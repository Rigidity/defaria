//! Stats through the whole game: falls hurt a survival player, the HUD
//! shows it, a fall too far kills them, and Respawn brings them back;
//! jumping makes them hungry, and food feeds them.

use bevy::prelude::*;
use defaria_client::{
    death::{DeathScreen, RespawnButton},
    hotbar_ui::StatsPod,
    stats_hud::StatBar,
    ui::Bar,
};
use defaria_core::{content::Content, game_mode::GameMode, inventory::Inventory};
use defaria_core::{
    physics::Body,
    player::{LocalPlayer, Player, start_pose},
    stats::Stats,
    testing::MAX_HEALTH,
};
use defaria_server::{inventory::player::NewPlayerMode, stats::Dead};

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

/// The health bar's fill, and whether its pod shows.
fn health_bar(app: &mut App) -> (f32, bool) {
    let world = app.world_mut();
    let shown = world
        .query_filtered::<&Node, With<StatsPod>>()
        .single(world)
        .unwrap()
        .display
        != Display::None;
    let mut bars = world.query::<(&Bar, &StatBar)>();
    let (bar, _) = (bars.iter(world))
        .find(|(_, stat)| stat.0 == defaria_core::stats::HEALTH)
        .unwrap();
    (bar.fraction, shown)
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
    let mut app = test_game(Script::parse("camera 41.5 112.56 41.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 36 100 36 46 100 46 stone\nwait 2\nhold MouseLeft 1  # lock the cursor\nwait 1",
    );
    // No bar in creative (where `camera` leaves the player flying).
    drop_from(&mut app, 30.0);
    assert_eq!(server_health(&mut app), (MAX_HEALTH, false));
    assert!(!health_bar(&mut app).1, "no bar in creative");

    run_more(&mut app, "hold KeyC 1\nwait 2");
    // Ten blocks: five past the five that are safe, three each.
    drop_from(&mut app, 10.0);
    assert_eq!(server_health(&mut app), (MAX_HEALTH - 15.0, false));
    assert_eq!(client_health(&mut app), MAX_HEALTH - 15.0);
    let (fraction, shown) = health_bar(&mut app);
    assert!(shown);
    assert!((fraction - 0.85).abs() < 1e-6, "{fraction}");
    // Five is safe.
    drop_from(&mut app, 5.0);
    assert_eq!(server_health(&mut app).0, MAX_HEALTH - 15.0);

    // Too far: dead, and shown it.
    drop_from(&mut app, 40.0);
    assert_eq!(server_health(&mut app), (0.0, true));
    assert_eq!(death_screens(&mut app), 1);

    // Respawn: on the ground where players start (far below where their
    // eyes start), whole, and still whole once they've landed.
    let at = {
        let mut buttons = app
            .world_mut()
            .query_filtered::<&UiGlobalTransform, With<RespawnButton>>();
        buttons.single(app.world()).unwrap().translation
    };
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 1\nhold MouseLeft 1\nwait 300",
            at.x, at.y
        ),
    );
    assert_eq!(death_screens(&mut app), 0);
    assert_eq!(server_health(&mut app), (MAX_HEALTH, false));
    assert_eq!(client_health(&mut app), MAX_HEALTH);
    let (start, _) = start_pose();
    let world = server(&mut app);
    let mut bodies = world.query_filtered::<&Body, With<Player>>();
    let body = bodies.single(world).unwrap();
    assert!(body.on_ground, "landed");
    assert!(
        body.position.xz().distance(start.xz()) < 1.0,
        "{} isn't where players start",
        body.position
    );
    assert!(
        body.position.y < start.y - 10.0,
        "{} is on the ground, well below where the start's eyes are",
        body.position
    );
}

