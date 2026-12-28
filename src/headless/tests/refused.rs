//! Worlds and planets that can't be opened, and worlds whose mods didn't
//! all load: refused with a reason and nothing written, warned about, and
//! what's missing kept until it's back.

use std::{
    path::{Path, PathBuf},
    sync::PoisonError,
};

use bevy::{ecs::system::RunSystemOnce, prelude::*};
use defaria_client::{
    chat::ChatLog,
    inventory_screen::list::ListEntry,
    menu::{MenuPage, WorldEntry, warning::RefusedText},
    net::{ServerConnection, ToServer},
    session::{GameState, WorldsFolder},
};
use defaria_core::{
    chat::ChatKind,
    content::{Content, ItemState},
    inventory::{Inventory, ItemStack},
    machine::Slots,
    net::ClientMessage,
    save::{
        DataFolder, GENERATOR, LOCK_FILE, WORLD_FILE, WORLD_FORMAT, WorldFolder, WorldLock,
        WorldRefused, WorldUnsaved, create_world, open_planet, open_world, planet_folder,
    },
    testing::temp_folder,
    world::{VoxelBlock, Voxels},
};
use defaria_server::{
    block_entity::BlockEntities, dropped_item::DroppedItem, server::Connection,
    streaming::is_saving,
};

use super::{
    menus::{click, count, page, state},
    mod_reload::copied_mods,
};
use crate::{
    ExitOnRefusal, IntegratedServer, ServerThread,
    dedicated::{self, DedicatedSettings},
    headless::{Script, run_more, server, settle, test_game},
    planets::Planets,
    quic::Listener,
};

const HOME: &str = "fixture:home";
const MASSES: &str = "fixture:masses";

/// Everything in `folder`: each file's path and what it holds.
fn contents(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.push((path.clone(), Vec::new()));
            found.extend(contents(&path));
        } else {
            let data = std::fs::read(&path).unwrap();
            found.push((path, data));
        }
    }
    found.sort();
    found
}

/// What the chat says was refused or went wrong.
fn refusals(app: &App) -> Vec<String> {
    let log = app.world().resource::<ChatLog>();
    log.lines
        .iter()
        .filter(|(line, _)| line.kind == ChatKind::Refused)
        .map(|(line, _)| line.text.clone())
        .collect()
}

/// The game playing the world in `folder`, with `script`'s mods.
fn game(folder: &Path, script: Script) -> App {
    let mut app = test_game(script);
    app.insert_resource(WorldFolder(folder.to_path_buf()))
        .insert_resource(DataFolder(folder.with_extension("data")));
    settle(&mut app);
    app
}

/// Leaves the world, which saves it, and the game.
pub(super) fn exit(mut app: App) {
    let mut next = app.world_mut().resource_mut::<NextState<GameState>>();
    next.set(GameState::Menu);
    app.update();
    assert!(!app.world().contains_non_send::<IntegratedServer>());
}

fn planet_of_player(app: &mut App) -> String {
    let content = server(app).resource::<Content>();
    content.planet().unwrap().id.clone()
}

/// The world list lists a world this build can't open; playing it comes
/// back to the menu, saying why, with its folder as it was, and another
/// can be played after.
fn a_world_that_cant_be_opened(name: &str, threaded: bool) {
    let worlds = temp_folder(name);
    let mut app = test_game(Script::parse("wait 1").unwrap());
    app.insert_resource(WorldsFolder(worlds.clone()));
    if threaded {
        app.insert_resource(ServerThread);
    }
    create_world(&worlds, "Good", 1, HOME).unwrap();
    let damaged = create_world(&worlds, "Damaged", 1, HOME).unwrap();
    std::fs::write(damaged.join(WORLD_FILE), "").unwrap();
    std::fs::create_dir_all(damaged.join("players")).unwrap();
    let before = contents(&damaged);

    settle(&mut app);
    run_more(&mut app, "hold MouseLeft 1\nwait 1\nhold Escape 1\nwait 2");
    click(&mut app, "Save and leave");
    click(&mut app, "Singleplayer");
    assert_eq!(count::<WorldEntry>(&mut app), 2);
    click(&mut app, "World: Damaged");
    run_more(&mut app, "wait 5");
    assert_eq!(state(&app), GameState::Menu);
    assert_eq!(page(&mut app), Some(MenuPage::WorldRefused));
    let mut why = app.world_mut().query_filtered::<&Text, With<RefusedText>>();
    let why = &why.single(app.world()).unwrap().0;
    assert!(
        why.starts_with("Can't read") && why.contains(WORLD_FILE),
        "{why}"
    );
    assert!(!app.world().contains_resource::<WorldFolder>());
    assert_eq!(contents(&damaged), before);

    click(&mut app, "Back");
    assert_eq!(page(&mut app), Some(MenuPage::Worlds));
    click(&mut app, "World: Good");
    assert_eq!(state(&app), GameState::Playing);
}

