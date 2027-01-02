//! Burning fuel: [`burn`] on a generator and a furnace held by hand, the
//! furnace running in an app, catching up, and the base game's furnace
//! turning logs into charcoal.

use std::{sync::OnceLock, time::Duration};

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::{
    block_entity::{BlockEntities, BlockEntityPlugin},
    catch_up::{Alone, run_alone},
    connections::ConnectionsPlugin,
    machine::MachinePlugin,
    network::{NetworkClock, NetworkCorePlugin, energy::EnergyPlugin},
    recipe::{Holdings, RecipePlugin, step},
};
use defaria_core::{
    block_entity::BlockEntityPart,
    content::{BlockState, ItemState},
    inventory::ItemStack,
    light::ChunkLight,
    recipe::RecipeStatus,
    testing::{chunk_app, insert_chunk, test_content},
    world::Chunk,
};

/// The test mods, with a hearth (a furnace that burns fuel at 500 W, as
/// the fixture's electric furnace uses, so a second of kindling smelts
/// a quarter of an ore), a stove (a generator burning at 100 W into a
/// buffer of 150 J) and kindling, which burns for a second.
fn content() -> &'static Content {
    static CONTENT: OnceLock<Content> = OnceLock::new();
    CONTENT.get_or_init(|| {
        test_content(&[
            (
                "blocks/hearth.json5",
                r#"{
                    properties: { lit: ["false", "true"] },
                    model: "fixture:cube",
                    textures: { all: "fixture:machine_side" },
                    variants: [{ when: { lit: "true" }, light: [12, 9, 5] }],
                    machine: {
                        slots: { input: 1, fuel: 2, output: 1 },
                        energy: { capacity: 100 },
                        burns: { stat: "fuel", heat_stat:"grade", slots: "fuel", power: 500 },
                        recipes: "smelting",
                        active_state: { lit: "true" },
                    },
                }"#,
            ),
            (
                "blocks/stove.json5",
                r#"{
                    properties: { lit: ["false", "true"] },
                    model: "fixture:cube",
                    textures: { all: "fixture:machine_side" },
                    machine: {
                        slots: { fuel: 1 },
                        energy: { capacity: 150 },
                        burns: { stat: "fuel", power: 100 },
                        active_state: { lit: "true" },
                    },
                }"#,
            ),
            (
                "items/peat.json5",
                r#"{ name: "Peat", texture: "fixture:glass", stats: { fuel: 1 } }"#,
            ),
            (
                "recipes/peat.json5",
                r#"{ tags: ["smelting"], inputs: [{ item: "peat" }, { energy: 100 }], outputs: [{ item: "fixture:ingot" }], time: 1 }"#,
            ),
            (
                "blocks/kiln.json5",
                r#"{
                    model: "fixture:cube",
                    textures: { all: "fixture:machine_side" },
                    machine: { slots: { fuel: 1 }, energy: { capacity: 102 }, burns: { stat: "fuel", power: 100 } },
                }"#,
            ),
            (
                "items/coke.json5",
                r#"{name:"Coke",texture:"fixture:glass",stats:{fuel:1,grade:1}}"#,
            ),
            (
                "recipes/hot.json5",
                r#"{tags:["smelting"],min_heat:1,inputs:[{item:"coke"},{energy:1000}],outputs:[{item:"fixture:ingot"}],time:2}"#,
            ),
            (
                "blocks/log_box.json5",
                r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
                     stats: { fuel: 1 }, machine: { slots: { items: 1 } } }"#,
            ),
            (
                "items/kindling.json5",
                r#"{ name: "Kindling", texture: "fixture:glass", stats: { fuel: 1 } }"#,
            ),
        ])
    })
}

fn state(name: &str) -> BlockState {
    content().default_state(&format!("test:{name}")).unwrap()
}

fn kindling() -> ItemState {
    content().item("test:kindling").unwrap().default_state()
}

fn ore() -> ItemState {
    (content().item("fixture:stone").unwrap())
        .state(&[("ore", "fixture:iron")])
        .unwrap()
}

