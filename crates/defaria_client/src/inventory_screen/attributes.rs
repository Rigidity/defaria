//! What an item is like, in numbers: how fast a tool mines and how long it
//! lasts, what food gives back, what a wire carries. An item's page on the
//! inventory screen shows these ([`attributes`]), and two alike are compared
//! by them ([`compare`]): a tool with another part, or what's to be made
//! with what the player carries.
//!
//! They're of what the engine itself reads from an item's file, so another
//! mod's tools, food and wires have them without saying anything.

use std::cmp::Ordering;

use defaria_core::{
    content::{Content, FULL_FLUID, ItemState, Solver, ToolStats},
    crafting::shared_name,
    durability,
    inventory::{Inventory, ItemStack},
    portable::{CAPACITY, Cell, WORK_WATTS, lift_of},
    stats::HEALTH,
    tool_parts::part_on,
};

use crate::{
    stats_hud::HEALTH_NAME,
    ui::{
        fluid_name,
        format::{format_energy, format_power, format_seconds, format_weight},
        format_fluid,
        slot::charge_text,
    },
};

/// The one attribute everything has.
const WEIGHT: &str = "Weight";
const USES: &str = "Uses left";
const CHARGE: &str = "Charge";
/// What follows a broken tool's numbers.
const MENDED: &str = " once mended";

/// Which way a number goes for the better.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Better {
    More,
    Less,
}

/// What an attribute is of, which is what two are matched by: a mod may call
/// two of them the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    /// The engine's own, by its name.
    Own(&'static str),
    /// A stat food gives back, by its id.
    Feeds(String),
    /// How much of a fluid is in it.
    Fluid(String),
}

/// One number of an item's.
#[derive(Debug, Clone, PartialEq)]
pub struct Attribute {
    pub key: Key,
    pub name: String,
    pub value: f32,
    /// The value in words, with its unit.
    pub text: String,
    pub better: Better,
    /// What a broken tool's would be once it's mended, which the words say,
    /// while `value` is what it is now: none.
    pub mended: Option<f32>,
}

impl Attribute {
    fn new(name: &'static str, value: f32, text: impl Into<String>, better: Better) -> Self {
        Self {
            key: Key::Own(name),
            name: name.to_owned(),
            value,
            text: text.into(),
            better,
            mended: None,
        }
    }

    fn is_weight(&self) -> bool {
        self.key == Key::Own(WEIGHT)
    }

    /// Its value, the higher the better.
    fn worth(&self) -> f32 {
        match self.better {
            Better::More => self.value,
            Better::Less => -self.value,
        }
    }
}

/// How an attribute changes, from one item to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Better,
    Worse,
    Same,
}

/// An attribute of an item, and what it was of the one it's compared with.
#[derive(Debug, Clone, PartialEq)]
pub struct Compared {
    pub now: Attribute,
    /// The other's, in words, if it has it and it reads differently.
    pub was: Option<String>,
    pub change: Change,
}