#[test]
fn a_world_that_cant_be_opened_goes_back_to_the_menu() {
    a_world_that_cant_be_opened("refused-menu", false);
}

#[test]
fn a_world_that_cant_be_opened_goes_back_to_the_menu_from_a_thread() {
    a_world_that_cant_be_opened("refused-thread", true);
}

/// A world that turns out not to open once its server's building (here,
/// a file is where its planet's regions go) is refused the same way.
fn a_world_that_fails_as_it_opens(name: &str, threaded: bool) {
    let folder = temp_folder(name);
    open_world(&folder, 1, HOME).unwrap();
    let planet = planet_folder(&folder, HOME);
    std::fs::create_dir_all(&planet).unwrap();
    std::fs::write(planet.join("regions"), "not a folder").unwrap();
    let before = contents(&folder);
    let mut app = test_game(Script::parse("wait 1").unwrap());
    app.insert_resource(WorldFolder(folder.clone()));
    if threaded {
        app.insert_resource(ServerThread);
    }
    let start = std::time::Instant::now();
    while page(&mut app).is_none() && start.elapsed().as_secs() < 60 {
        app.update();
    }
    assert_eq!(state(&app), GameState::Menu);
    assert_eq!(page(&mut app), Some(MenuPage::WorldRefused));
    assert!(!app.world().contains_non_send::<IntegratedServer>());
    // Locked by then, and let go of.
    WorldLock::take(&folder).unwrap();
    std::fs::remove_file(folder.join(LOCK_FILE)).unwrap();
    assert_eq!(contents(&folder), before);
}

#[test]
fn a_world_that_fails_as_it_opens_goes_back_to_the_menu() {
    a_world_that_fails_as_it_opens("refused-late", false);
}

#[test]
fn a_world_that_fails_as_it_opens_goes_back_to_the_menu_from_a_thread() {
    a_world_that_fails_as_it_opens("refused-late-thread", true);
}

/// So it is when the client leaves for the menu before it hears why, as it
/// does if it sees the connection close first.
#[test]
fn a_world_that_fails_as_the_client_leaves_says_why() {
    let folder = temp_folder("refused-leaving");
    open_world(&folder, 1, HOME).unwrap();
    let planet = planet_folder(&folder, HOME);
    std::fs::create_dir_all(&planet).unwrap();
    std::fs::write(planet.join("regions"), "not a folder").unwrap();
    let mut app = test_game(Script::parse("wait 1").unwrap());
    settle(&mut app);
    let go = |app: &mut App, to: GameState| {
        let mut next = app.world_mut().resource_mut::<NextState<GameState>>();
        next.set(to);
        app.update();
    };
    // In from the menu, as the game's first frame takes long enough for
    // the server to be done within it.
    go(&mut app, GameState::Menu);
    app.insert_resource(WorldFolder(folder))
        .insert_resource(ServerThread);
    go(&mut app, GameState::Playing);
    assert!(app.world().contains_non_send::<IntegratedServer>());
    go(&mut app, GameState::Menu);
    assert_eq!(state(&app), GameState::Menu);
    assert_eq!(page(&mut app), Some(MenuPage::WorldRefused));
}