fn ingot() -> ItemState {
    (content().item("fixture:ingot").unwrap())
        .state(&[("metal", "fixture:iron")])
        .unwrap()
}

/// A burning machine as its block entity starts, held by hand.
struct Held {
    burns: Burns,
    burning: Burning,
    slots: Slots,
    energy: EnergyBuffer,
}

impl Held {
    fn new(name: &str) -> Self {
        let state = state(name);
        Self {
            burns: content().machine(state).unwrap().burns.clone().unwrap(),
            burning: Burning::new(state, content()).unwrap(),
            slots: Slots::new(state, content()).unwrap(),
            energy: EnergyBuffer::new(state, content()).unwrap(),
        }
    }

    fn put(&mut self, group: &str, item: ItemState, count: u32) {
        let group = self.slots.group_mut(group).unwrap();
        assert!(
            group
                .insert(content(), ItemStack::new(item, count))
                .is_none()
        );
    }

    fn fuel(&self) -> u64 {
        self.slots.group("fuel").unwrap().total()
    }

    /// Burns `n` ticks, wanting energy or not, and returns what it made.
    fn burn(&mut self, n: u32, wants: bool) -> u64 {
        (0..n)
            .map(|_| {
                burn(
                    content(),
                    &self.burns,
                    &mut self.burning,
                    &mut self.slots,
                    &mut self.energy,
                    wants.then_some(Demand::default()),
                )
            })
            .sum()
    }
}

/// A box that burns isn't burned with things in it.
#[test]
fn whats_in_a_box_isnt_burned_with_it() {
    let mut stove = Held::new("stove");
    let mut full = ItemStack::one(content().default_item("test:log_box").unwrap());
    full.data.packed = Some(default());
    let fuel = stove.slots.group_mut("fuel").unwrap();
    assert_eq!(fuel.room_for(content(), &full), 0);
    fuel.slots[0] = Some(full.clone());
    assert_eq!(stove.burn(40, true), 0);
    let fuel = stove.slots.group_mut("fuel").unwrap();
    assert_eq!(fuel.slots[0], Some(full.clone()));
    fuel.slots[0] = Some(ItemStack::one(full.item));
    assert!(stove.burn(10, true) > 0);
    assert_eq!(stove.fuel(), 0);
}

#[test]
fn only_fuel_burns() {
    assert_eq!(content().burn_seconds("fuel", kindling()), Some(1.0));
    assert_eq!(content().burn_seconds("fuel", ore()), None);
    // The fuel group takes only fuel, the input only what it smelts.
    let hearth = content().machine(state("hearth")).unwrap();
    let fuel = hearth.slot_group("fuel").unwrap();
    let input = hearth.slot_group("input").unwrap();
    assert!(content().slot_group_takes(hearth, fuel, kindling()));
    assert!(!content().slot_group_takes(hearth, fuel, ore()));
    assert!(content().slot_group_takes(hearth, input, ore()));
    // A player's items go into the input, then the fuel.
    assert_eq!(
        defaria_core::machine::exchange::input_groups(hearth),
        [input, fuel]
    );
}