/// A number to two digits after the point, with none it doesn't need.
fn short(value: f32) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// What one of `stack` is like. What it weighs is last, and everything has
/// that.
pub fn attributes(content: &Content, stack: &ItemStack) -> Vec<Attribute> {
    use Better::{Less, More};
    let (Some(info), Some(item)) = (content.item_state(stack.item), content.item_of(stack.item))
    else {
        return Vec::new();
    };
    let mut all = Vec::new();
    if let Some(tool) = content.tool(stack.item) {
        tool_attributes(&tool, durability::is_broken(content, stack), &mut all);
    }
    if let Some(cell) = Cell::read(content, stack) {
        let charge = charge_text(cell);
        all.push(Attribute::new(CHARGE, cell.charge as f32, charge, More));
        let rated = info.stat(CAPACITY).unwrap_or_default();
        let holds = format_energy(rated as u64);
        all.push(Attribute::new("Holds, new", rated, holds, More));
    } else if let Some(left) = durability::durability(content, stack) {
        let (uses, most) = left.uses();
        let text = match left.is_worn() {
            true => format!("{uses} of {most}"),
            false => most.to_string(),
        };
        all.push(Attribute::new(USES, uses as f32, text, More));
    }
    if let Some(watts) = info.stat(WORK_WATTS) {
        all.push(Attribute::new(
            "Power used",
            watts,
            format_power(watts as u64),
            Less,
        ));
    }
    if let Some(lift) = lift_of(content, stack) {
        let seconds = info.stat(CAPACITY).unwrap_or_default() / lift.watts as f32;
        all.extend([
            Attribute::new(
                "Climbing speed",
                lift.speed as f32,
                format!("{} m/s", short(lift.speed as f32)),
                More,
            ),
            Attribute::new(
                "Thrust",
                lift.acceleration as f32,
                short(lift.acceleration as f32),
                More,
            ),
            Attribute::new("Climbs for, new", seconds, format_seconds(seconds), More),
        ]);
    }
    if let Some(food) = &item.food {
        for (stat, amount) in &food.feeds {
            let name = match content.stat(stat) {
                Some(stat) => stat.name.as_str(),
                None if stat == HEALTH => HEALTH_NAME,
                None => continue,
            };
            all.push(Attribute {
                key: Key::Feeds(stat.to_string()),
                name: name.to_owned(),
                ..Attribute::new("", *amount, format!("{amount:+}"), More)
            });
        }
    }
    if let Some(wear) = &item.wear {
        let share = |value: f32| format!("{}%", (value * 100.0).round());
        for (name, value, text) in [
            (
                "Carry more",
                wear.max_weight,
                format!("+{}", format_weight(wear.max_weight)),
            ),
            (
                "Stops contact harm",
                wear.contact_protection,
                share(wear.contact_protection),
            ),
            (
                "Saves breath",
                wear.breath_protection,
                share(wear.breath_protection),
            ),
        ] {
            if value > 0.0 {
                all.push(Attribute::new(name, value, text, More));
            }
        }
    }
    if let Some(capacity) = item.fluid_capacity {
        let most = format_fluid(capacity);
        all.push(match &stack.data.fluid {
            Some(held) => {
                let text = format!("{} of {most}", format_fluid(held.amount));
                Attribute {
                    key: Key::Fluid(held.fluid.to_string()),
                    name: fluid_name(content, &held.fluid),
                    ..Attribute::new("", held.amount as f32, text, More)
                }
            }
            None => Attribute::new("Holds", capacity as f32, most, More),
        });
    }
    if let Some(conduit) = info.block.and_then(|block| content.conduit(block)) {
        let carries = match content.networks[conduit.network].solver {
            Solver::Energy => format_power(conduit.throughput as u64),
            Solver::Fluid => {
                let amount = conduit.throughput * f32::from(FULL_FLUID);
                format!("{}/s", format_fluid(amount as u64))
            }
            Solver::Item => format!("{}/s", short(conduit.throughput)),
        };
        all.push(Attribute::new("Carries", conduit.throughput, carries, More));
        if let Some(spans) = conduit.spans {
            let reach = format!("{} blocks", spans.reach);
            all.push(Attribute::new(
                "Cables reach",
                spans.reach as f32,
                reach,
                More,
            ));
            let most = spans.most.to_string();
            all.push(Attribute::new(
                "Holds cables",
                spans.most as f32,
                most,
                More,
            ));
        }
    }
    let light = (item.light)
        .or(item.wear.as_ref().map(|wear| wear.light))
        .or(info.block.map(|block| content.state(block).light));
    let light = light.and_then(|light| light.into_iter().max()).unwrap_or(0);
    if light > 0 {
        let value = f32::from(light);
        all.push(Attribute::new("Light", value, light.to_string(), More));
    }
    let weight = stack.weight_each(content);
    all.push(Attribute::new(WEIGHT, weight, format_weight(weight), Less));
    all
}

/// A `broken` tool mines as a bare hand does, so how it would is only what
/// it's like once it's mended: no better than another that works.
fn tool_attributes(tool: &ToolStats, broken: bool, all: &mut Vec<Attribute>) {
    use Better::{Less, More};
    let speed = tool.damage / tool.interval;
    let hot = tool.heat.map(|heat| speed * heat.speed);
    for (name, value) in [
        ("Mining speed", Some(speed)),
        ("Speed once hot", hot),
        ("Tool level", Some(tool.level)),
    ] {
        let Some(value) = value else {
            continue;
        };
        all.push(match broken {
            true => Attribute {
                mended: Some(value),
                ..Attribute::new(name, 0.0, short(value) + MENDED, More)
            },
            false => Attribute::new(name, value, short(value), More),
        });
    }
    if let Some(heat) = tool.heat {
        for (name, rate, better) in [
            ("Overheats after", heat.heating, More),
            ("Cools down in", heat.cooling, Less),
        ] {
            if rate > 0.0 {
                let seconds = 1.0 / rate;
                all.push(Attribute::new(
                    name,
                    seconds,
                    format_seconds(seconds),
                    better,
                ));
            }
        }
    }
}

