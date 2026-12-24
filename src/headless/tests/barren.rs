//! The trial barren planet (`assets/trial-mods/`) through the whole game:
//! its air runs out about four times as fast in the midday sun as in the
//! shade or at night, a player without any dies, its hollows and canisters
//! give some back, and home fills it.

use bevy::{math::DVec3, prelude::*};
use defaria_client::death::DeathScreen;
use defaria_core::{
    content::Content,
    game_mode::GameMode,
    player::{EYE_HEIGHT, Player, start_pose},
    stats::Stats,
};
use defaria_server::{inventory::player::NewPlayerMode, stats::Dead, streaming::WorldSource};

use crate::headless::{Script, run_more, server, server_world, settle, test_game};

const AIR: &str = "barren:air";
/// Minutes a full player's air lasts in the hottest hours in the open, and
/// anywhere else.
const NOON_MINUTES: f32 = 3.0;
const SHADE_MINUTES: f32 = 12.0;

/// A survival player standing at the barren planet's start, the cursor
/// locked, with the world loaded.
fn on_the_barren_planet() -> App {
    let mut app =
        test_game(Script::parse("mods trial-mods\nplanet barren:barren\nwait 2").unwrap());
    app.insert_resource(NewPlayerMode(GameMode::Survival));
    settle(&mut app);
    run_more(&mut app, "hold MouseLeft 1\nwait 120");
    app
}

fn stats(app: &mut App) -> Stats {
    let world = server(app);
    let mut players = world.query_filtered::<&Stats, With<Player>>();
    players.single(world).unwrap().clone()
}

fn air(app: &mut App) -> f32 {
    stats(app).get(AIR).unwrap().value
}

/// How many minutes a full player's air would last at the rate it's going
/// now, measured over 20 seconds.
fn minutes_of_air(app: &mut App) -> f32 {
    // Light and the time settle first.
    run_more(app, "wait 60\nstat barren:air 100\nwait 2");
    let before = air(app);
    run_more(app, "wait 1200");
    let lost = before - air(app);
    assert!(lost > 0.0, "air runs out here");
    100.0 / (lost / 20.0) / 60.0
}

/// Stats change once a second, so 20 seconds' loss is out by up to a
/// twentieth.
fn assert_about(minutes: f32, expected: f32, place: &str) {
    assert!(
        (minutes / expected - 1.0).abs() < 0.07,
        "{place}: {minutes} minutes of air, not {expected}"
    );
}

#[test]
fn shade_and_night_last_much_longer_than_the_midday_sun() {
    let mut app = on_the_barren_planet();
    run_more(&mut app, "time set noon");
    let noon = minutes_of_air(&mut app);
    assert_about(noon, NOON_MINUTES, "noon");

    run_more(&mut app, "time set midnight");
    let night = minutes_of_air(&mut app);
    assert_about(night, SHADE_MINUTES, "midnight");

    // A single block overhead is shade.
    let world = server(&mut app);
    let mut players = world.query_filtered::<&defaria_core::physics::Body, With<Player>>();
    let head = players.single(world).unwrap().position.floor().as_ivec3() + IVec3::Y * 3;
    let IVec3 { x, y, z } = head;
    run_more(
        &mut app,
        &format!("time set noon\nfill {x} {y} {z} {x} {y} {z} defaria:stone"),
    );
    let shade = minutes_of_air(&mut app);
    assert_about(shade, SHADE_MINUTES, "shade at noon");
}

#[test]
fn a_player_with_no_air_is_hurt_and_dies() {
    let mut app = on_the_barren_planet();
    run_more(&mut app, "time set noon\nstat barren:air 1\nwait 480");
    let now = stats(&mut app);
    assert_eq!(now.get(AIR).unwrap().value, 0.0);
    assert!(now.health() < 100.0, "hurt: {}", now.health());
    run_more(&mut app, "health 3\nwait 180");
    let world = server(&mut app);
    let mut dead = world.query_filtered::<(), (With<Player>, With<Dead>)>();
    assert_eq!(dead.iter(world).count(), 1, "dead");
    let mut screens = app.world_mut().query::<&DeathScreen>();
    assert_eq!(screens.iter(app.world()).count(), 1);
}

#[test]
fn home_fills_air_again() {
    let mut app = on_the_barren_planet();
    run_more(&mut app, "stat barren:air 10\nplanet defaria:home\nwait 10");
    settle(&mut app);
    let planet = |app: &App| {
        let content = server_world(app).resource::<Content>();
        content.planet().unwrap().id.clone()
    };
    assert_eq!(planet(&app), "defaria:home");
    // Ten seconds fill an empty player, day or night, indoors or out.
    run_more(&mut app, "time set midnight\nstat barren:air 0\nwait 300");
    let halfway = air(&mut app);
    assert!((35.0..=65.0).contains(&halfway), "{halfway}");
    run_more(&mut app, "wait 360");
    assert_eq!(air(&mut app), 100.0);
}

#[test]
fn canisters_refill_air() {
    let mut app = on_the_barren_planet();
    run_more(&mut app, "time set midnight");
    for (item, gives) in [("weak_canister", 25.0), ("canister", 50.0)] {
        run_more(
            &mut app,
            &format!(
                "give barren:{item} 1\nhotbar 1 barren:{item}\nstat barren:air 20\nwait 2\n\
                 hold MouseRight 80\nwait 10"
            ),
        );
        let gained = air(&mut app) - 20.0;
        assert!((gained - gives).abs() < 0.5, "{item}: {gained}");
    }
}

/// The hollow nearest the start is shade at noon, and its air plants fill
/// a player who stands in them.
#[test]
fn a_hollow_near_the_start_has_shade_and_air() {
    let mut app = on_the_barren_planet();
    let start = start_pose().0.floor().as_ivec3().xz();
    let world = server(&mut app);
    let terrain = world.resource::<WorldSource>().terrain.clone().unwrap();
    let hollow = (terrain.structures(start - 600, start + 600).into_iter())
        .min_by_key(|hollow| (hollow.min + hollow.size / 2).xz().distance_squared(start))
        .unwrap();
    let plant = (world.resource::<Content>())
        .default_state("barren:air_plant")
        .unwrap();
    let plants: Vec<IVec3> = (hollow.blocks())
        .filter(|&(_, state)| state == plant)
        .map(|(pos, _)| pos)
        .collect();
    assert!(plants.len() >= 4, "{plants:?}");
    // On the floor by the door, away from the plants.
    let floor = hollow.min
        + hollow
            .structure
            .turned_pos(IVec3::new(5, 1, 6), hollow.turns);

    let stand = |app: &mut App, at: IVec3| {
        let eyes = at.as_dvec3() + DVec3::new(0.5, EYE_HEIGHT + 0.05, 0.5);
        run_more(
            app,
            &format!("camera {} {} {} 0 0\nwait 10", eyes.x, eyes.y, eyes.z),
        );
        settle(app);
        // Down onto the floor, if it's still flying.
        run_more(app, "wait 60");
    };
    run_more(&mut app, "time set noon");
    stand(&mut app, floor);
    let shade = minutes_of_air(&mut app);
    assert_about(shade, SHADE_MINUTES, "a hollow at noon");

    stand(&mut app, plants[0]);
    run_more(&mut app, "stat barren:air 20\nwait 600");
    let filled = air(&mut app);
    assert!((70.0..=88.0).contains(&filled), "{filled}");
}
