//! Something to make, on the inventory screen's page: how it comes out, not
//! which recipe makes it. Whatever ways the player knows to make just this,
//! they're used together, so six chunks are made of whichever ores they
//! carry ([`plan_outcome`]), and the page says what that uses, down to the
//! last one, and everything it gives ([`Ledger`]).
//!
//! The player still decides what goes in: clicking an ingredient it would
//! use leaves that alone ([`MakeChoice::keep`]), and the rest is worked out
//! again without it. Of several ways there's enough for, they pick which goes
//! first.
//!
//! While there's nothing to make it of, the page says what's missing for one
//! way, with buttons for the others. Ways are named by what sets them apart
//! ([`way_names`]).

use std::collections::BTreeMap;

use bevy::prelude::*;

use super::{
    attributes::numbers,
    crafting::{hand_ways, repair_text, seconds},
    outcome::{Batch, Have, Ledger},
    page::{
        Act, ByKind, Choice, ChoiceRow, Foot, Kept, PageView, Row, Section, Tone, Variant,
        choice_rows, has_line,
    },
};
use crate::ui::ItemSlot;
use defaria_core::{
    content::{Content, ItemState, Recipe, RecipeInput},
    crafting::{self, Craftable, MAX_REQUEST, craftable_items, input_name},
    durability,
    inventory::{Inventory, ItemStack},
    net::ClientMessage,
    recipe_knowledge::Known,
};

/// The hand recipe the player picked, by its id.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct PickedRecipe {
    pub current: Option<String>,
    /// Last chosen state and way for each item in this world.
    by_item: ByKind<String>,
}

impl PickedRecipe {
    pub(super) fn pick(&mut self, content: &Content, id: &str) {
        self.current = Some(id.to_owned());
        if let Some(item) = content
            .recipe(id)
            .and_then(Recipe::makes)
            .and_then(|state| content.item_of(state))
        {
            self.by_item.insert(item.first_state, id.to_owned());
        }
    }

    pub(super) fn for_item(&self, first_state: u32) -> Option<&str> {
        self.by_item
            .get(&first_state)
            .or(self.current.as_ref())
            .map(String::as_str)
    }
}

/// The copy the page last showed a repair of while it was worn, by its
/// number (`ItemData::copy`), and the repair's id. Once it's mended they
/// still show it, rather than another the repair covers that never was worn.
#[derive(Debug, Clone, Default, PartialEq)]
struct LastWorn(Option<(String, u64)>);

impl LastWorn {
    /// What to show `recipe` as: what it makes, or what it mends or, with
    /// nothing worn left, last did, while the player has it.
    fn shown(
        &mut self,
        content: &Content,
        inventory: &Inventory,
        recipe: &Recipe,
    ) -> Option<ItemState> {
        if let Some(worn) = crafting::most_worn(content, inventory, recipe) {
            self.0 = worn.data.copy.map(|copy| (recipe.id.clone(), copy));
            return Some(worn.item);
        }
        let last = self.0.as_ref().filter(|(id, _)| *id == recipe.id);
        last.and_then(|&(_, copy)| Some(inventory.copy(copy)?.item))
            // (Its head may have been changed since.)
            .filter(|item| (recipe.repair.iter()).any(|repair| repair.items.contains(item)))
            .or_else(|| crafting::shown_item(content, inventory, recipe))
    }
}

/// How many to make and what of, of the kind of thing that's picked.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct MakeChoice {
    /// How many, as many as there can be if that's fewer.
    pub amount: u32,
    /// What's carried that isn't to be used.
    pub keep: Kept,
    /// What these are for: another starts afresh.
    kind: Option<(usize, bool)>,
    last_worn: LastWorn,
}

impl Default for MakeChoice {
    fn default() -> Self {
        Self {
            amount: 1,
            keep: Kept::new(),
            kind: None,
            last_worn: LastWorn::default(),
        }
    }
}

/// What the player has that may go into something, without what's to be kept.
fn usable(inventory: &Inventory, keep: &Kept) -> Have {
    let mut have = craftable_items(inventory);
    have.retain(|item, _| !keep.contains(item));
    have
}