/// What a loose part brings to `tool` as part `index` of it: those attributes
/// of the tool's that are the part's doing, which are those another material
/// there would change.
pub fn part_attributes(
    content: &Content,
    part: &ItemStack,
    (tool, index): (ItemState, usize),
) -> Option<Vec<Attribute>> {
    let with = |part: ItemState| content.with_part(tool, index, part);
    let kind = content.item_of(part.item)?;
    let others: Vec<Vec<Attribute>> = (kind.first_state..kind.first_state + kind.state_count)
        .filter_map(|state| {
            Some(attributes(
                content,
                &ItemStack::one(with(ItemState(state))?),
            ))
        })
        .collect();
    let mut fitted = ItemStack::one(with(part.item)?);
    let wears = content.parts(tool)[index].wears;
    if wears {
        fitted.data.wear = part.data.wear;
        fitted.data.table = part.data.table.clone();
    }
    let mut own = attributes(content, &fitted);
    own.retain(|attribute| {
        // How worn it is is its own, whatever it's made of.
        let own = wears && [USES, CHARGE].map(Key::Own).contains(&attribute.key);
        let differs = || {
            others.iter().any(|other| {
                (other.iter().find(|other| other.key == attribute.key))
                    .is_none_or(|other| other.text != attribute.text)
            })
        };
        !attribute.is_weight() && (own || differs())
    });
    Some(own)
}

/// What a kind of tool is called, of any material, or as `tool` is if they've
/// no name in common.
fn kind_name(content: &Content, tool: ItemState) -> Option<String> {
    let any = content.item_of(tool)?;
    let names: Vec<&str> = (any.first_state..any.first_state + any.state_count)
        .filter_map(|state| content.item_name(ItemState(state)))
        .collect();
    shared_name(&names).or_else(|| content.item_name(tool).map(str::to_owned))
}

/// Numbers under a title that says what they're of, and what they're beside.
#[derive(Debug, Clone, PartialEq)]
pub struct Numbers {
    pub title: String,
    pub rows: Vec<Compared>,
    /// Which copy of a tool has the part that a loose one is beside.
    pub beside: Option<u64>,
}

/// Which of two is better: by the first number, which matters most, and if
/// they're as good by that, by the next.
fn better(a: &[Attribute], b: &[Attribute]) -> Ordering {
    let worths = a
        .iter()
        .zip(b)
        .map(|(a, b)| a.worth().total_cmp(&b.worth()));
    worths.fold(Ordering::Equal, Ordering::then)
}

/// What a loose part is like on a tool, if it's one: beside the best that's
/// on a tool the player carries and isn't just like it, or if there's none,
/// on a tool they carry or else the first there is.
fn part_numbers(content: &Content, inventory: &Inventory, part: &ItemStack) -> Option<Numbers> {
    let places: Vec<(ItemState, usize)> = content.part_of(part.item).collect();
    let kind = |item: ItemState| content.item_state(item).map(|info| info.item);
    let carried: Vec<(&ItemStack, usize)> = (inventory.entries().iter())
        .flat_map(|tool| {
            let at = places
                .iter()
                .filter(move |(of, _)| kind(*of) == kind(tool.item));
            at.map(move |&(_, index)| (tool, index))
        })
        .collect();
    let beside = (carried.iter())
        .filter_map(|&(tool, index)| {
            let had = part_on(content, tool, index)?;
            let was = part_attributes(content, &had, (tool.item, index))?;
            let own = part_attributes(content, part, (tool.item, index))?;
            // One of the same material may still be more or less worn.
            (had.item != part.item || was != own).then_some((tool, had, own, was))
        })
        .max_by(|(.., a), (.., b)| better(a, b));
    let copy = beside.as_ref().and_then(|(tool, ..)| tool.data.copy);
    let (title, was, own) = match beside {
        Some((tool, had, own, was)) => {
            let name = |stack: &ItemStack| content.item_name(stack.item).unwrap_or_default();
            (
                format!("Beside the {} on your {}", name(&had), name(tool)),
                was,
                own,
            )
        }
        None => {
            let place = (carried.first()).map(|&(tool, index)| (tool.item, index));
            let place = place.or_else(|| places.first().copied())?;
            let tool = kind_name(content, place.0)?;
            let own = part_attributes(content, part, place)?;
            (format!("Fitted to: {tool}"), Vec::new(), own)
        }
    };
    (!own.is_empty()).then(|| Numbers {
        title,
        rows: compare(&was, own),
        beside: copy,
    })
}