/// A machine burns by the stat it names: a stove for `charge` takes only
/// what has it, for as many seconds as it says, and a block cut from one
/// that has it has its share of it, as it does of any stat burnt.
#[test]
fn a_machine_burns_a_stat_of_its_own() {
    let content = test_content(&[
        (
            "blocks/charger.json5",
            r#"{
                model: "fixture:cube", textures: { all: "fixture:machine_side" },
                machine: {
                    slots: { cells: 1 }, energy: { capacity: 1000 },
                    burns: { stat: "charge", power: 100 },
                },
            }"#,
        ),
        (
            "blocks/crystal.json5",
            r#"{
                model: "fixture:cube", textures: { all: "fixture:machine_side" },
                hardness: 1, weight: 1, tags: ["cuttable"],
                stats: { charge: 4, shine: 4 },
            }"#,
        ),
        (
            "items/twig.json5",
            r#"{ name: "Twig", texture: "fixture:glass", stats: { fuel: 1 } }"#,
        ),
    ]);
    let state = content.default_state("test:charger").unwrap();
    let machine = content.machine(state).unwrap();
    let item = |id: &str| content.default_item(id).unwrap();
    let (crystal, slab) = (item("test:crystal"), item("fixture:slab(test:crystal)"));
    assert!(content.slot_group_takes(machine, 0, crystal));
    assert!(!content.slot_group_takes(machine, 0, item("test:twig")));
    assert_eq!(content.burn_seconds("charge", crystal), Some(4.0));
    assert_eq!(content.burn_seconds("charge", slab), Some(2.0));
    // Nothing burns its `shine`.
    assert_eq!(content.item_state(slab).unwrap().stat("shine"), Some(4.0));
    let mut slots = Slots::new(state, &content).unwrap();
    let mut energy = EnergyBuffer::new(state, &content).unwrap();
    let mut burning = Burning::default();
    assert_eq!(slots.0[0].insert(&content, ItemStack::one(slab)), None);
    let burns = machine.burns.as_ref().unwrap();
    let made: u64 = (0..100)
        .map(|_| {
            burn(
                &content,
                burns,
                &mut burning,
                &mut slots,
                &mut energy,
                Some(Demand::default()),
            )
        })
        .sum();
    assert_eq!((made, slots.0[0].total()), (200, 0));
}

/// A stove burns each kindling for a second at 100 W: 100 J each, a
/// tick's share at a time, taking the next as one burns out.
#[test]
fn fuel_burns_for_its_seconds_at_the_machines_power() {
    let mut stove = Held::new("stove");
    stove.put("fuel", kindling(), 3);
    assert_eq!(stove.burn(1, true), 5);
    assert_eq!(stove.fuel(), 2);
    assert_eq!(
        stove.burning,
        Burning {
            left: 19,
            total: 20,
            ..default()
        }
    );
    assert_eq!(stove.burn(19, true), 95);
    assert!(!stove.burning.is_lit());
    assert_eq!(stove.energy.stored, 100);
    assert_eq!(stove.fuel(), 2, "the next is lit only when it's needed");
}

/// Fuel waits, keeping what's left, while the buffer has no room for a
/// tick's share, and goes on as the buffer's drained: every joule of it
/// is made, none lost.
#[test]
fn a_full_buffer_waits_without_losing_fuel() {
    let mut stove = Held::new("stove");
    stove.put("fuel", kindling(), 2);
    let made = stove.burn(100, true);
    assert_eq!((made, stove.energy.stored), (150, 150));
    assert!(stove.burning.is_lit());
    assert_eq!(stove.burning.left, 10);
    assert_eq!(stove.fuel(), 0);
    // Nothing more while full.
    assert_eq!(stove.burn(50, true), 0);
    stove.energy.drain(150);
    assert_eq!(stove.burn(100, true), 50);
    assert!(!stove.burning.is_lit());
    // Two kindling, 200 J in all.
}

/// No fuel is lit while nothing wants the energy, and none with no room,
/// but what's burning goes on.
#[test]
fn fuel_is_lit_only_when_wanted() {
    let mut stove = Held::new("stove");
    stove.put("fuel", kindling(), 1);
    assert_eq!(stove.burn(40, false), 0);
    assert_eq!(stove.fuel(), 1);
    stove.burn(1, true);
    assert_eq!(stove.burn(40, false), 95, "it burns out");
    // An item that isn't fuel is never burnt.
    let mut stove = Held::new("stove");
    stove.put("fuel", ore(), 1);
    assert_eq!(stove.burn(40, true), 0);
    assert_eq!(stove.fuel(), 1);
}

