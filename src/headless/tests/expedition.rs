//! The base game's manufacturing example and the supplies for a second launch.

use bevy::{ecs::system::RunSystemOnce, prelude::*};
use defaria_core::{
    content::Content,
    game_mode::GameMode,
    inventory::Inventory,
    machine::{Slots, Tanks},
    player::Player,
    quest::QuestLog,
    ship::{fuel_litres, trips},
    world::Voxels,
};
use defaria_server::{
    block_entity::{BlockEntities, BlockEntity},
    crafting::Crafted,
    mining::BlockMined,
    ship::Ships,
};

use crate::headless::{Script, run_more, server, test_game};

#[test]
fn manufactured_parts_and_a_full_tank_for_the_round_trip() {
    let text = include_str!("../../../scenarios/expedition.txt");
    let (setup, launch) = text.split_at(text.find("# Launch with").unwrap());
    let mut app = test_game(Script::parse(setup).unwrap());
    run_more(&mut app, "wait 2");
    let world = server(&mut app);
    for (x, part) in [
        (56, "defaria:thruster"),
        (57, "defaria:thruster"),
        (58, "defaria:launch_controller"),
    ] {
        check_delivery(world, IVec3::new(x, 70, 89), "output", part, 1);
    }
    check_return_kit(world);
    let outbound = quote(world, IVec3::new(65, 70, 92), "defaria:near", 16_000);
    run_more(&mut app, launch);
    wait_for_planet(&mut app, "defaria:near");
    let world = server(&mut app);
    check_return_kit(world);
    let (tank, tanks) = world
        .query::<(&BlockEntity, &Tanks)>()
        .single(world)
        .unwrap();
    let left = tanks.total("defaria:rocket_fuel");
    assert_eq!(left, 16_000 - outbound);

    // Refit a pad under the actual landing site. Keep all the spares
    // aboard so even the return quote includes their weight.
    let min = tank.pos - IVec3::ONE;
    let max = min + IVec3::new(3, 0, 3);
    let control = max + IVec3::Z;
    let [x, y, z] = control.to_array();
    run_more(
        &mut app,
        &format!(
            "fill {} {y} {} {} {y} {} launch_pad\n\
             fill {x} {y} {z} {x} {y} {z} launch_controller[facing=south]\n\
             camera {x}.5 {}.7 {z}.9 0 -80\nsettle\nwait 15\nhold MouseRight 1\nwait 25",
            min.x,
            min.z,
            max.x,
            max.z,
            y + 2
        ),
    );
    let back = quote(server(&mut app), control, "defaria:home", left);
    run_more(
        &mut app,
        "cursor 1197 598\nwait 3\nhold MouseLeft 1\nwait 5",
    );
    wait_for_planet(&mut app, "defaria:home");
    let world = server(&mut app);
    check_return_kit(world);
    let remaining: u64 = world
        .query::<&Tanks>()
        .iter(world)
        .map(|tank| tank.total("defaria:rocket_fuel"))
        .sum();
    assert_eq!(remaining, left - back);
}

fn quote(world: &mut World, control: IVec3, destination: &'static str, fuel: u64) -> u64 {
    let pilot = world
        .query_filtered::<Entity, With<Player>>()
        .single(world)
        .unwrap();
    world
        .run_system_once(move |content: Res<Content>, ships: Ships| {
            let report = ships.report(&content, control, pilot);
            assert_eq!(report.problems, []);
            let stats = report.stats.unwrap();
            assert_eq!(fuel_litres(stats.fuel), fuel);
            let routes = trips(&content, &stats);
            let [trip] = routes.as_slice() else {
                panic!("expected one destination")
            };
            assert_eq!(trip.to.id, destination);
            assert_eq!((trip.short, trip.over), (None, None));
            if destination == "defaria:near" {
                assert_eq!(trip.back, None);
            }
            let burn = fuel_litres(trip.fuel);
            assert!(burn > 0 && burn < fuel);
            burn
        })
        .unwrap()
}

fn check_return_kit(world: &mut World) {
    let pilot = world
        .query_filtered::<Entity, With<Player>>()
        .single(world)
        .unwrap();
    assert_eq!(world.get::<GameMode>(pilot), Some(&GameMode::Survival));
    let content = world.resource::<Content>();
    let pack = world.get::<Inventory>(pilot).unwrap();
    for (id, count) in [
        ("defaria:launch_pad", 16),
        ("defaria:launch_controller", 1),
        ("defaria:roasted_blooms", 3),
        ("defaria:axe", 1),
        ("defaria:pickaxe", 1),
        ("defaria:shovel", 1),
    ] {
        assert!(
            pack.count(content.default_item(id).unwrap()) >= count,
            "{id}"
        );
    }
}

#[test]
fn first_steps_require_matching_stones_and_track_both_tools() {
    let mut app = workshop(
        "give stick 2\ngive loose_stone[rock=ivrel] 2\ngive loose_stone[rock=roskar] 2\nwait 5",
    );
    let world = server(&mut app);
    let player = world
        .query_filtered::<Entity, With<Player>>()
        .single(world)
        .unwrap();
    let gather = world
        .resource::<Content>()
        .quest("defaria:01_gathering")
        .unwrap();
    let log = world.get::<QuestLog>(player).unwrap();
    assert_eq!(log.progress(gather, 1), 2);
    assert!(!log.done.contains(&gather.id));
    run_more(&mut app, "give loose_stone[rock=ivrel] 2\nwait 5");
    for (tool, block) in [("pickaxe", "stone"), ("axe", "log")] {
        let world = server(&mut app);
        let content = world.resource::<Content>();
        let item = content.default_item(&format!("defaria:{tool}")).unwrap();
        let old = content.default_state(&format!("defaria:{block}")).unwrap();
        world.write_message(Crafted {
            player,
            item,
            count: 1,
        });
        world.write_message(BlockMined {
            player,
            old,
            pos: IVec3::ZERO,
        });
        run_more(&mut app, "wait 5");
    }
    let log = server(&mut app).get::<QuestLog>(player).unwrap();
    for id in [
        "defaria:01_gathering",
        "defaria:02_first_tools",
        "defaria:03_timber",
    ] {
        assert!(log.done.contains(id), "{log:?}");
    }
}

// Keep checks of the base game's supply chain here with its other examples.
// The engine's own tests use the frozen fixtures.
fn workshop(scene: &str) -> App {
    let mut app = test_game(Script::parse(&format!("mods mods\n{scene}")).unwrap());
    run_more(&mut app, "wait 2");
    app
}

fn check_delivery(world: &World, at: IVec3, group: &str, id: &str, count: u32) {
    let machine = world.resource::<BlockEntities>().get(at).unwrap();
    let slots = world.get::<Slots>(machine).unwrap().group(group).unwrap();
    let expected = world.resource::<Content>().default_item(id).unwrap();
    assert_eq!(slots.total(), u64::from(count), "{at}: {slots:?}");
    assert!(
        slots.slots.iter().flatten().all(|s| s.item == expected),
        "{at}: {slots:?}"
    );
}

