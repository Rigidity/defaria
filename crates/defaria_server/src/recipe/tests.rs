//! Recipe machines: [`step`] on the fixture's furnace and generator
//! held by hand, and a furnace smelting on an energy network.

use std::time::Duration;

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::{
    block_entity::{BlockEntities, BlockEntityPlugin},
    connections::ConnectionsPlugin,
    machine::MachinePlugin,
    network::{NetworkClock, NetworkCorePlugin, energy::EnergyPlugin},
};
use defaria_core::{
    block_entity::{BlockEntityPart, Value},
    content::{BlockState, ItemState, block, block_with, fixture},
    testing::{chunk_app, insert_chunk, test_content},
    world::{Chunk, Voxels},
};

/// A machine as its block entity starts, held by hand.
struct Held {
    progress: RecipeProgress,
    holdings: Holdings,
}

impl Held {
    fn new(name: &str) -> Self {
        let content = fixture();
        let state = block(name);
        Self {
            progress: RecipeProgress::new(state, content).unwrap(),
            holdings: Holdings {
                slots: Slots::new(state, content),
                tanks: Tanks::new(state, content),
                energy: EnergyBuffer::new(state, content),
                ..default()
            },
        }
    }

    /// Runs `n` ticks, returning how many it was running for.
    fn run(&mut self, n: u32) -> u32 {
        (0..n)
            .filter(|_| step(fixture(), &mut self.progress, &mut self.holdings, &mut 0))
            .count() as u32
    }

    fn group(&mut self, name: &str) -> &mut defaria_core::machine::SlotGroup {
        self.holdings
            .slots
            .as_mut()
            .unwrap()
            .group_mut(name)
            .unwrap()
    }

    fn put(&mut self, group: &str, item: ItemState, count: u32) {
        assert!(
            self.group(group)
                .insert(fixture(), ItemStack::new(item, count))
                .is_none()
        );
    }

    fn slot(&mut self, group: &str) -> Option<ItemStack> {
        self.group(group).slots[0].clone()
    }

    fn energy(&mut self) -> &mut EnergyBuffer {
        self.holdings.energy.as_mut().unwrap()
    }
}

fn ore(rock: &str, ore: &str) -> ItemState {
    fixture()
        .item("fixture:stone")
        .unwrap()
        .state(&[("rock", rock), ("ore", ore)])
        .unwrap()
}

fn ingot(metal: &str) -> ItemState {
    fixture()
        .item("fixture:ingot")
        .unwrap()
        .state(&[("metal", metal)])
        .unwrap()
}

fn log() -> ItemState {
    fixture().default_item("fixture:log").unwrap()
}

const IRON: &str = "fixture:iron";
const STONE: &str = "fixture:stone";

/// A powered furnace takes an ore, smelts it over the recipe's time using
/// exactly its energy, and gives its ingot.
#[test]
fn a_furnace_smelts_an_ore_to_completion() {
    let mut furnace = Held::new("electric_furnace");
    furnace.put("input", ore(STONE, IRON), 1);
    furnace.energy().stored = 10_000;
    let ran = furnace.run(79);
    assert_eq!(ran, 79);
    assert_eq!(furnace.progress.status, RecipeStatus::Running);
    assert_eq!(
        furnace.progress.recipe.as_deref(),
        Some("fixture:smelt_ore[ore=fixture:iron]")
    );
    assert_eq!((furnace.progress.ticks, furnace.progress.total), (79, 80));
    // The ore went in when it started; nothing's out yet.
    assert_eq!(furnace.slot("input"), None);
    assert_eq!(furnace.slot("output"), None);
    // The last tick finishes it, and with nothing more to smelt it stops.
    assert!(!step(
        fixture(),
        &mut furnace.progress,
        &mut furnace.holdings,
        &mut 0
    ));
    assert_eq!(furnace.slot("output"), Some(ItemStack::new(ingot(IRON), 1)));
    assert_eq!(furnace.progress.status, RecipeStatus::Idle);
    assert_eq!(furnace.progress.recipe, None);
    assert_eq!(furnace.energy().stored, 10_000 - 2000);
    assert_eq!(furnace.holdings.used, 2000);
}

/// It asks for the energy of as much work as it's about to do: none, two
/// ticks' worth, or only what's left of the recipe.
#[test]
fn a_furnace_asks_for_the_work_ahead() {
    let mut furnace = Held::new("electric_furnace");
    furnace.put("input", ore(STONE, IRON), 1);
    furnace.energy().stored = 10_000;
    furnace.run(10);
    let need = |furnace: &Held, ticks| furnace.progress.energy_need(fixture(), ticks);
    // 2 kJ over 80 ticks.
    assert_eq!([0, 1, 2].map(|ticks| need(&furnace, ticks)), [0, 25, 50]);
    furnace.run(69);
    assert_eq!(need(&furnace, 2), 25);
}

/// One recipe after another, with no tick lost between them.
#[test]
fn a_furnace_runs_recipes_back_to_back() {
    let mut furnace = Held::new("electric_furnace");
    furnace.put("input", ore(STONE, IRON), 3);
    furnace.energy().stored = 10_000;
    assert_eq!(furnace.run(240), 239);
    assert_eq!(furnace.slot("output"), Some(ItemStack::new(ingot(IRON), 3)));
    assert_eq!(furnace.energy().stored, 10_000 - 3 * 2000);
}

/// Out of energy part way, it stops where it is and goes on once its
/// buffer has some again, using no more than the recipe's energy in all.
#[test]
fn a_furnace_waits_for_energy_and_resumes() {
    let mut furnace = Held::new("electric_furnace");
    furnace.put("input", ore(STONE, IRON), 1);
    // Enough for 40 of the 80 ticks (25 J each).
    furnace.energy().stored = 1000;
    assert_eq!(furnace.run(60), 40);
    assert_eq!(furnace.progress.status, RecipeStatus::NoEnergy);
    assert_eq!(furnace.progress.ticks, 40);
    assert_eq!(furnace.energy().stored, 0);
    furnace.energy().stored = 5000;
    assert_eq!(furnace.run(60), 39);
    assert_eq!(furnace.slot("output"), Some(ItemStack::new(ingot(IRON), 1)));
    assert_eq!(furnace.energy().stored, 4000);
    assert_eq!(furnace.holdings.used, 2000);
}

