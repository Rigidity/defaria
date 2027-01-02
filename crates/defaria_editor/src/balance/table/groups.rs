//! Each group's rows and columns: which fields are worth comparing, what
//! they're called and measured in, and what the loader has for each.

use defaria_core::{
    content::{
        BlockState, FULL_FLUID, Item, ItemState, ItemStateInfo, Machine, RecipeInput, RecipeOutput,
        Solver, State, TOOL_COOLING, TOOL_DAMAGE, TOOL_DURABILITY, TOOL_HEATING, TOOL_INTERVAL,
        TOOL_LEVEL, qualify,
    },
    durability::WEAR_PER_USE,
    network::TICKS_PER_SECOND,
};

use super::*;
use crate::refs::Resolved;

pub fn materials(facts: &Facts) -> Table {
    const KINDS: [DefKind; 1] = [DefKind::Materials];
    let mut table = Builder::new(facts, &KINDS);
    table.worked(
        "=tags",
        "Tags",
        "",
        "The groups it's in, which properties choose from",
    );
    table.field(DefKind::Materials, "hardness", "Hardness", "");
    table.field(DefKind::Materials, "weight", "Weight", "");
    table.field(DefKind::Materials, "tool.level", "Tool level needed", "");
    let stats = keys(facts.sources.of(DefKind::Materials), "stats");
    let readers = stat_readers(facts);
    for stat in &stats {
        let used = match readers.get(stat) {
            Some(used) => format!(
                "Read by {}",
                used.iter().cloned().collect::<Vec<_>>().join(", ")
            ),
            None => "No block or item works anything out from it".into(),
        };
        table.worked(&format!("stats.{stat}"), &title_case(stat), "", &used);
    }
    let mut rows = Vec::new();
    for subject in table.subjects(DefKind::Materials) {
        let id = table.id_of(subject.file);
        let made = facts.content.and_then(|content| content.materials.get(&id));
        let mut cells = Cells::new();
        cells.insert("=tags".into(), Cell::Text(words(subject.at("tags"))));
        for (path, value) in [
            ("hardness", made.map(|m| m.hardness)),
            ("weight", made.map(|m| m.weight)),
            (
                "tool.level",
                made.and_then(|m| Some(m.tool.as_ref()?.level)),
            ),
        ] {
            cells.insert(path.into(), subject.cell(path, Known::maybe(value)));
        }
        for stat in &stats {
            let made = made.filter(|_| subject.made);
            let known = Known::maybe(made.and_then(|m| m.stats.get(stat).copied()));
            cells.insert(format!("stats.{stat}"), stat_cell(&subject, stat, known));
        }
        rows.push((
            RowKey::of(subject.file),
            made.map(|m| m.name.clone()),
            cells,
        ));
    }
    table.finish(rows, &KINDS)
}

/// A tool's numbers that average a stat of their own unless they name one.
const TOOL_STATS: [(&str, &str); 6] = [
    ("tool.damage", TOOL_DAMAGE),
    ("tool.interval", TOOL_INTERVAL),
    ("tool.level", TOOL_LEVEL),
    ("tool.durability", TOOL_DURABILITY),
    ("tool.heat.heating", TOOL_HEATING),
    ("tool.heat.cooling", TOOL_COOLING),
];

/// The stat an item's or block's field at `path` averages unless it names
/// one: a tool's own, or the one it's called.
fn own_stat(path: &[Step]) -> &str {
    let text = id_of_path(path);
    match (TOOL_STATS.iter().find(|(tool, _)| *tool == text), path) {
        (Some((_, stat)), _) => stat,
        (None, [.., Step::Key(name)]) => name,
        _ => "",
    }
}

/// What averages each stat of materials: the fields of blocks and items
/// that do, as `Drill (damage)`.
fn stat_readers(facts: &Facts) -> BTreeMap<String, BTreeSet<String>> {
    fn walk(
        value: &Json,
        path: &mut Vec<Step>,
        owner: &str,
        found: &mut BTreeMap<String, BTreeSet<String>>,
    ) {
        if let Some(mixed) = Mixed::read(Some(value), own_stat(path)) {
            let field: &str = match path.last() {
                Some(Step::Key(name)) => name,
                _ => "",
            };
            found
                .entry(mixed.stat.to_string())
                .or_default()
                .insert(format!("{owner} ({})", field.replace('_', " ")));
        } else if let Json::Object(members) = value {
            for (key, member) in members {
                path.push(Step::Key(key.clone()));
                walk(member, path, owner, found);
                path.pop();
            }
        }
    }
    let mut found = BTreeMap::new();
    for kind in [DefKind::Items, DefKind::Blocks] {
        for (file, source) in facts.sources.of(kind) {
            if let Ok(value) = &source.value {
                let owner = title_case(file.name());
                walk(value, &mut Vec::new(), &owner, &mut found);
            }
        }
    }
    found
}

