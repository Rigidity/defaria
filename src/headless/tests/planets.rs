//! A world of several planets through the whole game: the player sent
//! between the test mods' planets, each streamed and saved apart, the
//! client dropping one planet for the next, a planet with nobody on it
//! stopping, one with chunk loaders starting with the world, and machines
//! on a planet that stopped catching up when it's back.

use bevy::prelude::*;
use defaria_core::{
    content::{Content, ItemState},
    day::WorldTime,
    identity::PlayerId,
    inventory::ItemStack,
    machine::{EnergyBuffer, Slots},
    physics::Body,
    save::{DataFolder, WorldFolder, open_planet, planet_folder},
    testing::temp_folder,
    world::ChunkMap,
};
use defaria_server::{block_entity::BlockEntities, save::player as file, server::Connection};

use crate::{
    IntegratedServer,
    headless::{Script, run_more, server, server_world, settle, test_game},
    planets::IDLE_SECONDS,
};

const HOME: &str = "fixture:home";
const MASSES: &str = "fixture:masses";

/// The test game, playing the world in `folder`, as the player whose key
/// is in the data folder beside it.
fn game(folder: &std::path::Path) -> App {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    app.insert_resource(WorldFolder(folder.to_path_buf()))
        .insert_resource(DataFolder(folder.with_extension("data")));
    settle(&mut app);
    app
}

/// The planets running, the one the world starts on first.
fn running(app: &App) -> Vec<String> {
    let server = app.world().non_send::<IntegratedServer>();
    let planets = server.planets().unwrap();
    planets.running().map(str::to_owned).collect()
}

/// The planet the local player's server app plays.
fn planet_of_player(app: &App) -> String {
    let content = server_world(app).resource::<Content>();
    content.planet().unwrap().id.clone()
}

/// Whether `planet`'s app has a player on it.
fn has_player(app: &App, planet: &str) -> bool {
    let server = app.world().non_send::<IntegratedServer>();
    let Some(app) = server.planets().unwrap().app(planet) else {
        return false;
    };
    let world = app.world();
    let mut players = world.try_query::<&Connection>().unwrap();
    players.iter(world).next().is_some()
}

/// Sends the local player to `planet` and waits for its world around them.
fn go(app: &mut App, planet: &str) {
    run_more(app, &format!("wait 1\nplanet {planet}\nwait 5\nsettle"));
    assert_eq!(planet_of_player(app), planet);
}

/// Every chunk the client has is one the server sent it on the planet it's
/// on: none is left from the planet before.
fn client_has_only_this_planet(app: &mut App) {
    let sent = {
        let world = server(app);
        let mut connections = world.query::<&Connection>();
        connections.single(world).unwrap().chunks_sent()
    };
    let client = app.world().resource::<ChunkMap>().len();
    assert!(sent > 0);
    assert_eq!(client, sent, "the client's chunks are the server's");
}

/// Two planets in one world: the player goes from the first to another
/// and back, each streamed and saved apart, their file saying where they
/// are, the client dropping each planet's chunks for the next's, and the
/// world's time the same on both. The planet left stops once nobody's
/// been on it a while.
#[test]
fn a_player_moves_between_planets_each_saved_apart() {
    let folder = temp_folder("planets-hop");
    let mut app = game(&folder);
    assert_eq!(planet_of_player(&app), HOME);
    assert_eq!(running(&app), [HOME]);
    let client = app
        .world()
        .resource::<Content>()
        .planet()
        .unwrap()
        .id
        .clone();
    assert_eq!(client, HOME);

    go(&mut app, MASSES);
    assert_eq!(running(&app), [HOME, MASSES]);
    assert!(has_player(&app, MASSES) && !has_player(&app, HOME));
    let client = app
        .world()
        .resource::<Content>()
        .planet()
        .unwrap()
        .id
        .clone();
    assert_eq!(client, MASSES, "the client plays with its sky");
    client_has_only_this_planet(&mut app);
    // One clock.
    let times: Vec<u64> = ["fixture:home", MASSES]
        .iter()
        .map(|planet| {
            let server = app.world().non_send::<IntegratedServer>();
            let app = server.planets().unwrap().app(planet).unwrap();
            app.world().resource::<WorldTime>().ticks
        })
        .collect();
    assert_eq!(times[0], times[1]);

    // Saved apart, and the player as being there.
    run_more(&mut app, "save\nwait 2");
    let (_, home) = open_planet(&folder, HOME).unwrap();
    let (masses_folder, masses) = open_planet(&folder, MASSES).unwrap();
    assert_eq!(
        (home.planet.as_str(), masses.planet.as_str()),
        (HOME, MASSES)
    );
    assert!(
        masses_folder
            .join("regions")
            .read_dir()
            .unwrap()
            .next()
            .is_some()
    );
    let id = {
        let world = server(&mut app);
        let mut ids = world.query_filtered::<&PlayerId, With<Connection>>();
        *ids.single(world).unwrap()
    };
    let saved = file::read(&folder, id).unwrap().unwrap();
    assert_eq!(saved.planet.as_deref(), Some(MASSES));
    assert!(saved.position.is_some());

    go(&mut app, HOME);
    assert!(has_player(&app, HOME) && !has_player(&app, MASSES));
    client_has_only_this_planet(&mut app);
    assert_eq!(running(&app), [HOME, MASSES], "not stopped at once");
    let seconds = (IDLE_SECONDS + 2.0) as u32;
    run_more(&mut app, &format!("wait {}", seconds * 60));
    assert_eq!(running(&app), [HOME], "stopped once nobody's been there");
    assert!(
        planet_folder(&folder, MASSES)
            .join("planet.json5")
            .is_file()
    );
}