/// A hearth burns only while it smelts: four kindling smelt an ore (2 kJ
/// at 500 W), and with two ores and five kindling, one comes out, the
/// next starts and stops for want of fuel, keeping its progress.
#[test]
fn a_hearth_burns_while_it_smelts() {
    let mut hearth = Held::new("hearth");
    let mut progress = RecipeProgress::new(state("hearth"), content()).unwrap();
    // Nothing to smelt: the fuel stays.
    hearth.put("fuel", kindling(), 5);
    advance(&mut hearth, &mut progress, 200);
    assert_eq!(hearth.fuel(), 5);
    hearth.put("input", ore(), 2);
    advance(&mut hearth, &mut progress, 400);
    let output = hearth.slots.group("output").unwrap().slots[0].clone();
    assert_eq!(output, Some(ItemStack::new(ingot(), 1)));
    assert_eq!(hearth.fuel(), 0);
    assert!(!hearth.burning.is_lit());
    // The second ore is a quarter done (a kindling's 500 J of 2 kJ),
    // waiting for fuel.
    assert_eq!(progress.status, RecipeStatus::NoEnergy);
    assert_eq!((progress.ticks, progress.total), (20, 80));
    assert_eq!(hearth.energy.stored, 0);
}

/// Catching up, a hearth burns and smelts as it would loaded.
#[test]
fn a_hearth_catches_up() {
    let mut hearth = Held::new("hearth");
    let mut progress = RecipeProgress::new(state("hearth"), content()).unwrap();
    hearth.put("input", ore(), 2);
    hearth.put("fuel", kindling(), 8);
    run_alone(
        content(),
        10_000,
        Alone {
            progress: Some(&mut progress),
            slots: Some(&mut hearth.slots),
            energy: Some(&mut hearth.energy),
            burner: Some((&hearth.burns, &mut hearth.burning)),
            ..default()
        },
        &mut 0,
    );
    let output = hearth.slots.group("output").unwrap().slots[0].clone();
    assert_eq!(output, Some(ItemStack::new(ingot(), 2)));
    assert_eq!(hearth.fuel(), 0);
    assert_eq!(progress.status, RecipeStatus::Idle);
}

/// A stove catching up burns its fuel into its buffer, and stops when
/// it's full, keeping what's left.
#[test]
fn a_stove_catches_up_until_it_is_full() {
    let mut stove = Held::new("stove");
    stove.put("fuel", kindling(), 1);
    run_alone(
        content(),
        10_000,
        Alone {
            slots: Some(&mut stove.slots),
            energy: Some(&mut stove.energy),
            burner: Some((&stove.burns, &mut stove.burning)),
            ..default()
        },
        &mut 0,
    );
    assert_eq!(stove.energy.stored, 100);
    assert!(!stove.burning.is_lit());
}

#[test]
fn burning_is_saved() {
    let state = state("stove");
    let burning = Burning {
        left: 7,
        total: 20,
        ..default()
    };
    let mut saved = burning.save(content());
    // A pre-heat world has no grade in the burning part.
    if let defaria_core::block_entity::Value::Table(table) = &mut saved {
        table.remove("heat");
    }
    assert_eq!(
        Burning::load(&saved, 1, state, content()),
        Some(burning),
        "{saved:?}"
    );
    let out = Burning::default().save(content());
    assert_eq!(
        Burning::load(&out, 1, state, content()),
        Some(Burning::default())
    );
}

fn app() -> App {
    let mut app = chunk_app(content().clone(), Duration::from_millis(10));
    app.add_plugins((
        ConnectionsPlugin,
        NetworkCorePlugin,
        BlockEntityPlugin,
        MachinePlugin,
        EnergyPlugin,
        RecipePlugin,
        BurnerPlugin,
        crate::light::LightPlugin,
    ));
    insert_chunk(
        &mut app,
        IVec3::ZERO,
        (Chunk::default(), ChunkLight::default()),
    );
    app.update();
    app
}

/// Runs frames until `n` more network ticks have run.
fn ticks(app: &mut App, n: u64) {
    let until = app.world().resource::<NetworkClock>().ticks + n;
    while app.world().resource::<NetworkClock>().ticks < until {
        app.update();
    }
    app.update();
}

