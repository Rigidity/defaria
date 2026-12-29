//! The ship trial's manufacturing example and the supplies for a second launch.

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
use defaria_server::{block_edit::Placed, block_entity::BlockEntities, ship::Ships};

use crate::headless::{Script, run_more, server, test_game};

#[test]
fn manufactured_parts_and_a_full_tank_for_the_round_trip() {
    let text = include_str!("../../../scenarios/expedition.txt");
    let (setup, launch) = text.split_at(text.find("# Launch with").unwrap());
    let mut app = test_game(Script::parse(setup).unwrap());
    run_more(&mut app, "wait 2");
    let world = server(&mut app);
    let pilot = world
        .query_filtered::<Entity, With<Player>>()
        .single(world)
        .unwrap();
    for (x, part) in [
        (56, "ship:thruster"),
        (57, "ship:thruster"),
        (58, "ship:launch_controller"),
    ] {
        check_delivery(world, IVec3::new(x, 70, 89), "output", part, 1);
    }
    check_return_kit(world, pilot);
    let spent = world
        .run_system_once(move |content: Res<Content>, ships: Ships| {
            let report = ships.report(&content, IVec3::new(65, 70, 92), pilot);
            assert_eq!(report.problems, []);
            let stats = report.stats.unwrap();
            assert_eq!(stats.fuel, 16.0);
            let near = trips(&content, &stats)
                .into_iter()
                .find(|trip| trip.to.id == "ship:near")
                .unwrap();
            assert_eq!((near.short, near.over, near.back), (None, None, None));
            fuel_litres(near.fuel)
        })
        .unwrap();

    run_more(&mut app, launch);
    wait_for_near_world(&mut app);
    let world = server(&mut app);
    assert_eq!(
        world.resource::<Content>().planet().unwrap().id,
        "ship:near"
    );
    let pilot = world
        .query_filtered::<Entity, With<Player>>()
        .single(world)
        .unwrap();
    check_return_kit(world, pilot);
    let tanks = world.query::<&Tanks>().single(world).unwrap();
    assert!(spent > 0 && spent < 16_000);
    assert_eq!(tanks.total("ship:rocket_fuel"), 16_000 - spent);
}