/// Without the energy for its first tick it doesn't start, so the ore
/// stays in its slot.
#[test]
fn an_unpowered_furnace_leaves_its_input_alone() {
    let mut furnace = Held::new("electric_furnace");
    furnace.put("input", ore(STONE, IRON), 1);
    assert_eq!(furnace.run(10), 0);
    assert_eq!(furnace.progress.status, RecipeStatus::NoEnergy);
    assert_eq!(furnace.progress.recipe, None);
    assert_eq!(
        furnace.slot("input"),
        Some(ItemStack::new(ore(STONE, IRON), 1))
    );
}

/// A full output slot keeps it from starting, and one that fills while
/// it runs keeps it waiting at the end until there's room.
#[test]
fn a_full_output_stops_the_furnace() {
    let mut furnace = Held::new("electric_furnace");
    furnace.energy().stored = 10_000;
    furnace.put("input", ore(STONE, IRON), 2);
    furnace.put("output", ingot(IRON), 100);
    assert_eq!(furnace.run(10), 0);
    assert_eq!(furnace.progress.status, RecipeStatus::OutputFull);
    assert_eq!(furnace.slot("input").unwrap().count, 2);
    assert_eq!(furnace.energy().stored, 10_000);

    // Room for one: it smelts one, and doesn't start the next.
    furnace.group("output").take(0, 1);
    assert_eq!(furnace.run(200), 79);
    assert_eq!(furnace.progress.status, RecipeStatus::OutputFull);
    assert_eq!(furnace.progress.recipe, None);
    assert_eq!(furnace.slot("output").unwrap().count, 100);
    assert_eq!(furnace.slot("input").unwrap().count, 1);

    // An output that fills while it runs (from a tube, say) keeps it
    // waiting at the end, done, until there's room.
    furnace.group("output").take(0, 1);
    assert_eq!(furnace.run(40), 40);
    furnace.put("output", ingot(IRON), 1);
    assert_eq!(furnace.run(100), 39);
    assert_eq!(furnace.progress.status, RecipeStatus::OutputFull);
    assert_eq!((furnace.progress.ticks, furnace.progress.total), (80, 80));
    furnace.group("output").take(0, 1);
    assert!(!step(
        fixture(),
        &mut furnace.progress,
        &mut furnace.holdings,
        &mut 0
    ));
    assert_eq!(furnace.slot("output").unwrap().count, 100);
    assert_eq!(furnace.progress.status, RecipeStatus::Idle);
    assert_eq!(furnace.energy().stored, 10_000 - 2 * 2000);

    // An output slot holding something else is full too.
    let mut furnace = Held::new("electric_furnace");
    furnace.energy().stored = 10_000;
    furnace.put("input", ore(STONE, IRON), 1);
    furnace.put("output", ingot("fixture:gold"), 1);
    assert_eq!(furnace.run(10), 0);
    assert_eq!(furnace.progress.status, RecipeStatus::OutputFull);
}

/// The base game's separator gives each ore's chunk or coal and its rock,
/// each in a slot of its own. Once the rock has nowhere to go it stops with
/// its ore untouched, however much room the chunks have, and goes on when
/// some is taken away.
#[test]
fn a_separator_stops_until_its_rock_is_taken() {
    let content = Content::load(defaria_core::content::MODS_DIR);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let state = content.default_state("defaria:separator").unwrap();
    let mut progress = RecipeProgress::new(state, &content).unwrap();
    let mut holdings = Holdings {
        slots: Slots::new(state, &content),
        energy: EnergyBuffer::new(state, &content),
        ..default()
    };
    let stone = |values: &[(&str, &str)]| {
        let item = content.item("defaria:stone").unwrap();
        item.state(values).unwrap()
    };
    let (iron, rock) = (stone(&[("ore", "defaria:iron")]), stone(&[]));
    let chunk = content.item("defaria:ore_lump").unwrap();
    let chunk = chunk.state(&[("metal", "defaria:iron")]).unwrap();
    // A slot holds 100 of weight: 50 stone, at 2 each.
    let slots = holdings.slots.as_mut().unwrap();
    let output = slots.group_mut("output").unwrap();
    assert!(output.insert(&content, ItemStack::new(rock, 49)).is_none());
    let input = slots.group_mut("input").unwrap();
    assert!(input.insert(&content, ItemStack::new(iron, 3)).is_none());

    let mut run = |holdings: &mut Holdings, seconds: u32| {
        for _ in 0..seconds * defaria_core::network::TICKS_PER_SECOND {
            holdings.energy.as_mut().unwrap().stored = 10_000;
            step(&content, &mut progress, holdings, &mut 0);
        }
        progress.status
    };
    let count = |holdings: &mut Holdings, group: &str, item| -> u32 {
        let slots = holdings.slots.as_mut().unwrap();
        (slots.group_mut(group).unwrap().slots.iter().flatten())
            .filter(|stack| stack.item == item)
            .map(|stack| stack.count)
            .sum()
    };
    // Room for one ore's rock: one is separated, and the next waits whole.
    assert_eq!(run(&mut holdings, 10), RecipeStatus::OutputFull);
    assert_eq!(count(&mut holdings, "output", rock), 50);
    assert_eq!(count(&mut holdings, "output", chunk), 1);
    assert_eq!(count(&mut holdings, "input", iron), 2);
    // With its chunk taken away the rock doesn't spread into that slot.
    let slots = holdings.slots.as_mut().unwrap();
    let output = slots.group_mut("output").unwrap();
    let of = |item| move |slot: &Option<ItemStack>| slot.as_ref().is_some_and(|s| s.item == item);
    let at = output.slots.iter().position(of(chunk)).unwrap();
    output.take(at, 1);
    assert_eq!(run(&mut holdings, 5), RecipeStatus::OutputFull);
    assert_eq!(count(&mut holdings, "output", rock), 50);
    assert_eq!(count(&mut holdings, "input", iron), 2);
    // Some of the rock gone, it does the rest.
    let slots = holdings.slots.as_mut().unwrap();
    let output = slots.group_mut("output").unwrap();
    let at = output.slots.iter().position(of(rock)).unwrap();
    output.take(at, 10);
    run(&mut holdings, 5);
    assert_eq!(count(&mut holdings, "output", rock), 42);
    assert_eq!(count(&mut holdings, "output", chunk), 2);
    assert_eq!(count(&mut holdings, "input", iron), 0);
}