/// A full-rate burner spends its last payment finishing each item.
#[test]
fn consecutive_smelts_keep_lighting_the_neighbouring_voxel() {
    for (input, fuel, ticks_per_item) in [
        (ore(), kindling(), 80),
        (
            content().default_item("test:coke").unwrap(),
            content().default_item("test:coke").unwrap(),
            40,
        ),
    ] {
        let mut app = app();
        let pos = IVec3::splat(6);
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                assert!(voxels.set(pos, state("hearth")));
            })
            .unwrap();
        ticks(&mut app, 2);
        let entity = app.world().resource::<BlockEntities>().get(pos).unwrap();
        let mut slots = app.world_mut().get_mut::<Slots>(entity).unwrap();
        for (group, item, count) in [("input", input, 2), ("fuel", fuel, 8)] {
            assert!(
                slots
                    .group_mut(group)
                    .unwrap()
                    .insert(content(), ItemStack::new(item, count))
                    .is_none()
            );
        }
        let mut lights = app.world_mut().query::<&ChunkLight>();
        let mut running = false;
        for _ in 0..2 * ticks_per_item + 5 {
            ticks(&mut app, 1);
            let made = app
                .world()
                .get::<Slots>(entity)
                .unwrap()
                .group("output")
                .unwrap()
                .total();
            let active = app.world().get::<MachineActive>(entity).unwrap().0;
            running |= active;
            let light = lights
                .single(app.world())
                .unwrap()
                .at(pos + IVec3::X)
                .block();
            if running && made < 2 {
                assert!(active, "went dark after {made} outputs");
                assert_eq!(light, [11, 8, 4]);
            } else {
                assert!(!active);
                assert_eq!(light, [0; 3]);
            }
        }
        assert_eq!(
            app.world()
                .get::<Slots>(entity)
                .unwrap()
                .group("output")
                .unwrap()
                .total(),
            2
        );
    }
}

/// In the world, a hearth lights up while it smelts on burning fuel, and
/// a stove while it burns, and both go dark after.
#[test]
fn burning_machines_light_up_in_the_world() {
    let mut app = app();
    let (hearth, stove) = (IVec3::new(2, 2, 2), IVec3::new(5, 2, 2));
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            assert!(voxels.set(hearth, state("hearth")));
            assert!(voxels.set(stove, state("stove")));
        })
        .unwrap();
    app.update();
    app.update();
    let entity = |app: &App, pos| app.world().resource::<BlockEntities>().get(pos).unwrap();
    let (h, s) = (entity(&app, hearth), entity(&app, stove));
    {
        let world = app.world_mut();
        let mut slots = world.get_mut::<Slots>(h).unwrap();
        let group = slots.group_mut("input").unwrap();
        assert!(group.insert(content(), ItemStack::new(ore(), 1)).is_none());
        let group = slots.group_mut("fuel").unwrap();
        assert!(
            group
                .insert(content(), ItemStack::new(kindling(), 8))
                .is_none()
        );
        let mut slots = world.get_mut::<Slots>(s).unwrap();
        let group = slots.group_mut("fuel").unwrap();
        assert!(
            group
                .insert(content(), ItemStack::new(kindling(), 2))
                .is_none()
        );
    }
    ticks(&mut app, 10);
    let lit = |app: &App, entity| app.world().get::<MachineActive>(entity).unwrap().0;
    assert!(lit(&app, h) && lit(&app, s));
    assert!(app.world().get::<Burning>(s).unwrap().is_lit());
    ticks(&mut app, 100);
    // The stove's fuel waits on its full buffer, unlit.
    assert!(app.world().get::<Burning>(s).unwrap().is_lit());
    assert!(!lit(&app, h) && !lit(&app, s));
    let slots = app.world().get::<Slots>(h).unwrap();
    let output = slots.group("output").unwrap().slots[0].clone();
    assert_eq!(output, Some(ItemStack::new(ingot(), 1)));
    assert_eq!(
        slots.group("fuel").unwrap().total(),
        4,
        "four kindling burnt"
    );
    assert_eq!(app.world().get::<EnergyBuffer>(s).unwrap().stored, 150);
}