/// Up to `crafts` of just what `recipe` makes, by it and then by every other
/// way the player knows, those that need nothing made first before the rest.
/// A repair is done at most once for each worn thing it mends.
pub fn plan_outcome<'a>(
    content: &'a Content,
    inventory: &Inventory,
    recipe: &'a Recipe,
    known: Known,
    keep: &Kept,
    crafts: u32,
) -> Batch<'a> {
    let have = usable(inventory, keep);
    let repairs = crafting::repairs_left(content, inventory, recipe);
    let mut ways = hand_ways(content, recipe, known);
    if ways.len() > 1 {
        ways.sort_by_cached_key(|way| {
            let ready = crafting::craftable_known(content, &have, way, known) == Craftable::Now;
            (way.id != recipe.id, !ready)
        });
    }
    Batch::plan(
        content,
        &have,
        &ways,
        known,
        crafts.min(MAX_REQUEST).min(repairs),
    )
}

/// What asks the server for `batch`, a request for each way it's made by.
pub fn requests(batch: &Batch, keep: &Kept) -> Vec<ClientMessage> {
    (batch.parts.iter())
        .map(|(recipe, plan)| ClientMessage::Craft {
            recipe: recipe.id.clone(),
            count: plan.units,
            keep: keep.iter().copied().collect(),
        })
        .collect()
}

/// The states of the item `picked` makes that the player knows how to, each
/// by the recipe that gets there, which for the one it's on is `picked`.
fn variants(content: &Content, have: &Have, picked: &Recipe, known: Known) -> Vec<ChoiceRow> {
    let Some(state) = picked.makes() else {
        return Vec::new();
    };
    let Some(current) = content.item_state(state) else {
        return Vec::new();
    };
    if content.items[current.item].state_count == 1 {
        return Vec::new();
    }
    let variants: Vec<Variant> = (content.hand_recipes())
        .filter(|recipe| known.allows(&recipe.id))
        .filter_map(|recipe| {
            let makes = recipe.makes()?;
            let info = content.item_state(makes)?;
            if info.item != current.item || (makes == state && recipe.id != picked.id) {
                return None;
            }
            // Any way will do for the one that's picked.
            let able = |way: &Recipe| {
                crafting::craftable_known(content, have, way, known) != Craftable::No
            };
            Some(Variant {
                act: Act::Recipe(recipe.id.clone()),
                item: makes,
                values: &info.values,
                able: able(recipe)
                    || (makes == state
                        && hand_ways(content, picked, known)
                            .iter()
                            .any(|way| able(way))),
            })
        })
        .collect();
    choice_rows(content, state, &variants)
}