#[test]
fn wooden_tubes_run_two_jobs_without_emptying_the_furnace() {
    let mut app = workshop(include_str!("../../../scenarios/first-batches.txt"));
    let world = server(&mut app);
    let at = |y| {
        let entity = world
            .resource::<BlockEntities>()
            .get(IVec3::new(30, y, 30))
            .unwrap();
        world.get::<Slots>(entity).unwrap()
    };
    assert_eq!(at(44).total(), 0);
    assert_eq!(at(42).total(), 0);
    let bin = at(40).group("items").unwrap();
    assert_eq!((bin.slots.len(), bin.size), (2, 12));
    for (id, count) in [("defaria:smooth_stone", 2), ("defaria:charcoal", 3)] {
        let item = world.resource::<Content>().default_item(id).unwrap();
        assert!(
            bin.slots
                .iter()
                .flatten()
                .any(|s| s.item == item && s.count == count),
            "{bin:?}"
        );
    }
}

#[test]
fn tubes_deliver_the_ingots_for_the_workshop() {
    let mut app = workshop(include_str!("../../../scenarios/first-line.txt"));
    check_delivery(
        server(&mut app),
        IVec3::new(30, 40, 30),
        "items",
        "defaria:ingot",
        2,
    );
}

#[test]
fn two_presses_deliver_the_motors_for_two_thrusters() {
    let mut app = workshop(include_str!("../../../scenarios/industry.txt"));
    check_delivery(
        server(&mut app),
        IVec3::new(50, 81, 44),
        "items",
        "defaria:motor",
        4,
    );
}

#[test]
fn a_press_can_connect_its_output_after_the_first_batch() {
    let scene = include_str!("../../../scenarios/field-notes.txt");
    let (start, _) = scene.split_once("put 48 85 44").unwrap();
    let mut app = workshop(start);
    let batch = |app: &mut App| {
        run_more(
            app,
            "put 48 83 44 input 3 wire[metal=luma]\nput 48 83 44 feed 1 alloy_plate\nwait 320",
        );
    };
    batch(&mut app);
    check_delivery(
        server(&mut app),
        IVec3::new(48, 83, 44),
        "output",
        "defaria:motor",
        1,
    );
    // Connecting the output delivers the stored motor and the next one.
    run_more(
        &mut app,
        "fill 48 84 44 48 84 44 air\nfill 48 82 44 48 82 44 tube\nwait 5",
    );
    batch(&mut app);
    check_delivery(
        server(&mut app),
        IVec3::new(48, 81, 44),
        "items",
        "defaria:motor",
        2,
    );

    // Now connect the input too.
    run_more(
        &mut app,
        "camera 48.5 82.6 55 0 -8\nfill 48 84 44 48 84 44 tube\nwait 5\n\
         put 46 83 44 fuel 1 log\nput 48 85 44 items 6 wire[metal=luma]\n\
         put 48 83 44 feed 1 alloy_plate\nwait 320",
    );
    check_delivery(
        server(&mut app),
        IVec3::new(48, 81, 44),
        "items",
        "defaria:motor",
        3,
    );
    run_more(
        &mut app,
        "camera 48.5 82.6 49 0 -8\nput 48 83 44 feed 1 alloy_plate\nwait 320",
    );
    check_delivery(
        server(&mut app),
        IVec3::new(48, 81, 44),
        "items",
        "defaria:motor",
        4,
    );
}

fn farm_water(world: &World, pos: IVec3) -> u64 {
    let entity = world
        .resource::<BlockEntities>()
        .get(pos)
        .unwrap_or_else(|| panic!("no tank at {pos}"));
    world.get::<Tanks>(entity).unwrap().total("defaria:water")
}

fn farm_state(world: &mut World, pos: IVec3) -> String {
    world
        .run_system_once(move |voxels: Voxels, content: Res<Content>| {
            let state = voxels.get(pos).unwrap();
            defaria_core::content::StateName::new(
                &content.block_of(state).id,
                content.state(state).values.clone(),
            )
            .to_string()
        })
        .unwrap()
}

// Advance each scheduled sample individually. A single clock jump must
// never credit the whole gap with today's conditions.
fn grow(app: &mut App, samples: usize) {
    for _ in 0..samples {
        server(app)
            .resource_mut::<defaria_core::day::WorldTime>()
            .ticks += 40;
        run_more(app, "wait 3");
    }
}

