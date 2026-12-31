//! A world of several planets through the whole game: the player sent
//! between the test mods' planets, each streamed and saved apart, the
//! client dropping one planet for the next, a planet with nobody on it
//! stopping, one with chunk loaders starting with the world, and machines
//! on a planet that stopped catching up when it's back. And a planet of
//! weaker gravity, where client and server agree on how the player jumps.
//! What's drawn by the planet's own clock, an open screen and a held
//! button all survive the trip as they should.

use std::time::{Duration, Instant};

use bevy::{ecs::system::RunSystemOnce, math::DVec3, platform::collections::HashSet, prelude::*};
use defaria_client::{
    chat::ChatLog,
    far::{FarOverride, FarTile},
    prediction::Prediction,
    settings::PlayerSettings,
};
use defaria_core::{
    content::{Content, ItemState},
    day::WorldTime,
    identity::PlayerId,
    inventory::ItemStack,
    machine::{EnergyBuffer, Slots},
    physics::Body,
    player::LocalPlayer,
    save::{DataFolder, REGIONS_DIR, WorldFolder, open_planet, planet_folder},
    streaming::StreamingSettings,
    testing::temp_folder,
    world::{ChunkCoord, ChunkMap, Voxels},
};
use defaria_server::{
    block_entity::BlockEntities,
    save::{WorldStore, player as file, region},
    server::Connection,
    streaming::{ExitInBackground, SaveNow},
};

use super::mod_reload::copied_mods;
use crate::{
    IntegratedServer,
    headless::{Script, finish_saving, run_more, server, server_world, settle, test_game},
    integrated::DistancesFromSettings,
    planets::IDLE_SECONDS,
};

const HOME: &str = "fixture:home";
const MASSES: &str = "fixture:masses";

/// The test game, playing the world in `folder`, as the player whose key
/// is in the data folder beside it.
fn game(folder: &std::path::Path) -> App {
    game_with(folder, Script::parse("wait 1").unwrap())
}

