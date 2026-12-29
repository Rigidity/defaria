//! The ship trial's manufacturing example and the supplies for a second launch.

use bevy::{ecs::system::RunSystemOnce, prelude::*};
use defaria_core::{
    content::Content, inventory::Inventory, machine::Slots, player::Player, quest::QuestLog,
    ship::trips, world::Voxels,
};
use defaria_server::{block_edit::Placed, block_entity::BlockEntities, ship::Ships};

use crate::headless::{Script, run_more, server, test_game};

#[test]
fn manufactured_parts_and_a_full_tank_for_the_round_trip() {
    let text = include_str!("../../../scenarios/expedition.txt");
    let mut app = test_game(Script::parse(text).unwrap());
    run_more(&mut app, "wait 2");
    let world = server(&mut app);
    let pilot = world
        .query_filtered::<Entity, With<Player>>()
        .single(world)
        .unwrap();
    let content = world.resource::<Content>();
    for (x, part) in [
        (56, "ship:thruster"),
        (57, "ship:thruster"),
        (58, "ship:launch_controller"),
    ] {
        check_delivery(world, IVec3::new(x, 70, 89), "output", part, 1);
    }
    let pack = world.get::<Inventory>(pilot).unwrap();
    for (id, count) in [
        ("ship:launch_pad", 16),
        ("ship:launch_controller", 1),
        ("defaria:roasted_blooms", 3),
    ] {
        assert!(
            pack.count(content.default_item(id).unwrap()) >= count,
            "{id}"
        );
    }
    world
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
        })
        .unwrap();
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
    let (start, end) = scene.split_once("fill 48 82 44").unwrap();
    let mut app = workshop(start);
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
    run_more(&mut app, &format!("fill 48 82 44{end}"));
    assert!(watching(&mut app));
    check_delivery(
        server(&mut app),
        IVec3::new(48, 81, 44),
        "items",
        "defaria:motor",
        2,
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