/// What `stack` is like beside what's worn where it would go.
pub fn beside_worn(content: &Content, stack: &ItemStack, worn: &ItemStack) -> Numbers {
    Numbers {
        title: format!(
            "Beside the {} you're wearing",
            content.item_name(worn.item).unwrap_or_default()
        ),
        rows: changes(&attributes(content, worn), attributes(content, stack)),
        beside: None,
    }
}

/// What `stack` is like, beside the closest thing the player carries that it
/// could take the place of: for a part, the one on a tool of theirs, and
/// otherwise the best they have of the same item. `None` for what has
/// nothing to say but its weight.
pub fn numbers(content: &Content, inventory: &Inventory, stack: &ItemStack) -> Option<Numbers> {
    if content.part_of(stack.item).next().is_some() {
        return part_numbers(content, inventory, stack);
    }
    let name = |stack: &ItemStack| content.item_name(stack.item).unwrap_or_default();
    let own = attributes(content, stack);
    if own.iter().all(Attribute::is_weight) {
        return None;
    }
    let kind = |item: ItemState| content.item_state(item).map(|info| info.item);
    let carried = (inventory.entries().iter())
        .filter(|other| kind(other.item) == kind(stack.item) && other.item != stack.item)
        .map(|other| (other, attributes(content, other)))
        .max_by(|(_, a), (_, b)| better(a, b));
    Some(match carried {
        Some((other, was)) => Numbers {
            title: format!("Beside your {}", name(other)),
            rows: compare(&was, own),
            beside: None,
        },
        None => Numbers {
            title: "What it's like".to_owned(),
            rows: compare(&[], own),
            beside: None,
        },
    })
}

/// What becomes of one thing as it changes: every attribute that does, first,
/// with those it loses, and then the rest.
pub fn changes(was: &[Attribute], now: Vec<Attribute>) -> Vec<Compared> {
    let lost = was
        .iter()
        .filter(|old| now.iter().all(|now| now.key != old.key));
    let lost: Vec<Compared> = lost
        .map(|old| Compared {
            now: Attribute {
                value: 0.0,
                text: "none".to_owned(),
                ..old.clone()
            },
            was: Some(old.text.clone()),
            change: match old.better {
                // It did nothing for them.
                _ if old.value == 0.0 => Change::Same,
                Better::More => Change::Worse,
                Better::Less => Change::Better,
            },
        })
        .collect();
    let mut rows = compare(was, now);
    for row in &mut rows {
        // What it gains it had none of.
        let new = was.iter().all(|old| old.key != row.now.key);
        if new && !was.is_empty() {
            row.was = Some("none".to_owned());
            row.change = match row.now.better {
                _ if row.now.value == 0.0 => Change::Same,
                Better::More => Change::Better,
                Better::Less => Change::Worse,
            };
        }
    }
    rows.extend(lost);
    rows.sort_by_key(|row| row.was.is_none());
    rows
}