#[test]
fn farming_survival_from_hand_crafting_to_second_harvest() {
    use defaria_core::recipe_knowledge::{Known, KnownRecipes};
    use defaria_core::world::{ChunkCoord, ChunkMap};
    use defaria_server::{block_entity::ChunkSaver, crafting::CraftingQueue, save::WorldStore};
    let scene = include_str!("../../../scenarios/first-harvest.txt");
    let (start, rest) = scene.split_once("# Supplies").unwrap();
    let mut app = workshop(start);
    run_more(
        &mut app,
        "give stick 4\ngive loose_stone 2\ngive ribbon_grass 1\nwait 4",
    );
    let world = server(&mut app);
    let player = world
        .query_filtered::<Entity, With<Player>>()
        .single(world)
        .unwrap();
    assert_eq!(world.get::<GameMode>(player), Some(&GameMode::Survival));
    let stock = world
        .resource::<Content>()
        .default_item("defaria:honeybell")
        .unwrap();
    assert_eq!(world.get::<Inventory>(player).unwrap().count(stock), 1);
    world
        .run_system_once(
            |mut players: Query<
                (&mut Inventory, &mut CraftingQueue, &KnownRecipes),
                With<Player>,
            >,
             content: Res<Content>| {
                let (mut bag, mut queue, known) = players.single_mut().unwrap();
                for id in ["defaria:hoe", "defaria:watering_can"] {
                    assert_eq!(
                        queue.request_known(&content, &mut bag, id, 1, Known::Only(&known.0), &[]),
                        1
                    );
                }
            },
        )
        .unwrap();
    // The four ingredients took slots 1–4. Free the crafted tool's
    // automatic binding before selecting the same unique hoe in slot 1.
    run_more(&mut app, "wait 135\nhotbar 5 none\nwait 3");
    let (_, steps) = rest.split_once("# Till").unwrap();
    let (steps, _) = steps.split_once("inspect Inventory").unwrap();
    run_more(&mut app, steps);
    let bed = IVec3::new(48, 80, 45);
    let plant = bed + IVec3::Y;
    let world = server(&mut app);
    let soil = farm_state(world, bed);
    assert!(
        soil.contains("kind=loam") && soil.contains("damp=wet"),
        "{soil}"
    );
    let seed = farm_state(world, plant);
    assert!(
        seed.contains("crop_honeybell") && seed.contains("sprout"),
        "{seed}"
    );
    let count = |world: &World| world.get::<Inventory>(player).unwrap().count(stock);
    assert_eq!(count(world), 0);
    let can = world
        .get::<Inventory>(player)
        .unwrap()
        .entries()
        .iter()
        .find_map(|entry| entry.data.fluid.as_ref())
        .unwrap();
    assert_eq!(can.amount, 350);
    let pond = world
        .run_system_once(|voxels: Voxels| voxels.fluid_amount(IVec3::new(49, 80, 46)))
        .unwrap();
    assert_eq!(pond, 580);
    assert!((69..=70).contains(&farm_water(world, bed)));
    run_more(&mut app, "wait 131");
    grow(&mut app, 8);
    let world = server(&mut app);
    assert!(farm_state(world, plant).contains("young"));

    // Take a real snapshot with the timer, block data and tank. Verify
    // the in-memory region codec, independently of the live entities.
    let (coord, local) = ChunkCoord::split(bed);
    let entity = world.resource::<ChunkMap>().get(coord).unwrap();
    let chunk = world
        .run_system_once(move |saver: ChunkSaver| saver.chunk(entity).unwrap())
        .unwrap();
    let store = WorldStore::new(None, world.resource::<Content>());
    store.save(coord.0, chunk.clone(), 1234);
    store.flush(); // Encode the cached chunk, so load must decode it.

    let (loaded, tick) = store.load(coord.0).unwrap();
    assert_eq!(tick, 1234);
    assert_eq!(
        loaded.block_entity_at(local).unwrap(),
        chunk.block_entity_at(local).unwrap()
    );
    let plot = world.resource::<BlockEntities>().get(bed).unwrap();
    let saved = &loaded.block_entity_at(local).unwrap().parts;
    use defaria_core::block_entity::BlockEntityPart;
    use defaria_server::block_entity::BlockData;
    let data = world.get::<BlockData>(plot).unwrap();
    assert!(data.0.contains_key("growth"));
    let content = world.resource::<Content>();
    assert_eq!(saved[BlockData::KEY].value, data.save(content));
    assert_eq!(
        saved[Tanks::KEY].value,
        world.get::<Tanks>(plot).unwrap().save(content)
    );
    assert_eq!(loaded.at(local + IVec3::Y), chunk.at(local + IVec3::Y));
    let due = |snapshot: &defaria_core::world::Chunk| {
        snapshot
            .scheduled()
            .find(|(index, _)| defaria_core::world::Chunk::position_of(*index) == local)
    };
    assert!(due(&chunk).is_some());
    assert_eq!(due(&loaded), due(&chunk));
    grow(&mut app, 13);
    assert!(farm_state(server(&mut app), plant).contains("prime"));
    run_more(
        &mut app,
        "hotbar 4 none\nwait 6\nhold MouseRight 1\nwait 6\nhold MouseRight 1\nwait 6",
    );
    assert_eq!(count(server(&mut app)), 4);
    assert_eq!(farm_state(server(&mut app), plant), seed);
    // Without rotation, the same crop now takes longer than the first 17 samples.
    grow(&mut app, 18);
    assert!(farm_state(server(&mut app), plant).contains("young"));
    grow(&mut app, 9);
    assert!(farm_state(server(&mut app), plant).contains("prime"));
    run_more(&mut app, "hold MouseRight 1\nwait 6");
    assert_eq!(count(server(&mut app)), 8);
    run_more(
        &mut app,
        "stat hunger 40\nhotbar 2 honeybell\nwait 5\nmouse 0 -800\nwait 4\nhold MouseRight 40\nwait 4",
    );
    assert_eq!(count(server(&mut app)), 7);
}

#[test]
fn farming_refills_from_the_water_above_a_plot() {
    let mut app = workshop(
        "camera 48.5 84 45.6 0 -88
settle
weather clear 600
fill 46 79 43 50 81 47 soil
fill 46 82 43 50 87 47 air
fill 48 81 45 48 81 45 air
fill 48 80 45 48 80 45 growing_bed
wait 12
hold MouseLeft 1
wait 5
hold KeyC 1
wait 15",
    );
    grow(&mut app, 2);
    let pos = IVec3::new(48, 80, 45);
    let world = server(&mut app);
    let state = world
        .run_system_once(move |voxels: Voxels| voxels.get(pos).unwrap())
        .unwrap();
    // A dry, unused plot carries no unique data after ticking.
    assert!(defaria_server::packed::pack(world, pos, state).is_none());
    run_more(
        &mut app,
        "fill 48 81 45 48 81 45 honeybell
wait 8
pour 48 81 45 water 0.8
give watering_can 1
wait 5
hotbar 1 watering_can
wait 6
hold MouseRight 1
wait 8",
    );
    let world = server(&mut app);
    assert!(farm_state(world, pos + IVec3::Y).contains("crop_honeybell"));
    assert_eq!(farm_water(world, pos), 0);
    let inventory = world
        .query_filtered::<&Inventory, With<Player>>()
        .single(world)
        .unwrap();
    assert_eq!(
        inventory
            .entries()
            .iter()
            .find_map(|entry| entry.data.fluid.as_ref())
            .unwrap()
            .amount,
        420
    );
}

#[test]
fn farming_compares_soil_yield_and_stress_without_copying_or_losing_color() {
    let mut app = workshop(
        "camera 48.5 85 51 0 -36
settle
weather clear 600
time set noon
fill 43 79 42 53 80 50 soil
fill 43 81 42 53 88 50 air
fill 45 80 45 49 80 45 growing_bed[kind=loam]
fill 46 80 45 46 80 45 growing_bed[kind=sand]
fill 45 81 45 47 81 45 honeybell
fill 48 80 45 48 80 45 growing_bed[kind=rust]
fill 48 81 45 48 81 45 cinderbloom[color=pink]
fill 50 81 45 50 81 45 honeybell
wait 8
put 45 80 45 moisture 0.07 water
put 46 80 45 moisture 0.07 water
put 48 80 45 moisture 0.05 water
put 49 80 45 moisture 0.07 water
wait 5",
    );
    let at = |x| IVec3::new(x, 81, 45);
    let crop = |app: &mut App, x| farm_state(server(app), at(x));
    let pink = crop(&mut app, 48);
    assert!(
        pink.starts_with("defaria:crop_cinderbloom")
            && pink.contains("sprout")
            && pink.contains("color=defaria:pink"),
        "{pink}"
    );
    grow(&mut app, 20);
    assert!(crop(&mut app, 45).contains("prime"));
    assert!(crop(&mut app, 46).contains("young"));
    assert!(crop(&mut app, 47).contains("sprout"));
    assert!(
        farm_water(server(&mut app), at(45) - IVec3::Y)
            > farm_water(server(&mut app), at(46) - IVec3::Y)
    );
    run_more(&mut app, "put 47 80 45 moisture 0.07 water\nwait 5");
    grow(&mut app, 21);
    assert!(crop(&mut app, 46).contains("ripe"));
    assert!(crop(&mut app, 47).contains("prime"));
    let mature = crop(&mut app, 48);
    assert!(
        mature.contains("color=defaria:pink") && mature.contains("prime"),
        "{mature}"
    );
    assert_eq!(crop(&mut app, 49), "air");
    assert!(crop(&mut app, 50).starts_with("defaria:honeybell"));
    run_more(
        &mut app,
        "fill 45 81 45 45 81 45 air\nwait 4\nfill 45 81 45 45 81 45 honeybell\nwait 8",
    );
    assert!(crop(&mut app, 45).contains("sprout"));
    run_more(
        &mut app,
        "camera 48.5 82.56 47.5 0 -26\nwait 8\nhold MouseLeft 1\nwait 4\nhold KeyC 1\nwait 12\nhotbar 4 none\nwait 5\nhold MouseRight 1\nwait 10",
    );
    assert_eq!(crop(&mut app, 48), pink);
    let world = server(&mut app);
    let stock = world
        .resource::<Content>()
        .saved_item("defaria:cinderbloom[color=defaria:pink]")
        .unwrap();
    let inventory = world
        .query_filtered::<&Inventory, With<Player>>()
        .single(world)
        .unwrap();
    assert_eq!(inventory.count(stock), 4);
}