/// A machine runs recipes at its own `speed`, for its own `energy`, and
/// the same catching up; saved part way, it goes on from there. What a
/// recipe makes isn't scaled.
#[test]
fn a_machine_has_its_own_speed_and_energy() {
    let machine = |numbers: &str| {
        format!(
            r#"{{ model: "fixture:cube", textures: {{ all: "fixture:machine_side" }},
                 machine: {{
                   ports: [{{ faces: ["up"], network: "fixture:electric", role: "consume" }}],
                   slots: {{ input: 1, output: 1 }}, energy: {{ capacity: 10000, max_in: 1000 }},
                   recipes: {{ tags: "smelting", {numbers} }},
                 }} }}"#
        )
    };
    let content = test_content(&[
        ("blocks/slow.json5", &machine("speed: 0.5, energy: 2")),
        ("blocks/fast.json5", &machine("speed: 4, energy: 0.5")),
        ("blocks/free.json5", &machine("energy: 0")),
        // So fast that it's less than a tick.
        ("blocks/instant.json5", &machine("speed: 1000")),
    ]);
    // The recipe's own are 80 ticks and 2 kJ.
    for (name, ticks, uses) in [
        ("slow", 160, 4000),
        ("fast", 20, 1000),
        ("free", 80, 0),
        ("instant", 1, 2000),
    ] {
        let state = content.default_state(&format!("test:{name}")).unwrap();
        let mut progress = RecipeProgress::new(state, &content).unwrap();
        let mut holdings = Holdings {
            slots: Slots::new(state, &content),
            energy: EnergyBuffer::new(state, &content),
            ..default()
        };
        holdings.energy.as_mut().unwrap().stored = 10_000;
        let input = holdings.slots.as_mut().unwrap().group_mut("input").unwrap();
        input.insert(&content, ItemStack::new(ore(STONE, IRON), 1));
        let (mut slots, mut energy) = (holdings.slots.clone().unwrap(), holdings.energy.unwrap());

        for tick in 1..ticks {
            assert!(
                step(&content, &mut progress, &mut holdings, &mut 0),
                "{name}"
            );
            assert_eq!((progress.ticks, progress.total), (tick, ticks), "{name}");
            if tick == ticks / 2 {
                let saved = progress.save(&content);
                let version = RecipeProgress::VERSION;
                let loaded = RecipeProgress::load(&saved, version, state, &content).unwrap();
                assert_eq!((loaded.ticks, loaded.total), (tick, ticks), "{name}");
                progress = loaded;
            }
        }
        step(&content, &mut progress, &mut holdings, &mut 0);
        let output = |slots: &Slots| slots.group("output").unwrap().slots[0].clone();
        let iron = content.item("fixture:ingot").unwrap();
        let iron = iron.state(&[("metal", IRON)]).unwrap();
        let iron = Some(ItemStack::new(iron, 1));
        assert_eq!(output(holdings.slots.as_ref().unwrap()), iron, "{name}");
        assert_eq!(holdings.used, uses, "{name}");
        assert_eq!(holdings.stored(), 10_000 - uses, "{name}");

        let mut progress = RecipeProgress::new(state, &content).unwrap();
        let mut alone = |ticks: u32| {
            crate::catch_up::run_alone(
                &content,
                ticks.into(),
                crate::catch_up::Alone {
                    progress: Some(&mut progress),
                    slots: Some(&mut slots),
                    energy: Some(&mut energy),
                    ..default()
                },
                &mut 0,
            );
            output(&slots)
        };
        assert_eq!(alone(ticks - 1), None, "{name}");
        assert_eq!(alone(1), iron, "{name}");
        assert_eq!(energy.stored, holdings.stored(), "{name}");
    }
}

/// The fixture and two more `smelting` recipes, after its own: planks
/// into glass for 5 kJ a tick, and iron ore into nothing but energy.
fn dear_recipes() -> &'static Content {
    static CONTENT: std::sync::OnceLock<Content> = std::sync::OnceLock::new();
    CONTENT.get_or_init(|| {
        test_content(&[
            (
                "recipes/dear.json5",
                r#"{ tags: "smelting", inputs: [{ item: "fixture:planks" }, { energy: 100000 }], outputs: [{ item: "fixture:glass" }], time: 1 }"#,
            ),
            (
                "recipes/spark.json5",
                r#"{ tags: "electric_only", inputs: [{ item: "fixture:stone", when: { ore: "fixture:iron" } }, { energy: 1000 }], outputs: [{ energy: 10 }], time: 1 }"#,
            ),
        ])
    })
}

/// Waiting for energy to start, a furnace asks for the first tick of the
/// recipe it would start, not of the dearest recipe of its type; and it
/// waits for energy, asking for it, even when an earlier recipe is
/// waiting for room.
#[test]
fn a_waiting_furnace_asks_for_the_recipe_it_would_start() {
    let content = dear_recipes();
    let state = block("electric_furnace");
    let mut progress = RecipeProgress::new(state, content).unwrap();
    // Only the electric machine may also generate power from a recipe.
    std::sync::Arc::make_mut(&mut progress.spec)
        .tags
        .push("electric_only".into());
    let mut holdings = Holdings {
        slots: Slots::new(state, content),
        energy: EnergyBuffer::new(state, content),
        ..default()
    };
    let slots = holdings.slots.as_mut().unwrap();
    let ore = ore(STONE, IRON);
    slots
        .group_mut("input")
        .unwrap()
        .insert(content, ItemStack::new(ore, 1));
    assert!(!step(content, &mut progress, &mut holdings, &mut 0));
    assert_eq!(progress.status, RecipeStatus::NoEnergy);
    // The iron recipe's first tick, 2 kJ over 80 ticks; not the planks'
    // 5 kJ.
    assert_eq!(progress.energy_need(content, 1), 25);

    // An output slot full of glass: the ingot doesn't fit, but the spark
    // recipe's energy would, once it can pay 50 J.
    let glass = content.default_item("fixture:glass").unwrap();
    let slots = holdings.slots.as_mut().unwrap();
    slots.group_mut("output").unwrap().insert(
        content,
        ItemStack::new(glass, defaria_core::machine::SLOT_SIZE),
    );
    assert!(!step(content, &mut progress, &mut holdings, &mut 0));
    assert_eq!(progress.status, RecipeStatus::NoEnergy);
    assert_eq!(progress.energy_need(content, 1), 50);
    holdings.energy.as_mut().unwrap().stored = 50;
    assert!(step(content, &mut progress, &mut holdings, &mut 0));
    assert_eq!(progress.recipe.as_deref(), Some("test:spark"));
    assert_eq!(progress.energy_need(content, 1), 50);
}

