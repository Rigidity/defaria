//! Where players start, through the whole game: on `fixture:rugged`,
//! whose start is under the sea, a new player joins, and a player who
//! dies respawns, on the nearest dry land, not on the seabed.

use bevy::{ecs::system::RunSystemOnce, math::DVec3, prelude::*};
use defaria_client::net::ToServer;
use defaria_core::{
    fluid::FluidView,
    game_mode::GameMode,
    net::ClientMessage,
    physics::Body,
    player::{Player, start_pose},
};
use defaria_server::{inventory::player::NewPlayerMode, spawn::Start, stats::Dead};

use crate::headless::{Script, run_more, server, settle, test_game};

/// The server's player's feet, whether it stands on the ground and
/// whether it's in a fluid, and the planet's start.
fn where_the_player_is(app: &mut App) -> (DVec3, bool, bool, Start) {
    let world = server(app);
    let start = *world.resource::<Start>();
    let mut players = world.query_filtered::<&Body, With<Player>>();
    let body = players.single(world).unwrap();
    let (feet, on_ground) = (body.position, body.on_ground);
    let wet = world
        .run_system_once(move |fluids: FluidView| {
            let at = feet.floor().as_ivec3();
            [at, at + IVec3::Y]
                .into_iter()
                .any(|pos| fluids.surface(pos).is_some())
        })
        .unwrap();
    (feet, on_ground, wet, start)
}

fn assert_on_dry_land(app: &mut App, when: &str) {
    let (feet, on_ground, wet, start) = where_the_player_is(app);
    let column = start_pose().0.floor().as_ivec3().xz();
    assert_ne!(
        start.feet.floor().as_ivec3().xz(),
        column,
        "rugged's start is under the sea"
    );
    assert!(
        feet.xz().distance(start.feet.xz()) < 1.0,
        "{when}: at {feet}, not the start at {}",
        start.feet
    );
    assert!(on_ground, "{when}: standing at {feet}");
    assert!(!wet, "{when}: in the water at {feet}");
}

#[test]
fn players_start_and_respawn_on_dry_land() {
    let mut app = test_game(Script::parse("planet fixture:rugged\nwait 2").unwrap());
    app.insert_resource(NewPlayerMode(GameMode::Survival));
    settle(&mut app);
    run_more(&mut app, "wait 120");
    assert_on_dry_land(&mut app, "joined");

    // Dead, then back where players start.
    run_more(&mut app, "health 0\nwait 2");
    let world = server(&mut app);
    let mut dead = world.query_filtered::<(), (With<Player>, With<Dead>)>();
    assert_eq!(dead.iter(world).count(), 1, "dead");
    app.world_mut()
        .write_message(ToServer(ClientMessage::Respawn));
    run_more(&mut app, "wait 120");
    assert_on_dry_land(&mut app, "respawned");
}