#[test]
fn farming_darkness_pauses_growth_and_a_lamp_revives_it() {
    let mut app = workshop(
        "camera 48.5 85 51 0 -36
settle
time set midnight
weather clear 600
fill 43 79 42 53 80 50 soil
fill 43 81 42 53 88 50 air
fill 48 80 45 48 80 45 growing_bed[kind=loam]
fill 48 81 45 48 81 45 honeybell
wait 12
put 48 80 45 moisture 0.07 water
wait 6",
    );
    let bed = IVec3::new(48, 80, 45);
    grow(&mut app, 21);
    let world = server(&mut app);
    assert!(farm_state(world, bed + IVec3::Y).contains("sprout"));
    let entity = world.resource::<BlockEntities>().get(bed).unwrap();
    let status = &world
        .get::<defaria_core::machine::MachineStatus>(entity)
        .unwrap()
        .0;
    assert!(status.contains("Dark"), "{status}");
    run_more(&mut app, "fill 49 81 45 49 81 45 lamp\nwait 20");
    // Check partway through growth. In spring a lit plot may be
    // ready to pick by the time it would just bud in colder weather.
    grow(&mut app, 11);
    assert!(farm_state(server(&mut app), bed + IVec3::Y).contains("young"));
    let status = &server(&mut app)
        .get::<defaria_core::machine::MachineStatus>(entity)
        .unwrap()
        .0;
    assert!(!status.contains("shade"), "{status}");
}

/// Identical soil, planting stock, irrigation and noon sky on the first
/// day of each season. Use the planet's own calendar and temperatures.
#[test]
fn farming_compares_honeybell_time_and_yield_across_the_calendar() {
    let mut app = workshop(
        "camera 48.5 85 51 0 -36
settle
fill 43 79 42 53 80 50 soil
fill 43 81 42 53 88 50 air
wait 8",
    );
    let [spring, summer, autumn, winter] = [
        (45, "spring"),
        (46, "summer"),
        (47, "autumn"),
        (48, "winter"),
    ]
    .map(|(x, season)| {
        run_more(
            &mut app,
            &format!(
                "time season {season} 1
time set noon
weather clear 600
fill {x} 80 45 {x} 80 45 growing_bed[kind=loam]
fill {x} 81 45 {x} 81 45 honeybell
wait 10
put {x} 80 45 moisture 0.07 water
wait 6"
            ),
        );
        for sample in 1..=60 {
            grow(&mut app, 1);
            let state = farm_state(server(&mut app), IVec3::new(x, 81, 45));
            if state.contains("prime") || state.contains("ripe") {
                let seconds = sample * 2;
                println!("Honeybell on loam in {season} after {seconds}s of growth: {state}");
                return (seconds, state.contains("prime"));
            }
        }
        panic!("no ripe Honeybell in {season}");
    });
    assert!(spring.0 < autumn.0 && autumn.0 < summer.0 && summer.0 < winter.0);
    assert!(spring.1 && summer.1 && autumn.1 && !winter.1);
}

#[test]
fn farming_rain_catcher_and_soil_respect_cover() {
    let mut app = workshop(
        "camera 48.5 85 51 0 -36
settle
weather clear 600
fill 43 79 42 53 80 50 soil
fill 43 81 42 53 88 50 air
fill 45 80 45 46 80 45 growing_bed
fill 47 80 45 48 80 45 rain_catcher
fill 46 83 45 47 83 45 glass
fill 49 80 45 49 80 45 sprinkler
fill 49 79 45 52 79 45 pipe
fill 52 80 45 52 80 45 tank
fill 52 81 45 52 81 45 pipe
fill 52 82 45 52 82 45 rain_catcher
fill 50 80 45 50 80 45 growing_bed
fill 50 83 45 50 83 45 glass
wait 20
weather rain 1 60
wait 391",
    );
    let world = server(&mut app);
    let held = |x| farm_water(world, IVec3::new(x, 80, 45));
    assert_eq!(held(46), 0);
    assert_eq!(held(47), 0);
    assert!((3..=4).contains(&held(48)));
    assert_eq!(held(45), held(48));
    // Only the open basin feeds this covered plot. Stop the rain,
    // give both pipe networks time to clear, and compare to a control.
    let caught = held(48);
    run_more(&mut app, "weather clear 600\nwait 260");
    let world = server(&mut app);
    let watered = farm_water(world, IVec3::new(50, 80, 45));
    assert!(
        watered > 0 && watered <= caught,
        "watered {watered} of {caught}"
    );
    let content = world.resource::<Content>();
    let names = defaria_server::save::chunk::StateNames::new(content);
    let old_plot = names.state("defaria:growing_bed");
    assert_eq!(
        old_plot,
        content
            .block_state("defaria:growing_bed", &[("kind", "mulch"), ("damp", "dry")])
            .unwrap()
    );
    let old = content.saved_item("defaria:growing_bed").unwrap();
    assert_eq!(
        content.saved_item_name(old).as_deref(),
        Some("defaria:growing_bed[kind=mulch]")
    );
}