fn check_return_kit(world: &World, pilot: Entity) {
    assert_eq!(world.get::<GameMode>(pilot), Some(&GameMode::Survival));
    let content = world.resource::<Content>();
    let pack = world.get::<Inventory>(pilot).unwrap();
    for (id, count) in [
        ("ship:launch_pad", 16),
        ("ship:launch_controller", 1),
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
fn the_first_launch_site_does_not_count_as_spares() {
    let mut app = test_game(
        Script::parse(
            "mods trial-mods\ngive ship:launch_pad 16\ngive ship:launch_controller 1\nwait 5",
        )
        .unwrap(),
    );
    run_more(&mut app, "");
    let world = server(&mut app);
    let player = world
        .query_filtered::<Entity, With<Player>>()
        .single(world)
        .unwrap();
    let content = world.resource::<Content>();
    let pad = content.default_state("ship:launch_pad").unwrap();
    let controls = content.default_state("ship:launch_controller").unwrap();
    // Spend the entire first set and report its placements to the quest system.
    *world.get_mut::<Inventory>(player).unwrap() = Inventory::new();
    for i in 0..16 {
        world.write_message(Placed {
            player,
            pos: IVec3::new(62 + i % 4, 70, 88 + i / 4),
            block: pad,
        });
    }
    world.write_message(Placed {
        player,
        pos: IVec3::new(65, 70, 92),
        block: controls,
    });
    run_more(&mut app, "give roasted_blooms 1\nwait 5");
    let log = server(&mut app).get::<QuestLog>(player).unwrap();
    assert!(log.done.contains("ship:01_pad"), "{log:?}");
    assert!(!log.done.contains("ship:04_return"), "{log:?}");
    run_more(
        &mut app,
        "give ship:launch_pad 16\ngive ship:launch_controller 1\nwait 5",
    );
    assert!(
        server(&mut app)
            .get::<QuestLog>(player)
            .unwrap()
            .done
            .contains("ship:04_return")
    );
}

// Keep checks of the trial's supply chain here with its other examples.
// The engine's own tests use the frozen fixtures.
fn workshop(scene: &str) -> App {
    let mut app = test_game(Script::parse(&format!("mods trial-mods\n{scene}")).unwrap());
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
fn observing_a_batch_needs_both_connections() {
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
    let watching = |app: &mut App| {
        let world = server(app);
        world
            .query_filtered::<&QuestLog, With<Player>>()
            .single(world)
            .unwrap()
            .done
            .contains("defaria:07_line")
    };
    check_delivery(
        server(&mut app),
        IVec3::new(48, 83, 44),
        "output",
        "defaria:motor",
        1,
    );
    assert!(!watching(&mut app));
    // With only the output connected, the second motor still doesn't count.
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
    assert!(!watching(&mut app));

    // A fully connected line outside the observer's range.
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
    assert!(!watching(&mut app));
    run_more(
        &mut app,
        "camera 48.5 82.6 49 0 -8\nput 48 83 44 feed 1 alloy_plate\nwait 320",
    );
    assert!(watching(&mut app));
    check_delivery(
        server(&mut app),
        IVec3::new(48, 81, 44),
        "items",
        "defaria:motor",
        4,
    );
}

#[test]
fn a_watered_bed_replaces_the_harvest_and_supplies_the_workshop() {
    let scene = include_str!("../../../scenarios/growing-beds.txt");
    let (start, _) = scene.split_once("# Clear a harvested flower").unwrap();
    let mut app = workshop(start);
    let rows = |app: &mut App| {
        server(app)
            .run_system_once(|voxels: Voxels| {
                let crop = |x, z| voxels.get(IVec3::new(x, 81, z)).unwrap();
                assert!(crop(45, 48).is_air() && crop(48, 44).is_air());
                [(45, 44), (49, 44), (45, 46), (49, 46)]
                    .iter()
                    .all(|&(x, z)| !crop(x, z).is_air() && crop(x, z) == crop(x + 1, z))
            })
            .unwrap()
    };
    // Several chances for the random tick. Check the bare and dry
    // ground both before and after harvesting the yellow flower.
    for harvest in [false, true] {
        if harvest {
            run_more(&mut app, "fill 45 81 44 45 81 44 air\nwait 2");
        }
        for _ in 0..8 {
            if rows(&mut app) {
                break;
            }
            run_more(
                &mut app,
                "random-ticks 512\nwait 120\nrandom-ticks 1\nwait 2",
            );
        }
        assert!(rows(&mut app), "beds did not fill after harvest={harvest}");
    }
    run_more(&mut app, "wait 150");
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

/// The stocked scene places a cabin and pad. A survival player also
/// needs to discover and make both sets of hardware from the workshop.
#[test]
fn hand_recipes_cover_both_launch_sites_and_the_cabin() {
    use defaria_core::{
        crafting::plan_known,
        recipe_knowledge::{Known, known_recipes},
    };
    use std::collections::BTreeMap;

    let mut app = workshop("wait 2");
    let content = server(&mut app).resource::<Content>();
    let item = |id| content.default_item(id).unwrap();
    let mut stock = BTreeMap::from([
        (item("defaria:alloy_plate"), 22),
        (item("defaria:smooth_stone"), 8),
        (item("defaria:planks"), 3),
        (item("defaria:machine_casing"), 1),
        (item("defaria:motor"), 1),
        (item("defaria:pipe"), 2),
        (item("defaria:circuit"), 1),
        (item("defaria:glass"), 2),
        (item("defaria:ribbon_grass"), 4),
    ]);
    let known = known_recipes(content, &stock.keys().copied().collect(), &default());
    for (id, batches, per_batch) in [
        ("ship:launch_pad", 8, 4),
        ("ship:ship_seat", 1, 1),
        ("ship:life_support", 1, 1),
        ("ship:fuel_mixer", 1, 1),
    ] {
        let plan = plan_known(
            content,
            &stock,
            content.recipe(id).unwrap(),
            batches,
            Known::Only(&known),
        );
        assert_eq!(plan.units, batches, "{id}");
        let outputs: Vec<_> = plan
            .steps
            .iter()
            .filter(|s| s.last)
            .flat_map(|s| s.outputs.iter().copied())
            .collect();
        assert_eq!(
            outputs,
            vec![(item(id), per_batch); batches as usize],
            "{id}"
        );
        for (ingredient, n) in plan.taken() {
            *stock.get_mut(&ingredient).unwrap() -= n;
        }
    }
    assert!(stock.values().all(|&left| left == 0));
}

#[test]
fn a_harvest_still_teaches_dye_and_paste_alongside_food() {
    use defaria_core::recipe_knowledge::known_recipes;
    let mut app = workshop("wait 2");
    let content = server(&mut app).resource::<Content>();
    let flower = content
        .item("defaria:cinderbloom")
        .unwrap()
        .state(&[("color", "defaria:colors/yellow")])
        .unwrap();
    let duskbell = content.default_item("defaria:duskbell").unwrap();
    let known = known_recipes(content, &[flower, duskbell].into(), &default());
    for id in [
        "defaria:dye/bloom[color=defaria:colors/yellow]",
        "defaria:dye/duskbell",
        "defaria:glow_paste",
        "defaria:roasted_blooms",
    ] {
        assert!(known.contains(id), "{id}");
    }
    // The press also needs Luma wire.
    let circuit = "defaria:press_glow_circuit";
    assert!(!known.contains(circuit));
    let wire = content.default_item("defaria:wire").unwrap();
    assert!(known_recipes(content, &[wire, duskbell].into(), &default()).contains(circuit));
}

fn wait_for_near_world(app: &mut App) {
    for _ in 0..1500 {
        if app.world().resource::<Content>().planet().unwrap().id == "ship:near" {
            run_more(app, "wait 10\nsettle");
            return;
        }
        app.update();
    }
    panic!("did not reach Near World");
}

#[test]
fn stalled_quarries_restart_even_when_the_planet_clock_skips_ticks() {
    let mut app = workshop("wait 5");
    run_more(&mut app, "command planet ship:near\nwait 3");
    wait_for_near_world(&mut app);
    // A second planet copies the clock once a frame. At 125 ms a
    // frame it sees just two of the five possible tick residues.
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        std::time::Duration::from_millis(125),
    ));
    let mut setup = String::from(
        "camera 48 86 51 0 -40\nsettle\nfill 37 78 41 58 85 47 air\nfill 37 78 41 58 78 47 planks\n",
    );
    let mut start = String::new();
    let positions = [40, 44, 48, 52, 56];
    for x in positions {
        let wire = x - 1;
        let generator = x - 2;
        setup.push_str(&format!(
            "fill {x} 79 44 {x} 80 44 stone\n\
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
                    (79..=80)
                        .filter(|&y| !voxels.get(IVec3::new(x, y, 44)).unwrap().is_air())
                        .count()
                })
            })
            .unwrap()
    };
    assert_eq!(remaining(&mut app), [2; 5]);
    run_more(&mut app, &format!("{start}wait 60"));
    assert_eq!(remaining(&mut app), [0; 5]);
}