/// The page of the picked recipe's outcome, or none if it isn't known any
/// more.
pub fn making_page(
    content: &Content,
    inventory: &Inventory,
    known: Known,
    picked: &PickedRecipe,
    choice: &mut ResMut<MakeChoice>,
) -> Option<PageView> {
    let id = picked.current.as_ref().filter(|id| known.allows(id))?;
    let recipe = content.recipe(id)?;
    let item = {
        // Only remembered, which changes nothing that's shown.
        let choice = choice.bypass_change_detection();
        let item = choice.last_worn.shown(content, inventory, recipe)?;
        let kind = Some((content.item_state(item)?.item, recipe.repair.is_some()));
        if choice.kind != kind {
            (choice.kind, choice.amount) = (kind, 1);
            choice.keep.clear();
        }
        item
    };
    let keep = &choice.keep;
    let all = plan_outcome(content, inventory, recipe, known, keep, MAX_REQUEST);
    let most = all.crafts();
    let amount = choice.amount.clamp(1, most.max(1));
    // Going on from as many as there could be starts from there.
    if most > 0 && choice.amount > most {
        choice.bypass_change_detection().amount = most;
    }
    let batch = plan_outcome(content, inventory, recipe, known, &choice.keep, amount);
    let keep = &choice.keep;
    let have = usable(inventory, keep);
    let ledger = Ledger::of(content, &batch);
    let full = craftable_items(inventory);
    let count = |item: ItemState| full.get(&item).copied().unwrap_or(0);

    let mut uses = Vec::new();
    if most > 0 {
        for &(item, taken) in &ledger.takes {
            uses.push(Row {
                icon: Some(item),
                count: Some(taken.to_string()),
                note: format!("have {}", count(item)),
                tone: Tone::Dim,
                act: Some(Act::Keep(item)),
                tooltip: Some("Click to keep these and use something else.".into()),
                ..named(content, item)
            });
        }
        for &item in &ledger.keeps {
            uses.push(Row {
                icon: Some(item),
                note: "not used up".into(),
                tone: Tone::Dim,
                ..named(content, item)
            });
        }
        for &(item, made) in &ledger.on_the_way {
            uses.push(Row {
                icon: Some(item),
                count: Some(made.to_string()),
                note: "made first".into(),
                tone: Tone::Partly,
                dim: true,
                ..named(content, item)
            });
        }
    } else {
        for needed in needs(content, &have, recipe, false) {
            // Some of it is there, but to be kept.
            let held_back = !needed.enough()
                && (needed.icon).is_some_and(|item| keep.contains(&item) && needed.held == 0);
            uses.push(Row {
                icon: needed.icon,
                count: Some(needed.count.to_string()),
                name: needed.name.clone(),
                note: match held_back {
                    true => "only what you're keeping".to_owned(),
                    false => needed.note(),
                },
                tone: needed.tone(),
                ..default()
            });
        }
    }
    for &item in keep {
        uses.push(Row {
            icon: Some(item),
            dim: true,
            note: format!("keeping {}", count(item)),
            tone: Tone::Dim,
            act: Some(Act::Keep(item)),
            tooltip: Some("Click to use these after all.".into()),
            ..named(content, item)
        });
    }

    let repair = recipe.repair.as_ref();
    let mut gives = gives(content, recipe, item, &batch, &ledger);
    if let Some(repair) = repair {
        let name = repair_text(content, Some(item), repair.share);
        gives.push(Row {
            icon: Some(item),
            name,
            ..default()
        });
    }
    let info = content.item_state(item)?;
    let mended = crafting::repairs_left(content, inventory, recipe) == 0;
    let mut choices = variants(content, &have, recipe, known);
    choices.extend(other_ways(content, &have, recipe, known, &batch));
    Some(PageView {
        slot: ItemSlot {
            durability: crafting::most_worn(content, inventory, recipe)
                .and_then(|stack| durability::durability(content, stack)),
            ..ItemSlot::item(item)
        },
        name: content.item_full_name(item).unwrap_or_default(),
        line: has_line(inventory, item, info.weight),
        about: content.item_about(item),
        choices,
        numbers: (repair.is_none())
            .then(|| numbers(content, inventory, &ItemStack::one(item)))
            .flatten(),
        sections: [("Uses", uses), ("Gives", gives)]
            .into_iter()
            .filter(|(_, rows)| !rows.is_empty())
            .map(|(title, rows)| Section {
                title: title.to_owned(),
                rows,
                ..default()
            })
            .collect(),
        foot: Foot::Make {
            label: match repair {
                Some(_) if amount > 1 => format!("Repair {amount}"),
                Some(_) => "Repair".to_owned(),
                None => format!("Make {}", made(recipe, &ledger, item)),
            },
            amount,
            most,
            make: (most > 0).then(|| Act::Make {
                by: (batch.parts.iter())
                    .map(|(recipe, plan)| (recipe.id.clone(), plan.units))
                    .collect(),
                keep: keep.iter().copied().collect(),
            }),
            says: match most {
                0 if repair.is_some() && mended => "Nothing left to mend.".to_owned(),
                0 if !keep.is_empty() => "Nothing else to make it of.".to_owned(),
                0 => "You can't make it yet.".to_owned(),
                _ if repair.is_some() => format!("Takes {}.", seconds(ledger.ticks)),
                most => {
                    let more = if most >= MAX_REQUEST { "+" } else { "" };
                    let all = made(recipe, &Ledger::of(content, &all), item);
                    let time = seconds(ledger.ticks);
                    format!("Takes {time}. Enough for {all}{more}.")
                }
            },
        },
        beside: true,
        ..default()
    })
}

/// How many `item`s come of it, or of making it once if there's nothing to.
fn made(recipe: &Recipe, ledger: &Ledger, item: ItemState) -> String {
    let given = ledger.gives.iter().find(|&&(given, ..)| given == item);
    let once = || Ledger::once(recipe).gives;
    let (least, most) = match given {
        Some(&(_, least, most)) => (least, most),
        None => (once().iter())
            .find(|&&(given, ..)| given == item)
            .map_or((1, 1), |&(_, least, most)| (least, most)),
    };
    range(least, most)
}