#[test]
fn farming_irrigation_and_workshop() {
    let scene = include_str!("../../../scenarios/growing-beds.txt");
    let (start, _) = scene.split_once("# Show the heavier").unwrap();
    let mut app = workshop(start);
    run_more(&mut app, "wait 320");
    let world = server(&mut app);
    let furrow = world
        .run_system_once(|voxels: Voxels| {
            (45..=47)
                .map(|x| u64::from(voxels.fluid_amount(IVec3::new(x, 80, 45))))
                .sum::<u64>()
        })
        .unwrap();
    let mut banks = 0;
    for x in 45..=47 {
        for z in [44, 46] {
            banks += farm_water(world, IVec3::new(x, 80, z));
        }
    }
    assert!(banks > 340 && furrow < 2700);
    assert!((2990..=3000).contains(&(banks + furrow)));
    for x in 49..=51 {
        for z in 44..=46 {
            if (x, z) != (50, 45) {
                assert!(
                    (56..=58).contains(&farm_water(world, IVec3::new(x, 80, z))),
                    "{x} {z}"
                );
            }
        }
    }
    assert_eq!(farm_water(world, IVec3::new(46, 80, 48)), 0);
    check_delivery(
        server(&mut app),
        IVec3::new(46, 81, 42),
        "output",
        "defaria:circuit",
        2,
    );
    check_delivery(
        server(&mut app),
        IVec3::new(48, 81, 42),
        "output",
        "defaria:roasted_blooms",
        1,
    );
}

fn wait_for_planet(app: &mut App, destination: &str) {
    for _ in 0..1500 {
        if app.world().resource::<Content>().planet().unwrap().id == destination {
            run_more(app, "wait 10\nsettle");
            return;
        }
        app.update();
    }
    panic!("did not reach {destination}");
}

#[test]
fn stalled_quarries_restart_even_when_the_planet_clock_skips_ticks() {
    let mut app = workshop("wait 5");
    run_more(&mut app, "command planet defaria:near\nwait 3");
    wait_for_planet(&mut app, "defaria:near");
    // A second planet copies the clock once a frame. At 125 ms a
    // frame it sees just two of the five possible tick residues.
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        std::time::Duration::from_millis(125),
    ));
    let mut setup = String::from(
        "camera 48 86 51 0 -40\nsettle\nfill 37 56 41 58 85 47 air\nfill 37 56 41 58 56 47 planks\n",
    );
    let mut start = String::new();
    let positions = [40, 44, 48, 52, 56];
    for x in positions {
        let wire = x - 1;
        let generator = x - 2;
        setup.push_str(&format!(
            "fill {x} 57 44 {x} 80 44 stone\n\
             fill {x} 81 44 {x} 81 44 quarry\n\
             fill {generator} 81 44 {generator} 81 44 combustion_generator\n\
             fill {wire} 81 44 {wire} 81 44 wire[on=east]\n"
        ));
        start.push_str(&format!("put {generator} 81 44 fuel 1 log\n"));
    }
    run_more(&mut app, &format!("{setup}wait 30"));
    let remaining = |app: &mut App| {
        server(app)
            .run_system_once(move |voxels: Voxels| {
                positions.map(|x| {
                    (57..=80)
                        .filter(|&y| !voxels.get(IVec3::new(x, y, 44)).unwrap().is_air())
                        .count()
                })
            })
            .unwrap()
    };
    assert_eq!(remaining(&mut app), [24; 5]);
    run_more(&mut app, &format!("{start}wait 24"));
    let mut before = remaining(&mut app);
    assert!(before.iter().all(|&n| n < 24), "{before:?}");
    // Nine seconds at each frame rate. Neither a late sample nor a
    // frame containing several network ticks should cost a cut.
    for (micros, frames) in [(125_000, 72), (187_500, 48)] {
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_micros(micros),
        ));
        for _ in 0..frames {
            app.update();
        }
        let after = remaining(&mut app);
        assert_eq!(after, before.map(|n| n - 9), "{micros} us frames");
        before = after;
    }
}

#[test]
fn esharan_gear_line_makes_chips_polymer_and_concentrated_fuel() {
    let mut app = workshop(include_str!("../../../scenarios/eshara-gear.txt"));
    let world = server(&mut app);
    check_delivery(
        world,
        IVec3::new(44, 83, 44),
        "output",
        "defaria:control_chip",
        2,
    );
    check_delivery(
        world,
        IVec3::new(48, 83, 44),
        "output",
        "defaria:polymer",
        3,
    );
    let tank = world
        .resource::<BlockEntities>()
        .get(IVec3::new(50, 81, 44))
        .unwrap();
    assert_eq!(
        world
            .get::<Tanks>(tank)
            .unwrap()
            .total("defaria:rocket_fuel"),
        4000
    );
}

#[test]
fn esharan_minerals_require_veyrite() {
    use defaria_core::mining::{Blocked, hit_rule};

    let content = Content::load(defaria_core::content::MODS_DIR);
    let tool = |id: &str, part: &str, metal: &str| {
        content.item(id).unwrap().state(&[(part, metal)]).unwrap()
    };
    let quarry = content
        .machine(content.default_state("defaria:quarry").unwrap())
        .unwrap();
    let targets = &quarry.drill.as_ref().unwrap().targets;
    assert!(
        targets.contains_key(
            &content
                .block_state("defaria:stone", &[("ore", "defaria:veyrite")])
                .unwrap()
        )
    );
    for rock in [
        "defaria:saltstone",
        "defaria:finstone",
        "defaria:basin_rock",
    ] {
        for mineral in [
            "defaria:aurex",
            "defaria:cindral",
            "defaria:silven",
            "defaria:prism_salt",
        ] {
            let ore = content
                .block_state("defaria:stone", &[("rock", rock), ("ore", mineral)])
                .unwrap();
            assert!(!targets.contains_key(&ore));
            for (id, part) in [("defaria:pickaxe", "head"), ("defaria:drill", "bit")] {
                let hit = |metal| hit_rule(&content, ore, Some(tool(id, part, metal)));
                for metal in ["defaria:brindle", "defaria:luma"] {
                    assert_eq!(hit(metal), Err(Blocked::Level));
                }
                for metal in ["defaria:silven", "defaria:aurex", "defaria:cindral"] {
                    assert!(hit(metal).unwrap() > hit("defaria:veyrite").unwrap());
                }
            }
        }
    }
    let pick = |metal| {
        content
            .tool(tool("defaria:pickaxe", "head", metal))
            .unwrap()
    };
    let (silven, veyrite) = (pick("defaria:silven"), pick("defaria:veyrite"));
    assert_eq!(silven.level, 4.0);
    assert!(silven.interval < veyrite.interval);
    assert!(silven.durability.unwrap() < veyrite.durability.unwrap());
}