/// The templated recipe gives each ore its own metal's ingot, whatever
/// rock it's in, and leaves what has no recipe (coal ore) alone.
#[test]
fn each_ore_smelts_into_its_own_ingot() {
    for metal in ["fixture:copper", "fixture:gold", IRON] {
        let mut furnace = Held::new("electric_furnace");
        furnace.energy().stored = 10_000;
        furnace.put("input", ore("fixture:granite", metal), 1);
        furnace.run(80);
        assert_eq!(
            furnace.slot("output"),
            Some(ItemStack::new(ingot(metal), 1)),
            "{metal}"
        );
    }
    let mut furnace = Held::new("electric_furnace");
    furnace.energy().stored = 10_000;
    furnace.put("input", ore(STONE, "fixture:coal"), 1);
    assert_eq!(furnace.run(10), 0);
    assert_eq!(furnace.progress.status, RecipeStatus::Idle);
}

/// A generator burns a log into exactly the recipe's energy, stopping
/// while its buffer is full and going on once it's drawn from.
#[test]
fn a_generator_burns_fuel_into_energy() {
    let mut generator = Held::new("combustion_generator");
    generator.put("fuel", log(), 1);
    // 15 kJ over 15 s into a 10 kJ buffer: it fills two thirds of the way.
    assert_eq!(generator.run(300), 200);
    assert_eq!(generator.progress.status, RecipeStatus::OutputFull);
    assert_eq!(generator.energy().stored, 10_000);
    generator.energy().stored = 0;
    assert_eq!(generator.run(300), 99);
    assert_eq!(generator.progress.status, RecipeStatus::Idle);
    assert_eq!(generator.energy().stored, 5000);
    assert_eq!(generator.holdings.generated, 15_000);
    assert_eq!(generator.slot("fuel"), None);
}

/// Lava in its tank burns too, a tenth of a block a time.
#[test]
fn a_generator_burns_lava_from_its_tank() {
    let mut generator = Held::new("combustion_generator");
    let tank = &mut generator.holdings.tanks.as_mut().unwrap().0[0];
    assert_eq!(tank.fill("fixture:lava", 150), 150);
    generator.run(10);
    assert_eq!(
        generator.progress.recipe.as_deref(),
        Some("fixture:burn_lava")
    );
    assert_eq!(generator.holdings.tanks.as_ref().unwrap().0[0].amount, 50);
    // Its buffer drawn from as fast as it fills; not enough lava is left
    // for another.
    for _ in 0..400 {
        generator.energy().stored = 0;
        generator.run(1);
    }
    assert_eq!(generator.progress.status, RecipeStatus::Idle);
    assert_eq!(generator.holdings.generated, 20_000);
    assert_eq!(generator.holdings.tanks.as_ref().unwrap().0[0].amount, 50);
}

/// What's running and how far it's got is saved; the status isn't.
#[test]
fn progress_round_trips_through_its_saved_form() {
    let content = fixture();
    let state = block("electric_furnace");
    let mut furnace = Held::new("electric_furnace");
    furnace.put("input", ore(STONE, IRON), 1);
    furnace.energy().stored = 1000;
    furnace.run(50);
    let saved = furnace.progress.save(content);
    let loaded = RecipeProgress::load(&saved, 1, state, content).unwrap();
    assert_eq!(loaded.recipe, furnace.progress.recipe);
    assert_eq!((loaded.ticks, loaded.total), (40, 80));
    let idle = RecipeProgress::new(state, content).unwrap();
    assert_eq!(
        RecipeProgress::load(&idle.save(content), 1, state, content),
        Some(idle.clone())
    );
    assert_eq!(RecipeProgress::load(&saved, 2, state, content), None);
}

/// A machine whose recipe no loaded mod defines keeps it, as it has taken
/// its inputs, and runs others meanwhile. Once its mod is back it goes on
/// with it, after what it's running then.
#[test]
fn a_recipe_no_mod_defines_is_gone_on_with_once_its_back() {
    let with = fixture();
    let state = block("electric_furnace");
    let furnace = || {
        let mut furnace = Held::new("electric_furnace");
        furnace.put("input", ore(STONE, IRON), 1);
        furnace.energy().stored = 10_000;
        furnace
    };
    let mut before = furnace();
    before.run(40);
    let saved = before.progress.save(with);
    let id = before.progress.recipe.clone().unwrap();
    // Named otherwise, no recipe has its id.
    let Value::Table(mut table) = saved else {
        panic!("{saved:?}")
    };
    table.insert("recipe".into(), Value::Text("gone:smelting".into()));
    let load = |value: &Value| RecipeProgress::load(value, 1, state, with).unwrap();
    let mut without = furnace();
    without.progress = load(&Value::Table(table));
    let missing = Some(("gone:smelting".to_owned(), 40));
    assert_eq!(without.progress.recipe, None);
    assert_eq!(without.progress.missing, missing);
    without.run(20);
    assert_eq!(without.progress.recipe.as_ref(), Some(&id), "another runs");
    let kept = without.progress.save(with);
    assert_eq!(load(&kept).missing, missing, "saved beside it");
    without.run(200);
    assert_eq!(without.progress.recipe, None);
    assert_eq!(without.progress.missing, missing, "after it's done");

    // Its mod back, while it's idle and while another's running.
    let named = |value: Value| {
        let Value::Table(mut table) = value else {
            panic!("{value:?}")
        };
        let missing = [
            ("recipe", Value::Text(id.clone())),
            ("ticks", Value::Int(40)),
        ];
        let missing = missing.map(|(key, value)| (key.to_owned(), value));
        table.insert("missing".into(), Value::Table(missing.into()));
        Value::Table(table)
    };
    let idle = load(&named(without.progress.save(with)));
    assert_eq!((idle.recipe.as_ref(), idle.ticks), (Some(&id), 40));
    assert_eq!(idle.missing, None);
    // Back as the mod of the one it ran meanwhile goes: that's kept instead.
    let Value::Table(mut swapped) = named(kept.clone()) else {
        unreachable!("`named` makes tables")
    };
    let other = ("gone:other".to_owned(), 20);
    swapped.insert("recipe".into(), Value::Text(other.0.clone()));
    swapped.insert("ticks".into(), Value::Int(other.1.into()));
    let swapped = load(&Value::Table(swapped));
    assert_eq!((swapped.recipe.as_ref(), swapped.ticks), (Some(&id), 40));
    assert_eq!(swapped.missing, Some(other));
    let mut busy = furnace();
    busy.progress = load(&named(kept));
    assert_eq!(busy.progress.missing, Some((id, 40)));
    busy.group("input").slots[0] = None;
    for _ in 0..200 {
        if busy.progress.missing.is_none() {
            break;
        }
        busy.run(1);
    }
    assert_eq!(busy.progress.missing, None);
    assert!(
        (40..=41).contains(&busy.progress.ticks),
        "{:?}",
        busy.progress
    );
    assert_eq!(
        busy.progress.save(with),
        load(&busy.progress.save(with)).save(with)
    );
}