/// [`game`], playing `script` first, with its mods.
fn game_with(folder: &std::path::Path, script: Script) -> App {
    let mut app = test_game(script);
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

/// Plays on until `done`, however long the disk takes.
fn until(app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(120);
    while !done(app) {
        assert!(Instant::now() < deadline, "never {what}");
        std::thread::sleep(Duration::from_millis(1));
        app.update();
    }
}

/// Plays on until only `planets` run, which takes [`IDLE_SECONDS`] and then
/// as long as the disk does.
fn until_running(app: &mut App, planets: &[&str]) {
    until(app, "stopped", |app| running(app) == planets);
    // What came of it is said the frame after.
    run_more(app, "wait 2");
}

/// Leaves [`MASSES`] for [`HOME`], and plays on until it's tried to stop, with
/// [`HOME`] saved too: how that goes is known once it isn't [`stopping`].
fn leave_masses(app: &mut App) {
    // Not settling, which could take longer than it runs on.
    // (`command`, as a script's first line `planet` is its world's.)
    run_more(app, &format!("command planet {HOME}\nwait 1"));
    until(app, "stopping", |app| stopping(app, MASSES));
    let home = *world_of(app, HOME).resource::<SaveNow>();
    assert_eq!(home, SaveNow::WithAnother);
}

/// How many of the chat's lines say `text`.
fn told(app: &App, text: &str) -> usize {
    let log = app.world().resource::<ChatLog>();
    (log.lines.iter())
        .filter(|(line, _)| line.text.contains(text))
        .count()
}

/// The local player's id.
fn player_id(app: &mut App) -> PlayerId {
    let world = server(app);
    let mut ids = world.query_filtered::<&PlayerId, With<Connection>>();
    *ids.single(world).unwrap()
}

/// The planet the local player's server app plays.
fn planet_of_player(app: &App) -> String {
    let content = server_world(app).resource::<Content>();
    content.planet().unwrap().id.clone()
}

/// A planet left that can't be saved keeps running, holding what couldn't
/// be, and players are told, once, wherever they go; once it can be, it's
/// saved and stops.
#[test]
fn a_planet_that_cant_be_saved_keeps_running() {
    let folder = temp_folder("planets-unsaved");
    let mut app = game(&folder);
    go(&mut app, MASSES);
    // What going there asked for, so the lamp isn't in it.
    finish_saving(&mut app);
    let at = feet(&mut app).as_ivec3() + IVec3::new(2, 3, 0);
    place(&mut app, at, "lamp");
    // A folder where its region is written first.
    finish_saving(&mut app);
    let regions = planet_folder(&folder, MASSES).join(REGIONS_DIR);
    let region = region::split(ChunkCoord::split(at).0.0).0;
    let blocked = regions.join(format!("{}.tmp", region::file_name(region)));
    std::fs::create_dir_all(&blocked).unwrap();
    leave_masses(&mut app);
    until(&mut app, "tried", |app| !stopping(app, MASSES));
    assert_eq!(running(&app), [HOME, MASSES]);
    run_more(&mut app, "wait 2");
    assert_eq!(told(&app, "This world can't be saved (r."), 1);
    go(&mut app, MASSES);
    go(&mut app, HOME);
    assert_eq!(told(&app, "This world can't be saved"), 1);
    assert_eq!(told(&app, "saved again"), 0);
    std::fs::remove_dir(&blocked).unwrap();
    until_running(&mut app, &[HOME]);
    assert_eq!(told(&app, "saved again"), 1);
    go(&mut app, MASSES);
    let block = server(&mut app)
        .run_system_once(move |voxels: Voxels| voxels.get(at))
        .unwrap();
    let lamp = server_world(&app)
        .resource::<Content>()
        .default_state("fixture:lamp");
    assert_eq!(block, lamp);
}

/// Whether `planet` is saved and about to go.
fn stopping(app: &App, planet: &str) -> bool {
    let server = app.world().non_send::<IntegratedServer>();
    server.planets().unwrap().stopping(planet)
}

/// A player who goes to a planet as it stops finds it as it was: it runs
/// on, rather than being opened again.
#[test]
fn a_planet_gone_to_as_it_stops_runs_on() {
    #[derive(Resource)]
    struct SameApp;
    let mut app = game(&temp_folder("planets-wake"));
    go(&mut app, MASSES);
    server(&mut app).insert_resource(SameApp);
    leave_masses(&mut app);
    // At once: it's gone as soon as it's written.
    run_more(
        &mut app,
        &format!("command planet {MASSES}\nwait 5\nsettle"),
    );
    assert_eq!(planet_of_player(&app), MASSES);
    let world = server(&mut app);
    assert!(world.contains_resource::<SameApp>());
    // Or it wouldn't wait for the disk as the game exits.
    assert!(!world.contains_resource::<ExitInBackground>());
    assert!(!stopping(&app, MASSES));
    run_more(
        &mut app,
        &format!("wait {}", (IDLE_SECONDS as u32 + 1) * 60),
    );
    assert_eq!(running(&app), [HOME, MASSES], "with a player on it");
}

/// A world's planets write its files through one queue: a player's file
/// that couldn't be written as they left a planet doesn't land, once it can
/// be, on what's been saved of them since on another.
#[test]
fn an_older_file_never_lands_on_a_newer_one() {
    let folder = temp_folder("planets-files");
    let mut app = game(&folder);
    go(&mut app, MASSES);
    let id = player_id(&mut app);
    // A folder where their file is written first.
    let mut blocked = file::path(&folder, id).into_os_string();
    blocked.push(".tmp");
    let blocked = std::path::PathBuf::from(blocked);
    finish_saving(&mut app);
    std::fs::create_dir_all(&blocked).unwrap();
    go(&mut app, HOME);
    finish_saving(&mut app);
    std::fs::remove_dir(&blocked).unwrap();
    run_more(&mut app, "hold Digit4 1\nwait 2");
    // Only on this planet, so nothing else has the other write.
    *server(&mut app).resource_mut::<SaveNow>() = SaveNow::Now;
    run_more(&mut app, "wait 2");
    finish_saving(&mut app);
    let slot = || file::read(&folder, id).unwrap().unwrap().active_slot;
    assert_eq!(slot(), 3);
    until_running(&mut app, &[HOME]);
    assert_eq!(slot(), 3);
}

/// What a player did on a planet is saved soon after they leave it for
/// another, and not only with the next autosave.
#[test]
fn a_planet_left_is_saved_with_the_player() {
    let folder = temp_folder("planets-left");
    let mut app = game(&folder);
    // So the next autosave is far off.
    run_more(&mut app, "save\nwait 2");
    finish_saving(&mut app);
    let at = feet(&mut app).as_ivec3() + IVec3::new(2, 3, 0);
    place(&mut app, at, "lamp");
    run_more(&mut app, &format!("command planet {MASSES}\nwait 5"));
    finish_saving(&mut app);
    assert_eq!(planet_of_player(&app), MASSES);
    let content = server_world(&app).resource::<Content>().clone();
    let (chunk, local) = ChunkCoord::split(at);
    // As the game would find it, had it been killed now.
    let saved = WorldStore::new(Some(&planet_folder(&folder, HOME)), &content);
    let (saved, _) = saved.load(chunk.0).expect("the chunk was saved");
    assert_eq!(
        saved.at(local),
        content.default_state("fixture:lamp").unwrap()
    );
    let file = file::read(&folder, player_id(&mut app)).unwrap().unwrap();
    assert_eq!(file.planet.as_deref(), Some(MASSES));
}

/// The planets of a world are saved together, whichever one's save is due:
/// what a player did on one, and brought to another, is saved on both.
#[test]
fn planets_are_saved_together() {
    let folder = temp_folder("planets-together");
    let mut app = game(&folder);
    go(&mut app, MASSES);
    let at = feet(&mut app).as_ivec3() + IVec3::new(2, 3, 0);
    // So it doesn't stop.
    place(&mut app, at + IVec3::X, "fixture:chunk_loader");
    go(&mut app, HOME);
    finish_saving(&mut app);
    let content = server_world(&app).resource::<Content>().clone();
    let lamp = content.default_state("fixture:lamp").unwrap();
    world_of(&mut app, MASSES)
        .run_system_once(move |mut voxels: Voxels| voxels.set(at, lamp))
        .unwrap();
    run_more(&mut app, "wait 2");
    server(&mut app)
        .resource_mut::<SaveNow>()
        .ask(SaveNow::Soon);
    finish_saving(&mut app);
    let (chunk, local) = ChunkCoord::split(at);
    let saved = WorldStore::new(Some(&planet_folder(&folder, MASSES)), &content);
    let (saved, _) = saved.load(chunk.0).expect("the chunk was saved");
    assert_eq!(saved.at(local), lamp);

    // Both due in the same frame, they're saved once.
    run_more(&mut app, "wait 2");
    for planet in [HOME, MASSES] {
        *world_of(&mut app, planet).resource_mut::<SaveNow>() = SaveNow::Now;
    }
    app.update();
    for planet in [HOME, MASSES] {
        let asked = *world_of(&mut app, planet).resource::<SaveNow>();
        assert_eq!(asked, SaveNow::No, "{planet}");
    }
}

/// Another planet opens without writing the world's file, which the first
/// planet's server writes, maybe at that moment.
#[test]
fn another_planet_leaves_the_worlds_file_alone() {
    let folder = temp_folder("planets-world-file");
    let mut app = game(&folder);
    // A folder where it's written first.
    finish_saving(&mut app);
    std::fs::create_dir(folder.join("world.json5.tmp")).unwrap();
    go(&mut app, MASSES);
}

/// A planet nobody's on is kept for a file of its own that can't be written,
/// and not for one of the world's, which the first planet's server goes on
/// trying to write.
#[test]
fn a_planet_is_kept_only_for_its_own_files() {
    let folder = temp_folder("planets-own-files");
    let mut app = game(&folder);
    go(&mut app, MASSES);
    // Folders where they're written first.
    let own = planet_folder(&folder, MASSES).join("planet.json5.tmp");
    finish_saving(&mut app);
    std::fs::create_dir(folder.join("world.json5.tmp")).unwrap();
    std::fs::create_dir(&own).unwrap();
    leave_masses(&mut app);
    until(&mut app, "tried", |app| !stopping(app, MASSES));
    assert_eq!(running(&app), [HOME, MASSES]);
    std::fs::remove_dir(&own).unwrap();
    until_running(&mut app, &[HOME]);
    assert_eq!(told(&app, "This world can't be saved"), 1);
    assert_eq!(told(&app, "saved again"), 0, "the world's file isn't");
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

/// The first weather on each visit shows at once, even coming back to rain.
#[test]
fn rain_stays_on_its_planet() {
    use defaria_client::weather::Clouds;

    let mut app = game(&temp_folder("planets-rain"));
    let sky = |app: &App| app.world().resource::<ClearColor>().0;
    let dry = sky(&app);
    run_more(&mut app, "weather storm 1 600\nwait 500");
    assert_eq!(app.world().resource::<Clouds>().rain, 1.0);
    let storm = sky(&app);
    assert_ne!(dry, storm);
    for (planet, rain) in [(MASSES, 0.0), (HOME, 1.0)] {
        run_more(&mut app, &format!("command planet {planet}"));
        until(&mut app, "arrived", |app| {
            app.world().resource::<Content>().planet().unwrap().id == planet
        });
        let clouds = app.world().resource::<Clouds>();
        assert!(clouds.told);
        assert_eq!(clouds.heard, rain);
        assert_eq!(clouds.shown.as_deref(), (planet == HOME).then_some("storm"));
        assert_eq!(clouds.rain, rain, "arriving on {planet}");
        assert_eq!(sky(&app), if planet == HOME { storm } else { dry });
    }
}

/// Going to another planet, none of the last one's distant land is drawn
/// there, even from far off its start, where what's drawn over the start is
/// coarse, and nothing on the planet arrived on has loaded to cover it.
#[test]
fn distant_land_stays_on_its_planet() {
    let folder = temp_folder("planets-distant-land");
    let mut app = game(&folder);
    app.insert_resource(FarOverride(3));
    run_more(&mut app, "camera 600 120 90 0 0\nsettle");
    let drawn = |app: &mut App| -> HashSet<Entity> {
        let mut tiles = app.world_mut().query_filtered::<Entity, With<FarTile>>();
        tiles.iter(app.world()).collect()
    };
    let home = drawn(&mut app);
    assert!(!home.is_empty());
    let on = |app: &App| {
        app.world()
            .resource::<Content>()
            .planet()
            .map(|planet| planet.id.clone())
    };
    assert_eq!(on(&app).as_deref(), Some(HOME));
    run_more(&mut app, &format!("wait 1\nplanet {MASSES}"));
    for _ in 0..600 {
        if on(&app).as_deref() == Some(MASSES) {
            break;
        }
        app.update();
    }
    assert_eq!(on(&app).as_deref(), Some(MASSES));
    app.update();
    assert!(
        drawn(&mut app).is_disjoint(&home),
        "home's land on {MASSES}"
    );
    run_more(&mut app, "settle");
    assert!(!drawn(&mut app).is_empty(), "{MASSES} has its own");
}

/// Arriving on a planet that pulls less, the player jumps higher there, and
/// the client moves them by its gravity as the server does: once they've
/// arrived, nothing the client did has to be put right.
#[test]
fn a_jump_is_predicted_by_the_gravity_of_the_planet_arrived_on() {
    let (mods, script) = copied_mods("planets-gravity");
    let masses = mods.join("fixture/planets/masses.json5");
    let planet = std::fs::read_to_string(&masses).unwrap();
    let lighter = planet.replacen("  player:", "  gravity: 0.4,\n  player:", 1);
    assert_ne!(lighter, planet);
    std::fs::write(&masses, lighter).unwrap();
    let mut app = game_with(&temp_folder("planets-gravity"), script);

    // How high the client's player jumps from a floor cleared around them,
    // and how often the server put it right.
    let jump = |app: &mut App| {
        let feet = client_feet(app).floor();
        let (x, y, z) = (feet.x, feet.y, feet.z);
        run_more(
            app,
            &format!(
                "fill {} {y} {} {} {} {} air\nfill {} {} {} {} {} {} stone\nwait 60",
                x - 2.0,
                z - 2.0,
                x + 2.0,
                y + 7.0,
                z + 2.0,
                x - 2.0,
                y - 1.0,
                z - 2.0,
                x + 2.0,
                y - 1.0,
                z + 2.0,
            ),
        );
        let ground = client_feet(app).y;
        let put_right = app.world().resource::<Prediction>().corrections;
        run_more(app, "hold Space 2");
        let mut peak = ground;
        for _ in 0..100 {
            run_more(app, "wait 1");
            peak = peak.max(client_feet(app).y);
        }
        assert_eq!(client_feet(app).y, ground, "back down");
        let corrections = app.world().resource::<Prediction>().corrections;
        (peak - ground, corrections - put_right)
    };
    let (home, corrections) = jump(&mut app);
    assert!((1.2..1.35).contains(&home), "{home}");
    assert_eq!(corrections, 0, "at home");
    go(&mut app, MASSES);
    let (lighter, corrections) = jump(&mut app);
    assert!((3.0..3.4).contains(&lighter), "{lighter}");
    assert_eq!(corrections, 0, "on the lighter planet");
}

/// Where the client has its player's feet.
fn client_feet(app: &mut App) -> DVec3 {
    let world = app.world_mut();
    let mut bodies = world.query_filtered::<&Body, With<LocalPlayer>>();
    bodies.single(world).unwrap().position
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

    // Saved apart, and the player as being there: a block placed there
    // is saved in that planet's own regions. (Saving writes what was
    // edited; the rest is generated again.)
    let here = {
        let world = server(&mut app);
        let mut bodies = world.query_filtered::<&Transform, With<Connection>>();
        bodies.single(world).unwrap().translation.floor().as_ivec3() + IVec3::Y * 4
    };
    run_more(
        &mut app,
        &format!(
            "fill {0} {1} {2} {0} {1} {2} stone\nwait 2\nsave\nwait 2",
            here.x, here.y, here.z
        ),
    );
    finish_saving(&mut app);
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
    let id = player_id(&mut app);
    let saved = file::read(&folder, id).unwrap().unwrap();
    assert_eq!(saved.planet.as_deref(), Some(MASSES));
    assert!(saved.position.is_some());

    go(&mut app, HOME);
    assert!(has_player(&app, HOME) && !has_player(&app, MASSES));
    client_has_only_this_planet(&mut app);
    assert_eq!(running(&app), [HOME, MASSES], "not stopped at once");
    until_running(&mut app, &[HOME]);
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

/// A damaged block on a planet that has stopped has mended, by that
/// planet's own rule, for as long as everyone was away.
#[test]
fn a_block_mends_on_a_planet_left_behind() {
    let folder = temp_folder("planets-mending");
    let mut app = game(&folder);
    go(&mut app, MASSES);
    let pos = feet(&mut app).as_ivec3() + IVec3::new(2, 1, 0);
    place(&mut app, pos, "fixture:stone");
    server(&mut app)
        .run_system_once(move |mut voxels: Voxels| voxels.set_damage(pos, [u16::MAX - 1, 0]))
        .unwrap();
    let damage = |app: &mut App| {
        run_more(app, "wait 1");
        let world = server(app);
        let time = world.resource::<WorldTime>().ticks;
        let damage = world
            .run_system_once(move |voxels: Voxels| voxels.damage(pos)[0])
            .unwrap();
        (time, f64::from(damage) / f64::from(u16::MAX))
    };
    let (hit_at, all) = damage(&mut app);
    assert!(all > 0.99, "{all}");
    go(&mut app, HOME);
    until_running(&mut app, &[HOME]);
    // Half a minute more than it took to stop.
    server(&mut app).resource_mut::<WorldTime>().ticks += 600;
    go(&mut app, MASSES);
    let (back_at, left) = damage(&mut app);
    let away = (back_at - hit_at) as f64 / 20.0;
    // From two seconds after it was hit, or after its planet was saved.
    let most = 1.0 - (away - 2.0) / 90.0;
    assert!(
        (most - 0.01..most + 0.06).contains(&left),
        "{left} left, {away} seconds later"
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
            (slots.group_mut("input").unwrap()).insert(&content, ItemStack::new(ore(&content), 30));
        assert!(left.is_none());
        let mut energy = world.get_mut::<EnergyBuffer>(entity).unwrap();
        energy.stored = energy.capacity;
    }
    run_more(&mut app, "wait 2");
    let before = made(&mut app, pos);

    go(&mut app, HOME);
    until_running(&mut app, &[HOME]);

    go(&mut app, MASSES);
    run_more(&mut app, "wait 2");
    let after = made(&mut app, pos);
    assert!(after > before, "made {before}, then {after}");
}

/// The world's time, by `planet`'s app.
fn time_on(app: &App, planet: &str) -> u64 {
    let server = app.world().non_send::<IntegratedServer>();
    let planet = server.planets().unwrap().app(planet).unwrap();
    planet.world().resource::<WorldTime>().ticks
}

/// `planet`'s app's world, to change.
fn world_of<'a>(app: &'a mut App, planet: &str) -> &'a mut World {
    let server = app.world_mut().non_send_mut::<IntegratedServer>();
    server.into_inner().planet_mut(planet).unwrap().world_mut()
}

/// How far the player has the land loaded and simulated goes for every
/// planet, those running and one started later.
#[test]
fn the_distances_go_for_every_planet() {
    let mut app = game(&temp_folder("planets-distances"));
    let set = |app: &mut App, render_distance: i32, simulation_distance: i32| {
        let settings = &mut app.world_mut().resource_mut::<PlayerSettings>().0;
        settings.render_distance = render_distance;
        settings.simulation_distance = simulation_distance;
    };
    let distances = |app: &App, planet: &str| {
        let server = app.world().non_send::<IntegratedServer>();
        let planet = server.planets().unwrap().app(planet).unwrap();
        let streaming = planet.world().resource::<StreamingSettings>();
        (streaming.surface, streaming.simulation)
    };
    app.insert_resource(DistancesFromSettings);
    set(&mut app, 5, 3);
    until(&mut app, "heard", |app| distances(app, HOME) == (5, 3));
    go(&mut app, MASSES);
    assert_eq!(distances(&app, MASSES), (5, 3), "started since");
    set(&mut app, 6, 4);
    until(&mut app, "heard again", |app| {
        [HOME, MASSES].map(|planet| distances(app, planet)) == [(6, 4); 2]
    });
}

/// With two planets running, the world's time goes at its one rate,
/// whichever frame the second started on, and one set on either is both
/// planets'.
#[test]
fn two_planets_keep_one_clock() {
    let folder = temp_folder("planets-clock");
    let mut app = game(&folder);
    for wait in [1, 2, 3] {
        run_more(
            &mut app,
            &format!("wait {wait}\nplanet {MASSES}\nwait 5\nsettle"),
        );
        let start = time_on(&app, HOME);
        run_more(&mut app, "wait 300");
        let ran = time_on(&app, HOME) - start;
        assert!((99..=101).contains(&ran), "{ran} ticks in 5 seconds");
        assert_eq!(time_on(&app, HOME), time_on(&app, MASSES));
        go(&mut app, HOME);
    }
    // Set on the planet the player's on, which isn't the one counting.
    go(&mut app, MASSES);
    let before = time_on(&app, HOME);
    run_more(&mut app, "time set midnight\nwait 2");
    let after = time_on(&app, HOME);
    assert!(after > before + 20, "{before} {after}");
    assert_eq!(after, time_on(&app, MASSES));
}

/// Mods' storage is the world's: what a script keeps on either of two
/// running planets is on both.
#[test]
fn storage_is_the_worlds() {
    use defaria_core::block_entity::Value;
    use defaria_server::script::storage::ScriptStorage;

    let folder = temp_folder("planets-storage");
    let mut app = game(&folder);
    go(&mut app, MASSES);
    let keep = |app: &mut App, planet: &str, key: &str| {
        let world = world_of(app, planet);
        let mut storage = world.resource_mut::<ScriptStorage>();
        let table = storage.0.entry("test".into()).or_default();
        table.insert(key.into(), Value::Bool(true));
    };
    let kept = |app: &mut App, planet: &str| {
        let world = world_of(app, planet);
        let storage = world.resource::<ScriptStorage>();
        let table = storage.0.get("test").cloned().unwrap_or_default();
        let mut keys: Vec<String> = table.into_keys().collect();
        keys.sort();
        keys
    };
    keep(&mut app, HOME, "on_home");
    run_more(&mut app, "wait 2");
    assert_eq!(kept(&mut app, MASSES), ["on_home"]);
    assert_eq!(kept(&mut app, HOME), ["on_home"]);
    keep(&mut app, MASSES, "on_masses");
    run_more(&mut app, "wait 2");
    assert_eq!(kept(&mut app, HOME), ["on_home", "on_masses"]);
}

/// Chat said on one planet reaches the players on another; and a planet
/// with nobody on it pauses while the host, on another, is paused.
#[test]
fn chat_and_pausing_cross_planets() {
    use defaria_client::{chat::ChatLog, net::ToServer};
    use defaria_core::{
        chat::{ChatKind, ChatLine},
        net::ClientMessage,
    };
    use defaria_server::chat::ChatRelay;

    let folder = temp_folder("planets-chat");
    let mut app = game(&folder);
    go(&mut app, MASSES);
    world_of(&mut app, HOME)
        .resource_mut::<ChatRelay>()
        .out
        .push(ChatLine {
            kind: ChatKind::Said,
            from: Some("Someone".into()),
            text: "hello from home".into(),
        });
    run_more(&mut app, "wait 3");
    let log = app.world().resource::<ChatLog>();
    assert!(
        log.lines
            .iter()
            .any(|(line, _)| line.text == "hello from home"),
        "{:?}",
        log.lines
    );

    let paused = |app: &mut App| world_of(app, HOME).resource::<Time<Virtual>>().is_paused();
    assert!(!paused(&mut app));
    app.world_mut()
        .write_message(ToServer(ClientMessage::Paused(true)));
    run_more(&mut app, "wait 3");
    assert!(paused(&mut app), "paused with the host elsewhere");
    app.world_mut()
        .write_message(ToServer(ClientMessage::Paused(false)));
    run_more(&mut app, "wait 3");
    assert!(!paused(&mut app));
}

/// `planet` refuses a planet no mod has, and the one the player's on.
#[test]
fn planet_refuses_where_it_cant_go() {
    let content = defaria_core::content::fixture();
    let here = content.planet().unwrap().id.clone();
    assert!(defaria_server::planet::check_destination(content, "fixture:nowhere").is_err());
    assert!(defaria_server::planet::check_destination(content, &here).is_err());
    assert!(defaria_server::planet::check_destination(content, MASSES).is_ok());
    let report = defaria_server::planet::report(content);
    assert!(
        report.contains(MASSES) && report.starts_with(&format!("on {here}")),
        "{report}"
    );
}

/// Going to another planet, the client and server go on agreeing on the
/// slot in hand, whenever the player picks another on the way, and on
/// whether mining switches tools.
#[test]
fn the_slot_in_hand_is_agreed_across_planets() {
    use defaria_client::settings::PlayerSettings;
    use defaria_core::{hotbar::ActiveSlot, player::LocalPlayer};
    use defaria_server::mining::SwitchTools;
    let folder = temp_folder("planets-hand");
    let mut app = game(&folder);
    app.world_mut()
        .resource_mut::<PlayerSettings>()
        .0
        .switch_tools = defaria_core::settings::ToolSwitch::Never;
    // Picked before, and then on each of these frames after setting off.
    run_more(&mut app, "hold Digit2 1\nwait 3");
    let mut there = [MASSES, HOME].into_iter().cycle();
    for picks in [None, Some(0), Some(1), Some(2), Some(4)] {
        let planet = there.next().unwrap();
        let pick = picks.map_or(String::new(), |frames| match frames {
            0 => "hold Digit4 1\n".to_owned(),
            frames => format!("wait {frames}\nhold Digit4 1\n"),
        });
        run_more(
            &mut app,
            &format!("wait 1\nplanet {planet}\n{pick}wait 5\nsettle"),
        );
        assert_eq!(planet_of_player(&app), planet);
        let world = server(&mut app);
        let mut players = world.query::<(&mut ActiveSlot, &SwitchTools)>();
        let (mut slot, switches) = players.single_mut(world).unwrap();
        assert_eq!(slot.0, if picks.is_some() { 3 } else { 1 }, "{picks:?}");
        assert_eq!(
            *switches,
            SwitchTools(defaria_core::settings::ToolSwitch::Never)
        );
        // As a hit switching tools does.
        slot.0 = 7;
        run_more(&mut app, "wait 3");
        let world = app.world_mut();
        let mut slots = world.query_filtered::<&ActiveSlot, With<LocalPlayer>>();
        assert_eq!(slots.single(world).unwrap().0, 7, "{picks:?}");
    }
}

/// How hot a player's tools are goes with them, as their client goes on
/// counting it.
#[test]
fn a_hot_tool_is_as_hot_on_the_next_planet() {
    use defaria_core::tool_heat::ToolHeats;
    let folder = temp_folder("planets-heat");
    let mut app = game(&folder);
    let content = defaria_core::content::fixture();
    let drill = content.default_item("fixture:drill").unwrap();
    let here = planet_of_player(&app);
    let world = world_of(&mut app, &here);
    let mut players = world.query::<&mut ToolHeats>();
    let mut heats = players.single_mut(world).unwrap();
    // Venting for long enough to get there.
    heats.add(content, drill, 1.0);
    heats.0[0].venting = 1000.0;
    go(&mut app, "fixture:masses");
    let world = world_of(&mut app, "fixture:masses");
    let mut players = world.query::<&ToolHeats>();
    let venting = players.single(world).unwrap().of(drill).venting;
    assert!((900.0..1000.0).contains(&venting), "{venting}");
}

/// What the client draws on a planet goes by that planet's clock, though
/// it started long after the one the player came from: a dropped item
/// falls there as the server has it fall, and so on each trip after.
#[test]
fn what_moves_is_drawn_by_the_clock_of_the_planet_arrived_on() {
    use defaria_client::replication::{DrawnPose, Playback};
    use defaria_server::dropped_item::DroppedItem;
    let folder = temp_folder("planets-playback");
    let mut app = game(&folder);
    // Home has run a thousand seconds longer than any other planet.
    world_of(&mut app, HOME)
        .resource_mut::<Time<Virtual>>()
        .advance_by(Duration::from_secs(1000));
    let ahead = |app: &App| {
        let playback = app.world().resource::<Playback>();
        let server = server_world(app).resource::<Time>().elapsed_secs_f64();
        playback.time.expect("nothing to draw came") - server
    };
    for planet in [HOME, MASSES, HOME, MASSES] {
        if planet_of_player(&app) != planet {
            go(&mut app, planet);
        }
        // One on the way down, seen by the client.
        let from = client_feet(&mut app) + DVec3::new(0.0, 8.0, 0.0);
        run_more(
            &mut app,
            &format!("drop {} {} {} lamp\nwait 25", from.x, from.y, from.z),
        );
        let behind = -ahead(&app);
        assert!((0.0..0.5).contains(&behind), "{behind} behind on {planet}");
        let world = app.world_mut();
        let mut drawn = world.query::<&DrawnPose>();
        let drawn = drawn.single(world).unwrap().0.feet;
        let world = server(&mut app);
        let mut items = world.query_filtered::<(Entity, &Body), With<DroppedItem>>();
        let (item, body) = items.single(world).unwrap();
        let fallen = from.y - body.position.y;
        assert!(fallen > 1.0, "it fell only {fallen} on {planet}");
        assert!(
            from.y - drawn.y > fallen / 4.0,
            "drawn at {drawn}, fallen {fallen} from {from} on {planet}"
        );
        world.despawn(item);
    }
}

/// A meal begun on one planet is finished on the next, the button held
/// throughout.
#[test]
fn eating_goes_on_on_the_next_planet() {
    use defaria_core::{inventory::Inventory, player::Player};
    let folder = temp_folder("planets-eating");
    let mut app = game(&folder);
    let ration = defaria_core::content::fixture()
        .default_item("fixture:ration")
        .unwrap();
    let rations = |app: &mut App| {
        let world = server(app);
        let mut players = world.query_filtered::<&Inventory, With<Player>>();
        players.single(world).unwrap().count(ration)
    };
    // A ration takes a second and a half.
    run_more(
        &mut app,
        "hold MouseLeft 1\nwait 2\ngive ration 3\nhotbar 1 ration\nstat hunger 40\n\
         hold KeyC 1\nwait 5\npress MouseRight\nwait 20",
    );
    let had = rations(&mut app);
    assert!(had >= 3, "{had} rations, and none eaten yet");
    go(&mut app, MASSES);
    run_more(&mut app, "wait 90");
    assert_eq!(rations(&mut app), had - 1, "one eaten");
}

/// Sent to another planet with a machine's screen open, the player's
/// screen closes: the machine isn't there.
#[test]
fn a_machines_screen_closes_on_the_way_to_another_planet() {
    use defaria_client::machine_screen::MachineScreen;
    let folder = temp_folder("planets-screen");
    let mut app = game(&folder);
    run_more(
        &mut app,
        "camera 64.5 70.5 92.5 0 0\n\
         settle\n\
         fill 60 66 84 68 74 92 air\n\
         fill 64 70 89 64 70 89 electric_furnace[facing=south]\n\
         wait 2\n\
         hold MouseLeft 1\n\
         wait 1\n\
         hold MouseRight 1\n\
         wait 3",
    );
    let open = |app: &mut App| {
        let world = app.world_mut();
        world.query::<&MachineScreen>().iter(world).count()
    };
    assert_eq!(open(&mut app), 1, "the furnace's screen opened");
    go(&mut app, MASSES);
    assert_eq!(open(&mut app), 0, "and went with the furnace");
}

/// Buttons held on the way to another planet are held there too, without
/// letting go and pressing again.
#[test]
fn held_buttons_are_held_on_the_next_planet() {
    use defaria_core::{mining::Mining, use_action::HoldingUse};
    let folder = temp_folder("planets-held");
    let mut app = game(&folder);
    let held = |app: &mut App| {
        let world = server(app);
        let mut players = world.query::<(&Mining, &HoldingUse)>();
        let (mining, using) = players.single(world).unwrap();
        (mining.holding, using.0)
    };
    // The first click only locks the cursor.
    run_more(
        &mut app,
        "hold MouseLeft 1\nwait 2\npress MouseLeft\npress MouseRight\nwait 3",
    );
    assert_eq!(held(&mut app), (true, true));
    go(&mut app, MASSES);
    assert_eq!(held(&mut app), (true, true), "still held");
    run_more(&mut app, "release MouseLeft\nrelease MouseRight\nwait 3");
    assert_eq!(held(&mut app), (false, false), "let go");
}

#[test]
fn discovery_is_once_across_planets_and_rejoining() {
    let folder = temp_folder("arrival-discovery");
    let mut app = game(&folder);
    let discoveries = |app: &mut App| {
        run_more(app, "wait 150");
        app.world()
            .resource::<defaria_client::sound::SoundLog>()
            .count("fixture:discovery")
    };
    assert_eq!(discoveries(&mut app), 1);
    go(&mut app, "fixture:varied");
    assert_eq!(discoveries(&mut app), 2);
    let region = |app: &mut App| {
        let world = app.world_mut();
        world
            .query::<&defaria_client::arrival::Region>()
            .single(world)
            .ok()
            .cloned()
    };
    let before = region(&mut app).unwrap();
    assert_eq!(before.planet, "fixture:varied");
    assert!(before.id.starts_with("fixture:"));
    assert!(!before.name.is_empty());

    // Leaving synchronously saves every planet before we open the world again.
    use defaria_client::session::GameState;
    app.world_mut()
        .resource_mut::<NextState<GameState>>()
        .set(GameState::Menu);
    app.update();
    drop(app);
    let mut app = game(&folder);
    assert_eq!(planet_of_player(&app), "fixture:varied");
    assert_eq!(discoveries(&mut app), 0);
    assert_eq!(region(&mut app), Some(before));
    go(&mut app, HOME);
    assert_eq!(discoveries(&mut app), 0);
    assert_eq!(region(&mut app), None, "home has no biome list");
}

#[test]
fn an_airless_planet_sends_respawns_to_the_breathable_start_once() {
    use defaria_client::death::RespawnButton;
    use defaria_core::content::hazard::Atmosphere;
    use defaria_server::respawn_point::{RespawnElsewhere, RespawnPoint};
    let mut app = game(&temp_folder("respawn-refuge"));
    go(&mut app, MASSES);
    let bed = IVec3::new(24, 80, 24);
    run_more(
        &mut app,
        "camera 24.5 81.56 26.5 0 -35\nsettle\nfill 18 79 18 30 79 30 stone\nfill 18 80 18 30 85 30 air\nfill 24 80 24 24 80 24 bedroll\nwait 3\nhold MouseLeft 1\nwait 2\nhold KeyC 1\nwait 10",
    );
    let world = server(&mut app);
    let entity = world
        .query_filtered::<Entity, With<Connection>>()
        .single(world)
        .unwrap();
    world.entity_mut(entity).insert(RespawnPoint(bed));
    let mut content = world.resource_mut::<Content>();
    let reserve = &mut content.stats[0];
    reserve.breath = true;
    reserve.rate = 0.;
    let stat = reserve.id.clone();
    content
        .planets
        .iter_mut()
        .find(|p| p.id == MASSES)
        .unwrap()
        .atmosphere = vec![Atmosphere {
        stat,
        rate: -1.,
        when: default(),
    }];
    run_more(&mut app, "health 0\nwait 12");
    let at = app
        .world_mut()
        .query_filtered::<&UiGlobalTransform, With<RespawnButton>>()
        .single(app.world())
        .unwrap()
        .translation;
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 1\nhold MouseLeft 1\nwait 300\nsettle",
            at.x, at.y
        ),
    );
    assert_eq!(planet_of_player(&app), HOME);
    let world = server(&mut app);
    let (point, stats) = world
        .query_filtered::<(&RespawnElsewhere, &defaria_core::stats::Stats), With<Connection>>()
        .single(world)
        .unwrap();
    assert_eq!(point.planet, MASSES);
    assert_eq!(point.point, bed);
    assert_eq!(stats.health(), stats.health_stat().max);
}