/// Fuel a recipe takes goes into the fuel slot only when it's put there:
/// what doesn't fit the input stays with the player rather than being
/// burnt. Fuel nothing smelts goes into the fuel slot.
#[test]
fn smeltable_fuel_goes_in_the_fuel_slot_only_when_put_there() {
    use defaria_core::{inventory::Inventory, machine::exchange::into_machine_from};
    let hearth = content().machine(state("hearth")).unwrap();
    let peat = content().item("test:peat").unwrap().default_state();
    let fuel = hearth.slot_group("fuel").unwrap();
    let mut slots = Slots::new(state("hearth"), content()).unwrap();
    let mut inventory = Inventory::default();
    inventory.add(content(), ItemStack::new(peat, 136));
    inventory.add(content(), ItemStack::new(kindling(), 10));
    let moved = |slots: &mut Slots, inventory: &mut Inventory, item, first| {
        into_machine_from(
            content(),
            inventory,
            slots,
            hearth,
            None,
            &ItemStack::one(item),
            136,
            first,
        )
    };
    assert_eq!(moved(&mut slots, &mut inventory, peat, None), 100);
    assert_eq!(slots.group("fuel").unwrap().total(), 0);
    assert_eq!(moved(&mut slots, &mut inventory, peat, Some(fuel)), 36);
    assert_eq!(slots.group("fuel").unwrap().total(), 36);
    let mut slots = Slots::new(state("hearth"), content()).unwrap();
    assert_eq!(moved(&mut slots, &mut inventory, kindling(), None), 10);
    assert_eq!(slots.group("fuel").unwrap().total(), 10);
}

/// A burning machine whose buffer has room for less than a tick's share
/// neither lights fuel nor burns, and catching up an hour of it stops
/// at once.
#[test]
fn too_little_room_burns_nothing_and_catches_up_quickly() {
    let mut kiln = Held::new("kiln");
    kiln.put("fuel", kindling(), 1);
    kiln.energy.stored = 100;
    assert_eq!(kiln.burn(10, true), 0);
    assert_eq!(kiln.fuel(), 1);
    let started = std::time::Instant::now();
    run_alone(
        content(),
        3600 * u64::from(TICKS_PER_SECOND),
        Alone {
            slots: Some(&mut kiln.slots),
            energy: Some(&mut kiln.energy),
            burner: Some((&kiln.burns, &mut kiln.burning)),
            ..default()
        },
        &mut 0,
    );
    assert!(started.elapsed() < Duration::from_millis(50));
    assert_eq!(kiln.fuel(), 1);
}

fn advance(hearth: &mut Held, progress: &mut RecipeProgress, ticks: u64) {
    run_alone(
        content(),
        ticks,
        Alone {
            progress: Some(progress),
            slots: Some(&mut hearth.slots),
            energy: Some(&mut hearth.energy),
            burner: Some((&hearth.burns, &mut hearth.burning)),
            ..default()
        },
        &mut 0,
    );
}

#[test]
fn cooler_fire_and_buffer_are_set_aside_and_cannot_finish_a_hot_recipe() {
    let mut hearth = Held::new("hearth");
    let state = state("hearth");
    let mut progress = RecipeProgress::new(state, content()).unwrap();
    let coke = content().default_item("test:coke").unwrap();
    hearth.put("fuel", kindling(), 2);
    assert_eq!(hearth.burn(4, true), 100);
    hearth.put("input", coke, 1);
    advance(&mut hearth, &mut progress, 100);
    assert_eq!(progress.status, RecipeStatus::NeedsHeat(1));
    assert_eq!(hearth.slots.group("input").unwrap().total(), 1);
    assert_eq!(
        (hearth.fuel(), hearth.burning.left, hearth.energy.stored),
        (1, 16, 100)
    );
    // Skip the queued wood. One hot item runs exactly half a recipe.
    hearth.put("fuel", coke, 1);
    advance(&mut hearth, &mut progress, 100);
    assert_eq!(progress.status, RecipeStatus::NeedsHeat(1));
    assert_eq!((progress.ticks, progress.total), (20, 40));
    assert_eq!(hearth.slots.group("input").unwrap().total(), 0);
    assert_eq!(hearth.fuel(), 1);
    assert_eq!(hearth.energy.stored, 0);
    let saved = hearth.burning.save(content());
    let restored = Burning::load(&saved, Burning::VERSION, state, content()).unwrap();
    assert_eq!(hearth.burning, restored);
    hearth.burning = restored;
    progress = RecipeProgress::load(
        &progress.save(content()),
        RecipeProgress::VERSION,
        state,
        content(),
    )
    .unwrap();
    hearth.put("fuel", coke, 1);
    advance(&mut hearth, &mut progress, 100);
    assert_eq!(
        hearth.slots.group_mut("output").unwrap().take(0, 1),
        Some(ItemStack::one(ingot()))
    );
    assert_eq!(hearth.fuel(), 1);
    // A regular recipe spends the interrupted fire's remaining second.
    hearth.put("input", ore(), 1);
    advance(&mut hearth, &mut progress, 21);
    assert_eq!(progress.ticks, 20);
    assert_eq!(hearth.fuel(), 1);
    assert!(hearth.burning.paused.is_empty());
}