/// The registry knows the part, so `inspect RecipeProgress` shows it.
#[test]
fn progress_is_reflected() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(fixture().clone())
        .add_plugins((BlockEntityPlugin, RecipePlugin));
    let registry = app.world().resource::<AppTypeRegistry>().read();
    assert!(
        registry
            .get_with_short_type_path("RecipeProgress")
            .is_some()
    );
}

// On a network.

fn app() -> App {
    let mut app = chunk_app(fixture().clone(), Duration::from_millis(10));
    app.add_plugins((
        ConnectionsPlugin,
        NetworkCorePlugin,
        BlockEntityPlugin,
        MachinePlugin,
        EnergyPlugin,
        RecipePlugin,
    ));
    insert_chunk(&mut app, IVec3::ZERO, Chunk::default());
    app.update();
    app
}

fn set(app: &mut App, voxels: Vec<(IVec3, BlockState)>) {
    app.world_mut()
        .run_system_once(move |mut world: Voxels| {
            for &(pos, state) in &voxels {
                assert!(world.set(pos, state), "{pos} isn't loaded");
            }
        })
        .unwrap();
    app.update();
    app.update();
}

fn get(app: &mut App, pos: IVec3) -> BlockState {
    app.world_mut()
        .run_system_once(move |voxels: Voxels| voxels.get(pos).unwrap())
        .unwrap()
}

/// Runs frames until `n` more network ticks have run.
fn ticks(app: &mut App, n: u64) {
    let until = app.world().resource::<NetworkClock>().ticks + n;
    while app.world().resource::<NetworkClock>().ticks < until {
        app.update();
    }
    app.update();
}

fn entity(app: &App, pos: IVec3) -> Entity {
    app.world().resource::<BlockEntities>().get(pos).unwrap()
}

/// A creative generator powers a furnace over a wire: it lights up while
/// it smelts two ores, puts out two ingots, and goes dark again. The
/// generators' and the furnace's energy all adds up.
#[test]
fn a_powered_furnace_smelts_and_lights_up() {
    let mut app = app();
    let furnace = IVec3::new(2, 4, 4);
    // The furnace faces south, so its back (the power) is north; the
    // generator faces north, so its back is south.
    let lit = |facing: &str| block_with("electric_furnace", &[("facing", facing), ("lit", "true")]);
    set(
        &mut app,
        vec![
            (
                furnace,
                block_with("electric_furnace", &[("facing", "south")]),
            ),
            (IVec3::new(2, 4, 3), block("wire")),
            (IVec3::new(2, 4, 2), block("creative_generator")),
        ],
    );
    let e = entity(&app, furnace);
    app.world_mut()
        .get_mut::<Slots>(e)
        .unwrap()
        .group_mut("input")
        .unwrap()
        .insert(fixture(), ItemStack::new(ore(STONE, IRON), 2));
    ticks(&mut app, 20);
    assert_eq!(get(&mut app, furnace), lit("south"));
    assert!(app.world().get::<MachineActive>(e).unwrap().0);
    let progress = app.world().get::<RecipeProgress>(e).unwrap();
    assert_eq!(progress.status, RecipeStatus::Running);
    ticks(&mut app, 180);
    let slots = app.world().get::<Slots>(e).unwrap();
    assert_eq!(
        slots.group("output").unwrap().slots[0],
        Some(ItemStack::new(ingot(IRON), 2))
    );
    assert_eq!(slots.group("input").unwrap().total(), 0);
    assert_eq!(
        get(&mut app, furnace),
        block_with("electric_furnace", &[("facing", "south")])
    );
    // Energy in the buffers is what was generated less what was used.
    let stored: u64 = app
        .world_mut()
        .query::<&EnergyBuffer>()
        .iter(app.world())
        .map(|b| b.stored)
        .sum();
    let report = app.world().resource::<EnergyReport>();
    assert_eq!(stored + report.used, report.generated);
    assert!(report.used >= 4000);
}

/// A furnace that's lit goes dark when its power's cut, partway through a
/// recipe, and stays so; with power again it goes on and is lit. Before
/// it ever had power, it's dark. The voxel, which is what's drawn, says
/// the same.
#[test]
fn a_furnace_is_dark_while_it_waits_for_power() {
    let mut app = app();
    let furnace = IVec3::new(2, 4, 4);
    let wire = IVec3::new(2, 4, 3);
    set(
        &mut app,
        vec![
            (
                furnace,
                block_with("electric_furnace", &[("facing", "south")]),
            ),
            (IVec3::new(2, 4, 2), block("creative_generator")),
        ],
    );
    let e = entity(&app, furnace);
    app.world_mut()
        .get_mut::<Slots>(e)
        .unwrap()
        .group_mut("input")
        .unwrap()
        .insert(fixture(), ItemStack::new(ore(STONE, IRON), 8));
    let looks = |app: &mut App| {
        let active = app.world().get::<MachineActive>(e).unwrap().0;
        let lit = if active { "true" } else { "false" };
        let facing = [("facing", "south"), ("lit", lit)];
        assert_eq!(get(app, furnace), block_with("electric_furnace", &facing));
        active
    };
    let status = |app: &App| app.world().get::<RecipeProgress>(e).unwrap().clone();
    ticks(&mut app, 30);
    assert_eq!(status(&app).status, RecipeStatus::NoEnergy);
    assert!(!looks(&mut app), "never powered");

    set(&mut app, vec![(wire, block("wire"))]);
    ticks(&mut app, 3);
    assert_eq!(status(&app).status, RecipeStatus::Running);
    ticks(&mut app, 10);
    assert!(looks(&mut app), "powered");

    set(&mut app, vec![(wire, BlockState::AIR)]);
    let drain = |app: &mut App| app.world_mut().get_mut::<EnergyBuffer>(e).unwrap().stored = 0;
    drain(&mut app);
    ticks(&mut app, 5);
    assert!(looks(&mut app), "a moment without");
    ticks(&mut app, 10);
    let waiting = status(&app);
    assert_eq!(waiting.status, RecipeStatus::NoEnergy);
    assert!(waiting.recipe.is_some(), "it's partway");
    for _ in 0..30 {
        assert!(!looks(&mut app), "cut off");
        ticks(&mut app, 1);
    }

    set(&mut app, vec![(wire, block("wire"))]);
    ticks(&mut app, 20);
    assert!(status(&app).ticks > waiting.ticks, "it went on");
    assert!(looks(&mut app), "power back");
}