/// A headless run of a world that can't be opened ends with an error,
/// rather than waiting at a menu nobody's at.
#[test]
fn a_headless_run_of_a_world_that_cant_be_opened_fails() {
    let folder = temp_folder("refused-headless");
    std::fs::write(folder.join(WORLD_FILE), "{ format: 99 }").unwrap();
    let before = contents(&folder);
    let mut app = test_game(Script::parse("wait 1").unwrap());
    app.insert_resource(WorldFolder(folder.clone()))
        .insert_resource(ExitOnRefusal);
    let exit = (0..10).find_map(|_| {
        app.update();
        app.should_exit()
    });
    assert!(exit.is_some_and(|exit| exit.is_error()));
    assert_eq!(contents(&folder), before);
}

/// A dedicated server of the world in `folder`, at any port. Hold
/// [`SIGNALLED`](crate::signals::SIGNALLED) meanwhile, as it stops at a
/// signal.
fn start_dedicated(folder: &Path) -> Result<(Planets, Listener), String> {
    dedicated::start(DedicatedSettings {
        port: Some(0),
        world: Some(folder.to_path_buf()),
        radius: Some(2),
        simulation: None,
        data: None,
        mods: Some(defaria_core::content::TEST_MODS_DIR.into()),
    })
}

/// A dedicated server doesn't start on a world it can't open, and writes
/// nothing there, its own key included.
#[test]
fn a_dedicated_server_refuses_a_world_it_cant_open() {
    let _signalled = (crate::signals::SIGNALLED.lock()).unwrap_or_else(PoisonError::into_inner);
    let folder = temp_folder("refused-dedicated");
    let gone = format!(
        "{{ format: {WORLD_FORMAT}, seed: 1, generator: {GENERATOR}, planet: \"gone:planet\" }}"
    );
    let older = "{ format: 8, seed: 1, generator: 5, planet: \"fixture:home\" }";
    for text in ["{ format: 8, se", "{ format: 99 }", older, &gone] {
        std::fs::write(folder.join(WORLD_FILE), text).unwrap();
        let before = contents(&folder);
        let started = start_dedicated(&folder);
        let error = started.map(|_| ()).unwrap_err();
        assert!(error.contains("can't open the world"), "{text}: {error}");
        assert_eq!(contents(&folder), before, "{text}");
    }
}

/// A world that's being played is refused to a second game, and to a
/// dedicated server before it writes its key there; it can be played once
/// the first is done with it.
fn a_world_being_played_is_refused(name: &str, threaded: bool) {
    let _signalled = (crate::signals::SIGNALLED.lock()).unwrap_or_else(PoisonError::into_inner);
    let folder = temp_folder(name);
    let mut first = test_game(Script::parse("wait 1").unwrap());
    first.insert_resource(WorldFolder(folder.clone()));
    if threaded {
        first.insert_resource(ServerThread);
    }
    settle(&mut first);

    let second = || {
        let mut app = test_game(Script::parse("wait 1").unwrap());
        app.insert_resource(WorldFolder(folder.clone()));
        app.update();
        app.update();
        app
    };
    let mut refused = second();
    assert_eq!(state(&refused), GameState::Menu);
    refused.update();
    let mut why = (refused.world_mut()).query_filtered::<&Text, With<RefusedText>>();
    let why = &why.single(refused.world()).unwrap().0;
    assert!(why.contains("being played already"), "{why}");
    let started = start_dedicated(&folder);
    let error = started.map(|_| ()).unwrap_err();
    assert!(error.contains("being played already"), "{error}");
    assert!(!folder.join("server.pem").exists());

    exit(first);
    assert_eq!(state(&second()), GameState::Playing);

    // A dedicated server holds it as well.
    let server = start_dedicated(&folder).unwrap();
    assert_eq!(state(&second()), GameState::Menu);
    drop(server);
    assert_eq!(state(&second()), GameState::Playing);
}

#[test]
fn a_world_being_played_is_refused_in_step() {
    a_world_being_played_is_refused("refused-locked", false);
}

#[test]
fn a_world_being_played_is_refused_from_a_thread() {
    a_world_being_played_is_refused("refused-locked-thread", true);
}

