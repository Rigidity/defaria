//! Health through the whole game: falls hurt a survival player, the HUD
//! shows it, a fall too far kills them, and Respawn brings them back.

use bevy::prelude::*;
use defaria_client::{
    death::{DeathScreen, RespawnButton},
    stats_hud::StatBar,
    ui::Bar,
};
use defaria_core::{
    physics::Body,
    player::{LocalPlayer, Player, start_pose},
    stats::{MAX_HEALTH, Stats},
};
use defaria_server::stats::Dead;

use crate::headless::{Script, run_more, server, settle, test_game};

/// The server's player's health, and whether it's dead.
fn server_health(app: &mut App) -> (f32, bool) {
    let world = server(app);
    let mut players = world.query_filtered::<(&Stats, Has<Dead>), With<Player>>();
    let (stats, dead) = players.single(world).unwrap();
    (stats.health(), dead)
}

/// The local player's health, as the client was told.
fn client_health(app: &mut App) -> f32 {
    let mut players = app
        .world_mut()
        .query_filtered::<&Stats, With<LocalPlayer>>();
    players.single(app.world()).unwrap().health()
}

/// The health bar's fill, and whether it shows.
fn health_bar(app: &mut App) -> (f32, bool) {
    let mut bars = app
        .world_mut()
        .query::<(&StatBar, &Bar, &InheritedVisibility)>();
    let (_, bar, visible) = bars.single(app.world()).unwrap();
    (bar.fraction, visible.get())
}

fn death_screens(app: &mut App) -> usize {
    let mut screens = app.world_mut().query::<&DeathScreen>();
    screens.iter(app.world()).count()
}

/// Drops the player from `height` blocks above a stone platform in the
/// air (its top at y 101), in survival.
fn drop_from(app: &mut App, height: f32) {
    run_more(
        app,
        &format!(
            "camera 41.5 {} 41.5 0 0\nwait 240",
            101.0 + defaria_core::player::EYE_HEIGHT as f32 + height
        ),
    );
}

#[test]
fn falls_hurt_and_a_long_one_kills() {
    let mut app = test_game(Script::parse("camera 41.5 112.62 41.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 36 100 36 46 100 46 stone\nwait 2\nhold MouseLeft 1  # lock the cursor\nwait 1",
    );
    // In creative a fall doesn't hurt, and there's no bar.
    drop_from(&mut app, 30.0);
    assert_eq!(server_health(&mut app), (MAX_HEALTH, false));
    assert!(!health_bar(&mut app).1, "no bar in creative");

    run_more(&mut app, "hold KeyC 1\nwait 2");
    // Ten blocks: seven past the three that are safe, five each.
    drop_from(&mut app, 10.0);
    assert_eq!(server_health(&mut app), (MAX_HEALTH - 35.0, false));
    assert_eq!(client_health(&mut app), MAX_HEALTH - 35.0);
    let (fraction, shown) = health_bar(&mut app);
    assert!(shown);
    assert!((fraction - 0.65).abs() < 1e-6, "{fraction}");
    // Three is safe.
    drop_from(&mut app, 3.0);
    assert_eq!(server_health(&mut app).0, MAX_HEALTH - 35.0);

    // Too far: dead, and shown it.
    drop_from(&mut app, 30.0);
    assert_eq!(server_health(&mut app), (0.0, true));
    assert_eq!(death_screens(&mut app), 1);

    // Respawn: back where players start, whole.
    let at = {
        let mut buttons = app
            .world_mut()
            .query_filtered::<&UiGlobalTransform, With<RespawnButton>>();
        buttons.single(app.world()).unwrap().translation
    };
    run_more(
        &mut app,
        &format!("cursor {} {}\nwait 1\nhold MouseLeft 1\nwait 3", at.x, at.y),
    );
    assert_eq!(death_screens(&mut app), 0);
    assert_eq!(server_health(&mut app), (MAX_HEALTH, false));
    assert_eq!(client_health(&mut app), MAX_HEALTH);
    let (feet, _) = start_pose();
    let world = server(&mut app);
    let mut bodies = world.query_filtered::<&Body, With<Player>>();
    let body = bodies.single(world).unwrap();
    assert!(
        body.position.xz().distance(feet.xz()) < 1.0,
        "{} isn't where players start",
        body.position
    );
}