#[test]
fn a_stick_starts_two_batches_of_oil_coke() {
    use defaria_core::{
        machine::{Burning, EnergyBuffer},
        network::TICKS_PER_SECOND,
        recipe_knowledge::known_recipes,
    };

    let scene = include_str!("../../../scenarios/oil-coke.txt");
    let (pool, line) = scene.split_at(scene.find("# Draw through").unwrap());
    let mut app = workshop(pool);
    let world = server(&mut app);
    let content = world.resource::<Content>();
    assert!(
        known_recipes(content, &Default::default(), &Default::default())
            .contains("defaria:refine_oil")
    );
    let tank = world
        .resource::<BlockEntities>()
        .get(IVec3::new(46, 86, 44))
        .unwrap();
    assert_eq!(world.get::<Tanks>(tank).unwrap().total("defaria:oil"), 1250);

    run_more(&mut app, line);
    let world = server(&mut app);
    let generator = IVec3::new(48, 83, 44);
    let refinery = generator + 2 * IVec3::Y;
    let entities = world.resource::<BlockEntities>();
    let intake = entities.get(refinery).unwrap();
    let burner = entities.get(generator).unwrap();
    assert_eq!(
        world.get::<Tanks>(intake).unwrap().total("defaria:oil"),
        250
    );
    check_delivery(world, refinery, "output", "defaria:oil_coke", 0);
    check_delivery(world, generator, "fuel", "defaria:oil_coke", 1);

    // The other piece is burning. Its remaining energy plus both buffers
    // accounts for a stick and one coke less the cost of BOTH batches.
    let fire = world.get::<Burning>(burner).unwrap();
    assert_eq!(fire.total, 40 * TICKS_PER_SECOND);
    let stored = |entity| world.get::<EnergyBuffer>(entity).unwrap().stored;
    let remaining = u64::from(fire.left) * 1000 / u64::from(TICKS_PER_SECOND);
    assert_eq!(
        remaining + stored(burner) + stored(intake),
        2500 + 40000 - 4000
    );
}

#[test]
fn a_partial_oil_batch_waits_then_fuels_a_metal_smelting_job() {
    let mut app = workshop(
        "camera 48 88 52 0 -18\nsettle\ntime set noon\nweather clear\n\
         fill 48 85 44 48 85 44 seep_refinery\n\
         fill 49 86 44 52 86 44 solar_panel\n\
         fill 49 85 44 52 85 44 wire[on=up]\n\
         fill 48 84 44 48 84 45 tube\n\
         fill 48 84 46 48 84 46 furnace\nwait 10\n\
         put 48 84 46 input 1 metal_chunk\nput 48 85 44 feed 0.25 oil\nwait 360",
    );
    let furnace = IVec3::new(48, 84, 46);
    let world = server(&mut app);
    let intake = world
        .resource::<BlockEntities>()
        .get(IVec3::new(48, 85, 44))
        .unwrap();
    assert_eq!(
        world.get::<Tanks>(intake).unwrap().total("defaria:oil"),
        250
    );
    run_more(&mut app, "put 48 85 44 feed 0.25 oil\nwait 1300");
    let world = server(&mut app);
    assert_eq!(world.get::<Tanks>(intake).unwrap().total("defaria:oil"), 0);
    check_delivery(world, furnace, "output", "defaria:ingot", 1);
}

#[test]
fn silven_makes_light_hulls_and_pumped_amber_fuels_the_ship() {
    let mut app = workshop(include_str!("../../../scenarios/seep-refinery.txt"));
    let world = server(&mut app);
    check_delivery(
        world,
        IVec3::new(54, 83, 44),
        "output",
        "defaria:light_hull",
        4,
    );
    let content = world.resource::<Content>();
    for (x, id) in [(48, "defaria:metal_chunk"), (44, "defaria:ingot")] {
        let entity = world
            .resource::<BlockEntities>()
            .get(IVec3::new(x, 83, 44))
            .unwrap();
        let output = world.get::<Slots>(entity).unwrap().group("output").unwrap();
        let expected = content
            .item(id)
            .unwrap()
            .state(&[("metal", "defaria:silven")])
            .unwrap();
        assert!(
            output
                .slots
                .iter()
                .flatten()
                .any(|s| s.item == expected && s.count == 1),
            "{output:?}"
        );
    }
    let tank = world
        .resource::<BlockEntities>()
        .get(IVec3::new(50, 81, 44))
        .unwrap();
    assert_eq!(
        world
            .get::<Tanks>(tank)
            .unwrap()
            .total("defaria:rocket_fuel"),
        4000
    );

    // A 4×4 roof of the same area frees 8 or 14 weight for freight.
    let roof = |id| content.state(content.default_state(id).unwrap()).weight * 16.0;
    let planks = roof("defaria:planks");
    assert_eq!(planks - roof("defaria:silven_plate"), 8.0);
    assert_eq!(planks - roof("defaria:light_hull"), 14.0);
}

/// The suggested flight must work even on a seed with a cave under the shelf.
/// Check generated chunks, including the fluid layer, before the ship arrives.
#[test]
fn suggested_landing_has_a_clear_walk_into_the_seep() {
    use defaria_core::{content::MODS_DIR, world::ChunkCoord};
    use defaria_server::worldgen::{Terrain, TerrainSettings};

    let mut content = Content::load(MODS_DIR);
    content.set_planet("defaria:near").unwrap();
    let planet = content.planet().unwrap();
    let landing = planet.space.as_ref().unwrap().landing;
    for seed in [TerrainSettings::default().seed, 1, 98] {
        let terrain = Terrain::new(seed, planet);
        let mut chunks = std::collections::HashMap::new();
        let mut read = |at: IVec3| {
            let (coord, local) = ChunkCoord::split(at);
            let chunk = chunks.entry(coord).or_insert_with(|| terrain.chunk(coord));
            (
                content.block_of(chunk.at(local)).id.as_str(),
                chunk.fluid_at(local),
            )
        };
        for x in -8..8 {
            for z in -8..8 {
                let at = landing + IVec3::new(x, 0, z);
                assert_ne!(read(at - IVec3::Y).0, "air");
                for y in 0..16 {
                    assert_eq!(read(at + IVec3::Y * y), ("air", None));
                }
            }
        }
        for north in 0..=23 {
            let at = landing - IVec3::Z * north;
            assert_ne!(read(at - IVec3::Y).0, "air");
            assert_eq!(read(at + IVec3::Y), ("air", None));
            let feet = if north >= 22 {
                "defaria:bellows"
            } else {
                "air"
            };
            assert_eq!(read(at), (feet, None), "{at}");
        }
        for at in [IVec3::new(61, 20, 81), IVec3::new(62, 20, 77)] {
            let (coord, local) = ChunkCoord::split(at);
            let block = terrain.chunk(coord).at(local);
            assert!(
                content
                    .state(block)
                    .values
                    .iter()
                    .any(|(k, v)| k == "ore" && v == "defaria:silven")
            );
        }
        let liquid = read(IVec3::new(59, 20, 68)).1.unwrap();
        assert_eq!(content.block_of(liquid.kind).id, "defaria:amber_seep");
        let sites = terrain.structures(IVec2::splat(-950), IVec2::splat(950));
        assert_eq!(
            sites
                .iter()
                .filter(|s| s.structure.id == "defaria:seep_hollow")
                .count(),
            1
        );
        assert!(sites.iter().all(|site| matches!(
            site.structure.id.as_str(),
            "defaria:landing_shelf" | "defaria:seep_hollow"
        )));

        // A walk across the old seabed should have long easy stretches
        // between its scarps. Sample sixteen-block walks in both directions.
        let mut walks = 0;
        let mut gentle = 0;
        for x in (-768..=768).step_by(32) {
            for z in (-768..=768).step_by(32) {
                let start = terrain.top(x, z);
                for end in [terrain.top(x + 16, z), terrain.top(x, z + 16)] {
                    walks += 1;
                    gentle += usize::from(start.abs_diff(end) <= 2);
                }
            }
        }
        println!("Gentle stretches on {seed}: {gentle}/{walks}");
        assert!(gentle * 4 >= walks * 3);

        // Sample across both axes to catch a return to the flat start and
        // to make sure all three landscapes still occur beyond it.
        let mut regions = [0; 3];
        let mut low = i32::MAX;
        let mut high = i32::MIN;
        for i in -32_i32..=32 {
            for dir in [IVec2::X, IVec2::Y] {
                let at = landing.xz() + dir * (i * 12);
                let height = terrain.top(at.x, at.y);
                let region = terrain.region(at) as usize;
                regions[region] += 1;
                if i.abs() <= 8 {
                    low = low.min(height);
                    high = high.max(height);
                }
            }
        }
        println!("Relief on {seed} from {low} to {high}, regions {regions:?}");
        assert!(high - low >= 12);
        assert!(regions.iter().all(|n| *n > 0));
    }
}