fn range(least: u32, most: u32) -> String {
    match least {
        _ if least == most => most.to_string(),
        0 => format!("up to {most}"),
        _ => format!("{least}-{most}"),
    }
}

/// Everything that comes of making it, what was asked for first: of what
/// there's enough for, or of one if there isn't.
fn gives(
    content: &Content,
    recipe: &Recipe,
    item: ItemState,
    batch: &Batch,
    ledger: &Ledger,
) -> Vec<Row> {
    let mut gives = ledger.gives.clone();
    if batch.parts.is_empty() {
        gives = Ledger::once(recipe).gives;
    }
    gives.sort_by_key(|&(given, ..)| given != item);
    (gives.into_iter())
        .map(|(given, least, most)| Row {
            icon: Some(given),
            count: Some(range(least, most)),
            ..named(content, given)
        })
        .collect()
}

fn named(content: &Content, item: ItemState) -> Row {
    Row {
        name: content.item_full_name(item).unwrap_or_default(),
        ..default()
    }
}

/// The known ways to make just what `recipe` does, if there are several: of
/// those there's enough for, which to use up first, or if there are none, all
/// of them, to see what each takes.
fn other_ways(
    content: &Content,
    have: &Have,
    recipe: &Recipe,
    known: Known,
    batch: &Batch,
) -> Option<ChoiceRow> {
    let mut ways = hand_ways(content, recipe, known);
    if ways.len() < 2 {
        return None;
    }
    let able: Vec<&str> = (ways.iter())
        .filter(|way| crafting::craftable_known(content, have, way, known) != Craftable::No)
        .map(|way| way.id.as_str())
        .collect();
    if !able.is_empty() {
        ways.retain(|way| able.contains(&way.id.as_str()));
    }
    // With nothing for the one that's picked, another goes first.
    let first = batch.parts.first().map_or(recipe, |(way, _)| way);
    let choices: Vec<Choice> = (ways.iter().zip(way_names(content, &ways)))
        .map(|(way, name)| Choice {
            act: Act::Recipe(way.id.clone()),
            name,
            icon: None,
            selected: way.id == first.id,
            able: !able.is_empty(),
        })
        .collect();
    (choices.len() > 1).then(|| ChoiceRow {
        label: if able.is_empty() {
            "Made from"
        } else {
            "Use first"
        }
        .to_owned(),
        choices,
    })
}

/// One kind of thing a recipe takes, and how the player stands for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Needed {
    /// What it's shown as: the item they have most of, or the first that
    /// would do.
    pub icon: Option<ItemState>,
    pub name: String,
    pub count: u32,
    pub held: u32,
    /// Needed, but not used up.
    pub keep: bool,
    /// Whether what's short is made first, of the rest they carry.
    pub made_first: bool,
}

impl Needed {
    pub fn enough(&self) -> bool {
        self.held >= self.count
    }

    /// How they stand for it, in words.
    pub fn note(&self) -> String {
        let note = if self.enough() {
            format!("have {}", self.held)
        } else if self.made_first && self.held == 0 {
            "made first".to_owned()
        } else if self.made_first {
            format!("have {}, rest made first", self.held)
        } else if self.held == 0 {
            "none".to_owned()
        } else {
            format!("only {}", self.held)
        };
        if self.keep {
            format!("{note}, not used up")
        } else {
            note
        }
    }

    /// What that's to the player.
    fn tone(&self) -> Tone {
        if self.enough() {
            Tone::Good
        } else if self.made_first {
            Tone::Partly
        } else {
            Tone::Bad
        }
    }
}