/// `now` beside `was`, attribute by attribute. What only `was` has is left
/// out: they're compared to choose `now`.
pub fn compare(was: &[Attribute], now: Vec<Attribute>) -> Vec<Compared> {
    (now.into_iter())
        .map(|now| {
            let old = was.iter().find(|old| old.key == now.key);
            let differs = old.filter(|old| old.text != now.text);
            let change = match (differs, now.better) {
                (None, _) => Change::Same,
                // More than a broken one does now, but less than it says.
                (Some(old), _) if old.mended.is_some_and(|mended| mended > now.value) => {
                    Change::Same
                }
                (Some(old), Better::More) if now.value > old.value => Change::Better,
                (Some(old), Better::Less) if now.value < old.value => Change::Better,
                (Some(old), _) if now.value == old.value => Change::Same,
                _ => Change::Worse,
            };
            // With both broken, saying so once is enough.
            let both = now.mended.is_some();
            let was = differs.map(|old| match old.text.strip_suffix(MENDED) {
                Some(value) if both => value.to_owned(),
                _ => old.text.clone(),
            });
            Compared { was, now, change }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::fixture;

    fn attribute(name: &'static str, value: f32, better: Better) -> Attribute {
        Attribute::new(name, value, value.to_string(), better)
    }

    fn one(id: &str, values: &[(&str, &str)]) -> ItemStack {
        ItemStack::one(fixture().item(id).unwrap().state(values).unwrap())
    }

    /// More is better of some things and worse of others. What changes is
    /// first, with what's gained and lost, which was or is none.
    #[test]
    fn what_changes_comes_first_and_says_which_way() {
        use Better::{Less, More};
        let was = [
            attribute("Speed", 2.0, More),
            attribute("Level", 1.0, More),
            attribute("Light", 5.0, More),
            attribute("Weight", 3.0, Less),
        ];
        let now = vec![
            attribute("Level", 1.0, More),
            attribute("Speed", 4.0, More),
            attribute("Charge", 9.0, More),
            attribute("Weight", 6.0, Less),
        ];
        let rows: Vec<_> = (changes(&was, now).into_iter())
            .map(|row| (row.now.name, row.was, row.now.text, row.change))
            .collect();
        let row = |name: &str, was: Option<&str>, now: &str, change| {
            (
                name.to_owned(),
                was.map(str::to_owned),
                now.to_owned(),
                change,
            )
        };
        assert_eq!(
            rows,
            [
                row("Speed", Some("2"), "4", Change::Better),
                row("Charge", Some("none"), "9", Change::Better),
                row("Weight", Some("3"), "6", Change::Worse),
                row("Light", Some("5"), "none", Change::Worse),
                row("Level", None, "1", Change::Same),
            ]
        );
    }

    /// A tool's numbers are of this copy, as worn as it is. What a part
    /// brings is only what it decides: a chain how fast and long it cuts, a
    /// body how soon it's hot.
    #[test]
    fn a_part_has_the_numbers_it_decides() {
        let content = fixture();
        let names = |all: &[Attribute]| -> Vec<String> {
            all.iter().map(|attribute| attribute.name.clone()).collect()
        };
        let iron = [("chain", "fixture:iron"), ("body", "fixture:iron")];
        let mut saw = one("fixture:chainsaw", &iron);
        saw.data.wear = 10;
        let all = attributes(content, &saw);
        let left = all.iter().find(|a| a.name == "Uses left").unwrap();
        let (uses, most) = durability::durability(content, &saw).unwrap().uses();
        assert_eq!(left.text, format!("{uses} of {most}"));

        let of = |id| {
            let part = one(id, &[("metal", "fixture:iron")]);
            let place = content.part_of(part.item).next().unwrap();
            part_attributes(content, &part, place).unwrap()
        };
        assert_eq!(kind_name(content, saw.item).unwrap(), "Chainsaw");
        let chain = of("fixture:saw_chain");
        let body = of("fixture:chainsaw_body");
        for name in ["Mining speed", "Uses left"] {
            assert!(names(&chain).contains(&name.to_owned()), "{chain:?}");
            assert!(!names(&body).contains(&name.to_owned()), "{body:?}");
        }
        assert!(
            names(&body).contains(&"Overheats after".to_owned()),
            "{body:?}"
        );
        assert_eq!(content.part_of(saw.item).count(), 0);
    }

    /// A loose cell says its charge even when it's empty, as another of its
    /// material is.
    #[test]
    fn a_loose_cell_says_its_charge() {
        let thing = |name: &str, rest: &str| {
            format!(
                r#"{{ name: "{name}", texture: "fixture:mushroom", hardness: 1, unique: true, category: "fixture:tools", {rest} }}"#
            )
        };
        let of = |part: &str| {
            format!(
                r#"stats: {{ cell_capacity: 1000, tool_durability: 100 }},
                   properties: {{ {part}: {{ materials: ["fixture:iron"], default: "fixture:iron" }} }}"#
            )
        };
        let rig = of("cell") + r#", parts: { cell: { item: "cell", wears: true } }"#;
        let content = defaria_core::testing::test_content(&[
            ("items/cell.json5", &thing("Cell", &of("metal"))),
            ("items/rig.json5", &thing("Rig", &rig)),
        ]);
        let cell = ItemStack::one(content.default_item("test:cell").unwrap());
        let place = content.part_of(cell.item).next().unwrap();
        let all = part_attributes(&content, &cell, place).unwrap();
        let said: Vec<_> = (all.iter().map(|a| (a.name.as_str(), a.text.as_str()))).collect();
        assert_eq!(said, [("Charge", "0 J of 1 kJ")]);
    }

    /// What's looked at is beside what the player has of its kind; something
    /// with nothing to say but its weight says nothing.
    #[test]
    fn numbers_are_beside_what_the_player_has() {
        let content = fixture();
        let pickaxe = |head| {
            one(
                "fixture:pickaxe",
                &[("head", head), ("handle", "fixture:oak")],
            )
        };
        let (stone, iron) = (pickaxe("fixture:stone"), pickaxe("fixture:iron"));
        let mut inventory = Inventory::new();
        let alone = numbers(content, &inventory, &iron).unwrap();
        assert!(alone.rows.iter().all(|row| row.was.is_none()));
        inventory.add(content, stone.clone());
        let beside = numbers(content, &inventory, &iron).unwrap();
        assert_eq!(beside.title, "Beside your Stone Pickaxe");
        let speed = (beside.rows.iter()).find(|row| row.now.name == "Mining speed");
        let speed = speed.unwrap();
        let was = attributes(content, &stone);
        assert_eq!(speed.was.as_ref(), Some(&was[0].text));
        let log = ItemStack::one(content.default_item("fixture:log").unwrap());
        assert_eq!(numbers(content, &inventory, &log), None);
    }

    /// A broken tool is no better for how it would be once it's mended.
    #[test]
    fn a_broken_tool_isnt_an_improvement() {
        let content = fixture();
        let pickaxe = |head| {
            let values = [("head", head), ("handle", "fixture:oak")];
            one("fixture:pickaxe", &values)
        };
        let (stone, mut iron) = (pickaxe("fixture:stone"), pickaxe("fixture:iron"));
        iron.data.wear = durability::most(content, iron.item).unwrap();
        let rows = compare(&attributes(content, &stone), attributes(content, &iron));
        let speed = rows
            .iter()
            .find(|row| row.now.name == "Mining speed")
            .unwrap();
        assert!(speed.now.text.ends_with(" once mended"), "{speed:?}");
        assert_eq!(speed.change, Change::Worse);
        // Nor is one that works better than what a broken one would be, if it
        // isn't.
        let change = |was: &ItemStack, now: &ItemStack| {
            let rows = compare(&attributes(content, was), attributes(content, now));
            let speed = rows.iter().find(|row| row.now.name == "Mining speed");
            speed.unwrap().change
        };
        assert_eq!(change(&iron, &stone), Change::Same);
        let mut broken_stone = stone.clone();
        broken_stone.data.wear = durability::most(content, stone.item).unwrap();
        let working = pickaxe("fixture:iron");
        assert_eq!(change(&broken_stone, &working), Change::Better);
        // Of two that are, it's said once.
        let rows = compare(
            &attributes(content, &broken_stone),
            attributes(content, &iron),
        );
        let speed = rows.iter().find(|row| row.now.name == "Mining speed");
        let speed = speed.unwrap();
        let was = speed.was.as_deref().unwrap();
        assert!(was.parse::<f32>().is_ok(), "{speed:?}");
        assert!(speed.now.text.ends_with(" once mended"), "{speed:?}");
        assert_eq!(speed.change, Change::Same);
    }

    /// What's in something is among its numbers, and in what it weighs.
    #[test]
    fn a_bucket_says_whats_in_it() {
        let content = fixture();
        let mut bucket = one("fixture:bucket", &[]);
        let weight = |all: &[Attribute]| all.last().unwrap().value;
        let empty = attributes(content, &bucket);
        assert!(empty.iter().any(|a| a.name == "Holds"), "{empty:?}");
        bucket.data = defaria_core::inventory::model::ItemData::holding("fixture:water", 500);
        let full = attributes(content, &bucket);
        let water = full.iter().find(|a| a.name == "Water").unwrap();
        assert!(water.text.starts_with("500 L of "), "{water:?}");
        assert!(weight(&full) > weight(&empty));
    }

    /// Each kind of thing says what's its own, with its unit, before what it
    /// weighs.
    #[test]
    fn each_kind_of_thing_has_its_numbers() {
        let item = |rest: &str| {
            format!(
                r#"{{ name: "Thing", texture: "fixture:mushroom", hardness: 1, weight: 1, category: "fixture:tools", {rest} }}"#
            )
        };
        let content = defaria_core::testing::test_content(&[
            (
                "items/welder.json5",
                &item("unique: true, stats: { work_watts: 1500 }"),
            ),
            (
                "items/vest.json5",
                &item(
                    r#"unique: true, wear: { slots: ["back"], light: [2, 7, 1], adds: {
                    max_weight: 40, contact_protection: 0.75, breath_protection: 0.5 } }"#,
                ),
            ),
        ]);
        let said = |id: &str, values: &[(&str, &str)]| -> Vec<String> {
            let item = content.item(id).unwrap().state(values).unwrap();
            let mut all = attributes(&content, &ItemStack::one(item));
            assert_eq!(all.pop().unwrap().name, WEIGHT, "{id}");
            (all.into_iter())
                .map(|attribute| format!("{}: {}", attribute.name, attribute.text))
                .collect()
        };
        assert_eq!(said("fixture:ration", &[]), ["Hunger: +30"]);
        assert_eq!(said("test:welder", &[]), ["Power used: 1.5 kW"]);
        assert_eq!(
            said("test:vest", &[]),
            [
                "Carry more: +40",
                "Stops contact harm: 75%",
                "Saves breath: 50%",
                "Light: 7"
            ]
        );
        assert_eq!(said("fixture:blue_lamp", &[]), ["Light: 15"]);
        let copper = [("metal", "fixture:copper")];
        let frame = [("frame", "fixture:copper")];
        assert_eq!(said("fixture:wire", &copper), ["Carries: 1 kW"]);
        let pole = [
            "Carries: 4 kW",
            "Cables reach: 12 blocks",
            "Holds cables: 3",
        ];
        assert_eq!(said("fixture:power_pole", &[]), pole);
        assert_eq!(said("fixture:pipe", &copper), ["Carries: 1,250 L/s"]);
        assert_eq!(said("fixture:tube", &frame), ["Carries: 5/s"]);

        // Half worn, a cell holds half what it's rated for.
        let mut pack = ItemStack::one(content.default_item("fixture:flight_pack").unwrap());
        pack.data.wear = durability::most(&content, pack.item).unwrap() / 2;
        defaria_core::portable::charge(&content, &mut pack, 20_000);
        let all = attributes(&content, &pack);
        let said: Vec<_> = (all.iter().map(|a| (a.name.as_str(), a.text.as_str()))).collect();
        assert_eq!(
            said[..2],
            [("Charge", "20 kJ of 50 kJ"), ("Holds, new", "100 kJ")]
        );
        assert!(said.iter().all(|(name, _)| *name != "Uses left"));
        // Gaining or losing an empty one is no better and no worse.
        let empty = one("fixture:flight_pack", &[]);
        for (stack, change) in [(&pack, true), (&empty, false)] {
            let light = || attributes(&content, &one("fixture:lamp_cap", &[]));
            let own = || attributes(&content, stack);
            let of = |rows: Vec<Compared>| {
                let row = rows.into_iter().find(|row| row.now.name == CHARGE);
                row.unwrap().change
            };
            let (gained, lost) = match change {
                true => (Change::Better, Change::Worse),
                false => (Change::Same, Change::Same),
            };
            assert_eq!(of(changes(&light(), own())), gained);
            assert_eq!(of(changes(&own(), light())), lost);
        }
        for flies in [
            ("Climbing speed", "12 m/s"),
            ("Thrust", "80"),
            ("Climbs for, new", "100 s"),
        ] {
            assert!(said.contains(&flies), "{said:?}");
        }
    }

    /// Of several the player has, it's beside the best; and a part is beside
    /// one that isn't the same.
    #[test]
    fn numbers_are_beside_the_best_and_not_the_same() {
        let content = fixture();
        let pickaxe = |head, handle| {
            let values = [("head", head), ("handle", handle)];
            one("fixture:pickaxe", &values)
        };
        let stone = pickaxe("fixture:stone", "fixture:oak");
        let iron = pickaxe("fixture:iron", "fixture:oak");
        let other = pickaxe("fixture:iron", "fixture:birch");
        for carried in [[&stone, &iron], [&iron, &stone]] {
            let mut inventory = Inventory::new();
            for tool in carried {
                inventory.add(content, tool.clone());
            }
            let beside = numbers(content, &inventory, &other).unwrap();
            assert_eq!(beside.title, "Beside your Iron Pickaxe");
        }

        let saw = |chain| {
            one(
                "fixture:chainsaw",
                &[("chain", chain), ("body", "fixture:iron")],
            )
        };
        let chain = one("fixture:saw_chain", &[("metal", "fixture:iron")]);
        let mut inventory = Inventory::new();
        inventory.add(content, saw("fixture:iron"));
        let title = |inventory: &Inventory| numbers(content, inventory, &chain).unwrap().title;
        assert_eq!(title(&inventory), "Fitted to: Chainsaw");
        // One just like it but for its wear is worth comparing.
        let mut worn = saw("fixture:iron");
        worn.data.wear = 50 * durability::WEAR_PER_USE;
        let mut with_worn = Inventory::new();
        with_worn.add(content, worn);
        let beside = numbers(content, &with_worn, &chain).unwrap();
        assert!(beside.title.starts_with("Beside the Iron "));
        let changed: Vec<&str> = (beside.rows.iter().filter(|row| row.was.is_some()))
            .map(|row| row.now.name.as_str())
            .collect();
        assert_eq!(changed, ["Uses left"]);
        // Though there's only the one material it comes in.
        let plain = defaria_core::testing::test_content(&[
            (
                "items/edge.json5",
                r##"{ name: "Edge", texture: "fixture:mushroom", hardness: 1, unique: true,
                     category: "fixture:materials",
                     properties: { metal: { materials: ["fixture:iron"], default: "fixture:iron" } } }"##,
            ),
            (
                "items/reaper.json5",
                r##"{ name: "Reaper", texture: "fixture:mushroom", hardness: 1, unique: true,
                     category: "fixture:tools",
                     properties: { edge: { materials: ["fixture:iron"], default: "fixture:iron" } },
                     parts: { edge: { item: "edge", wears: true } },
                     tool: { kind: "axe", interval: 0.1, damage: 5, durability: 300 } }"##,
            ),
        ]);
        let of = |id, wear| {
            let mut stack = ItemStack::one(plain.default_item(id).unwrap());
            stack.data.wear = wear * durability::WEAR_PER_USE;
            stack
        };
        let mut inventory = Inventory::new();
        inventory.add(&plain, of("test:reaper", 50));
        let beside = numbers(&plain, &inventory, &of("test:edge", 0)).unwrap();
        let row = &beside.rows[0];
        assert_eq!(
            (row.was.as_deref(), row.now.text.as_str(), row.change),
            (Some("250 of 300"), "300", Change::Better)
        );
        inventory.add(content, saw("fixture:copper"));
        assert!(title(&inventory).starts_with("Beside the Copper "));
    }

    /// A part that goes on several tools is as it is on the one the player
    /// has.
    #[test]
    fn numbers_go_by_the_tool_the_player_has() {
        let content = defaria_core::testing::test_content(&[(
            "items/ripper.json5",
            r##"{ name: "Ripper", texture: "fixture:mushroom", hardness: 1, unique: true,
                 category: "fixture:tools",
                 properties: { chain: { materials: "#metal", default: "fixture:iron" } },
                 parts: { chain: { item: "fixture:saw_chain", wears: true } },
                 tool: { kind: "axe", interval: 0.1, durability: { materials: { chain: 1 }, default: 300 },
                         damage: { base: 40, materials: { chain: 100 }, default: 5 } } }"##,
        )]);
        let one = |id: &str, values: &[(&str, &str)]| {
            ItemStack::one(content.item(id).unwrap().state(values).unwrap())
        };
        let (iron, copper) = ("fixture:iron", "fixture:copper");
        let chain = one("fixture:saw_chain", &[("metal", copper)]);
        let ripper = |metal| one("test:ripper", &[("chain", metal)]);
        let speed = |stack: &ItemStack| {
            let all = attributes(&content, stack).into_iter();
            all.filter(|a| a.name == "Mining speed")
                .map(|a| a.text)
                .next()
                .unwrap()
        };
        for metal in [iron, copper] {
            let mut inventory = Inventory::new();
            inventory.add(&content, ripper(metal));
            let numbers = numbers(&content, &inventory, &chain).unwrap();
            assert!(numbers.title.ends_with("Ripper"), "{}", numbers.title);
            let row = numbers
                .rows
                .iter()
                .find(|row| row.now.name == "Mining speed");
            let row = row.unwrap();
            assert_eq!(row.now.text, speed(&ripper(copper)));
            let was = (metal != copper).then(|| speed(&ripper(metal)));
            assert_eq!(row.was, was);
        }
    }

    /// Of numbers where less is better, the least is the best there is.
    #[test]
    fn the_best_isnt_always_the_most() {
        let watts = |value, better| Attribute::new("Power used", value, "", better);
        assert!(watts(5.0, Better::Less).worth() > watts(9.0, Better::Less).worth());
        assert!(watts(5.0, Better::More).worth() < watts(9.0, Better::More).worth());
    }

    /// A stat is matched by what it is, whatever a mod calls it.
    #[test]
    fn a_stat_may_have_the_name_of_another_number() {
        let content = defaria_core::testing::test_content(&[
            ("stats/bulk.json5", STAT),
            (
                "items/stew.json5",
                r#"{ name: "Stew", texture: "fixture:mushroom", hardness: 1, weight: 1,
                     category: "fixture:tools", food: { feeds: { bulk: 5 }, time: 1 } }"#,
            ),
        ]);
        let stew = ItemStack::one(content.default_item("test:stew").unwrap());
        let numbers = numbers(&content, &Inventory::new(), &stew).unwrap();
        let said: Vec<_> = (numbers.rows.iter())
            .map(|row| (row.now.name.as_str(), row.now.text.as_str()))
            .collect();
        assert_eq!(said, [("Weight", "+5"), ("Weight", "1")]);
    }

    const STAT: &str = r##"{ name: "Weight", max: 100, color: "#c8873a", order: 9, rate: 0 }"##;
}