pub fn tools(facts: &Facts) -> Table {
    const KINDS: [DefKind; 2] = [DefKind::Items, DefKind::Players];
    const ITEM: DefKind = DefKind::Items;
    let mut table = Builder::new(facts, &KINDS);
    table.worked("=kind", "Works", "", "The kinds of tool it counts as");
    table.field(ITEM, "tool.damage", "Damage per hit", "hardness");
    table.field(ITEM, "tool.damage.base", "Damage factor", "×");
    table.help(OWN_FACTOR);
    table.always();
    table.field(ITEM, "tool.interval", "Time per hit", "s");
    if table
        .subjects(ITEM)
        .iter()
        .any(|item| Mixed::read(item.at("tool.interval"), TOOL_INTERVAL).is_some())
    {
        table.field(ITEM, "tool.interval.base", "Interval factor", "×");
        table.help(OWN_FACTOR);
        table.always();
    }
    table.worked(
        "=rate",
        "Damage per second",
        "hardness/s",
        "Damage per hit over time per hit: how quickly it mines what needs it. Cold, for a tool that heats up.",
    );
    table.worked(
        "=hot_rate",
        "Damage per second, hot",
        "hardness/s",
        "The same once it's hot enough to work faster",
    );
    table.field(ITEM, "tool.level", "Level", "");
    table.field(ITEM, "tool.durability", "Durability", "uses");
    table.field(ITEM, "tool.durability.base", "Durability factor", "×");
    table.help(OWN_FACTOR);
    table.always();
    table.field(ITEM, "tool.wear", "Wear per hit", "uses");
    table.worked(
        "=hits",
        "Hits until broken",
        "",
        "Durability over wear per hit: hits that each do their full damage",
    );
    table.worked(
        "=lifetime",
        "Mined until broken",
        "hardness",
        "All the hardness it takes off before it breaks: a block of hardness 2 is 2 of it",
    );
    table.field(ITEM, "tool.heat.heating", "Heating", "/s");
    table.field(ITEM, "tool.heat.cooling", "Cooling", "/s");
    table.field(ITEM, "tool.heat.hot", "Hot from", "0–1");
    table.field(ITEM, "tool.heat.speed", "Speed when hot", "×");
    table.field(ITEM, "tool.heat.vent", "Venting", "s");
    table.field(ITEM, "weight", "Weight", "");
    let mut rows = Vec::new();
    for subject in table.subjects(ITEM) {
        if subject.at("tool").is_none() {
            continue;
        }
        let item = (facts.content)
            .and_then(|content| Some((content, content.item(&table.id_of(subject.file))?)));
        // Every state that's a different tool, or one row of what's written
        // until the loader has made it.
        let states = item.map_or_else(Vec::new, |(content, item)| {
            telling_states(
                &item.properties,
                states_of_item(content, item)
                    .iter()
                    .map(|info| info.values.as_slice()),
                |values| item.state(values),
                |state| {
                    content.tool(state).map(|tool| {
                        let heat = tool.heat.map(|heat| (heat.heating, heat.cooling));
                        (
                            tool.damage,
                            tool.interval,
                            tool.level,
                            tool.durability,
                            heat,
                        )
                    })
                },
            )
        });
        let states: Vec<(Option<ItemState>, String)> = if states.is_empty() {
            vec![(None, String::new())]
        } else {
            (states.into_iter())
                .map(|(state, label)| (Some(state), label))
                .collect()
        };
        let shared = states.len() > 1;
        let every = shared.then(|| title_case(subject.file.name()));
        let every = every.as_deref();
        for (state, label) in states {
            let info = state.and_then(|state| facts.content?.item_state(state));
            let tool = state.and_then(|state| facts.content?.tool(state));
            // Those it's a row for, alike as tools.
            let alike: Vec<_> = (item.map(|(content, item)| states_of_item(content, item)))
                .unwrap_or_default()
                .iter()
                .filter(|state| is_labelled(&state.values, &label))
                .collect();
            let values: Vec<_> = alike.iter().map(|state| &state.values[..]).collect();
            let mut cells = Cells::new();
            cells.insert("=kind".into(), Cell::Text(words(subject.at("tool.kind"))));
            let heat = tool.and_then(|tool| tool.heat);
            let uses = |units: u32| f64::from(units) / f64::from(WEAR_PER_USE);
            let weight = Known::over(
                (alike.iter()).map(|state| (state.name.clone(), f64::from(state.weight))),
            );
            for (path, known) in [
                (
                    "tool.damage",
                    Known::maybe(tool.map(|t| f64::from(t.damage))),
                ),
                ("tool.level", Known::maybe(tool.map(|t| f64::from(t.level)))),
                (
                    "tool.durability",
                    Known::maybe(tool.and_then(|t| t.durability).map(uses)),
                ),
                (
                    "tool.heat.heating",
                    Known::maybe(heat.map(|h| f64::from(h.heating))),
                ),
                (
                    "tool.heat.cooling",
                    Known::maybe(heat.map(|h| f64::from(h.cooling))),
                ),
                (
                    "tool.interval",
                    Known::maybe(tool.map(|t| f64::from(t.interval))),
                ),
                ("tool.wear", Known::maybe(tool.map(|t| uses(t.wear)))),
                (
                    "tool.heat.hot",
                    Known::maybe(heat.map(|h| f64::from(h.hot))),
                ),
                (
                    "tool.heat.speed",
                    Known::maybe(heat.map(|h| f64::from(h.speed))),
                ),
                (
                    "tool.heat.vent",
                    Known::maybe(heat.map(|h| f64::from(h.vent))),
                ),
                ("weight", weight),
            ] {
                let steps = parse_path(path);
                let own = own_stat(&steps);
                let mut known = explained(facts, &subject, &steps, own, &values, known);
                known = match path {
                    "tool.damage" => or_its_factor(known, "Damage factor", every),
                    "tool.interval" => or_its_factor(known, "Interval factor", every),
                    "tool.durability" => or_its_factor(known, "Durability factor", every),
                    _ => known,
                };
                let parts = path == "weight" && subject.at("parts").is_some();
                if parts {
                    known.note = "What its parts weigh together".into();
                }
                if path == "tool.interval" && subject.at(path).is_none() {
                    known.note = "A bare hand's, as the player's rules have it".into();
                }
                let mut cell = subject.cell(path, known);
                if let Cell::Number(value) = &mut cell {
                    if parts {
                        value.field = None;
                        if let Shown::Default(Some((low, high))) = value.shown {
                            value.shown = Shown::Worked(low, high);
                        }
                    }
                    if shared && matches!(value.shown, Shown::Written(..)) && value.note.is_empty()
                    {
                        value.note = "The same for every material it's made in".into();
                    }
                }
                cells.insert(path.into(), cell);
            }
            for path in ["tool.damage", "tool.interval", "tool.durability"] {
                cells.insert(format!("{path}.base"), factor(&subject, path));
            }
            if let Some(tool) = tool {
                let rate = f64::from(tool.damage) / f64::from(tool.interval);
                let mut add = |id: &str, value: f64, note: &str| {
                    cells.insert(id.into(), worked(value, note));
                };
                add("=rate", rate, "Damage per hit ÷ time per hit");
                if let Some(heat) = heat {
                    add(
                        "=hot_rate",
                        rate * f64::from(heat.speed),
                        "Damage per second × speed when hot",
                    );
                }
                if let Some(durability) = tool.durability.filter(|_| tool.wear > 0) {
                    // Whole hits: the one that wears it through still lands.
                    let hits = durability.div_ceil(tool.wear);
                    add(
                        "=hits",
                        f64::from(hits),
                        "Durability ÷ wear per hit, rounded up",
                    );
                    add(
                        "=lifetime",
                        f64::from(hits) * f64::from(tool.damage),
                        "Hits until broken × damage per hit",
                    );
                }
            }
            let key = RowKey {
                file: subject.file.clone(),
                state: label,
            };
            rows.push((key, info.map(|info| info.name.clone()), cells));
        }
    }
    for subject in table.subjects(DefKind::Players) {
        let id = table.id_of(subject.file);
        let hand = facts
            .content
            .and_then(|content| Some(content.players.get(&id)?.hand.clone()));
        let mut cells = Cells::new();
        cells.insert("=kind".into(), Cell::Text("what needs no tool".into()));
        for (column, path, value) in [
            (
                "tool.damage",
                "hand.damage",
                hand.as_ref().map(|h| h.damage),
            ),
            (
                "tool.interval",
                "hand.interval",
                hand.as_ref().map(|h| h.interval),
            ),
        ] {
            cells.insert(column.into(), subject.cell(path, Known::maybe(value)));
        }
        if let Some(hand) = &hand {
            let rate = f64::from(hand.damage) / f64::from(hand.interval);
            cells.insert(
                "=rate".into(),
                worked(rate, "Damage per hit ÷ time per hit"),
            );
        }
        let name = format!("Bare hands ({})", title_case(subject.file.name()));
        rows.push((RowKey::of(subject.file), Some(name), cells));
    }
    table.finish(rows, &KINDS)
}