#[test]
fn eshara_has_local_soils_and_ore_bearing_rock() {
    use defaria_core::{content::MODS_DIR, world::ChunkCoord};
    use defaria_server::worldgen::{Terrain, TerrainSettings};

    let mut content = Content::load(MODS_DIR);
    content.set_planet("defaria:near").unwrap();
    let terrain = Terrain::new(TerrainSettings::default().seed, content.planet().unwrap());
    let mut found = std::collections::HashSet::new();
    for x in [-420, -160, 60, 320, 550] {
        for z in [-460, -210, 90, 300, 520] {
            let top = terrain.top(x, z);
            for y in [top - 1, top - 24, top - 48, top - 65] {
                let chunk = terrain.chunk(ChunkCoord::split(IVec3::new(x, y, z)).0);
                found.extend(chunk.voxels().iter().copied());
            }
        }
    }
    for soil in [
        "defaria:salt_dust",
        "defaria:rust_sand",
        "defaria:volcanic_grit",
    ] {
        let state = content
            .block_state("defaria:soil", &[("soil", soil)])
            .unwrap();
        assert!(found.contains(&state), "{soil}");
    }
    let rocks = [
        "defaria:saltstone",
        "defaria:finstone",
        "defaria:basin_rock",
    ];
    for ore in [
        "defaria:aurex",
        "defaria:cindral",
        "defaria:silven",
        "defaria:prism_salt",
    ] {
        assert!(
            rocks.iter().any(|rock| {
                let state = content
                    .block_state("defaria:stone", &[("rock", rock), ("ore", ore)])
                    .unwrap();
                found.contains(&state)
            }),
            "missing {ore}"
        );
    }
    for rock in rocks {
        for ore in [
            "defaria:brindle",
            "defaria:luma",
            "defaria:veyrite",
            "defaria:volcanite",
        ] {
            let state = content
                .block_state("defaria:stone", &[("rock", rock), ("ore", ore)])
                .unwrap();
            assert!(!found.contains(&state), "{ore} in {rock}");
        }
    }
    for state in found {
        if matches!(
            content.block_of(state).id.as_str(),
            "defaria:stone" | "defaria:loose_stone"
        ) {
            assert!(
                content
                    .state(state)
                    .values
                    .iter()
                    .any(|(key, value)| key == "rock" && rocks.contains(&value.as_str()))
            );
        }
    }
}

#[test]
fn finstone_pipe_can_carry_lava() {
    let content = Content::load(defaria_core::content::MODS_DIR);
    let pipe = content
        .block_state("defaria:pipe", &[("metal", "defaria:finstone")])
        .unwrap();
    let lava = content.default_state("defaria:lava").unwrap();
    let limit = content
        .state(pipe)
        .conduit
        .as_ref()
        .unwrap()
        .max_temperature
        .unwrap();
    assert!(
        limit
            >= content
                .state(lava)
                .fluid
                .as_ref()
                .unwrap()
                .temperature
                .unwrap()
    );
}

#[test]
fn portable_charger_feeds_pack_and_thrust_costs_energy() {
    use defaria_core::{portable::Cell, worn::Worn};
    let scene = include_str!("../../../scenarios/portable-power.txt");
    let mut app = test_game(Script::parse(scene.split("hold MouseLeft").next().unwrap()).unwrap());
    run_more(&mut app, "wait 2");
    let world = server(&mut app);
    let machine = world
        .resource::<BlockEntities>()
        .get(IVec3::new(48, 83, 44))
        .unwrap();
    let pack = world.get_mut::<Slots>(machine).unwrap().0[0].slots[0]
        .take()
        .unwrap();
    let initial = Cell::read(world.resource::<Content>(), &pack).unwrap();
    // The generator delivers 50 J per network tick. Only the last tick
    // may still be buffered when we remove the charged pack.
    let buffer = world
        .get::<defaria_core::machine::EnergyBuffer>(machine)
        .unwrap();
    assert!(buffer.stored <= 50);
    let mut empty = defaria_core::inventory::ItemStack::one(pack.item);
    defaria_core::portable::charge(world.resource::<Content>(), &mut empty, 33);
    let low = Worn([("backpack".to_string(), empty)].into());
    assert!(
        defaria_core::portable::lift(world.resource::<Content>(), &low)
            .unwrap()
            .payment(0)
            .is_none()
    );
    assert_eq!(initial.capacity, 500_000);
    assert!(initial.charge > 1000 && initial.charge <= 5000);
    let mut worn = world.query::<&mut Worn>().single_mut(world).unwrap();
    worn.0.insert("backpack".into(), pack);
    run_more(
        &mut app,
        "hold MouseLeft 1\nwait 3\nhold KeyC 1\nwait 10\nhold Space 45\nwait 1",
    );
    let world = server(&mut app);
    let (player, worn) = world.query::<(&Player, &Worn)>().single(world).unwrap();
    assert!(!player.flying && player.lift_airborne);
    let now = Cell::read(world.resource::<Content>(), &worn.0["backpack"]).unwrap();
    // 45 jump inputs include the unpowered jump from the ground.
    assert_eq!(initial.charge - now.charge, (44_u32 * 2000).div_ceil(60));
    assert_eq!(
        initial.charge - now.charge,
        initial.life.left - now.life.left
    );
}

