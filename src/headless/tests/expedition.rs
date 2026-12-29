//! The ship trial's manufacturing example and the supplies for a second launch.

use bevy::{ecs::system::RunSystemOnce, prelude::*};
use defaria_core::{
    content::Content, inventory::Inventory, machine::Slots, player::Player, quest::QuestLog,
    ship::trips,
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
        let press = world
            .resource::<BlockEntities>()
            .get(IVec3::new(x, 70, 89))
            .unwrap();
        let output = world
            .get::<Slots>(press)
            .unwrap()
            .0
            .iter()
            .find(|g| g.name == "output")
            .unwrap();
        let stack = output.slots[0].as_ref().unwrap();
        assert_eq!(stack.item, content.default_item(part).unwrap());
        assert_eq!(stack.count, 1);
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