const OWN_FACTOR: &str = "What this multiplies its material's number by. Change it to tune \
    this in every material it's made of, and nothing else. Left out, it's 1.";

/// What a number averaged from materials' stats is multiplied by, which is
/// its own, where the stats are shared with everything made of them.
fn factor(subject: &Subject, path: &str) -> Cell {
    if Mixed::read(subject.at(path), "").is_none() {
        return Cell::Blank("It isn't worked out from its material".into());
    }
    let mut cell = subject.cell(&format!("{path}.base"), Known::one(1.0));
    if let Cell::Number(value) = &mut cell {
        value.note = "It's the same whatever it's made of, and nothing else uses it".into();
    }
    cell
}

/// Says which column changes a number that comes from its material's, for
/// it alone, or for `every` one its file is, where that's several rows.
fn or_its_factor(mut known: Known, title: &str, every: Option<&str>) -> Known {
    if known.from.is_some() {
        known.note += &match every {
            None => format!("\nTo change only this one, change its {title}"),
            Some(every) => {
                format!("\nTo change every {every} and nothing else, change its {title}")
            }
        };
    }
    known
}

/// A number that's only ever worked out.
fn worked(value: f64, note: &str) -> Cell {
    Cell::Number(Box::new(Value {
        shown: Shown::Worked(value, value),
        unit: String::new(),
        field: None,
        note: note.into(),
        from: None,
        saved: None,
    }))
}

/// A string, or a list of them, as words.
fn words(value: Option<&Json>) -> String {
    match value {
        Some(Json::String(text)) => text.clone(),
        Some(Json::Array(items)) => (items.iter())
            .filter_map(Json::as_str)
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    }
}