/// A dedicated server that couldn't save all of the world as it stopped
/// exits with an error.
#[test]
fn a_dedicated_server_that_cant_save_exits_with_an_error() {
    let _signalled = (crate::signals::SIGNALLED.lock()).unwrap_or_else(PoisonError::into_inner);
    let folder = temp_folder("unsaved-dedicated");
    let (mut planets, _listener) = start_dedicated(&folder).unwrap();
    planets.update(None);
    // A folder where the world's file is written first.
    let blocked = folder.join("world.json5.tmp");
    std::fs::create_dir(&blocked).unwrap();
    planets.stop();
    assert!(dedicated::exit_with(&planets, AppExit::Success).is_error());
    std::fs::remove_dir(&blocked).unwrap();
    planets.stop();
    let exit = dedicated::exit_with(&planets, AppExit::Success);
    assert_eq!(exit, AppExit::Success);
}

/// A dedicated server sent `SIGTERM`, as `docker stop` and `systemctl stop`
/// do, exits as `/stop` has it, with the world saved.
#[cfg(unix)]
#[test]
fn a_dedicated_server_exits_when_the_system_asks() {
    use rustix::process::{Signal, getpid, kill_process};
    let _signalled = (crate::signals::SIGNALLED.lock()).unwrap_or_else(PoisonError::into_inner);
    let folder = temp_folder("dedicated-sigterm");
    let (mut planets, _listener) = start_dedicated(&folder).unwrap();
    planets.update(None);
    let start = std::time::Instant::now();
    let on_time = || assert!(start.elapsed().as_secs() < 60, "it never stopped");
    // What it wrote as it opened isn't what's looked for.
    while is_saving(planets.app(HOME).unwrap().world()) {
        on_time();
        planets.update(None);
    }
    let saved = folder.join(WORLD_FILE);
    std::fs::remove_file(&saved).unwrap();
    kill_process(getpid(), Signal::TERM).unwrap();
    while planets.should_exit().is_none() {
        on_time();
        planets.update(None);
    }
    assert_eq!(planets.should_exit(), Some(AppExit::Success));
    assert!(saved.exists(), "saved again");
}

/// Going to a planet that can't be opened leaves the player where they
/// are, with why in the chat, and that planet's folder as it was. Once
/// it can be, they can go.
#[test]
fn a_planet_that_cant_be_opened_keeps_the_player_where_they_are() {
    let folder = temp_folder("refused-travel");
    let mut app = game(&folder, Script::parse("wait 1").unwrap());
    let (planet, _) = open_planet(&folder, MASSES).unwrap();
    let file = planet.join("planet.json5");
    let good = std::fs::read(&file).unwrap();
    std::fs::write(&file, "{ format: 99 }").unwrap();
    let before = contents(&planet);

    run_more(&mut app, &format!("wait 1\nplanet {MASSES}\nwait 10"));
    assert_eq!(planet_of_player(&mut app), HOME);
    let world = server(&mut app);
    assert_eq!(world.query::<&Connection>().iter(world).count(), 1);
    let said = refusals(&app);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains(MASSES) && said[0].contains("newer version"),
        "{said:?}"
    );
    // Where the server keeps the world isn't the players' to know.
    assert!(said[0].contains("planet.json5"), "{said:?}");
    assert!(!said[0].contains("refused-travel"), "{said:?}");
    let running = app.world().non_send::<IntegratedServer>();
    assert_eq!(running.planets().unwrap().running().count(), 1);
    assert_eq!(contents(&planet), before);

    std::fs::write(&file, good).unwrap();
    run_more(
        &mut app,
        &format!("wait 1\nplanet {MASSES}\nwait 5\nsettle"),
    );
    assert_eq!(planet_of_player(&mut app), MASSES);
}

/// The same for one that turns out not to open once its server's building
/// (a file is where its regions go).
#[test]
fn a_planet_that_fails_as_it_opens_keeps_the_player_where_they_are() {
    let folder = temp_folder("refused-travel-late");
    let mut app = game(&folder, Script::parse("wait 1").unwrap());
    let planet = planet_folder(&folder, MASSES);
    std::fs::create_dir_all(&planet).unwrap();
    std::fs::write(planet.join("regions"), "not a folder").unwrap();
    let before = contents(&planet);
    run_more(&mut app, &format!("wait 1\nplanet {MASSES}\nwait 10"));
    assert_eq!(state(&app), GameState::Playing);
    assert_eq!(planet_of_player(&mut app), HOME);
    let said = refusals(&app);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains(MASSES), "{said:?}");
    let running = app.world().non_send::<IntegratedServer>();
    assert_eq!(running.planets().unwrap().running().count(), 1);
    assert_eq!(contents(&planet), before);
}