#[test]
fn portable_swap_preserves_energy_and_repair_restores_capacity() {
    use defaria_core::{
        inventory::ItemStack,
        portable::{self, Cell},
        tool_parts::{self, PartsChange},
        worn::Worn,
    };
    let c = Content::load(defaria_core::content::MODS_DIR);
    let pack = c.default_item("defaria:battery_pack").unwrap();
    let cell = c.default_item("defaria:power_cell").unwrap();
    let mut worn = Worn::default();
    worn.0.insert("backpack".into(), ItemStack::one(pack));
    assert!(!portable::spend(&c, &mut worn, 1));
    assert_eq!(
        portable::charge(&c, worn.0.get_mut("backpack").unwrap(), u64::MAX),
        100000
    );
    assert!(portable::spend(&c, &mut worn, 50000));
    let before = portable::supply(&c, &worn).unwrap().1;
    assert_eq!((before.charge, before.capacity), (50000, 99500));
    let mut inv = Inventory::new();
    inv.add(&c, worn.0.remove("backpack").unwrap());
    inv.add(&c, ItemStack::one(cell));
    let swap = PartsChange::Swap {
        tool: inv.latest(pack).unwrap().data.copy.unwrap(),
        part: c.wearing_part(pack).unwrap(),
        with: inv.latest(cell).unwrap().clone(),
    };
    let mut next = tool_parts::change(&c, &inv, None, &swap).unwrap();
    assert_eq!(
        Cell::read(&c, next.latest(pack).unwrap()).unwrap().charge,
        0
    );
    assert_eq!(Cell::read(&c, next.latest(cell).unwrap()).unwrap(), before);
    assert_eq!(
        defaria_core::durability::repair(&c, &mut next, &[cell], 0.5),
        Some(cell)
    );
    let after = Cell::read(&c, next.latest(cell).unwrap()).unwrap();
    assert_eq!((after.charge, after.capacity), (50000, 100000));
}

#[test]
fn portable_drill_needs_power_and_draws_only_on_hits() {
    use defaria_core::{
        inventory::ItemStack,
        portable::{self, Cell},
        worn::Worn,
    };
    let mut app = workshop(
        "camera 64.5 105 88.5 0 -90\nsettle\nfill 63 100 87 65 102 89 stone\ngive drill 1\nhotbar 1 drill\nwait 2\nhold MouseLeft 1\nwait 1\nhold KeyC 1\nwait 40\nhold MouseLeft 15\nwait 10",
    );
    let world = server(&mut app);
    let c = world.resource::<Content>();
    let drill = c.default_item("defaria:drill").unwrap();
    let mut pack = ItemStack::one(c.default_item("defaria:battery_pack").unwrap());
    assert_eq!(portable::charge(c, &mut pack, 5000), 5000);
    assert_eq!(
        world
            .query::<&Inventory>()
            .single(world)
            .unwrap()
            .latest(drill)
            .unwrap()
            .data
            .wear,
        0
    );
    world
        .query::<&mut Worn>()
        .single_mut(world)
        .unwrap()
        .0
        .insert("backpack".into(), pack);
    run_more(&mut app, "wait 30");
    let charge = |world: &mut World| {
        let pack = &world.query::<&Worn>().single(world).unwrap().0["backpack"];
        Cell::read(world.resource::<Content>(), pack)
            .unwrap()
            .charge
    };
    assert_eq!(charge(server(&mut app)), 5000);
    run_more(&mut app, "hold MouseLeft 15\nwait 10");
    let world = server(&mut app);
    assert!(charge(world) < 5000);
    assert!(
        world
            .query::<&Inventory>()
            .single(world)
            .unwrap()
            .latest(drill)
            .unwrap()
            .data
            .wear
            > 0
    );
}

#[test]
fn eshara_shelter_canisters_and_bellows_preserve_breath() {
    use defaria_core::stats::Stats;
    let script = include_str!("../../../scenarios/eshara-shade.txt");
    let commands: Vec<_> = script
        .lines()
        .map(|line| line.split('#').next().unwrap().trim())
        .collect();
    let oxygen = |app: &mut App| {
        let world = server(app);
        world
            .query_filtered::<&Stats, With<Player>>()
            .single(world)
            .unwrap()
            .get("defaria:oxygen")
            .unwrap()
            .value
    };
    let start = commands
        .iter()
        .position(|line| *line == "stat oxygen 24")
        .unwrap();
    let (setup, measurements) = commands.split_at(start);
    let mut app = test_game(Script::parse(&setup.join("\n")).unwrap());
    run_more(&mut app, "");

    // Hazards accrue every half second and post once a second. Start just
    // after a stat tick so no sun drain carries over into the shade sample.
    let before = oxygen(&mut app);
    for _ in 0..120 {
        app.update();
        if oxygen(&mut app) < before {
            break;
        }
    }
    assert!(oxygen(&mut app) < before, "no oxygen drain in the sun");

    let mut parts = measurements.split(|line| *line == "stat oxygen");
    run_more(&mut app, &parts.next().unwrap().join("\n"));
    let mut samples = Vec::new();
    for step in parts {
        samples.push(oxygen(&mut app));
        if !step.is_empty() {
            run_more(&mut app, &step.join("\n"));
        }
    }
    let [sun, shade, night, first, second, refilled] = samples[..] else {
        panic!("{samples:?}")
    };
    assert!(
        (24. - sun - 4. * (0.139 + 0.417)).abs() < 0.001
            && (sun - shade - 4. * 0.139).abs() < 0.001
            && (shade - night - 4. * 0.139).abs() < 0.001,
        "{samples:?}"
    );
    assert!(
        (first - night - 25.).abs() < 1. && (second - first - 50.).abs() < 1.,
        "{samples:?}"
    );
    assert_eq!(refilled, 100.);
}

#[test]
fn portable_tools_require_the_whole_hit_cost() {
    use defaria_core::{inventory::ItemStack, portable, worn::Worn};
    let c = Content::load(defaria_core::content::MODS_DIR);
    for (name, cost) in [("defaria:drill", 80), ("defaria:chainsaw", 60)] {
        let item = c.default_item(name).unwrap();
        assert_eq!(portable::hit_cost(&c, Some(item), 0.1), cost);
        let mut worn = Worn::default();
        let mut pack = ItemStack::one(c.default_item("defaria:battery_pack").unwrap());
        portable::charge(&c, &mut pack, u64::from(cost - 1));
        worn.0.insert("backpack".into(), pack);
        assert!(!portable::spend(&c, &mut worn, cost));
        assert_eq!(portable::supply(&c, &worn).unwrap().1.charge, cost - 1);
        portable::charge(&c, worn.0.get_mut("backpack").unwrap(), 1);
        assert!(portable::spend(&c, &mut worn, cost));
        assert_eq!(portable::supply(&c, &worn).unwrap().1.charge, 0);
    }
}