pub fn machines(facts: &Facts) -> Table {
    const KIND: DefKind = DefKind::Blocks;
    let mut table = Builder::new(facts, &[KIND]);
    table.worked("=runs", "Runs", "", "The tags of the recipes it runs");
    table.field(KIND, "machine.recipes.speed", "Recipe speed", "×");
    table.field(KIND, "machine.recipes.energy", "Recipe energy", "×");
    table.field(KIND, "machine.recipes.power", "Recipe power", "W");
    table.field(KIND, "machine.recipes.ahead", "Brought ahead", "crafts");
    table.worked(
        "=draw",
        "Hungriest recipe",
        "W",
        "The most any recipe it runs draws, at its speed and energy. More than it takes in, and it slows down.",
    );
    for (path, title, unit) in [
        ("machine.energy.capacity", "Energy stored", "J"),
        ("machine.energy.max_in", "Most taken in", "W"),
        ("machine.energy.max_out", "Most given out", "W"),
        ("machine.energy.use", "Used while working", "W"),
        ("machine.energy.generate", "Makes", "W"),
        ("machine.energy.max_generate", "Script may make", "W"),
    ] {
        table.field(KIND, path, title, unit);
    }
    table.field(KIND, "machine.burns.power", "Burns fuel for", "W");
    table.field(KIND, "machine.pump.rate", "Pumps", "blocks/s");
    table.field(KIND, "machine.pump.reach", "Pump reach", "blocks");
    table.field(KIND, "machine.outlet.rate", "Pours", "blocks/s");
    let tanks = keys(facts.sources.of(KIND), "machine.tanks");
    for tank in &tanks {
        let title = format!("Tank: {}", title_case(tank).to_lowercase());
        table.field(
            KIND,
            &under("machine.tanks", tank, "capacity")[..],
            &title,
            "blocks",
        );
    }
    let groups = keys(facts.sources.of(KIND), "machine.slots");
    for group in &groups {
        let name = title_case(group);
        for (part, title, unit) in [
            ("count", format!("{name} slots"), ""),
            ("size", format!("{name} slot size"), "items"),
            ("max_weight", format!("{name} weight limit"), ""),
        ] {
            table.field(KIND, &under("machine.slots", group, part)[..], &title, unit);
        }
    }
    let mut rows = Vec::new();
    for subject in table.subjects(KIND) {
        if subject.at("machine").is_none() {
            continue;
        }
        let state = usual_state(facts, &table.id_of(subject.file));
        let made = state.and_then(|(content, state)| content.machine(state));
        let mut cells = Cells::new();
        let runs = subject.at("machine.recipes");
        cells.insert(
            "=runs".into(),
            Cell::Text(words(runs.and_then(|runs| runs.get("tags")).or(runs))),
        );
        let recipes = made.and_then(|machine| machine.recipes.as_ref());
        let id = table.id_of(subject.file);
        let states = states_of(facts, &id);
        let mut add = |path: &[Step], value: &dyn Fn(&Machine) -> Option<f64>| {
            let mut known = Known::over(
                (states.iter())
                    .filter_map(|s| Some((s.name.clone(), value(s.machine.as_deref()?)?))),
            );
            if let Some(Step::Key(own)) = path.last() {
                let values: Vec<_> = states.iter().map(|s| &s.values[..]).collect();
                known = explained(facts, &subject, path, own, &values, known);
            }
            cells.insert(id_of_path(path), subject.cell(path, known));
        };
        type Read = fn(&Machine) -> Option<f64>;
        let numbers: [(&str, Read); 12] = [
            ("machine.recipes.speed", |m| {
                Some(m.recipes.as_ref()?.speed.into())
            }),
            ("machine.recipes.energy", |m| {
                Some(m.recipes.as_ref()?.energy.into())
            }),
            ("machine.energy.capacity", |m| {
                Some(m.energy?.capacity as f64)
            }),
            ("machine.energy.max_in", |m| Some(m.energy?.max_in as f64)),
            ("machine.energy.max_out", |m| Some(m.energy?.max_out as f64)),
            ("machine.energy.use", |m| Some(m.energy?.uses as f64)),
            ("machine.energy.generate", |m| {
                Some(m.energy?.generate as f64)
            }),
            ("machine.energy.max_generate", |m| {
                Some(m.energy?.max_generate as f64)
            }),
            ("machine.burns.power", |m| {
                Some(m.burns.as_ref()?.power as f64)
            }),
            ("machine.pump.rate", |m| {
                Some(m.pump.as_ref()?.mover.rate.into())
            }),
            ("machine.pump.reach", |m| {
                Some(m.pump.as_ref()?.reach.into())
            }),
            ("machine.outlet.rate", |m| {
                Some(m.outlet.as_ref()?.rate.into())
            }),
        ];
        for (path, value) in numbers {
            add(&parse_path(path), &value);
        }
        for tank in &tanks {
            add(&under("machine.tanks", tank, "capacity"), &|m| {
                Some(m.tanks[m.tank(tank)?].capacity as f64 / f64::from(FULL_FLUID))
            });
        }
        for group in &groups {
            let path = |part: &str| under("machine.slots", group, part);
            let Some(written) = subject.at(&path("")[..]) else {
                continue;
            };
            let made = made.and_then(|m| Some(&m.slots[m.slot_group(group)?]));
            let by_weight = written.get("max_weight").is_some();
            // `input: 1` is the count alone.
            let count = if by_weight {
                Cell::Blank("As many slots as its weight limit needs".into())
            } else {
                let alone = matches!(written, Json::Number(_));
                let at = path(if alone { "" } else { "count" });
                let mut cell = subject.cell(&at[..], Known::maybe(made.map(|g| g.count)));
                if alone
                    && let Cell::Number(value) = &mut cell
                    && let Some(field) = &mut value.field
                {
                    // Without it, there'd be no such slots.
                    field.optional = false;
                }
                cell
            };
            cells.insert(id_of_path(&path("count")), count);
            let (part, known) = if by_weight {
                ("max_weight", Known::maybe(made.and_then(|g| g.max_weight)))
            } else {
                ("size", Known::maybe(made.map(|g| g.size)))
            };
            let at = path(part);
            cells.insert(id_of_path(&at), subject.cell(&at[..], known));
        }
        if let (Some((content, _)), Some(machine), Some(runs)) = (state, made, recipes) {
            let draw = content
                .recipes_of(&runs.tags)
                .filter(|recipe| content.can_run(machine, recipe))
                .map(|recipe| {
                    let watts = runs.uses(recipe) as f64 * f64::from(TICKS_PER_SECOND)
                        / f64::from(runs.ticks(recipe));
                    (watts, &recipe.file)
                })
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .filter(|(watts, _)| *watts > 0.0);
            if let Some((watts, recipe)) = draw {
                let name = title_case(recipe);
                cells.insert(
                    "=draw".into(),
                    worked(watts, &format!("Drawn by the recipe {name}")),
                );
            }
        }
        rows.push(block_row(&subject, state, cells));
    }
    table.finish(rows, &[KIND])
}

/// The state a block's placed in, if the loader made it.
fn usual_state<'a>(facts: &Facts<'a>, id: &str) -> Option<(&'a Content, BlockState)> {
    let content = facts.content?;
    Some((content, content.block(id)?.default_state()))
}

/// Every state of an item.
fn states_of_item<'a>(content: &'a Content, item: &Item) -> &'a [ItemStateInfo] {
    let first = item.first_state as usize;
    &content.item_states[first..first + item.state_count as usize]
}

/// Every state of a block, if the loader made it.
fn states_of<'a>(facts: &Facts<'a>, id: &str) -> &'a [State] {
    let Some((content, block)) =
        (facts.content).and_then(|content| Some((content, content.block(id)?)))
    else {
        return &[];
    };
    let first = usize::from(block.first_state);
    &content.states[first..first + usize::from(block.state_count)]
}

/// A block's one row, named as the game names it unless that goes by its
/// material.
fn block_row(
    subject: &Subject,
    state: Option<(&Content, BlockState)>,
    cells: Cells,
) -> (RowKey, Option<String>, Cells) {
    let name = state
        .map(|(content, state)| content.state(state))
        .filter(|state| state.named.is_empty())
        .map(|state| state.name.clone());
    (RowKey::of(subject.file), name, cells)
}

