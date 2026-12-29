//! Hot reloading mods while a world is played (`mod_reload`).
//!
//! The game's script is kept going throughout ([`play_until`]): a
//! headless run's script that ends exits the game, which stops and saves
//! the world, and the reload must be what saves it here.

use std::{path::Path, time::Duration};

use bevy::prelude::*;
use defaria_client::{chat::ChatLog, menu::MenuPage, session::GameState};
use defaria_core::{
    content::{BlockState, Content, TEST_MODS_DIR, assets_dir},
    identity::PlayerId,
    player::{LocalPlayer, Look},
    save::{DataFolder, WorldFolder, WorldUnsaved},
    testing::{temp_folder, test_mods},
    world::{Chunk, ChunkCoord},
};
use defaria_server::save::player as file;

use super::menus::{page, state};
use crate::{
    headless::{Script, finish_saving, runner::ScriptRunner, server, server_world, test_game},
    mod_reload::{WatchMods, reload_content},
};

const STONE: &str = "fixture:stone";
/// Where the tests put their stone: in the air, near the camera.
const POS: IVec3 = IVec3::new(8, 95, 12);
/// A block for the fixture mod that sorts before stone, so stone and
/// everything after it are numbered one state higher with it.
const FIRST: (&str, &str) = (
    "blocks/aaa.json5",
    r#"{ model: "cube", textures: { all: "glass" } }"#,
);
/// How long a test waits for something that takes real time (the watcher
/// looks at the files by the clock): long, for a busy CI machine; a
/// passing test is done as soon as it happens.
const PATIENCE: Duration = Duration::from_secs(60);

/// The block at `pos` in `world`'s chunks (the client's or the server's).
fn voxel(world: &mut World, pos: IVec3) -> BlockState {
    let (coord, local) = ChunkCoord::split(pos);
    let mut chunks = world.query::<(&ChunkCoord, &Chunk)>();
    chunks
        .iter(world)
        .find(|(c, _)| **c == coord)
        .map_or(BlockState::AIR, |(_, chunk)| chunk.at(local))
}

/// The test mods, with `change` made to the fixture's files.
fn changed_fixture(
    change: impl FnOnce(&mut std::collections::BTreeMap<String, String>),
) -> Content {
    let mut mods = test_mods(&[]);
    let fixture = mods
        .iter_mut()
        .find(|m| m.dir.ends_with("fixture"))
        .unwrap();
    change(&mut fixture.files);
    let content = Content::from_mods(mods);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    content
}

/// The test mods with [`FIRST`] added.
fn with_a_first_block() -> Content {
    changed_fixture(|files| {
        files.insert(FIRST.0.into(), FIRST.1.into());
    })
}

/// Where the local player's feet are, and which way it looks.
fn local_player(app: &mut App) -> (Vec3, Look) {
    let mut players = app
        .world_mut()
        .query_filtered::<(&Transform, &Look), With<LocalPlayer>>();
    let (transform, look) = players.single(app.world()).unwrap();
    (transform.translation, *look)
}

fn chat_says(app: &App, start: &str) -> bool {
    app.world()
        .resource::<ChatLog>()
        .lines
        .iter()
        .any(|(line, _)| line.text.starts_with(start))
}

/// The test game, playing a world in a folder of its own named `name`,
/// its script not yet started.
fn game_on_disk(name: &str) -> App {
    on_disk(name, test_game(Script::parse("wait 1").unwrap()))
}

/// [`game_on_disk`], playing a copy of the test mods (an absolute folder
/// reads as it is, wherever `assets/` is), which it returns.
fn game_on_copied_mods(name: &str) -> (App, std::path::PathBuf) {
    let (mods, script) = copied_mods(name);
    (on_disk(name, test_game(script)), mods)
}

/// A copy of the test mods for test `name`, and a script that plays it.
pub(super) fn copied_mods(name: &str) -> (std::path::PathBuf, Script) {
    let mods = temp_folder(&format!("{name}-mods")).join("mods");
    copy_folder(&assets_dir().join(TEST_MODS_DIR), &mods);
    let script = Script::parse(&format!("mods {}\nwait 1", mods.display())).unwrap();
    (mods, script)
}

fn on_disk(name: &str, mut app: App) -> App {
    app.insert_resource(WorldFolder(temp_folder(name)))
        .insert_resource(DataFolder(temp_folder(&format!("{name}-data"))));
    app
}