/// Short of power, a furnace runs on some ticks and waits on the others,
/// and never blinks: with three quarters of what it needs it stays lit,
/// and with a quarter it goes dark, though it still smelts.
#[test]
fn a_furnace_short_of_power_doesnt_blink() {
    for (watts, settled) in [(375, true), (125, false)] {
        let mut app = app();
        let furnace = IVec3::new(2, 4, 4);
        set(&mut app, vec![(furnace, block("electric_furnace"))]);
        let e = entity(&app, furnace);
        app.world_mut()
            .get_mut::<Slots>(e)
            .unwrap()
            .group_mut("input")
            .unwrap()
            .insert(fixture(), ItemStack::new(ore(STONE, IRON), 8));
        let mut looks = Vec::new();
        let mut ran = 0;
        for tick in 0..200 {
            let mut buffer = app.world_mut().get_mut::<EnergyBuffer>(e).unwrap();
            buffer.stored += watts * (tick + 1) / 20 - watts * tick / 20;
            ticks(&mut app, 1);
            looks.push(app.world().get::<MachineActive>(e).unwrap().0);
            let progress = app.world().get::<RecipeProgress>(e).unwrap();
            ran += usize::from(progress.status == RecipeStatus::Running);
        }
        assert!((20..180).contains(&ran), "{ran} at {watts} W");
        let changes = looks.windows(2).filter(|two| two[0] != two[1]).count();
        assert!(changes <= 2, "{changes} changes at {watts} W");
        assert!(looks[100..].iter().all(|&lit| lit == settled), "{watts} W");

        // Done, but with no room for what it made: it looks the same.
        let glass = fixture().default_item("fixture:glass").unwrap();
        let mut machine = app.world_mut().entity_mut(e);
        let mut slots = machine.get_mut::<Slots>().unwrap();
        slots.group_mut("output").unwrap().slots[0] = Some(ItemStack::new(glass, 1));
        machine.get_mut::<EnergyBuffer>().unwrap().stored = 100;
        let mut progress = machine.get_mut::<RecipeProgress>().unwrap();
        assert!(progress.recipe.is_some());
        progress.ticks = progress.total - 1;
        ticks(&mut app, 20);
        let progress = app.world().get::<RecipeProgress>(e).unwrap();
        assert_eq!(progress.status, RecipeStatus::OutputFull);
        assert_eq!(app.world().get::<MachineActive>(e).unwrap().0, settled);
    }
}

/// Two furnaces on a generator that just covers both their recipes both
/// run: neither fills its buffer with the power the other needs, even
/// one that could take twenty times what the generator gives.
#[test]
fn two_furnaces_share_a_generator_that_covers_both() {
    let mut app = app();
    let generator = IVec3::new(4, 4, 2);
    let furnaces = [IVec3::new(2, 4, 4), IVec3::new(6, 4, 4)];
    let furnace = block_with("electric_furnace", &[("facing", "south")]);
    let mut voxels = vec![(generator, block("combustion_generator"))];
    voxels.extend((2..=6).map(|x| (IVec3::new(x, 4, 3), block("wire"))));
    voxels.extend(furnaces.map(|pos| (pos, furnace)));
    set(&mut app, voxels);
    let e = entity(&app, generator);
    let mut world = app.world_mut().entity_mut(e);
    let mut buffer = world.get_mut::<EnergyBuffer>().unwrap();
    buffer.stored = buffer.capacity;
    world
        .get_mut::<Slots>()
        .unwrap()
        .group_mut("fuel")
        .unwrap()
        .insert(fixture(), ItemStack::new(log(), 8));
    for pos in furnaces {
        let e = entity(&app, pos);
        app.world_mut()
            .get_mut::<Slots>(e)
            .unwrap()
            .group_mut("input")
            .unwrap()
            .insert(fixture(), ItemStack::new(ore(STONE, IRON), 8));
    }
    // Once it's lit (which sets its buffer's rates from its state), the
    // first could take twenty times what the generator gives.
    ticks(&mut app, 2);
    let greedy = entity(&app, furnaces[0]);
    assert!(app.world().get::<MachineActive>(greedy).unwrap().0);
    app.world_mut()
        .get_mut::<EnergyBuffer>(greedy)
        .unwrap()
        .max_in = 20_000;
    // Ten seconds: two ores' worth each, and a tick or two to spare.
    ticks(&mut app, 200);
    for pos in furnaces {
        let e = entity(&app, pos);
        let slots = app.world().get::<Slots>(e).unwrap();
        let done = slots.group("output").unwrap().total();
        assert!(done >= 2, "the furnace at {pos} smelted {done}");
        let progress = app.world().get::<RecipeProgress>(e).unwrap();
        assert_eq!(progress.status, RecipeStatus::Running, "at {pos}");
    }
}

/// A full generator feeding a 20 W lamp burns one tick in fifty, waiting
/// for room in between: it stays lit the whole time rather than blinking,
/// and goes dark once its fuel has burnt.
#[test]
fn a_waiting_generator_stays_lit() {
    let mut app = app();
    let generator = IVec3::new(2, 4, 2);
    // The generator faces north, so its back (the power) is south.
    set(
        &mut app,
        vec![
            (generator, block("combustion_generator")),
            (IVec3::new(2, 4, 3), block("wire")),
            (IVec3::new(2, 4, 4), block("powered_lamp")),
        ],
    );
    let e = entity(&app, generator);
    let mut world = app.world_mut().entity_mut(e);
    let mut buffer = world.get_mut::<EnergyBuffer>().unwrap();
    // Room for two ticks of burning: it starts, then waits for room.
    buffer.stored = buffer.capacity - 100;
    world
        .get_mut::<Slots>()
        .unwrap()
        .group_mut("fuel")
        .unwrap()
        .insert(fixture(), ItemStack::new(log(), 1));
    ticks(&mut app, 2);
    for _ in 0..200 {
        ticks(&mut app, 1);
        assert!(app.world().get::<MachineActive>(e).unwrap().0);
    }
    let progress = app.world().get::<RecipeProgress>(e).unwrap();
    assert_eq!(progress.status, RecipeStatus::OutputFull);
    assert!(progress.ticks > 0);
}