#[test]
fn electric_heat_is_independent_of_fuel() {
    let state = content().default_state("fixture:electric_furnace").unwrap();
    let mut progress = RecipeProgress::new(state, content()).unwrap();
    let mut slots = Slots::new(state, content()).unwrap();
    let mut energy = EnergyBuffer::new(state, content()).unwrap();
    energy.stored = 1000;
    let coke = content().default_item("test:coke").unwrap();
    slots
        .group_mut("input")
        .unwrap()
        .insert(content(), ItemStack::one(coke));
    run_alone(
        content(),
        100,
        Alone {
            progress: Some(&mut progress),
            slots: Some(&mut slots),
            energy: Some(&mut energy),
            ..default()
        },
        &mut 0,
    );
    assert_eq!(slots.group("output").unwrap().total(), 1);
    assert_eq!(energy.stored, 0);
}

#[test]
fn hot_fuel_never_upgrades_a_cool_balance_and_partial_payments_resume() {
    let mut h = Held::new("hearth");
    let coke = content().default_item("test:coke").unwrap();
    h.put("fuel", coke, 1);
    let tick = |h: &mut Held| {
        burn(
            content(),
            &h.burns,
            &mut h.burning,
            &mut h.slots,
            &mut h.energy,
            Some(Demand {
                payment: 25,
                heat: 0,
            }),
        )
    };
    h.energy.stored = 50;
    assert_eq!(tick(&mut h), 0);
    assert_eq!(h.fuel(), 1);
    h.energy.drain(30);
    assert_eq!(tick(&mut h), 25);
    assert_eq!(h.energy.stored, 25);
    assert_eq!(h.burning.heat, 1);
    assert_eq!(h.burning.paused[0].stored, 20);
    h.burning.left = 0;
    h.energy.drain(20);
    assert_eq!(tick(&mut h), 0);
    assert_eq!(h.energy.stored, 25);
    assert_eq!(h.burning.heat, 0);
    assert!(h.burning.paused.is_empty());
}

#[test]
fn a_live_hearth_leaves_wood_alone_and_lights_hot_fuel() {
    let mut app = app();
    let at = IVec3::new(2, 2, 2);
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| assert!(voxels.set(at, state("hearth"))))
        .unwrap();
    app.update();
    app.update();
    let entity = app.world().resource::<BlockEntities>().get(at).unwrap();
    let coke = content().default_item("test:coke").unwrap();
    let put = |app: &mut App, group: &str, item, count| {
        let mut slots = app.world_mut().get_mut::<Slots>(entity).unwrap();
        assert!(
            slots
                .group_mut(group)
                .unwrap()
                .insert(content(), ItemStack::new(item, count))
                .is_none()
        );
    };
    put(&mut app, "input", coke, 1);
    put(&mut app, "fuel", kindling(), 1);
    ticks(&mut app, 10);
    assert_eq!(
        app.world().get::<RecipeProgress>(entity).unwrap().status,
        RecipeStatus::NeedsHeat(1)
    );
    let count = |app: &App, name: &str| {
        app.world()
            .get::<Slots>(entity)
            .unwrap()
            .group(name)
            .unwrap()
            .total()
    };
    assert_eq!((count(&app, "input"), count(&app, "fuel")), (1, 1));
    put(&mut app, "fuel", coke, 2);
    ticks(&mut app, 50);
    assert_eq!(
        (
            count(&app, "input"),
            count(&app, "fuel"),
            count(&app, "output")
        ),
        (0, 1, 1)
    );
}