/// A player who leaves the game on another planet comes back there, where
/// they were.
#[test]
fn a_player_comes_back_on_the_planet_they_left() {
    let folder = temp_folder("planets-rejoin");
    let mut app = game(&folder);
    go(&mut app, MASSES);
    let feet = feet(&mut app);
    app.world_mut().write_message(AppExit::Success);
    app.update();
    drop(app);

    let mut app = game(&folder);
    assert_eq!(planet_of_player(&app), MASSES);
    let back = self::feet(&mut app);
    assert!(back.distance(feet) < 0.5, "{back} {feet}");
}

/// Where the player's feet are, on the server.
fn feet(app: &mut App) -> bevy::math::DVec3 {
    let world = server(app);
    let mut bodies = world.query_filtered::<&Body, With<Connection>>();
    bodies.single(world).unwrap().position
}

/// Sets the block at `pos` on the player's planet.
fn place(app: &mut App, pos: IVec3, block: &str) {
    let (x, y, z) = (pos.x, pos.y, pos.z);
    run_more(
        app,
        &format!("fill {x} {y} {z} {x} {y} {z} {block}\nwait 2"),
    );
}

/// A planet with a chunk loader on it keeps running with nobody there,
/// and runs from the start when the world's played again.
#[test]
fn a_planet_with_chunk_loaders_keeps_running() {
    let folder = temp_folder("planets-loaders");
    let mut app = game(&folder);
    go(&mut app, MASSES);
    let pos = feet(&mut app).as_ivec3() + IVec3::new(2, 1, 0);
    place(&mut app, pos, "fixture:chunk_loader");
    go(&mut app, HOME);
    let seconds = (IDLE_SECONDS + 2.0) as u32;
    run_more(&mut app, &format!("wait {}", seconds * 60));
    assert_eq!(running(&app), [HOME, MASSES]);
    app.world_mut().write_message(AppExit::Success);
    app.update();
    drop(app);

    let app = game(&folder);
    assert_eq!(running(&app), [HOME, MASSES]);
    assert!(!has_player(&app, MASSES));
}

/// Iron ore, as the fixture's furnace smelts it.
fn ore(content: &Content) -> ItemState {
    content
        .item("fixture:stone")
        .unwrap()
        .state(&[("rock", "fixture:stone"), ("ore", "fixture:iron")])
        .unwrap()
}

/// What the furnace at `pos` on the player's planet has made.
fn made(app: &mut App, pos: IVec3) -> u64 {
    let world = server(app);
    let entity = world.resource::<BlockEntities>().get(pos).unwrap();
    world.get::<Slots>(entity).unwrap().0[1].total()
}

/// A furnace on a planet that stops while it's smelting catches up on
/// the time it was stopped when the planet's back.
#[test]
fn machines_on_a_planet_that_stopped_catch_up() {
    let folder = temp_folder("planets-catch-up");
    let mut app = game(&folder);
    go(&mut app, MASSES);
    let pos = feet(&mut app).as_ivec3() + IVec3::new(2, 1, 0);
    place(&mut app, pos, "fixture:electric_furnace");
    {
        let world = server(&mut app);
        let content = world.resource::<Content>().clone();
        let entity = world.resource::<BlockEntities>().get(pos).unwrap();
        let mut slots = world.get_mut::<Slots>(entity).unwrap();
        let left =
            (slots.group_mut("input").unwrap()).insert(&content, ItemStack::new(ore(&content), 64));
        assert!(left.is_none());
        let mut energy = world.get_mut::<EnergyBuffer>(entity).unwrap();
        energy.stored = energy.capacity;
    }
    run_more(&mut app, "wait 2");
    let before = made(&mut app, pos);

    go(&mut app, HOME);
    let seconds = (IDLE_SECONDS + 5.0) as u32;
    run_more(&mut app, &format!("wait {}", seconds * 60));
    assert_eq!(running(&app), [HOME]);

    go(&mut app, MASSES);
    run_more(&mut app, "wait 2");
    let after = made(&mut app, pos);
    assert!(after > before, "made {before}, then {after}");
}