/// An unpowered furnace with an ore waits for energy; once the ore is
/// taken out it's idle, through the shortcut for empty machines, which
/// copies nothing.
#[test]
fn an_emptied_furnace_goes_idle() {
    let mut app = app();
    let furnace = IVec3::new(2, 4, 4);
    set(&mut app, vec![(furnace, block("electric_furnace"))]);
    let e = entity(&app, furnace);
    let input = |app: &mut App| {
        let mut slots = app.world_mut().get_mut::<Slots>(e).unwrap();
        slots.group_mut("input").unwrap().slots[0].take()
    };
    app.world_mut()
        .get_mut::<Slots>(e)
        .unwrap()
        .group_mut("input")
        .unwrap()
        .insert(fixture(), ItemStack::new(ore(STONE, IRON), 1));
    ticks(&mut app, 2);
    let progress = app.world().get::<RecipeProgress>(e).unwrap();
    assert_eq!(progress.status, RecipeStatus::NoEnergy);
    assert_eq!(progress.recipe, None);
    assert!(input(&mut app).is_some());
    ticks(&mut app, 2);
    let progress = app.world().get::<RecipeProgress>(e).unwrap();
    assert_eq!(progress.status, RecipeStatus::Idle);
    assert!(!app.world().get::<MachineActive>(e).unwrap().0);
    // Idle ticks after that change nothing.
    let changed = |app: &App| {
        let entity = app.world().entity(e);
        (
            entity.get_ref::<RecipeProgress>().unwrap().last_changed(),
            entity.get_ref::<Slots>().unwrap().last_changed(),
        )
    };
    let before = changed(&app);
    ticks(&mut app, 5);
    assert_eq!(changed(&app), before);
}