/// Runs `script` on `app`, then steps it until `done`, for at most
/// [`PATIENCE`] of real time, its script waiting meanwhile, so it never
/// ends.
fn play_until(app: &mut App, script: &str, mut done: impl FnMut(&mut App) -> bool) {
    let script = Script::parse(&format!("{script}\nwait 1000000")).unwrap();
    let mut runner = app.world_mut().resource_mut::<ScriptRunner>();
    // In place of what's left of the last: its endless wait too.
    runner.commands.clear();
    runner.waiting = 0;
    runner.commands.extend(script.commands);
    let start = std::time::Instant::now();
    while !done(app) {
        assert!(start.elapsed() < PATIENCE, "it never happened");
        assert!(app.should_exit().is_none(), "the game exited");
        app.update();
    }
}

/// Steps `app` `frames` frames, its script waiting.
fn play_frames(app: &mut App, frames: u32) {
    let mut stepped = 0;
    play_until(app, "", |_| {
        stepped += 1;
        stepped > frames
    });
}

/// Settles around the camera, fills [`POS`] with stone and steps until
/// the client has it: the scene the tests reload.
fn build_the_scene(app: &mut App) -> BlockState {
    let stone = app
        .world()
        .resource::<Content>()
        .default_state(STONE)
        .unwrap();
    let script = format!(
        "camera 8.5 100.5 8.5 70 -40\nsettle\nfill {x} {y} {z} {x} {y} {z} stone",
        x = POS.x,
        y = POS.y,
        z = POS.z,
    );
    play_until(app, &script, |app| voxel(app.world_mut(), POS) == stone);
    stone
}

/// Steps until the reload has restarted the world and the client has the
/// stone back, numbered as `new`.
fn until_reloaded(app: &mut App, new: BlockState) {
    play_until(app, "", |app| {
        chat_says(app, "Mods reloaded") && voxel(app.world_mut(), POS) == new
    });
}

/// In a world on disk: new content restarts the world with it, where the
/// player was and looking where it looked. The block placed before comes
/// back as the same block, numbered as the new content numbers it, on
/// both sides.
#[test]
fn reloading_restarts_the_world_with_the_new_content() {
    let mut app = game_on_disk("mod-reload");
    let old = build_the_scene(&mut app);
    let before = local_player(&mut app);

    let content = with_a_first_block();
    let new = content.default_state(STONE).unwrap();
    assert_ne!(new, old, "the test needs stone to be numbered differently");
    reload_content(app.world_mut(), content).unwrap();
    until_reloaded(&mut app, new);

    for content in [
        app.world().resource::<Content>(),
        server_world(&app).resource::<Content>(),
    ] {
        assert_eq!(content.default_state(STONE), Some(new));
        assert!(content.block("fixture:aaa").is_some());
    }
    assert_eq!(voxel(server(&mut app), POS), new);
    // Back where it was (it was flying, so it hasn't fallen), looking the
    // same way.
    play_frames(&mut app, 30);
    let (feet, look) = local_player(&mut app);
    assert!(feet.distance(before.0) < 0.5, "{feet} {}", before.0);
    assert!(
        (look.yaw - before.1.yaw).abs() < 1e-5,
        "{look:?} {:?}",
        before.1
    );
    assert!(
        (look.pitch - before.1.pitch).abs() < 1e-5,
        "{look:?} {:?}",
        before.1
    );
}

/// Content that no longer defines a block the world had is put in
/// place all the same, with a warning in the chat naming what went.
#[test]
fn a_reload_that_removes_blocks_warns() {
    let mut app = game_on_disk("mod-reload-removes");
    let old = build_the_scene(&mut app);
    let without = changed_fixture(|files| {
        files.remove("blocks/bluebell.json5");
        files.remove("items/bluebell.json5");
    });
    // The bluebell came before stone: stone is numbered one lower now.
    let new = without.default_state(STONE).unwrap();
    assert_ne!(new, old);
    reload_content(app.world_mut(), without).unwrap();
    until_reloaded(&mut app, new);
    assert!(chat_says(
        &app,
        "No mod defines fixture:bluebell any more: they're missing from this world until one does"
    ));
    assert_eq!(voxel(server(&mut app), POS), new);
    assert!(
        app.world()
            .resource::<Content>()
            .block("fixture:bluebell")
            .is_none()
    );
}

