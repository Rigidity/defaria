//! Dropped items through the whole game: Q throws one of the item in
//! hand, walking onto it leaves it lying (the test mods' player has no
//! `pickup`; one with it collects it), and right clicking it picks it up
//! again (rather than placing the block in hand); the `drop` command puts
//! one in the world for the client to draw.

use bevy::{ecs::system::RunSystemOnce, math::DVec3, prelude::*};
use defaria_client::replication::Replica;
use defaria_core::player::EYE_HEIGHT;
use defaria_core::{
    content::{Content, PickupRules, block, fixture},
    inventory::{Inventory, ItemStack},
    player::{LocalPlayer, Player},
    replication::Kind,
    world::Voxels,
};
use defaria_server::dropped_item::{DroppedItem, drop_item};

use crate::headless::{Script, run_more, server, settle, test_game, test_multiplayer};

/// How many times the sound `id` has played on the client.
fn played(app: &App, id: &str) -> usize {
    app.world()
        .resource::<defaria_client::sound::SoundLog>()
        .count(id)
}

/// What the player carries of `item`, on the server.
fn carried(app: &mut App, item: defaria_core::content::ItemState) -> u32 {
    let world = server(app);
    let mut players = world.query_filtered::<&Inventory, With<Player>>();
    players.single(world).unwrap().count(item)
}

/// Every dropped item on the server: where it is, and how many.
fn dropped(app: &mut App) -> Vec<(Vec3, u32)> {
    let world = server(app);
    world
        .query::<(&Transform, &DroppedItem)>()
        .iter(world)
        .map(|(transform, item)| (transform.translation, item.stack.count))
        .collect()
}

/// On a stone floor at y 45, the camera above it.
const SETUP: &str = "\
camera 8.5 47.56 8.5 0 0
settle
fill 0 45 0 16 45 16 stone
fill 0 46 0 16 52 16 air
wait 2
";

/// Q throws one lamp out in front; it lands a way off. Standing on it
/// leaves it lying; right clicking it from beside it picks it up, and
/// places no lamp (the one in hand) in its place.
#[test]
fn a_thrown_item_lands_and_is_picked_up_again() {
    let lamp = fixture().default_item("fixture:lamp").unwrap();
    let mut app = test_game(Script::parse(SETUP).unwrap());
    settle(&mut app);
    // Locking the cursor now, looking level at nothing, mines nothing.
    run_more(&mut app, "hold MouseLeft 1\nwait 2\nhotbar 1 lamp\nwait 2");
    let had = carried(&mut app, lamp);
    assert!(had > 0, "the kit has lamps");
    run_more(&mut app, "hold KeyQ 1\nwait 120");
    assert_eq!(carried(&mut app, lamp), had - 1);
    assert_eq!(played(&app, "fixture:drop"), 1, "throwing sounds");
    assert_eq!(played(&app, "fixture:pickup"), 0);
    let [(at, 1)] = dropped(&mut app)[..] else {
        panic!("one lamp lying: {:?}", dropped(&mut app));
    };
    assert!((at.y - 46.0).abs() < 1e-3, "on the floor: {at}");
    assert!(at.z < 8.0 - 1.5, "thrown north, out of reach: {at}");

    // The client draws it.
    let world = app.world_mut();
    let replicas: Vec<Kind> = world
        .query::<&Replica>()
        .iter(world)
        .map(|replica| replica.kind)
        .collect();
    assert!(replicas.contains(&Kind::Item(lamp)), "{replicas:?}");

    run_more(
        &mut app,
        &format!(
            "camera {} {} {} 0 0\nwait 10",
            at.x,
            at.y + EYE_HEIGHT as f32,
            at.z
        ),
    );
    assert_eq!(
        carried(&mut app, lamp),
        had - 1,
        "walking onto it isn't picking it up"
    );
    assert_eq!(dropped(&mut app).len(), 1);

    let rolled_back = |app: &App| {
        let edits = app
            .world()
            .resource::<defaria_client::edit_prediction::PredictedEdits>();
        (edits.pending(), edits.rolled_back)
    };
    let before = rolled_back(&app);
    // From a block and a half south, looking down at it.
    let pitch = (EYE_HEIGHT as f32 - 0.12).atan2(1.5).to_degrees();
    run_more(
        &mut app,
        &format!(
            "camera {} {} {} 0 -{pitch}\nwait 5\nhold MouseRight 1\nwait 5",
            at.x,
            at.y + EYE_HEIGHT as f32,
            at.z + 1.5
        ),
    );
    assert_eq!(carried(&mut app, lamp), had, "picked up");
    assert_eq!(played(&app, "fixture:pickup"), 1, "picking up sounds");
    let floor_top = at.floor().as_ivec3();
    let placed = app
        .world_mut()
        .run_system_cached_with(
            |In(pos): In<IVec3>, voxels: defaria_core::world::Voxels| voxels.get(pos),
            floor_top,
        )
        .unwrap();
    assert_eq!(
        placed,
        Some(defaria_core::content::BlockState::AIR),
        "no lamp placed"
    );
    assert_eq!(rolled_back(&app), before, "nor predicted and taken back");
    assert!(dropped(&mut app).is_empty());
    let world = app.world_mut();
    assert_eq!(world.query::<&Replica>().iter(world).count(), 0, "gone");
}

