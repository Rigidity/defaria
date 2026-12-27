//! The server in the game's own process on a thread of its own
//! (`integrated::ServerThread`), as the windowed game runs it: it plays,
//! saves the world when the game exits or the player leaves, and stops
//! for the host's `/stop`. It runs in real time, so these tests take a few
//! seconds of it.

use std::time::{Duration, Instant};

use bevy::{ecs::system::RunSystemOnce, prelude::*};
use defaria_client::{net::ServerConnection, session::GameState, settings::PlayerSettings};
use defaria_core::{
    content::block,
    day::WorldTime,
    net::ClientMessage,
    network::TICKS_PER_SECOND,
    save::{WorldFolder, open_world},
    testing::temp_folder,
    world::{ChunkMap, Voxels},
};

use crate::{
    IntegratedServer, ServerThread,
    headless::{Script, test_game},
    integrated::DistancesFromSettings,
};

/// Where the tests build: near where they put the camera.
const AT: IVec3 = IVec3::new(8, 70, 8);

/// A game playing the world in `folder`, its server on a thread or not,
/// running `script`.
fn game(folder: &std::path::Path, thread: bool, script: &str) -> App {
    let mut app = test_game(Script::parse(script).unwrap());
    app.insert_resource(WorldFolder(folder.to_path_buf()));
    if thread {
        app.insert_resource(ServerThread);
    }
    app
}

/// Updates `app` until `done`, failing after a minute of real time.
fn until(app: &mut App, mut done: impl FnMut(&mut App) -> bool) {
    let start = Instant::now();
    while !done(app) {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "it never happened"
        );
        app.update();
    }
}

fn voxel(app: &mut App, at: IVec3) -> Option<defaria_core::content::BlockState> {
    app.world_mut()
        .run_system_once(move |voxels: Voxels| voxels.get(at))
        .unwrap()
}

/// On its thread, the server plays the world (what a command builds
/// reaches the client) and can't be reached into; the game exiting saves
/// it, and the next run, in step, finds what was built.
#[test]
fn a_server_on_its_own_thread_plays_and_saves_on_exit() {
    let folder = temp_folder("server-thread-exit");
    let mut app = game(
        &folder,
        true,
        &format!(
            "camera 8 80 8 0 -60\nsettle\nfill {0} {1} {2} {0} {1} {2} glass\nwait 5",
            AT.x, AT.y, AT.z
        ),
    );
    until(&mut app, |app| app.should_exit().is_some());
    assert_eq!(app.should_exit(), Some(AppExit::Success));
    let server = app.world().non_send::<IntegratedServer>();
    assert!(server.on_a_thread());
    assert!(server.app().is_none());
    assert_eq!(voxel(&mut app, AT), Some(block("glass")));
    drop(app);

    let mut again = game(&folder, false, "camera 8 80 8 0 -60\nsettle\nwait 100000");
    until(&mut again, settled);
    assert_eq!(
        voxel(&mut again, AT),
        Some(block("glass")),
        "the world was saved when the game exited"
    );
}

/// Whether the script has got past its `settle` to its last `wait`.
fn settled(app: &mut App) -> bool {
    let runner = app
        .world()
        .resource::<crate::headless::runner::ScriptRunner>();
    runner.commands.is_empty() && runner.settling.is_none()
}

/// Leaving for the menu stops the server on its thread, saving the world;
/// playing it again starts another, which finds what was built. (The
/// script goes on waiting meanwhile: its end would exit the game.)
#[test]
fn leaving_saves_and_playing_again_starts_another() {
    let folder = temp_folder("server-thread-leave");
    let mut app = game(
        &folder,
        true,
        &format!(
            "camera 8 80 8 0 -60\nsettle\nfill {0} {1} {2} {0} {1} {2} glass\nwait 100000",
            AT.x, AT.y, AT.z
        ),
    );
    until(&mut app, |app| voxel(app, AT) == Some(block("glass")));
    (app.world_mut().resource_mut::<NextState<GameState>>()).set(GameState::Menu);
    app.update();
    assert!(app.world().get_non_send::<IntegratedServer>().is_none());
    // Saved: another server, in step, reads it (the player back where it
    // was, by it).
    app.world_mut().remove_resource::<ServerThread>();
    app.insert_resource(WorldFolder(folder.clone()));
    (app.world_mut().resource_mut::<NextState<GameState>>()).set(GameState::Playing);
    until(&mut app, |app| voxel(app, AT).is_some());
    assert!(!app.world().non_send::<IntegratedServer>().on_a_thread());
    assert_eq!(voxel(&mut app, AT), Some(block("glass")));
}