/// A player who left the game on a planet that can't be opened now comes
/// back on the world's first, and is told why.
#[test]
fn a_player_on_a_planet_that_cant_be_opened_is_told() {
    let folder = temp_folder("refused-join");
    let mut app = game(&folder, Script::parse("wait 1").unwrap());
    run_more(
        &mut app,
        &format!("wait 1\nplanet {MASSES}\nwait 5\nsettle"),
    );
    exit(app);
    std::fs::write(planet_folder(&folder, MASSES).join("planet.json5"), "").unwrap();

    let mut app = game(&folder, Script::parse("wait 1").unwrap());
    assert_eq!(planet_of_player(&mut app), HOME);
    let said = refusals(&app);
    assert!(
        said.iter()
            .any(|line| line.contains(MASSES) && line.contains(HOME)),
        "{said:?}"
    );
    // Where the server keeps the world isn't the players' to know.
    assert!(
        !said.iter().any(|line| line.contains("refused-join")),
        "{said:?}"
    );
}

/// A world that can't be saved as it's left says so on the menu.
fn a_world_left_unsaved(name: &str, threaded: bool) {
    let folder = temp_folder(name);
    let mut app = test_game(Script::parse("wait 1").unwrap());
    app.insert_resource(WorldFolder(folder.clone()))
        .insert_resource(DataFolder(folder.with_extension("data")));
    if threaded {
        app.insert_resource(ServerThread);
    }
    let start = std::time::Instant::now();
    while !folder.join(WORLD_FILE).exists() && start.elapsed().as_secs() < 60 {
        app.update();
    }
    // A folder where the world's file is written first.
    std::fs::create_dir(folder.join("world.json5.tmp")).unwrap();
    let mut next = app.world_mut().resource_mut::<NextState<GameState>>();
    next.set(GameState::Menu);
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(state(&app), GameState::Menu);
    assert_eq!(page(&mut app), Some(MenuPage::WorldUnsaved));
    let world = app.world_mut();
    let mut text = world.query_filtered::<&Text, With<RefusedText>>();
    let text = &text.single(world).unwrap().0;
    assert!(text.contains("world.json5: "), "{text}");
}

#[test]
fn a_world_left_unsaved_is_told_on_the_menu() {
    a_world_left_unsaved("left-unsaved", false);
}

#[test]
fn a_world_left_unsaved_on_a_thread_is_told_on_the_menu() {
    a_world_left_unsaved("left-unsaved-thread", true);
}

/// So does one whose server, on its own thread, had stopped for the host's
/// `/stop` before the client saw the connection close.
#[test]
fn a_world_stopped_unsaved_on_a_thread_is_told_on_the_menu() {
    let folder = temp_folder("stopped-unsaved-thread");
    let mut app = test_game(Script::parse("wait 1").unwrap());
    app.insert_resource(WorldFolder(folder.clone()))
        .insert_resource(DataFolder(folder.with_extension("data")))
        .insert_resource(ServerThread);
    let start = std::time::Instant::now();
    while !folder.join(WORLD_FILE).exists() && start.elapsed().as_secs() < 60 {
        app.update();
    }
    std::fs::create_dir(folder.join("world.json5.tmp")).unwrap();
    let mut connection = app.world_mut().resource_mut::<ServerConnection>();
    connection.0.send(ClientMessage::Command {
        id: 1,
        line: "stop".into(),
    });
    // No frame of the client's until the server has gone, and then the end
    // of one, so that's what sees it first.
    while !app.world().non_send::<IntegratedServer>().thread_finished() {
        assert!(start.elapsed().as_secs() < 60, "it never stopped");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // The client may still save its map there.
    assert!(WorldLock::take(&folder).is_err(), "let go of too soon");
    app.world_mut().run_schedule(Last);
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(state(&app), GameState::Menu);
    assert_eq!(page(&mut app), Some(MenuPage::WorldUnsaved));
    WorldLock::take(&folder).unwrap();
}

/// A world that wasn't all saved as it restarted, and then couldn't be
/// opened, has the menu say both, once.
#[test]
fn a_world_unsaved_and_refused_is_told_of_both() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    app.update();
    let world = app.world_mut();
    world.insert_resource(WorldUnsaved("a.json5: no room".into()));
    world.insert_resource(WorldRefused("no mod has it".into()));
    let mut next = world.resource_mut::<NextState<GameState>>();
    next.set(GameState::Menu);
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(page(&mut app), Some(MenuPage::WorldRefused));
    let world = app.world_mut();
    let texts: Vec<String> = (world.query::<&Text>().iter(world))
        .map(|text| text.0.clone())
        .collect();
    for said in ["No mod has it", "(a.json5: no room)"] {
        assert!(texts.iter().any(|text| text.contains(said)), "{texts:?}");
    }
    assert!(!world.contains_resource::<WorldRefused>());
    assert!(!world.contains_resource::<WorldUnsaved>());
}