/// Ctrl+Q throws the whole stack in hand.
#[test]
fn ctrl_q_throws_the_stack() {
    let lamp = fixture().default_item("fixture:lamp").unwrap();
    let mut app = test_game(Script::parse(SETUP).unwrap());
    settle(&mut app);
    run_more(&mut app, "hotbar 1 lamp\nwait 2");
    let had = carried(&mut app, lamp);
    run_more(
        &mut app,
        "press ControlLeft\nhold KeyQ 1\nrelease ControlLeft\nwait 5",
    );
    assert_eq!(carried(&mut app, lamp), 0);
    let counts: Vec<u32> = dropped(&mut app).iter().map(|(_, count)| *count).collect();
    assert_eq!(counts, [had]);
}

/// Where the player's rules say so, walking near an item collects it: the
/// server gives it to the first of two clients to come near, whose
/// inventory shows it, and both see it gone.
#[test]
fn walking_near_an_item_collects_it_in_multiplayer() {
    let lamp = fixture().default_item("fixture:lamp").unwrap();
    let mut game = test_multiplayer(2);
    game.settle();
    let mut content = game.server.world_mut().resource_mut::<Content>();
    content.players.get_mut("fixture:human").unwrap().pickup = Some(PickupRules {
        reach: 1.5,
        delay: 1.0,
    });
    // Each at an end of a floor in the sky, the lamps in the middle.
    game.server
        .world_mut()
        .run_system_once(move |mut voxels: Voxels, mut commands: Commands| {
            for x in 56..73 {
                for z in 84..93 {
                    voxels.set(IVec3::new(x, 65, z), block("stone"));
                }
            }
            let at = DVec3::new(64.5, 66.0, 88.5);
            drop_item(&mut commands, ItemStack::new(lamp, 3), at, DVec3::ZERO);
        })
        .unwrap();
    game.run(0, "camera 60.5 67.56 88.5 0 0\nwait 2\nsettle");
    game.run(1, "camera 68.5 67.56 88.5 0 0\nwait 2\nsettle");
    game.settle();
    let carried = |app: &mut App| {
        let world = app.world_mut();
        let mut own = world.query_filtered::<&Inventory, With<LocalPlayer>>();
        own.single(world).unwrap().count(lamp)
    };
    let seen = |app: &mut App| {
        let world = app.world_mut();
        let mut views = world.query::<&Replica>();
        (views.iter(world))
            .filter(|replica| replica.kind == Kind::Item(lamp))
            .count()
    };
    let before = [0, 1].map(|client| carried(&mut game.clients[client]));
    assert_eq!([0, 1].map(|client| seen(&mut game.clients[client])), [1, 1]);
    game.run(1, "camera 65.5 67.56 88.5 0 0\nwait 20");
    let after = [0, 1].map(|client| carried(&mut game.clients[client]));
    assert_eq!(after, [before[0], before[1] + 3]);
    assert_eq!([0, 1].map(|client| seen(&mut game.clients[client])), [0, 0]);
}