#[test]
fn a_planet_transfer_resets_only_local_reserves() {
    use defaria_core::stats::Stats;
    let mut app = game(&temp_folder("local-reserves"));
    run_more(&mut app, "stat warmth 0\nstat hunger 40\nwait 5");
    let values = |app: &mut App| {
        let world = server(app);
        let stats = world
            .query_filtered::<&Stats, With<Connection>>()
            .single(world)
            .unwrap();
        (
            stats.get("fixture:warmth").unwrap().value,
            stats.get("fixture:hunger").unwrap().value,
        )
    };
    assert_eq!(values(&mut app), (0., 40.));
    go(&mut app, MASSES);
    assert_eq!(values(&mut app), (100., 40.));
    go(&mut app, HOME);
    assert_eq!(values(&mut app), (100., 40.));
}

/// Saving must retain the world pose, including the fraction which would
/// round into the next chunk in a single-precision transform.
#[test]
fn a_far_teleport_survives_rejoining() {
    let folder = temp_folder("far-rejoin");
    let mut app = game(&folder);
    run_more(
        &mut app,
        "tp 999999.999 205.25 -1000000.007\nwait 10\nsettle\nsave\nwait 2",
    );
    let target = DVec3::new(
        999999.999,
        205.25 - defaria_core::player::EYE_HEIGHT,
        -1000000.007,
    );
    assert!(feet(&mut app).distance(target) < 1e-7);
    finish_saving(&mut app);
    let saved = file::read(&folder, player_id(&mut app)).unwrap().unwrap();
    let written = DVec3::from_array(saved.position.unwrap().feet);
    assert!(written.distance(target) < 1e-7, "{written} {target}");
    app.world_mut().write_message(AppExit::Success);
    app.update();
    drop(app);
    let mut app = game(&folder);
    assert!(feet(&mut app).distance(target) < 1e-7);
    assert!(client_feet(&mut app).distance(target) < 1e-7);
}