pub fn conduits(facts: &Facts) -> Table {
    const KIND: DefKind = DefKind::Blocks;
    let mut table = Builder::new(facts, &[KIND]);
    table.worked(
        "=network",
        "Carries",
        "",
        "The kind of network it's part of",
    );
    table.field(KIND, "conduit.throughput", "Passes on", "");
    table.field(KIND, "conduit.throughput.base", "Passes on factor", "×");
    table.help(OWN_FACTOR);
    table.always();
    table.field(KIND, "conduit.capacity", "Holds", "");
    table.field(KIND, "conduit.max_temperature", "Hottest fluid", "K");
    table.field(KIND, "conduit.spans.reach", "Cables reach", "blocks");
    table.field(KIND, "conduit.spans.most", "Cables", "");
    table.field(KIND, "hardness", "Hardness", "");
    table.field(KIND, "weight", "Weight", "");
    let mut rows = Vec::new();
    for subject in table.subjects(KIND) {
        if subject.at("conduit").is_none() {
            continue;
        }
        let block = (facts.content)
            .and_then(|content| Some((content, content.block(&table.id_of(subject.file))?)));
        let states = block.map_or_else(Vec::new, |(content, block)| {
            telling_states(
                &block.properties,
                block
                    .states()
                    .map(|state| content.state(state).values.as_slice()),
                |values| block.state(values),
                |state| {
                    content
                        .conduit(state)
                        .map(|c| (c.capacity, c.throughput, c.max_temperature))
                },
            )
        });
        let states: Vec<(Option<BlockState>, String)> = if states.is_empty() {
            vec![(None, String::new())]
        } else {
            (states.into_iter())
                .map(|(state, label)| (Some(state), label))
                .collect()
        };
        let every = (states.len() > 1).then(|| title_case(subject.file.name()));
        let every = every.as_deref();
        for (state, label) in states {
            let info = state.and_then(|state| Some(facts.content?.state(state)));
            // Those it's a row for, alike as conduits.
            let alike: Vec<_> = (states_of(facts, &table.id_of(subject.file)).iter())
                .filter(|state| is_labelled(&state.values, &label))
                .collect();
            let values: Vec<_> = alike.iter().map(|state| &state.values[..]).collect();
            let over = |value: fn(&State) -> f32| {
                Known::over((alike.iter()).map(|s| (s.name.clone(), f64::from(value(s)))))
            };
            let conduit = state.and_then(|state| facts.content?.conduit(state));
            let network = conduit.and_then(|c| facts.content?.networks.get(c.network));
            let (flow, held) = match network.map(|network| network.solver) {
                Some(Solver::Energy) => (["W"; 2], ["J"; 2]),
                Some(Solver::Fluid) => (["block/s", "blocks/s"], ["block", "blocks"]),
                Some(Solver::Item) => (["item/s", "items/s"], ["item", "items"]),
                None => ([""; 2], [""; 2]),
            };
            let mut cells = Cells::new();
            let carries = network.map_or_else(
                || title_case(&words(subject.at("conduit.network"))),
                |network| network.name.clone(),
            );
            cells.insert("=network".into(), Cell::Text(carries));
            for (path, own, unit, known) in [
                (
                    "conduit.throughput",
                    "throughput",
                    flow,
                    Known::maybe(conduit.map(|c| c.throughput)),
                ),
                (
                    "conduit.capacity",
                    "capacity",
                    held,
                    Known::maybe(conduit.map(|c| c.capacity)),
                ),
                (
                    "conduit.max_temperature",
                    "max_temperature",
                    [""; 2],
                    Known::maybe(conduit.and_then(|c| c.max_temperature)),
                ),
                ("hardness", "hardness", [""; 2], over(|s| s.hardness)),
                ("weight", "weight", [""; 2], over(|s| s.weight)),
            ] {
                let steps = parse_path(path);
                let mut known = explained(facts, &subject, &steps, own, &values, known);
                if path == "conduit.throughput" {
                    known = or_its_factor(known, "Passes on factor", every);
                }
                let mut cell = subject.cell(path, known);
                if let Cell::Number(value) = &mut cell
                    && value.shown != Shown::Missing
                {
                    let one = matches!(value.shown, Shown::Written(n, _) | Shown::Worked(n, _) if n == 1.0);
                    value.unit = unit[usize::from(!one)].into();
                }
                cells.insert(path.into(), cell);
            }
            cells.insert(
                "conduit.throughput.base".into(),
                factor(&subject, "conduit.throughput"),
            );
            let key = RowKey {
                file: subject.file.clone(),
                state: label,
            };
            rows.push((key, info.map(|info| info.name.clone()), cells));
        }
    }
    table.finish(rows, &[KIND])
}