/// A world that isn't all saved as a reload restarts it says so in the
/// chat, and not on the menu later.
#[test]
fn a_reload_that_cant_save_says_so() {
    let mut app = game_on_disk("mod-reload-unsaved");
    build_the_scene(&mut app);
    let id = {
        let world = server(&mut app);
        *world.query::<&PlayerId>().single(world).unwrap()
    };
    let folder = app.world().resource::<WorldFolder>().0.clone();
    let path = file::path(&folder, id);
    // Where they are, to come back near the stone.
    play_until(&mut app, "save", |_| path.exists());
    // A folder where their file is written first.
    let mut blocked = path.into_os_string();
    blocked.push(".tmp");
    finish_saving(&mut app);
    std::fs::create_dir(&blocked).unwrap();
    let content = with_a_first_block();
    let new = content.default_state(STONE).unwrap();
    reload_content(app.world_mut(), content).unwrap();
    until_reloaded(&mut app, new);
    assert!(chat_says(&app, "Not all of this world was saved"));
    std::fs::remove_dir(&blocked).unwrap();
    let mut next = app.world_mut().resource_mut::<NextState<GameState>>();
    next.set(GameState::Menu);
    play_frames(&mut app, 3);
    assert_eq!(state(&app), GameState::Menu);
    assert_eq!(page(&mut app), Some(MenuPage::Main));
    assert!(!app.world().contains_resource::<WorldUnsaved>());
}

/// A world that a reload can neither save nor open again goes to the menu,
/// which says both.
#[test]
fn a_reload_that_cant_save_or_open_says_both() {
    let mut app = game_on_disk("mod-reload-unopened");
    build_the_scene(&mut app);
    // A folder where the world's file is written first, as it's saved and as
    // it's opened.
    let folder = app.world().resource::<WorldFolder>().0.clone();
    finish_saving(&mut app);
    std::fs::create_dir(folder.join("world.json5.tmp")).unwrap();
    reload_content(app.world_mut(), with_a_first_block()).unwrap();
    play_until(&mut app, "", |app| state(app) == GameState::Menu);
    play_frames(&mut app, 3);
    assert_eq!(page(&mut app), Some(MenuPage::WorldRefused));
    let world = app.world_mut();
    let mut texts = world.query::<&Text>();
    assert!(
        (texts.iter(world)).any(|text| text.starts_with("It wasn't all saved before that")),
        "the page says what's lost"
    );
}

/// A world kept in memory has nowhere to come back from: it plays on
/// with the content it has.
#[test]
fn a_world_in_memory_keeps_its_content() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    play_frames(&mut app, 20);
    let before = app.world().resource::<Content>().fingerprint();
    assert!(reload_content(app.world_mut(), with_a_first_block()).is_err());
    play_frames(&mut app, 10);
    assert_eq!(app.world().resource::<Content>().fingerprint(), before);
    assert_eq!(server(&mut app).resource::<Content>().fingerprint(), before);
}

/// At the menu, the new content just takes the old one's place.
#[test]
fn at_the_menu_the_content_is_replaced() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    play_frames(&mut app, 5);
    app.world_mut()
        .resource_mut::<NextState<GameState>>()
        .set(GameState::Menu);
    app.update();
    let content = with_a_first_block();
    let fingerprint = content.fingerprint();
    reload_content(app.world_mut(), content).unwrap();
    assert_eq!(app.world().resource::<Content>().fingerprint(), fingerprint);
}

/// Leaving for the menu in the same frame as a reload goes to the menu,
/// which takes the new content and forgets the world.
#[test]
fn leaving_as_the_mods_reload_goes_to_the_menu() {
    let mut app = game_on_disk("mod-reload-leaving");
    build_the_scene(&mut app);
    app.world_mut()
        .resource_mut::<NextState<GameState>>()
        .set(GameState::Menu);
    let content = with_a_first_block();
    let fingerprint = content.fingerprint();
    reload_content(app.world_mut(), content).unwrap();
    app.update();
    assert_eq!(
        *app.world().resource::<State<GameState>>().get(),
        GameState::Menu
    );
    assert_eq!(app.world().resource::<Content>().fingerprint(), fingerprint);
    assert!(!app.world().contains_resource::<WorldFolder>());
    assert!(!app.world().contains_non_send::<crate::IntegratedServer>());
}

/// The `reload-mods` command reloads a world on disk when its mods
/// changed, and does nothing when they didn't; in a world kept in memory
/// it fails the run.
#[test]
fn the_reload_mods_command_reloads() {
    let (mut app, mods) = game_on_copied_mods("mod-reload-command");
    // Done once all but the endless wait has run.
    play_until(&mut app, "settle\nreload-mods", |app| {
        app.world().resource::<ScriptRunner>().commands.is_empty()
    });
    play_frames(&mut app, 10);
    assert!(
        !chat_says(&app, "Mods"),
        "nothing changed, so nothing reloads"
    );
    std::fs::write(mods.join("fixture").join(FIRST.0), FIRST.1).unwrap();
    play_until(&mut app, "reload-mods", |app| {
        chat_says(app, "Mods reloaded")
    });
    assert!(
        app.world()
            .resource::<Content>()
            .block("fixture:aaa")
            .is_some()
    );
}