/// A region that can't be read is told to those playing, once.
#[test]
fn a_region_that_cant_be_read_is_told() {
    let folder = temp_folder("refused-region");
    exit(game(&folder, Script::parse("wait 1").unwrap()));
    let regions = planet_folder(&folder, HOME).join("regions");
    // One of them, as each is told of as it's found.
    let region = regions.join("r.0.0.0.dfr");
    assert!(region.exists());
    std::fs::write(region, "not a region").unwrap();
    let mut app = game(&folder, Script::parse("wait 1").unwrap());
    run_more(&mut app, "wait 200");
    let said = refusals(&app);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains(".broken"), "{said:?}");
}

/// The test mods with a mod `extra` of a gem and a lantern, for test
/// `name`: its folder, the mods' and a script that plays them.
fn with_an_extra_mod(name: &str) -> (PathBuf, PathBuf, Script) {
    let (mods, script) = copied_mods(name);
    let extra = mods.join("extra");
    for (path, text) in [
        (
            "mod.json5",
            r#"{ id: "extra", name: "Extra", version: "0.1.0", dependencies: ["fixture"] }"#,
        ),
        (
            "items/gem.json5",
            r#"{ name: "Gem", texture: "fixture:moss", weight: 1, category: "fixture:materials" }"#,
        ),
        (
            "blocks/lantern.json5",
            r#"{ name: "Lantern", model: "fixture:cube", textures: { all: "fixture:glass" },
                hardness: 1, weight: 1, category: "fixture:building" }"#,
        ),
    ] {
        let path = extra.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    (extra, mods, script)
}