pub fn items(facts: &Facts) -> Table {
    const KINDS: [DefKind; 2] = [DefKind::Items, DefKind::Blocks];
    const ITEM: DefKind = DefKind::Items;
    let mut table = Builder::new(facts, &KINDS);
    table.worked(
        "=category",
        "Category",
        "",
        "What it's listed under in the inventory",
    );
    table.field(ITEM, "weight", "Weight", "");
    table.always();
    table.field(ITEM, "hardness", "Hardness", "");
    let mut stats: BTreeSet<String> = keys(facts.sources.of(ITEM), "stats").into_iter().collect();
    stats.extend(keys(facts.sources.of(DefKind::Blocks), "stats"));
    for stat in &stats {
        table.stat(stat);
    }
    let feeds = keys(facts.sources.of(ITEM), "food.feeds");
    for stat in &feeds {
        let title = format!("Feeds {}", title_case(stat).to_lowercase());
        table.worked(
            &format!("food.feeds.{stat}"),
            &title,
            "",
            "How much of this stat eating one gives back",
        );
    }
    table.field(ITEM, "food.time", "Eating time", "s");
    table.field(ITEM, "wear.adds.max_weight", "Worn: carry more", "");
    table.field(ITEM, "fluid_container.capacity", "Holds fluid", "blocks");
    table.field(ITEM, "fluid_container.water_to", "Water to", "blocks");
    let mut rows = Vec::new();
    for subject in table.subjects(ITEM) {
        let made = (facts.content)
            .and_then(|content| Some((content, content.item(&table.id_of(subject.file))?)));
        let states = made.map_or(&[][..], |(content, item)| states_of_item(content, item));
        let item = made.map(|(_, item)| item);
        let mut cells = Cells::new();
        let category = made
            .and_then(|(content, item)| Some(content.categories[item.category?].name.clone()))
            .unwrap_or_else(|| words(subject.at("category")));
        cells.insert("=category".into(), Cell::Text(category));
        // What it leaves out is the block's it places.
        let places = states.iter().any(|state| state.block.is_some());
        let placed = |known: Known| {
            if places {
                known.note("Left out, so it's the block's it places")
            } else {
                known
            }
        };
        let values: Vec<_> = states.iter().map(|state| &state.values[..]).collect();
        let explain =
            |path: &[Step], own: &str, known| explained(facts, &subject, path, own, &values, known);
        let over = |value: &dyn Fn(&ItemStateInfo) -> Option<f32>| {
            Known::over((states.iter()).filter_map(|s| Some((s.name.clone(), value(s)?.into()))))
        };
        for (path, known) in [
            ("weight", over(&|s| Some(s.weight))),
            ("hardness", over(&|s| Some(s.hardness))),
        ] {
            let written = subject.at(path).is_some();
            let parts = path == "weight" && subject.at("parts").is_some();
            let known = if written {
                explain(&[Step::Key(path.into())], path, known)
            } else if parts {
                known
            } else {
                placed(known)
            };
            let mut cell = subject.cell(path, known);
            if parts && let Cell::Number(value) = &mut cell {
                value.field = None;
                value.note = "What its parts weigh together".into();
                if let Shown::Default(Some((low, high))) = value.shown {
                    value.shown = Shown::Worked(low, high);
                }
            }
            cells.insert(path.into(), cell);
        }
        for stat in &stats {
            let path = under("stats", stat, "");
            let known = if subject.at(&path[..]).is_some() {
                explain(&path, stat, over(&|s| s.stats.get(stat).copied()))
            } else if subject.made {
                placed(over(&|s| s.stats.get(stat).copied()))
            } else {
                // Its own before a change isn't what it has without it.
                let block = |s: &ItemStateInfo| Some(facts.content?.state(s.block?));
                placed(over(&|s| block(s)?.stats.get(stat).copied()))
            };
            cells.insert(format!("stats.{stat}"), stat_cell(&subject, stat, known));
        }
        for stat in &feeds {
            let mut cell = subject.cell(&under("food.feeds", stat, "")[..], Known::default());
            if let Cell::Number(value) = &mut cell
                && value.shown == Shown::Default(None)
            {
                value.shown = Shown::Missing;
            }
            cells.insert(format!("food.feeds.{stat}"), cell);
        }
        let food = item.and_then(|item| item.food.as_ref());
        let capacity = item.and_then(|item| item.fluid_capacity);
        let adds = item.and_then(|item| item.wear.as_ref());
        for (path, value) in [
            ("food.time", food.map(|food| f64::from(food.time))),
            (
                "wear.adds.max_weight",
                adds.map(|wear| f64::from(wear.max_weight)),
            ),
            (
                "fluid_container.capacity",
                capacity.map(|c| c as f64 / f64::from(FULL_FLUID)),
            ),
            (
                "fluid_container.water_to",
                item.and_then(|item| item.water_to)
                    .map(|c| c as f64 / f64::from(FULL_FLUID)),
            ),
        ] {
            cells.insert(path.into(), subject.cell(path, Known::maybe(value)));
        }
        let name = (states.first())
            .filter(|state| state.named.is_empty())
            .map(|state| state.name.clone());
        rows.push((RowKey::of(subject.file), name, cells));
    }
    for subject in table.subjects(DefKind::Blocks) {
        if !matches!(subject.at("stats"), Some(Json::Object(stats)) if !stats.is_empty()) {
            continue;
        }
        let (state, mut cells) = block_numbers(facts, &table, &subject, &stats);
        cells.insert("=category".into(), Cell::Text(category_of(facts, &subject)));
        rows.push(block_row(&subject, state, cells));
    }
    let mut table = table.finish(rows, &[ITEM]);
    // One that's an item's own and one that's a block's can share a name.
    table.rows.sort_by(|a, b| a.key.cmp(&b.key));
    table
}

/// A stat an item or block may have, which has no default.
fn stat_cell(subject: &Subject, stat: &str, known: Known) -> Cell {
    let mut cell = subject.stat("stats", stat, known);
    if let Cell::Number(value) = &mut cell
        && value.shown == Shown::Default(None)
    {
        value.shown = Shown::Missing;
    }
    cell
}

/// The category a block's file names, as the inventory heads it.
fn category_of(facts: &Facts, subject: &Subject) -> String {
    let named = words(subject.at("category"));
    let kind = RefKind::Def(DefKind::Categories);
    let Resolved::Found(file) = facts.refs.resolve(kind, &named, &subject.file.module) else {
        return title_case(&named);
    };
    (facts.refs.id_of(&file))
        .and_then(|id| {
            let categories = &facts.content?.categories;
            Some(
                categories
                    .iter()
                    .find(|category| category.id == id)?
                    .name
                    .clone(),
            )
        })
        .unwrap_or_else(|| title_case(&named))
}