/// Mod `test`'s press: a knife it keeps and a plank make 1 to 3 sticks,
/// and a glass half the time.
fn pressing() -> Content {
    let content = test_content(&[
        (
            "blocks/press.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
                 machine: { slots: { input: 2, output: 2 }, recipes: "pressing" } }"#,
        ),
        (
            "recipes/press.json5",
            r#"{ tags: "pressing",
                 inputs: [{ item: "fixture:knife", keep: true }, { item: "fixture:planks" }],
                 outputs: [{ item: "fixture:stick", count: [1, 3] }, { item: "fixture:glass", chance: 0.5 }],
                 time: 0.05 }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    content
}

/// A machine keeps what a recipe keeps in its input slots, and rolls
/// outputs by chance as each recipe finishes.
#[test]
fn a_machine_keeps_what_it_keeps_and_rolls_its_outputs() {
    let content = pressing();
    let state = content.default_state("test:press").unwrap();
    let mut progress = RecipeProgress::new(state, &content).unwrap();
    let mut holdings = Holdings {
        slots: Slots::new(state, &content),
        ..default()
    };
    let knife = content.default_item("fixture:knife").unwrap();
    let planks = content.default_item("fixture:planks").unwrap();
    let stick = content.default_item("fixture:stick").unwrap();
    let glass = content.default_item("fixture:glass").unwrap();
    let input = holdings.slots.as_mut().unwrap().group_mut("input").unwrap();
    assert!(input.insert(&content, ItemStack::new(knife, 1)).is_none());
    assert!(input.insert(&content, ItemStack::new(planks, 40)).is_none());
    let mut rng = 5;
    let mut sticks = Vec::new();
    let mut glasses = 0;
    for _ in 0..40 {
        // Empties the outputs, to count what each recipe gave.
        step(&content, &mut progress, &mut holdings, &mut rng);
        let output = holdings
            .slots
            .as_mut()
            .unwrap()
            .group_mut("output")
            .unwrap();
        let count = |item| -> u32 {
            output
                .slots
                .iter()
                .flatten()
                .filter(|stack| stack.item == item)
                .map(|stack| stack.count)
                .sum()
        };
        if count(stick) > 0 || count(glass) > 0 {
            sticks.push(count(stick));
            glasses += count(glass);
            output.slots.iter_mut().for_each(|slot| *slot = None);
        }
    }
    let input = holdings.slots.as_ref().unwrap().group("input").unwrap();
    let held = |item| -> u32 {
        input
            .slots
            .iter()
            .flatten()
            .filter(|stack| stack.item == item)
            .map(|stack| stack.count)
            .sum()
    };
    assert_eq!(held(knife), 1, "the knife is kept");
    assert!(sticks.len() >= 30, "{} recipes finished", sticks.len());
    // A plank each, and maybe one more for a recipe under way.
    let used = 40 - held(planks);
    assert!(
        (sticks.len() as u32..=sticks.len() as u32 + 1).contains(&used),
        "{used} planks for {} recipes",
        sticks.len()
    );
    assert!(sticks.iter().all(|&n| (1..=3).contains(&n)), "{sticks:?}");
    assert!((1..=3).all(|n| sticks.contains(&n)), "{sticks:?}");
    let share = glasses as f32 / sticks.len() as f32;
    assert!(
        (0.2..0.8).contains(&share),
        "glass {glasses} of {}",
        sticks.len()
    );
}

#[test]
fn kept_inputs_stay_in_their_original_overweight_slot() {
    let c = pressing();
    let state = c.default_state("test:press").unwrap();
    let machine = c.machine(state).unwrap().recipes.as_ref().unwrap();
    let glass = c.default_item("fixture:glass").unwrap();
    let planks = c.default_item("fixture:planks").unwrap();
    let mut recipe = c.recipe("test:press").unwrap().clone();
    recipe.inputs[0] = RecipeInput::Item {
        items: vec![glass],
        count: 1,
        keep: true,
    };
    for count in [1, 40] {
        let mut holdings = Holdings {
            slots: Slots::new(state, &c),
            ..default()
        };
        let input = holdings.slots.as_mut().unwrap().group_mut("input").unwrap();
        input.slots = vec![
            Some(ItemStack::new(glass, 64)),
            Some(ItemStack::new(planks, count)),
        ];
        assert!(take_inputs(&recipe, machine, &mut holdings));
        let input = holdings.slots.as_ref().unwrap().group("input").unwrap();
        assert_eq!(input.slots[0], Some(ItemStack::new(glass, 64)));
        assert_eq!(input.total(), 64 + u64::from(count) - 1);
    }
}

/// A recipe takes plain crates, never one with things in it: a machine's
/// inputs don't let one in, and one that got in is left as it is.
#[test]
fn a_recipe_leaves_a_crate_with_things_in_it() {
    let content = test_content(&[
        (
            "blocks/breaker.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
                 machine: { slots: { input: 2, output: 2 }, recipes: "breaking" } }"#,
        ),
        (
            "recipes/breaking.json5",
            r#"{ tags: "breaking", inputs: [{ item: "fixture:crate" }],
                 outputs: [{ item: "fixture:planks" }], time: 0.05 }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let state = content.default_state("test:breaker").unwrap();
    let mut progress = RecipeProgress::new(state, &content).unwrap();
    let mut holdings = Holdings {
        slots: Slots::new(state, &content),
        ..default()
    };
    let planks = content.default_item("fixture:planks").unwrap();
    let full = defaria_core::testing::crate_of(&content, &[ItemStack::new(planks, 9)]);
    let empty = ItemStack::one(full.item);
    let input = holdings.slots.as_mut().unwrap().group_mut("input").unwrap();
    assert_eq!(input.room_for(&content, &full), 0);
    assert!(input.room_for(&content, &empty) > 0);
    input.slots[0] = Some(full.clone());
    let mut run = |holdings: &mut Holdings| {
        for _ in 0..40 {
            step(&content, &mut progress, holdings, &mut 0);
        }
        let slots = holdings.slots.as_ref().unwrap();
        (
            slots.group("input").unwrap().slots.clone(),
            slots.group("output").unwrap().total(),
        )
    };
    assert_eq!(run(&mut holdings), (vec![Some(full.clone()), None], 0));
    let input = holdings.slots.as_mut().unwrap().group_mut("input").unwrap();
    input.slots[1] = Some(empty);
    assert_eq!(run(&mut holdings), (vec![Some(full), None], 1));
}

#[test]
fn changing_speed_mid_recipe_keeps_payments_and_requests_in_step() {
    let mut app = app();
    let at = IVec3::new(2, 4, 4);
    set(&mut app, vec![(at, block("electric_furnace"))]);
    let e = entity(&app, at);
    app.world_mut()
        .get_mut::<Slots>(e)
        .unwrap()
        .group_mut("input")
        .unwrap()
        .insert(fixture(), ItemStack::new(ore(STONE, IRON), 1));
    let rate = |app: &mut App, factor| {
        app.world_mut()
            .entity_mut(e)
            .insert(MachineSpeed::of(factor).unwrap());
    };
    let paid = |app: &App| 10_000 - app.world().get::<EnergyBuffer>(e).unwrap().stored;
    let need = |app: &App| app.world().get::<EnergyNeed>(e).unwrap().0;
    let progress = |app: &App| app.world().get::<RecipeProgress>(e).unwrap().ticks;
    app.world_mut().get_mut::<EnergyBuffer>(e).unwrap().stored = 10_000;
    rate(&mut app, 0.25);
    ticks(&mut app, 40);
    assert_eq!((progress(&app), paid(&app)), (10, 250));
    rate(&mut app, 0.0);
    ticks(&mut app, 1);
    assert_eq!(need(&app), 0);
    ticks(&mut app, 19);
    assert_eq!((progress(&app), paid(&app)), (10, 250));
    rate(&mut app, 1.5);
    ticks(&mut app, 1);
    assert_eq!(need(&app), paid(&app) - 250);
    ticks(&mut app, 47);
    assert_eq!(paid(&app), 2000);
    let slots = app.world().get::<Slots>(e).unwrap();
    assert_eq!(slots.group("output").unwrap().total(), 1);
}

#[test]
fn a_boosted_furnace_reports_partial_work_and_lights_by_its_power_share() {
    let mut app = app();
    let at = IVec3::new(2, 4, 4);
    set(&mut app, vec![(at, block("electric_furnace"))]);
    let e = entity(&app, at);
    app.world_mut()
        .entity_mut(e)
        .insert(MachineSpeed::of(1.5).unwrap());
    app.world_mut()
        .get_mut::<Slots>(e)
        .unwrap()
        .group_mut("input")
        .unwrap()
        .insert(fixture(), ItemStack::new(ore(STONE, IRON), 8));
    let active = |app: &App| app.world().get::<MachineActive>(e).unwrap().0;
    for tick in 0..180 {
        // Start at 500 W (one payment every tick), then 300 W of 750 W.
        let joules = if tick < 40 { 25 } else { 15 };
        app.world_mut().get_mut::<EnergyBuffer>(e).unwrap().stored += joules;
        ticks(&mut app, 1);
        if tick < 40 {
            assert_eq!(
                app.world().get::<RecipeProgress>(e).unwrap().status,
                RecipeStatus::Running
            );
            assert!(active(&app));
        } else if tick >= 120 {
            assert!(!active(&app));
        }
    }
}

#[test]
fn skipped_work_does_not_count_twice_towards_the_power_indicator() {
    let mut app = app();
    let at = IVec3::new(2, 4, 4);
    set(&mut app, vec![(at, block("electric_furnace"))]);
    let e = entity(&app, at);
    app.world_mut()
        .entity_mut(e)
        .insert(MachineSpeed::of(0.75).unwrap());
    app.world_mut()
        .get_mut::<Slots>(e)
        .unwrap()
        .group_mut("input")
        .unwrap()
        .insert(fixture(), ItemStack::new(ore(STONE, IRON), 1));
    for _ in 0..80 {
        // Every third payment succeeds, just before a skipped tick.
        if app.world().resource::<NetworkClock>().ticks % 4 == 3 {
            app.world_mut().get_mut::<EnergyBuffer>(e).unwrap().stored += 25;
        }
        ticks(&mut app, 1);
    }
    assert_eq!(app.world().get::<RecipeProgress>(e).unwrap().ticks, 20);
    assert!(!app.world().get::<MachineActive>(e).unwrap().0);
}

/// Each half-speed payment empties the buffer. The next ore must wait
/// for its first payment, but there is no break in the power supply.
#[test]
fn a_slow_furnace_stays_lit_between_ingots() {
    let mut app = app();
    let at = IVec3::new(2, 4, 4);
    set(&mut app, vec![(at, block("electric_furnace"))]);
    let e = entity(&app, at);
    app.world_mut()
        .entity_mut(e)
        .insert(MachineSpeed::of(0.5).unwrap());
    app.world_mut()
        .get_mut::<Slots>(e)
        .unwrap()
        .group_mut("input")
        .unwrap()
        .insert(fixture(), ItemStack::new(ore(STONE, IRON), 2));
    for _ in 0..80 {
        app.world_mut().get_mut::<EnergyBuffer>(e).unwrap().stored += 25;
        ticks(&mut app, 2);
    }
    let progress = app.world().get::<RecipeProgress>(e).unwrap();
    assert_eq!(progress.status, RecipeStatus::NoEnergy);
    assert!(progress.recipe.is_none());
    assert!(app.world().get::<MachineActive>(e).unwrap().0);
    ticks(&mut app, 1);
    assert!(app.world().get::<MachineActive>(e).unwrap().0);
}