/// What a player carries, what's in a crate and a block of a mod that's
/// gone are all there again once it's back, though the world was played
/// and saved without it.
#[test]
fn a_session_without_a_mod_loses_nothing_of_its() {
    let (extra, mods, script) = with_an_extra_mod("refused-missing");
    let play = || Script::parse(&format!("mods {}\nwait 1", mods.display())).unwrap();
    let folder = temp_folder("refused-missing");
    let crate_at = IVec3::new(64, 70, 64);
    let lantern = IVec3::new(66, 70, 64);

    let carried = |app: &mut App| {
        let world = server(app);
        let mut players = world.query_filtered::<&Inventory, With<Connection>>();
        let inventory = players.single(world).unwrap();
        let entries = inventory.entries().iter();
        entries
            .map(|stack| (stack.item, stack.count, stack.data.missing.clone()))
            .collect::<Vec<_>>()
    };
    let in_crate = |app: &mut App| {
        server(app)
            .run_system_once(move |blocks: Res<BlockEntities>, slots: Query<&Slots>| {
                let entity = blocks.get(crate_at).expect("the crate");
                let stack = slots.get(entity).unwrap().0[0].slots[0].clone().unwrap();
                (stack.item, stack.count)
            })
            .unwrap()
    };
    let block_at = |app: &mut App| {
        server(app)
            .run_system_once(move |voxels: Voxels| voxels.block(lantern))
            .unwrap()
    };

    let mut app = game(&folder, script);
    let content = app.world().resource::<Content>().clone();
    assert!(content.errors.is_empty(), "{:?}", content.errors);
    run_more(
        &mut app,
        "fill 64 70 64 64 70 64 crate\nfill 66 70 64 66 70 64 extra:lantern\n\
         give extra:gem 40\nwait 3\nput 64 70 64 items 7 extra:gem\nwait 3",
    );
    let gem = content.default_item("extra:gem").unwrap();
    let before = carried(&mut app);
    assert!(before.contains(&(gem, 40, None)), "{before:?}");
    assert_eq!(in_crate(&mut app), (gem, 7));
    let placed = block_at(&mut app);
    exit(app);

    // Twice without it, changing the chunk, so everything's saved again.
    let aside = mods.with_extension("aside");
    std::fs::rename(&extra, &aside).unwrap();
    for x in [68, 69] {
        let mut app = game(&folder, play());
        let left = if x == 68 { 40 } else { 35 };
        let missing = (ItemState::MISSING, left, Some("extra:gem".to_owned()));
        assert!(carried(&mut app).contains(&missing));
        assert_eq!(in_crate(&mut app), (ItemState::MISSING, 7));
        if x == 68 {
            // They're on the inventory screen, and can be thrown away.
            run_more(
                &mut app,
                "hold MouseLeft 1\nwait 1\nhold KeyC 1\nwait 2\nhold KeyE 1\nwait 3",
            );
            let mut listed = app.world_mut().query::<&ListEntry>();
            let gems = (listed.iter(app.world())).find(|e| e.stack.item == ItemState::MISSING);
            let mut some = gems.expect("on the screen").stack.clone();
            some.count = 5;
            app.world_mut()
                .write_message(ToServer(ClientMessage::Drop(some)));
            run_more(&mut app, "wait 5");
        }
        assert!(block_at(&mut app).is_some_and(VoxelBlock::is_air));
        run_more(&mut app, &format!("fill {x} 70 64 {x} 70 64 glass\nwait 2"));
        exit(app);
    }

    std::fs::rename(&aside, &extra).unwrap();
    let mut app = game(&folder, play());
    assert!(carried(&mut app).contains(&(gem, 35, None)));
    assert_eq!(in_crate(&mut app), (gem, 7));
    assert_eq!(block_at(&mut app), placed);
    let world = server(&mut app);
    let mut dropped = world.query::<&DroppedItem>();
    let dropped: Vec<_> = (dropped.iter(world))
        .map(|item| item.stack.clone())
        .collect();
    assert_eq!(dropped, [ItemStack::new(gem, 5)]);
}

/// With mods that didn't all load, playing a world or making one asks
/// first: **Back** goes back to the list, **Play anyway** plays.
#[test]
fn mods_that_didnt_load_are_warned_about_before_playing() {
    let (mods, script) = copied_mods("refused-errors");
    std::fs::write(mods.join("fixture/items/stick.json5"), "{ name: ").unwrap();
    let worlds = temp_folder("refused-errors");
    let saved = create_world(&worlds, "Alps", 1, HOME).unwrap();
    let mut app = test_game(script);
    app.insert_resource(WorldsFolder(worlds.clone()));
    settle(&mut app);
    let leave = |app: &mut App| {
        run_more(app, "hold MouseLeft 1\nwait 1\nhold Escape 1\nwait 2");
        click(app, "Save and leave");
        click(app, "Singleplayer");
    };
    leave(&mut app);

    click(&mut app, "World: Alps");
    assert_eq!(page(&mut app), Some(MenuPage::ModErrors));
    assert_eq!(state(&app), GameState::Menu);
    let mut texts = app.world_mut().query::<&Text>();
    let listed = texts
        .iter(app.world())
        .any(|text| text.0.contains("stick.json5"));
    assert!(listed);
    click(&mut app, "Back");
    assert_eq!(page(&mut app), Some(MenuPage::Worlds));
    click(&mut app, "World: Alps");
    click(&mut app, "Play anyway");
    assert_eq!(state(&app), GameState::Playing);
    assert_eq!(app.world().resource::<WorldFolder>().0, saved);

    settle(&mut app);
    leave(&mut app);
    click(&mut app, "New world");
    click(&mut app, "Create");
    assert_eq!(page(&mut app), Some(MenuPage::ModErrors));
    assert_eq!(std::fs::read_dir(&worlds).unwrap().count(), 1, "not yet");
    click(&mut app, "Play anyway");
    assert_eq!(state(&app), GameState::Playing);
    assert_eq!(std::fs::read_dir(&worlds).unwrap().count(), 2);
}