/// A block's hardness, weight and stats, over all its states.
fn block_numbers<'a>(
    facts: &Facts<'a>,
    table: &Builder,
    subject: &Subject,
    stats: &BTreeSet<String>,
) -> (Option<(&'a Content, BlockState)>, Cells) {
    let id = table.id_of(subject.file);
    let state = usual_state(facts, &id);
    let states = states_of(facts, &id);
    let over = |value: &dyn Fn(&State) -> Option<f32>| {
        Known::over((states.iter()).filter_map(|s| Some((s.name.clone(), value(s)?.into()))))
    };
    let values: Vec<_> = states.iter().map(|state| &state.values[..]).collect();
    let explain =
        |path: &[Step], own: &str, known| explained(facts, subject, path, own, &values, known);
    let mut cells = Cells::new();
    for (path, known) in [
        ("hardness", over(&|s| Some(s.hardness))),
        ("weight", over(&|s| Some(s.weight))),
    ] {
        let known = explain(&[Step::Key(path.into())], path, known);
        cells.insert(path.into(), subject.cell(path, known));
    }
    for stat in stats {
        let path = under("stats", stat, "");
        // Its own before a change isn't what it has without it.
        let known = if subject.made || subject.at(&path[..]).is_some() {
            over(&|s| s.stats.get(stat).copied())
        } else {
            Known::default()
        };
        let known = explain(&path, stat, known);
        cells.insert(format!("stats.{stat}"), stat_cell(subject, stat, known));
    }
    (state, cells)
}

pub fn blocks(facts: &Facts) -> Table {
    const KIND: DefKind = DefKind::Blocks;
    let mut table = Builder::new(facts, &[KIND]);
    table.worked(
        "=category",
        "Category",
        "",
        "What its item is listed under in the inventory",
    );
    table.field(KIND, "hardness", "Hardness", "");
    table.field(KIND, "weight", "Weight", "");
    table.worked(
        "=tool",
        "Mined with",
        "",
        "The tool it needs, from its own `tool` or its material's, and the least level of it",
    );
    table.field(KIND, "tool.level", "Tool level", "");
    let stats: BTreeSet<String> = keys(facts.sources.of(KIND), "stats").into_iter().collect();
    for stat in &stats {
        table.stat(stat);
    }
    table.field(KIND, "fall_damage", "Fall damage", "×");
    table.field(KIND, "contact.damage", "Contact damage", "health/s");
    table.field(KIND, "light_filter", "Light filtered", "levels");
    table.field(KIND, "fluid_room", "Room for fluid", "blocks");
    table.field(KIND, "loads_chunks.radius", "Loads chunks", "chunks");
    for (path, title, unit) in [
        ("fluid.speed", "Flow speed", "blocks/s"),
        ("fluid.rate", "Flow steps", "/s"),
        ("fluid.move_speed", "Swimming speed", "×"),
        ("fluid.evaporation", "Evaporation", "blocks/s"),
        ("fluid.temperature", "Temperature", "K"),
    ] {
        table.field(KIND, path, title, unit);
    }
    let mut rows = Vec::new();
    for subject in table.subjects(KIND) {
        let (state, mut cells) = block_numbers(facts, &table, &subject, &stats);
        cells.insert("=category".into(), Cell::Text(category_of(facts, &subject)));
        let made = state.map(|(content, state)| (content.block_of(state), content.state(state)));
        if let Some((block, _)) = made {
            let tools = if block.mineable {
                mined_with(states_of(facts, &table.id_of(subject.file)))
            } else {
                "can't be mined".into()
            };
            cells.insert("=tool".into(), Cell::Text(tools));
        }
        let full = f64::from(FULL_FLUID);
        let fluid = made.and_then(|(_, state)| state.fluid.as_ref());
        for (path, value) in [
            (
                "tool.level",
                made.and_then(|(_, s)| Some(f64::from(s.tool.as_ref()?.level))),
            ),
            ("fall_damage", made.map(|(b, _)| b.fall_damage.into())),
            (
                "contact.damage",
                made.and_then(|(b, _)| Some(b.contact.as_ref()?.damage.into())),
            ),
            ("light_filter", made.map(|(_, s)| s.light_filter.into())),
            (
                "fluid_room",
                made.map(|(_, s)| f64::from(s.fluid_room) / full),
            ),
            ("loads_chunks.radius", None),
            ("fluid.speed", None),
            ("fluid.rate", None),
            ("fluid.move_speed", None),
            ("fluid.evaporation", fluid.map(|f| f.evaporation.into())),
            (
                "fluid.temperature",
                fluid.and_then(|f| Some(f.temperature?.into())),
            ),
        ] {
            cells.insert(path.into(), subject.cell(path, Known::maybe(value)));
        }
        rows.push(block_row(&subject, state, cells));
    }
    table.finish(rows, &[KIND])
}

/// The tools a block's states need, with the levels they do: `pickaxe 0 – 2`.
fn mined_with(states: &[State]) -> String {
    let mut needs: BTreeMap<&str, (f32, f32)> = BTreeMap::new();
    for state in states {
        let (kind, level) = match &state.tool {
            Some(tool) => (tool.kind.as_str(), tool.level),
            None => ("nothing", 0.0),
        };
        let (low, high) = needs.entry(kind).or_insert((level, level));
        *low = low.min(level);
        *high = high.max(level);
    }
    (needs.into_iter())
        .map(
            |(kind, (low, high))| match (tidy(low.into()), tidy(high.into())) {
                (_, high) if high == "0" => kind.to_string(),
                (low, high) if low == high => format!("{kind} {high}"),
                (low, high) => format!("{kind} {low} – {high}"),
            },
        )
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn recipes(facts: &Facts) -> Table {
    const KIND: DefKind = DefKind::Recipes;
    let mut table = Builder::new(facts, &[KIND]);
    table.worked(
        "=by",
        "Made by",
        "",
        "Its tags: machines that run one of them, or `hand` for the player",
    );
    table.field(KIND, "time", "Time", "s");
    table.worked("=energy", "Energy taken", "J", "Energy drawn over its time");
    table.worked(
        "=power",
        "Power",
        "W",
        "Energy over time, in a machine that runs it at 1× speed and energy",
    );
    table.worked(
        "=makes_energy",
        "Energy made",
        "J",
        "Energy made over its time",
    );
    table.field(KIND, "min_heat", "Fuel heat needed", "");
    // As many as the recipe with most has, kept though no file writes how
    // many: what it takes and makes is worth seeing.
    let things = |list: &str| {
        (facts.sources.of(KIND))
            .filter_map(|(_, source)| Some(entries(source.value.as_ref().ok()?, list).len()))
            .max()
            .unwrap_or_default()
    };
    let (takes, makes) = (things("inputs"), things("outputs"));
    for i in 1..=takes {
        table.worked(
            &format!("=takes{i}"),
            &format!("Takes {i}"),
            "",
            "How much of each thing it takes",
        );
        table.always();
    }
    for i in 1..=makes {
        table.worked(
            &format!("=makes{i}"),
            &format!("Makes {i}"),
            "",
            "How much of each thing it gives",
        );
        table.always();
        table.worked(
            &format!("=chance{i}"),
            &format!("Chance of {i}"),
            "0–1",
            "How likely it is to give it",
        );
    }
    table.field(KIND, "repair.share", "Mends", "0–1");
    let mut rows = Vec::new();
    for subject in table.subjects(KIND) {
        let module = &subject.file.module;
        let id = table.id_of(subject.file);
        // Every combination of its materials takes and gives as much.
        let made = (facts.content).and_then(|content| {
            content
                .recipes
                .iter()
                .find(|recipe| recipe.template() == id)
        });
        let mut cells = Cells::new();
        cells.insert("=by".into(), Cell::Text(words(subject.at("tags"))));
        let ticks = made.map(|recipe| f64::from(recipe.ticks) / f64::from(TICKS_PER_SECOND));
        cells.insert("time".into(), subject.cell("time", Known::maybe(ticks)));
        cells.insert(
            "min_heat".into(),
            subject.cell("min_heat", Known::maybe(made.map(|r| r.min_heat))),
        );
        let share = made.and_then(|recipe| Some(recipe.repair.as_ref()?.share));
        cells.insert(
            "repair.share".into(),
            subject.cell("repair.share", Known::maybe(share)),
        );
        for (list, column) in [("inputs", "=energy"), ("outputs", "=makes_energy")] {
            let energy: Vec<String> = match subject.at(list) {
                Some(Json::Array(items)) => (0..items.len())
                    .filter(|i| items[*i].get("energy").is_some())
                    .map(|i| format!("{list}[{i}].energy"))
                    .collect(),
                _ => Vec::new(),
            };
            let cell = match &energy[..] {
                [] => continue,
                [path] => subject.cell(path, Known::default()),
                several => {
                    let total = several.iter().filter_map(|path| match subject.at(path)? {
                        Json::Number(number) => Some(number.as_f64()),
                        _ => None,
                    });
                    worked(total.sum(), "Several added up: its page has each")
                }
            };
            cells.insert(column.into(), cell);
        }
        if let (Some(recipe), Some(seconds)) = (made, ticks)
            && recipe.uses() > 0
        {
            let watts = recipe.uses() as f64 / seconds;
            cells.insert("=power".into(), worked(watts, "Energy taken ÷ time"));
        }
        for (list, column) in [("inputs", "=takes"), ("outputs", "=makes")] {
            for (n, (i, entry)) in entries(subject.value, list).into_iter().enumerate() {
                let path = format!("{list}[{i}]");
                let known = made.map_or_else(Known::default, |recipe| {
                    if list == "inputs" {
                        match recipe.inputs.get(i) {
                            Some(RecipeInput::Item { count, .. }) => Known::one(*count),
                            _ => Known::default(),
                        }
                    } else {
                        match recipe.outputs.get(i) {
                            Some(RecipeOutput::Item(output)) => Known {
                                range: Some((output.min.into(), output.max.into())),
                                ..Known::default()
                            },
                            _ => Known::default(),
                        }
                    }
                });
                let (part, unit) = match entry.get("fluid") {
                    Some(fluid) => (
                        "amount",
                        format!(
                            "blocks {}",
                            thing(facts, module, DefKind::Blocks, Some(fluid), |_| {
                                Asked::Usual
                            })
                        ),
                    ),
                    None => (
                        "count",
                        format!(
                            "× {}",
                            thing(facts, module, DefKind::Items, entry.get("item"), |name| {
                                asked(entry, list, name)
                            })
                        ),
                    ),
                };
                let mut cell = subject.cell(&format!("{path}.{part}"), known);
                if let Cell::Number(value) = &mut cell {
                    value.unit = unit;
                    if entry.get("keep") == Some(&Json::Bool(true)) {
                        value.note = "Needed, but not used up".into();
                    }
                }
                cells.insert(format!("{column}{}", n + 1), cell);
                if list == "outputs" && entry.get("item").is_some() {
                    let chance = made.and_then(|recipe| match recipe.outputs.get(i)? {
                        RecipeOutput::Item(output) => Some(output.chance),
                        _ => None,
                    });
                    cells.insert(
                        format!("=chance{}", n + 1),
                        subject.cell(&format!("{path}.chance"), Known::maybe(chance)),
                    );
                }
            }
        }
        rows.push((RowKey::of(subject.file), None, cells));
    }
    table.finish(rows, &[KIND])
}

/// A recipe's entries that are things (items and fluids), with where in the
/// list each is.
fn entries<'a>(recipe: &'a Json, list: &str) -> Vec<(usize, &'a Json)> {
    match recipe.get(list) {
        Some(Json::Array(items)) => (items.iter().enumerate())
            .filter(|(_, entry)| entry.get("energy").is_none())
            .collect(),
        _ => Vec::new(),
    }
}

/// What a recipe's entry says of one of its item's properties.
enum Asked<'a> {
    /// It's this value.
    Is(&'a str),
    /// It can be several, or differs with the recipe's materials.
    Any,
    /// The item's own default.
    Usual,
}

fn asked<'a>(entry: &'a Json, list: &str, property: &str) -> Asked<'a> {
    let (field, left_out) = match list {
        "inputs" => ("when", Asked::Any),
        _ => ("properties", Asked::Usual),
    };
    match entry.get(field).and_then(|values| values.get(property)) {
        None => left_out,
        Some(Json::String(value)) if !value.contains(['{', '#']) => Asked::Is(value),
        Some(_) => Asked::Any,
    }
}