/// What `recipe` takes, for a player with `have` who can make it or not.
/// Inputs that take the same (a drill's bit and body of one metal) are
/// one, or each would seem to be there.
pub fn needs(
    content: &Content,
    have: &BTreeMap<ItemState, u32>,
    recipe: &Recipe,
    can_make: bool,
) -> Vec<Needed> {
    let mut inputs: Vec<(&RecipeInput, u32)> = Vec::new();
    for input in &recipe.inputs {
        let RecipeInput::Item { items, count, keep } = input else {
            continue;
        };
        let same = inputs.iter_mut().find(|(other, _)| {
            matches!(other, RecipeInput::Item { items: i, keep: k, .. } if i == items && k == keep)
        });
        match same {
            Some((_, total)) => *total += count,
            None => inputs.push((input, *count)),
        }
    }
    let mut needs = Vec::new();
    for (input, count) in inputs {
        let RecipeInput::Item { items, keep, .. } = input else {
            continue;
        };
        let held = crafting::held(have, input);
        let of = |item: &ItemState| have.get(item).copied().unwrap_or(0);
        // The first of those they have most of.
        let icon = items.iter().rev().max_by_key(|item| of(item)).copied();
        needs.push(Needed {
            icon,
            name: input_name(content, items),
            count,
            held,
            keep: *keep,
            made_first: can_make && held < count,
        });
    }
    needs
}