/// How far out the player has the land drawn takes effect as they play:
/// the server on its thread loads more of it, and lets it go again.
#[test]
fn the_view_distance_changes_while_playing() {
    let folder = temp_folder("server-thread-distance");
    let mut app = game(&folder, true, "camera 8 80 8 0 -60\nsettle\nwait 100000");
    let set = |app: &mut App, distance: i32| {
        let settings = &mut app.world_mut().resource_mut::<PlayerSettings>().0;
        settings.render_distance = distance;
        settings.simulation_distance = 4;
    };
    let chunks = |app: &App| app.world().resource::<ChunkMap>().len();
    app.insert_resource(DistancesFromSettings);
    set(&mut app, 6);
    until(&mut app, settled);
    let near = chunks(&app);
    set(&mut app, 12);
    until(&mut app, |app| chunks(app) > near * 2);
    set(&mut app, 6);
    until(&mut app, |app| chunks(app) < near * 2);
}

/// Sends `message` to the server, as the client would.
fn send(app: &mut App, message: ClientMessage) {
    app.world_mut()
        .resource_mut::<ServerConnection>()
        .0
        .send(message);
}

/// The host's `/stop` stops the server on its thread, saving the world,
/// and the game goes back to the menu.
#[test]
fn stop_on_a_thread_saves_and_goes_back_to_the_menu() {
    let folder = temp_folder("server-thread-stop");
    let mut app = game(
        &folder,
        true,
        &format!(
            "camera 8 80 8 0 -60\nsettle\nfill {0} {1} {2} {0} {1} {2} glass\nwait 100000",
            AT.x, AT.y, AT.z
        ),
    );
    until(&mut app, |app| voxel(app, AT) == Some(block("glass")));
    send(
        &mut app,
        ClientMessage::Command {
            id: 1,
            line: "stop".into(),
        },
    );
    until(&mut app, |app| {
        *app.world().resource::<State<GameState>>().get() == GameState::Menu
    });
    assert!(app.world().get_non_send::<IntegratedServer>().is_none());
    drop(app);

    let mut again = game(&folder, false, "camera 8 80 8 0 -60\nsettle\nwait 100000");
    until(&mut again, settled);
    assert_eq!(voxel(&mut again, AT), Some(block("glass")));
}

/// Paused, the server on its thread stands still, in real time as it
/// runs: the time it saves is about where it was when the player paused,
/// not seconds on.
#[test]
fn a_server_on_a_thread_pauses_with_the_player() {
    let folder = temp_folder("server-thread-pause");
    let mut app = game(&folder, true, "camera 8 80 8 0 -60\nsettle\nwait 100000");
    until(&mut app, settled);
    let paused_at = app.world().resource::<WorldTime>().ticks;
    send(&mut app, ClientMessage::Paused(true));
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        app.update();
    }
    send(
        &mut app,
        ClientMessage::Command {
            id: 1,
            line: "stop".into(),
        },
    );
    until(&mut app, |app| {
        *app.world().resource::<State<GameState>>().get() == GameState::Menu
    });
    let saved = open_world(&folder, 0, "")
        .unwrap()
        .time
        .expect("the time, saved");
    // Five seconds on would be a hundred ticks; the client's clock may be
    // up to a second behind the server's.
    let second = u64::from(TICKS_PER_SECOND);
    assert!(
        saved < paused_at + 2 * second,
        "paused at {paused_at}, but saved at {saved}"
    );
}