/// What a recipe's entry is of, in a few words: what the game calls it, if
/// everything it can be (as `asked` says of each property) goes by one name.
fn thing<'a>(
    facts: &Facts,
    module: &str,
    kind: DefKind,
    named: Option<&Json>,
    asked: impl Fn(&str) -> Asked<'a>,
) -> String {
    let Some(Json::String(text)) = named else {
        return "any of several".into();
    };
    if let Some(tag) = text.strip_prefix('#') {
        return format!("any {}", tag.replace('_', " "));
    }
    let own = facts.refs.namespaces.get(module);
    // The file it's from, or none for a block a shape makes.
    let id = match facts.refs.resolve(RefKind::Def(kind), text, module) {
        Resolved::Found(file) => facts.refs.id_of(&file),
        _ => own.and_then(|own| qualify(text, own).ok()),
    };
    let name = id.and_then(|id| {
        let content = facts.content?;
        let item = content.item(&id)?;
        let usual = content.item_state(item.default_state())?;
        let mut names = (states_of_item(content, item).iter())
            .filter(|state| {
                (state.values.iter().zip(&usual.values)).all(|((property, value), (_, usual))| {
                    match asked(property) {
                        Asked::Any => true,
                        Asked::Usual => value == usual,
                        // A material's id, or a word as it is.
                        Asked::Is(is) => {
                            value == is
                                || (own.and_then(|own| qualify(is, own).ok()))
                                    .is_some_and(|id| *value == id)
                        }
                    }
                })
            })
            .map(|state| &state.name);
        let first = names.next()?;
        names.all(|name| name == first).then(|| first.clone())
    });
    name.unwrap_or_else(|| title_case(text)).to_lowercase()
}