/// What each of several recipes for the same item is called: something
/// only it takes, or else all it takes that they don't all; then, if that
/// doesn't tell it from the others, how many it gives, or its number.
pub fn way_names(content: &Content, ways: &[&Recipe]) -> Vec<String> {
    let taken: Vec<Vec<&Vec<ItemState>>> = (ways.iter())
        .map(|way| {
            (way.inputs.iter())
                .filter_map(|input| match input {
                    RecipeInput::Item { items, .. } => Some(items),
                    RecipeInput::Fluid { .. } | RecipeInput::Energy(_) => None,
                })
                .collect()
        })
        .collect();
    let takers = |items: &Vec<ItemState>| taken.iter().filter(|way| way.contains(&items)).count();
    let by_what_it_takes: Vec<String> = (taken.iter())
        .map(|way| {
            let own = way.iter().find(|items| takers(items) == 1);
            let own = own.map(|items| input_name(content, items));
            own.unwrap_or_else(|| {
                let some = way.iter().filter(|items| takers(items) < ways.len());
                let names: Vec<String> = some.map(|items| input_name(content, items)).collect();
                names.join(" and ")
            })
        })
        .collect();
    let given = |way: &Recipe| way.item_outputs().next().map(|output| output.max);
    (ways.iter().zip(&by_what_it_takes).enumerate())
        .map(|(n, (way, name))| {
            if !name.is_empty()
                && by_what_it_takes
                    .iter()
                    .filter(|other| *other == name)
                    .count()
                    == 1
            {
                return name.clone();
            }
            let alike = ways.iter().filter(|other| given(other) == given(way));
            match given(way) {
                Some(count) if alike.count() == 1 => format!("{count} at once"),
                _ => format!("Way {}", n + 1),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use defaria_core::content::fixture;

    /// Three ways that share what they take in pairs are still told apart.
    #[test]
    fn three_ways_have_three_names() {
        let recipe = |a: &str, b: &str| {
            format!(
                r#"{{ tags: "hand", inputs: [{{ item: "fixture:{a}" }}, {{ item: "fixture:{b}" }}],
                      outputs: [{{ item: "fixture:bucket" }}], time: 1 }}"#
            )
        };
        let (a, b, c) = (
            recipe("glass", "stone"),
            recipe("glass", "lamp"),
            recipe("stone", "lamp"),
        );
        let content = defaria_core::testing::test_content(&[
            ("recipes/a.json5", &a),
            ("recipes/b.json5", &b),
            ("recipes/c.json5", &c),
        ]);
        let ways = ["test:a", "test:b", "test:c"].map(|id| content.recipe(id).unwrap());
        let names = way_names(&content, &ways);
        assert_eq!(
            names,
            [
                "Glass and Stone or similar",
                "Glass and Lamp",
                "Stone or similar and Lamp"
            ]
        );
    }

    /// Ways that take the same are told apart by how many they give, or
    /// numbered.
    #[test]
    fn ways_that_take_the_same_are_still_told_apart() {
        let content = fixture();
        let recipe = |id| content.recipe(id).unwrap();
        let saw = recipe("fixture:planks[wood=fixture:oak]");
        let split = recipe("fixture:split_planks[wood=fixture:oak]");
        assert_eq!(
            way_names(content, &[saw, split]),
            ["4 at once", "6 at once"]
        );
        assert_eq!(way_names(content, &[saw, saw]), ["Way 1", "Way 2"]);
    }

    /// Two inputs of the same thing are one, so that having enough for
    /// either but not both doesn't look like enough.
    #[test]
    fn a_recipe_adds_up_what_it_takes_twice() {
        let content = defaria_core::testing::test_content(&[(
            "recipes/twice.json5",
            r#"{ tags: "hand",
                 inputs: [{ item: "fixture:stone", count: 3 }, { item: "fixture:stone", count: 5 }],
                 outputs: [{ item: "fixture:glass" }], time: 1 }"#,
        )]);
        let mut inventory = Inventory::new();
        let stone = content.default_item("fixture:stone").unwrap();
        inventory.add(&content, ItemStack::new(stone, 6));
        let have = craftable_items(&inventory);
        let needs = needs(
            &content,
            &have,
            content.recipe("test:twice").unwrap(),
            false,
        );
        assert_eq!(needs.len(), 1);
        assert_eq!((needs[0].count, needs[0].held), (8, 6));
        assert_eq!(needs[0].icon, Some(stone));
        assert!(!needs[0].enough());
    }

    /// What a recipe needs but doesn't use up says so.
    #[test]
    fn a_recipe_says_what_it_keeps() {
        let content = defaria_core::testing::test_content(&[(
            "recipes/carve.json5",
            r#"{ tags: "hand",
                 inputs: [{ item: "fixture:knife", keep: true }],
                 outputs: [{ item: "fixture:glass" }], time: 1 }"#,
        )]);
        let carve = content.recipe("test:carve").unwrap();
        let needs = needs(&content, &Default::default(), carve, false);
        assert_eq!(needs[0].note(), "none, not used up");
    }

    const PICKAXE: &str = "fixture:rock_pickaxe[rock=fixture:stone,wood=fixture:oak]";

    fn carrying(logs: u32, stone: u32) -> Inventory {
        let content = fixture();
        let log = content.item("fixture:log").unwrap();
        let log = log.state(&[("wood", "fixture:oak")]).unwrap();
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(log, logs));
        let item = content.default_item("fixture:stone").unwrap();
        inventory.add(content, ItemStack::new(item, stone));
        inventory
    }

    fn picked(id: &str) -> PickedRecipe {
        PickedRecipe {
            current: Some(id.to_owned()),
            ..default()
        }
    }

    /// The page of recipe `id`, as `choice` has it.
    fn page(
        content: &Content,
        inventory: &Inventory,
        known: Known,
        id: &str,
        choice: &mut MakeChoice,
    ) -> PageView {
        let mut world = World::new();
        world.insert_resource(std::mem::take(choice));
        let (content, inventory, picked) = (content.clone(), inventory.clone(), picked(id));
        let known: Option<std::collections::BTreeSet<String>> = match known {
            Known::All => None,
            Known::Only(known) => Some(known.clone()),
        };
        let view = world
            .run_system_once(move |mut choice: ResMut<MakeChoice>| {
                let known = known.as_ref().map_or(Known::All, Known::Only);
                making_page(&content, &inventory, known, &picked, &mut choice)
            })
            .unwrap();
        *choice = world.remove_resource().unwrap();
        view.unwrap()
    }

    /// What a page's section says, a line each: how many, of what, and how
    /// the player stands for it.
    fn lines(view: &PageView, title: &str) -> Vec<String> {
        let section = view.sections.iter().find(|section| section.title == title);
        (section.into_iter().flat_map(|section| &section.rows))
            .map(|row| {
                let count = row.count.clone().unwrap_or_default();
                format!("{count} {}, {}", row.name, row.note)
            })
            .collect()
    }

    /// It says what's used up, what's made on the way and everything that
    /// comes of it, and while there isn't enough, what's missing.
    #[test]
    fn it_says_what_goes_in_and_what_comes_out() {
        let content = fixture();
        let mut choice = MakeChoice::default();
        let of = |inventory: &Inventory, choice: &mut MakeChoice| {
            page(content, inventory, Known::All, PICKAXE, choice)
        };
        let view = of(&carrying(3, 7), &mut choice);
        assert_eq!(
            lines(&view, "Uses"),
            [
                "1 Oak Log, have 3",
                "3 Stone, have 7",
                "4 Oak Planks, made first",
                "4 Oak Stick, made first"
            ]
        );
        let gives = lines(&view, "Gives");
        assert_eq!(gives[0], "1 Stone Pickaxe (Handle: Oak), ");
        // A log makes more sticks than it takes.
        assert!(
            gives[1..].iter().any(|line| line.contains("Oak Stick")),
            "{gives:?}"
        );
        let Foot::Make {
            label, most, make, ..
        } = &view.foot
        else {
            panic!("{view:#?}");
        };
        assert_eq!((label.as_str(), *most), ("Make 1", 2));
        let by = vec![(PICKAXE.to_owned(), 1)];
        assert_eq!(*make, Some(Act::Make { by, keep: vec![] }));

        let view = of(&carrying(0, 1), &mut choice);
        assert_eq!(
            lines(&view, "Uses"),
            ["3 Stone, only 1", "2 Oak Stick, none"]
        );
        let Foot::Make {
            most, make, says, ..
        } = &view.foot
        else {
            panic!("{view:#?}");
        };
        assert_eq!((*most, make), (0, &None));
        assert_eq!(says, "You can't make it yet.");
    }

    /// Everything that makes the same thing is used for it, the picked way
    /// first; what the player keeps isn't, though it's still listed; and how
    /// many is of the thing, however many each way gives.
    #[test]
    fn a_result_is_made_by_every_way_there_is() {
        let recipe = |takes: &str| {
            format!(
                r#"{{ tags: "hand", inputs: [{{ item: "fixture:{takes}" }}],
                      outputs: [{{ item: "fixture:bucket", count: 2 }}], time: 1 }}"#
            )
        };
        let content = defaria_core::testing::test_content(&[
            ("recipes/a.json5", &recipe("glass")),
            ("recipes/b.json5", &recipe("lamp")),
        ]);
        let item = |id| content.default_item(id).unwrap();
        let (glass, lamp) = (item("fixture:glass"), item("fixture:lamp"));
        let mut inventory = Inventory::new();
        inventory.add(&content, ItemStack::new(glass, 2));
        inventory.add(&content, ItemStack::new(lamp, 3));
        let mut choice = MakeChoice::default();
        let first = page(&content, &inventory, Known::All, "test:b", &mut choice);
        assert_eq!(lines(&first, "Uses"), ["1 Lamp, have 3"]);
        choice.amount = u32::MAX;
        let view = page(&content, &inventory, Known::All, "test:b", &mut choice);
        let mut uses = lines(&view, "Uses");
        uses.sort();
        assert_eq!(uses, ["2 Glass, have 2", "3 Lamp, have 3"]);
        let asked = |view: &PageView| match &view.foot {
            Foot::Make {
                label,
                make: Some(Act::Make { by, keep }),
                ..
            } => (label.clone(), by.clone(), keep.clone()),
            foot => panic!("{foot:?}"),
        };
        let by = |id: &str, count| (id.to_owned(), count);
        let all = vec![by("test:b", 3), by("test:a", 2)];
        assert_eq!(asked(&view), ("Make 10".to_owned(), all, vec![]));

        choice.keep.insert(lamp);
        let view = page(&content, &inventory, Known::All, "test:b", &mut choice);
        assert_eq!(
            lines(&view, "Uses"),
            ["2 Glass, have 2", " Lamp, keeping 3"]
        );
        let asks = ("Make 4".to_owned(), vec![by("test:a", 2)], vec![lamp]);
        assert_eq!(asked(&view), asks);
        // A way the player doesn't know isn't one.
        let one = ["test:b".to_owned()].into();
        let view = page(
            &content,
            &inventory,
            Known::Only(&one),
            "test:b",
            &mut choice,
        );
        let Foot::Make { make, says, .. } = &view.foot else {
            panic!("{view:#?}");
        };
        assert_eq!(*make, None);
        assert_eq!(says, "Nothing else to make it of.");
    }

    /// What varies is offered by the names a mod gives it, in just the
    /// combinations there are.
    #[test]
    fn sparse_mod_choices_use_known_combinations_and_property_labels() {
        let recipe = |properties: &str| {
            format!(
                r#"{{ tags: "hand", inputs: [{{ item: "fixture:glass" }}],
                      outputs: [{{ item: "part", properties: {{ {properties} }} }}], time: 1 }}"#
            )
        };
        let content = defaria_core::testing::test_content(&[
            (
                "items/part.json5",
                r#"{ name: "Part", texture: "fixture:machine_side",
                     properties: { cut: { name: "Profile", values: ["flat", "round", "square"] },
                                   size: ["small", "large"], finish: ["matte", "gloss"] } }"#,
            ),
            ("recipes/a.json5", &recipe("")),
            ("recipes/b.json5", &recipe(r#"cut: "round", size: "large""#)),
            ("recipes/c.json5", &recipe(r#"cut: "square""#)),
            (
                "recipes/d.json5",
                &recipe(r#"finish: "gloss", size: "large""#),
            ),
        ]);
        let of = |known: Known| {
            let recipe = content.recipe("test:a").unwrap();
            variants(&content, &default(), recipe, known)
        };
        let ids = ["test:a".to_owned(), "test:b".to_owned()].into();
        let rows = of(Known::Only(&ids));
        let labels: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(
            labels,
            ["Profile", "Size"],
            "without the finish, which is always the same"
        );
        for row in &rows {
            assert_eq!(row.choices.len(), 2, "unknown combinations are left out");
            assert!(row.choices[0].selected && !row.choices[1].able);
            let both = Act::Recipe("test:b".to_owned());
            assert_eq!(row.choices[1].act, both, "both values change together");
        }
        // Two ways to get a large part, each changing two properties: the
        // first property keeps its value.
        let rows = of(Known::All);
        let size = rows.iter().find(|row| row.label == "Size").unwrap();
        assert_eq!(size.choices[1].act, Act::Recipe("test:d".to_owned()));
    }

    #[test]
    fn choosing_one_material_keeps_the_other_and_fades_what_is_missing() {
        let content = fixture();
        let have = craftable_items(&carrying(3, 7));
        let rows = variants(content, &have, content.recipe(PICKAXE).unwrap(), Known::All);
        assert_eq!(rows.len(), 2);
        for row in &rows {
            assert!(
                row.choices
                    .iter()
                    .any(|choice| choice.selected && choice.able)
            );
        }
        let granite = (rows.iter().flat_map(|row| &row.choices))
            .find(|choice| choice.name == "Granite")
            .unwrap();
        assert!(!granite.able);
        let id = "fixture:rock_pickaxe[rock=fixture:granite,wood=fixture:oak]";
        assert_eq!(granite.act, Act::Recipe(id.to_owned()));
        assert_eq!(granite.icon, content.recipe(id).unwrap().makes());
    }

    /// Once the last worn thing a repair mends is whole, it says so of that
    /// one, not of another it covers that never was worn, though it's the
    /// first they carry. Without it, it's one they do carry.
    #[test]
    fn a_repair_done_says_theres_nothing_left() {
        let content = fixture();
        let pickaxe = content.item("fixture:pickaxe").unwrap();
        let of = |wood, wear| {
            let state = [("head", "fixture:stone"), ("handle", wood)];
            let mut stack = ItemStack::one(pickaxe.state(&state).unwrap());
            stack.data.wear = wear;
            stack
        };
        let (oak, birch) = (of("fixture:oak", 0), of("fixture:birch", 9));
        let mut inventory = Inventory::new();
        inventory.add(content, oak.clone());
        inventory.add(content, birch.clone());
        let copy = inventory.entries()[1].data.copy.unwrap();
        let id = "fixture:repair_pickaxe[rock=fixture:stone]";
        let mut choice = MakeChoice::default();
        let mut says = |inventory: &Inventory| {
            let view = page(content, inventory, Known::All, id, &mut choice);
            let Foot::Make { label, says, .. } = view.foot else {
                panic!("{:?}", view.foot);
            };
            assert_eq!(label, "Repair");
            (view.slot.item.unwrap(), says)
        };
        let done = "Nothing left to mend.".to_owned();
        assert_eq!(
            says(&inventory),
            (birch.item, "You can't make it yet.".to_owned())
        );
        inventory.copy_mut(copy).unwrap().data.wear = 0;
        let first = crafting::shown_item(content, &inventory, content.recipe(id).unwrap());
        assert_eq!(first, Some(oak.item));
        assert_eq!(says(&inventory), (birch.item, done.clone()));
        assert!(inventory.remove_copy(copy));
        assert_eq!(says(&inventory), (oak.item, done));
    }
}