/// The `reload-mods` command fails the run when the reload is refused:
/// here, changed mods in a world kept in memory.
#[test]
fn a_refused_reload_mods_fails_the_run() {
    let (mods, script) = copied_mods("mod-reload-command-refused");
    let mut app = test_game(script);
    play_frames(&mut app, 10);
    std::fs::write(mods.join("fixture").join(FIRST.0), FIRST.1).unwrap();
    let script = Script::parse("reload-mods\nwait 5").unwrap();
    let mut runner = app.world_mut().resource_mut::<ScriptRunner>();
    runner.commands.clear();
    runner.waiting = 0;
    runner.commands.extend(script.commands);
    let exit = (0..600).find_map(|_| {
        app.update();
        app.should_exit()
    });
    assert!(exit.as_ref().is_some_and(AppExit::is_error), "{exit:?}");
    assert!(chat_says(&app, "Mods changed, but this world isn't saved"));
}

/// Copies the folder `from` into `to`, as it is.
fn copy_folder(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Through the watcher, on a copy of the test mods: a broken file is
/// reported and changes nothing; fixing it reloads the world with it, the
/// stone renumbered on both sides.
#[test]
fn editing_the_mods_on_disk_reloads_them() {
    let (mut app, mods) = game_on_copied_mods("mod-reload-watched");
    app.insert_resource(WatchMods);
    let old = build_the_scene(&mut app);
    let before = app.world().resource::<Content>().fingerprint();

    let block = mods.join("fixture").join(FIRST.0);
    std::fs::write(&block, "{ this isn't json5").unwrap();
    play_until(&mut app, "", |app| chat_says(app, "Mods not reloaded"));
    assert_eq!(app.world().resource::<Content>().fingerprint(), before);

    std::fs::write(&block, FIRST.1).unwrap();
    let new = with_a_first_block().default_state(STONE).unwrap();
    assert_ne!(new, old);
    until_reloaded(&mut app, new);
    assert_eq!(voxel(server(&mut app), POS), new);
    for content in [
        app.world().resource::<Content>(),
        server_world(&app).resource::<Content>(),
    ] {
        assert!(content.block("fixture:aaa").is_some());
    }
}

/// A script-spawned body is shared while present, but belongs to neither
/// the player's save nor the planet's chunks.
#[test]
fn wanderers_leave_with_the_planet_and_world() {
    use defaria_core::replication::Rig;
    use defaria_server::script::wander::WanderPose;
    let (mods, script) = copied_mods("wanderers");
    let trial = mods.join("encounter");
    std::fs::create_dir_all(trial.join("scripts")).unwrap();
    std::fs::write(
        trial.join("mod.json5"),
        r#"{ id:"encounter", name:"Encounter", main:"test", dependencies:["fixture"] }"#,
    )
    .unwrap();
    std::fs::write(
        trial.join("scripts/test.luau"),
        r#"
local v = vector.create
commands.register("encounter", "", function(player, args)
    local at = v(math.floor(player.pos.x),70,86)
    local options = {
        item = "fixture:stone", near = "fixture:glass", speed = .5, radius = 3,
        shy = 3, release = 4, transition = .2, chance = .5, rest = 1, linger = 2,
        parts = {{ size=v(.5,.2,.5), rest=v(0,.1,0), moving=v(0,.6,0),
                   rotation=vector.zero, turn=v(0,20,0) }},
    }
    if args[1] == "crowd" then
        for i = 1, 32 do assert(world.wander(at, options)) end
        return not world.wander(at, options), "crowd"
    elseif args[1] == "wet" then
        return not world.wander(at, options), "wet"
    end
    return world.wander(at, options), "encounter"
end)
"#,
    )
    .unwrap();
    let mut app = on_disk("wanderers", test_game(script));
    let count = |world: &mut World| world.query::<&Rig>().iter(world).count();
    let spawn = "camera 64.5 71.6 91.5 0 -10\nsettle\nfill 60 69 82 68 69 90 stone\nfill 60 70 82 68 74 90 air\nwait 5\ncommand encounter\nwait 40";
    let run = |app: &mut App, lines: &str| {
        play_until(app, lines, |app| {
            app.world().resource::<ScriptRunner>().commands.is_empty()
        });
    };
    run(&mut app, spawn);
    assert_eq!(count(app.world_mut()), 1);
    let body = |world: &mut World| {
        let pose = world.query::<&WanderPose>().single(world).unwrap();
        (pose.extension, pose.feet)
    };
    let (open, first) = body(server(&mut app));
    assert_eq!(open, 1.);
    assert_ne!(first, bevy::math::DVec3::new(64.5, 70., 86.5));
    run(&mut app, "camera 64.5 71.6 87.5 0 -30\nwait 35");
    let (closed, still) = body(server(&mut app));
    assert_eq!(closed, 0.);
    run(&mut app, "wait 25");
    assert_eq!(body(server(&mut app)).1, still);
    run(&mut app, "camera 64.5 71.6 93 0 -10\nwait 35");
    assert_eq!(body(server(&mut app)).0, 1.);
    run(&mut app, "wait 1\nplanet fixture:masses\nwait 5\nsettle");
    assert_eq!(count(app.world_mut()), 0);
    assert_eq!(count(server(&mut app)), 0);
    if let Some(home) = app
        .world_mut()
        .non_send_mut::<crate::IntegratedServer>()
        .planet_mut("fixture:home")
    {
        assert_eq!(count(home.world_mut()), 0);
    }
    run(&mut app, "wait 1\nplanet fixture:home\nwait 5\nsettle");
    assert_eq!(count(app.world_mut()), 0);
    // At this distance f32 would round even the voxel centre away.
    // Only the step east is open. Check the server, the interpolated
    // snapshot and the local transform after the camera origin shifts.
    run(
        &mut app,
        "camera 9999900.25 71.6 91.5 0 -10
settle
fill 9999900 69 86 9999901 69 86 stone
fill 9999899 70 85 9999902 74 92 air
fill 9999899 70 86 9999899 70 86 stone
fill 9999900 70 85 9999900 70 85 stone
fill 9999900 70 87 9999900 70 87 stone
wait 5
command encounter
wait 50",
    );
    let (open, at) = body(server(&mut app));
    assert_eq!(open, 1.);
    assert!((9_999_900.5..9_999_901.).contains(&at.x), "{at}");
    let world = app.world_mut();
    let (drawn, transform) = world
        .query_filtered::<(&defaria_client::replication::DrawnPose, &Transform), With<Rig>>()
        .single(world)
        .unwrap();
    let (shown, local) = (drawn.0, transform.translation);
    assert_eq!(shown.extension, 255);
    assert!(
        shown.feet.x > 9_999_900.5 && shown.feet.x <= at.x,
        "{shown:?} vs {at}"
    );
    let mut origin = bevy::ecs::system::SystemState::<defaria_client::origin::Origin>::new(world);
    assert!(origin.get(world).unwrap().world(local).distance(shown.feet) < 0.0001);
    // Removing the destination mid-step frees the slot. Water in the
    // remaining cell keeps it empty even with its floor intact.
    run(&mut app, "fill 9999901 69 86 9999901 69 86 air\nwait 10");
    assert_eq!(count(server(&mut app)), 0);
    assert_eq!(count(app.world_mut()), 0);
    let wet = |world: &mut World| {
        let (coord, local) = ChunkCoord::split(IVec3::new(9_999_900, 70, 86));
        let (_, chunk) = world
            .query::<(&ChunkCoord, &Chunk)>()
            .iter(world)
            .find(|(at, _)| **at == coord)
            .unwrap();
        chunk.fluid_at(local).is_some()
    };
    run(
        &mut app,
        "fill 9999901 70 86 9999901 70 86 stone\nwait 5\npour 9999900 70 86 water 1\nwait 3",
    );
    assert!(wet(server(&mut app)));
    run(&mut app, "command encounter wet\nwait 5");
    assert_eq!(count(server(&mut app)), 0);
    // Fill with air directly. Stone would push the water up, letting it
    // fall back into the cell when the stone was removed.
    run(&mut app, "fill 9999900 70 86 9999900 70 86 air\nwait 3");
    assert!(!wet(server(&mut app)));
    run(&mut app, "command encounter crowd\nwait 10");
    assert_eq!(count(server(&mut app)), 32);
    assert_eq!(count(app.world_mut()), 32);
    std::fs::write(mods.join("fixture").join(FIRST.0), FIRST.1).unwrap();
    play_until(&mut app, "reload-mods", |app| {
        chat_says(app, "Mods reloaded")
    });
    run(&mut app, "wait 10\nsettle");
    assert_eq!(count(server(&mut app)), 0);
    assert_eq!(count(app.world_mut()), 0);
}