#[test]
fn a_cooler_job_can_start_while_another_waits_for_hot_fuel() {
    let mut hearth = Held::new("hearth");
    hearth.slots.group_mut("input").unwrap().slots.push(None);
    let mut progress = RecipeProgress::new(state("hearth"), content()).unwrap();
    let coke = content().default_item("test:coke").unwrap();
    hearth.put("input", coke, 1);
    hearth.put("fuel", coke, 2);
    advance(&mut hearth, &mut progress, 100);
    assert_eq!(hearth.energy.stored, 0);
    assert!(!hearth.burning.is_lit());
    assert!(
        hearth
            .slots
            .group_mut("output")
            .unwrap()
            .take(0, 1)
            .is_some()
    );
    hearth.put("input", coke, 1);
    hearth.put("input", content().default_item("test:peat").unwrap(), 1);
    hearth.put("fuel", kindling(), 1);
    advance(&mut hearth, &mut progress, 100);
    assert_eq!(hearth.slots.group("output").unwrap().total(), 1);
    assert_eq!(
        hearth.slots.group("input").unwrap().slots[0],
        Some(ItemStack::one(coke))
    );
    assert_eq!(progress.status, RecipeStatus::NeedsHeat(1));
}

#[test]
fn heat_does_not_reorder_electricity_requests() {
    let state = content().default_state("fixture:electric_furnace").unwrap();
    let mut progress = RecipeProgress::new(state, content()).unwrap();
    let mut slots = Slots::new(state, content()).unwrap();
    let input = slots.group_mut("input").unwrap();
    input.slots.push(None);
    for item in ["test:coke", "test:peat"] {
        assert!(
            input
                .insert(
                    content(),
                    ItemStack::one(content().default_item(item).unwrap())
                )
                .is_none()
        );
    }
    let mut holdings = Holdings {
        slots: Some(slots),
        energy: EnergyBuffer::new(state, content()),
        ..default()
    };
    assert!(!step(content(), &mut progress, &mut holdings, &[], &mut 0));
    assert_eq!(progress.energy_need(content()), 25);
}

#[test]
fn a_partial_burn_payment_survives_a_reload() {
    let mut h = Held::new("hearth");
    h.energy.capacity = 25;
    h.energy.stored = 5;
    h.burning.heat = 1;
    h.burning.paused.push(PausedFire {
        left: 1,
        total: 20,
        stored: 0,
        heat: 0,
    });
    let tick = |h: &mut Held| {
        burn(
            content(),
            &h.burns,
            &mut h.burning,
            &mut h.slots,
            &mut h.energy,
            Some(Demand {
                payment: 25,
                heat: 0,
            }),
        )
    };
    assert_eq!(tick(&mut h), 25);
    assert_eq!(h.energy.drain(25), 25);
    assert_eq!(h.burning.pending, 5);
    h.burning = Burning::load(
        &h.burning.save(content()),
        Burning::VERSION,
        state("hearth"),
        content(),
    )
    .unwrap();
    assert_eq!(tick(&mut h), 0);
    assert_eq!(h.energy.stored, 5);
    assert_eq!(h.burning.pending, 0);
    assert_eq!(h.burning.available_heat(0), 0);
}

#[test]
fn an_impossible_payment_does_not_light_more_fuel() {
    let mut h = Held::new("hearth");
    h.put("fuel", kindling(), 3);
    h.energy.stored = h.energy.capacity;
    for _ in 0..100 {
        assert_eq!(
            burn(
                content(),
                &h.burns,
                &mut h.burning,
                &mut h.slots,
                &mut h.energy,
                Some(Demand {
                    payment: 101,
                    heat: 0
                })
            ),
            0
        );
    }
    assert_eq!(h.fuel(), 3);
    assert_eq!(h.burning.pending, 0);
}