/// A new player in survival starts on the ground where players start,
/// whole, not in the air above it.
#[test]
fn a_new_survival_player_starts_on_the_ground() {
    let mut app = test_game(Script::parse("wait 300").unwrap());
    // The integrated server takes it from the game as it starts.
    app.insert_resource(NewPlayerMode(GameMode::Survival));
    settle(&mut app);
    run_more(&mut app, "wait 300");
    assert_eq!(server_health(&mut app), (MAX_HEALTH, false));
    let (start, _) = start_pose();
    let world = server(&mut app);
    let mut players = world.query_filtered::<(&Body, &GameMode), With<Player>>();
    let (body, mode) = players.single(world).unwrap();
    assert_eq!(*mode, GameMode::Survival);
    assert!(body.on_ground, "landed");
    assert!(body.position.xz().distance(start.xz()) < 1.0);
    assert!(body.position.y < start.y - 10.0, "{}", body.position);
}

/// The test mods' hunger (`stats/`) through the whole game: jumping on a
/// platform in survival costs it, more than standing does, and the
/// client is told.
#[test]
fn jumping_makes_a_player_hungry() {
    let mut app = test_game(Script::parse("camera 41.5 102.56 41.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 36 100 36 46 100 46 stone\nwait 2\nhold MouseLeft 1  # lock the cursor\n\
         wait 1\nhold KeyC 1\nwait 60\nstat hunger 50\nwait 2",
    );
    let hunger = |app: &mut App| {
        let world = server(app);
        let mut players = world.query_filtered::<&Stats, With<Player>>();
        players
            .single(world)
            .unwrap()
            .get("fixture:hunger")
            .unwrap()
            .value
    };
    // Stats tick once a second, counted from when the server started, so
    // where the ticks fall depends on how long the world took to load.
    // Step to just after one, then half a second on, so each wait below
    // starts and ends about half a second from a tick: each holds a
    // known number of ticks, and none falls on its last frame, which the
    // client would only hear of the frame after.
    let start = hunger(&mut app);
    let mut steps = 0;
    while hunger(&mut app) == start {
        // Two frames a step: the one `wait` is read on, and the one waited.
        steps += 1;
        assert!(steps <= 35, "no stat tick in {steps} steps");
        run_more(&mut app, "wait 1");
    }
    run_more(&mut app, "wait 30");

    // Standing for two seconds: two ticks of 0.05.
    let before = hunger(&mut app);
    run_more(&mut app, "wait 120");
    let idle = before - hunger(&mut app);
    assert!((idle - 0.1).abs() < 1e-3, "standing: {idle}");
    // Jumping for two seconds, then a second more for the last jump's
    // tick: three ticks of standing, and 0.15 a jump.
    let before = hunger(&mut app);
    run_more(&mut app, "hold Space 120\nwait 60");
    let jumps = (before - hunger(&mut app) - 0.15) / 0.15;
    // At least two jumps, each counted once: about four in two seconds,
    // not one a step.
    assert!((2.0 - 1e-2..=6.0 + 1e-2).contains(&jumps), "jumps: {jumps}");
    assert!((jumps - jumps.round()).abs() < 1e-2, "jumps: {jumps}");
    let mut players = app
        .world_mut()
        .query_filtered::<&Stats, With<LocalPlayer>>();
    let told = players.single(app.world()).unwrap().get("fixture:hunger");
    assert_eq!(told.map(|stat| stat.value), Some(hunger(&mut app)));
}

/// Food through the whole game: holding right click with a ration in hand
/// (the test mods') eats one after its time and feeds hunger; a quick
/// click eats nothing.
#[test]
fn holding_right_click_eats() {
    let mut app = test_game(Script::parse("camera 41.5 102.56 41.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 36 100 36 46 100 46 stone\nwait 2\nhold MouseLeft 1  # lock the cursor\n\
         wait 1\nhold KeyC 1\nwait 60\ngive ration 3\nhotbar 2 ration\nstat hunger 50\nwait 2",
    );
    let fed = |app: &mut App| {
        let world = server(app);
        let mut players = world.query_filtered::<(&Stats, &Inventory), With<Player>>();
        let (stats, inventory) = players.single(world).unwrap();
        let content = world.resource::<Content>();
        let ration = content.default_item("fixture:ration").unwrap();
        let hunger = stats.get("fixture:hunger").unwrap().value;
        (hunger, inventory.count(ration))
    };
    let (hunger, rations) = fed(&mut app);
    assert!(hunger > 49.0, "{hunger}");
    assert_eq!(rations, 3);
    // A quick click: not eaten.
    run_more(&mut app, "hold MouseRight 10\nwait 120");
    assert_eq!(fed(&mut app).1, 3);
    let eaten = |app: &App| {
        (app.world().resource::<defaria_client::sound::SoundLog>()).count("fixture:eat")
    };
    assert_eq!(eaten(&app), 0);
    // Held past the ration's 1.5 seconds: one eaten, 30 back.
    run_more(&mut app, "hold MouseRight 110\nwait 10");
    let (now, rations) = fed(&mut app);
    assert_eq!(rations, 2);
    assert!((now - (hunger + 30.0)).abs() < 0.5, "{hunger} to {now}");
    assert_eq!(eaten(&app), 1, "eating sounds");
}

#[test]
fn shallow_oil_pauses_healing_until_the_recovery_bar_fills() {
    let mut app = test_game(Script::parse("camera 35.5 122.56 41.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 32 120 38 42 125 44 stone\nfill 33 121 39 41 126 43 air\n\
        fill 38 121 39 41 121 43 stone\nfill 33 121 39 37 121 43 oil\nwait 4\n\
        hold MouseLeft 1\nwait 2\nhold KeyC 1\nhealth 60\nwait 600",
    );
    let recovery = |app: &mut App| {
        let world = app.world_mut();
        world
            .query::<(&StatBar, &Bar)>()
            .iter(world)
            .find(|(id, _)| id.0 == "fixture:recovery")
            .unwrap()
            .1
            .fraction
    };
    assert_eq!(client_health(&mut app), 60.);
    assert_eq!(recovery(&mut app), 0.);
    // Direct healing still works. Only natural regeneration pauses.
    run_more(&mut app, "health 65\nwait 120");
    assert_eq!(client_health(&mut app), 65.);
    run_more(&mut app, "command tp 39.5 123.65 41.5\nwait 300");
    assert_eq!(client_health(&mut app), 65.);
    assert!((0.4..=0.6).contains(&recovery(&mut app)));
    run_more(&mut app, "wait 450");
    assert_eq!(recovery(&mut app), 1.);
    assert!(client_health(&mut app) > 65.);
}

#[test]
fn a_cold_walk_is_predicted_at_the_servers_speed_until_warm() {
    use defaria_client::prediction::Prediction;
    let mut app = test_game(Script::parse("camera 35.5 122.56 41.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 32 120 15 42 120 44 stone\nfill 32 121 15 42 125 44 air\nwait 3\nhold MouseLeft 1\nwait 2\nhold KeyC 1\nwait 30",
    );
    let walk = |app: &mut App| {
        run_more(app, "press KeyW\nwait 40");
        let corrections = app.world().resource::<Prediction>().corrections;
        run_more(app, "wait 26");
        assert_eq!(
            app.world().resource::<Prediction>().corrections,
            corrections
        );
        let world = app.world_mut();
        let predicted = world
            .query_filtered::<&Body, With<LocalPlayer>>()
            .single(world)
            .unwrap()
            .velocity
            .z;
        let world = server(app);
        let actual = world
            .query_filtered::<&Body, With<Player>>()
            .single(world)
            .unwrap()
            .velocity
            .z;
        assert!((predicted - actual).abs() < 0.01);
        run_more(app, "release KeyW\nwait 30");
        -actual
    };
    let normal = walk(&mut app);
    run_more(&mut app, "stat warmth 0\nwait 5");
    let cold = walk(&mut app);
    assert!((cold / normal - 0.9).abs() < 0.005, "{cold} vs {normal}");
    run_more(&mut app, "wait 330");
    assert!((walk(&mut app) - normal).abs() < 0.01);
}
