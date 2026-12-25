use std::time::Duration;

use bevy::{app::ScheduleRunnerPlugin, prelude::*, window::PresentMode};
use defaria::{
    Cli, DevToolsPlugin, ExitOnRefusal, GamePlugin, ServerThread,
    connecting::ConnectOnStart,
    dedicated,
    headless::{self, HeadlessPlugin, Script},
    signals::{StopSignalsPlugin, log_plugin},
};
use defaria_client::session::{StartAtMenu, WorldsFolder};
use defaria_core::{
    content::ModsFolder,
    save::{self, DataFolder, WorldFolder},
    streaming::StreamingSettings,
};

fn main() -> AppExit {
    // `content-check` and `content-schema` are tools, not the game, and
    // `editor` is the content editor.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "editor") {
        return defaria::editor::run(&args[1..]);
    }
    if let Some(code) = defaria::content_tools::run(&args) {
        return if code == std::process::ExitCode::SUCCESS {
            AppExit::Success
        } else {
            AppExit::error()
        };
    }
    let cli = Cli::from_args(std::env::args().skip(1));
    if cli.server {
        return dedicated::run(dedicated::DedicatedSettings {
            port: cli.port,
            world: cli.world,
            radius: cli.radius,
            simulation: cli.simulation,
            data: cli.data.or_else(save::data_dir),
            mods: cli.mods,
        });
    }
    let mut app = App::new();
    // `--connect` waits at the menu, connecting in the background, and
    // plays once it has (a headless run with nobody to read why it failed
    // exits).
    if let Some(address) = cli.connect.clone() {
        app.insert_resource(ConnectOnStart {
            address,
            exit_on_failure: cli.headless.is_some(),
        })
        .insert_resource(StartAtMenu);
    }
    // `--world` plays that world at once. Otherwise the game opens at the
    // main menu, and headless runs play a world in memory, so every run of
    // a scenario starts from the same world; their world list (reached
    // through the pause menu) is a folder of their own, never the player's.
    match cli.world.clone() {
        Some(folder) => {
            app.insert_resource(WorldFolder(folder));
            if cli.headless.is_some() {
                app.insert_resource(ExitOnRefusal);
            }
        }
        // A windowed screenshot (`cargo shot`) is of a world, in memory.
        None if cli.headless.is_none() && cli.screenshot.is_none() => {
            app.insert_resource(StartAtMenu);
        }
        None => {}
    }
    // The game's data folder: the install's identity and the worlds. A
    // headless run's is its own, never the player's, so it plays as
    // someone new and its world list is empty.
    let run_data = std::env::temp_dir().join(format!("defaria-headless-{}", std::process::id()));
    let data = match (&cli.data, &cli.headless) {
        (Some(data), _) => Some(data.clone()),
        (None, Some(_)) => Some(run_data.clone()),
        (None, None) => save::data_dir(),
    };
    if let Some(data) = data {
        app.insert_resource(WorldsFolder(data.join("worlds")))
            .insert_resource(DataFolder(data));
    }

    // The windowed game runs its server on a thread of its own, so what
    // the world simulates never holds up a frame; headless runs keep it in
    // step with the client, so every run of a scenario plays the same,
    // unless they're measuring frame times as a player would see them.
    // (A windowed screenshot is of a world played in step, too.)
    if cli.server_thread || (cli.headless.is_none() && cli.screenshot.is_none()) {
        app.insert_resource(ServerThread);
    }
    let windowed = cli.headless.is_none();
    if let Some(path) = cli.headless {
        let script = match Script::load(&path) {
            Ok(script) => script,
            Err(error) => {
                eprintln!("error: {error}");
                return AppExit::error();
            }
        };
        // Before the game's plugins, which load the content: `--mods`, or
        // the scenario's own `mods` line.
        if let Some(mods) = cli.mods.clone().or_else(|| script.mods.clone()) {
            app.insert_resource(ModsFolder(mods));
        }
        let rendering = !cli.no_render;
        app.add_plugins((
            headless::sized_plugins(rendering, cli.size.unwrap_or(headless::RESOLUTION)),
            // No window means no winit event loop; run frames back to back.
            ScheduleRunnerPlugin::run_loop(Duration::ZERO),
            GamePlugin,
            HeadlessPlugin { script, rendering },
        ));
    } else {
        if let Some(mods) = cli.mods.clone() {
            app.insert_resource(ModsFolder(mods));
        }
        // In dev builds, mods hot reload as they're edited (images and
        // scripts reload through the asset server's file watcher, which
        // only dev builds have).
        #[cfg(feature = "dev")]
        app.insert_resource(defaria::mod_reload::WatchMods);
        app.add_plugins(DefaultPlugins.set(log_plugin()).set(WindowPlugin {
            primary_window: Some(Window {
                title: "Defaria".into(),
                // One frame per display refresh, so motion advances evenly
                // and nothing tears (an uncapped frame rate did both, and
                // felt unsmooth). `--no-vsync` uncaps it to measure speed.
                present_mode: if cli.no_vsync {
                    PresentMode::AutoNoVsync
                } else {
                    PresentMode::AutoVsync
                },
                ..default()
            }),
            ..default()
        }))
        .add_plugins((
            GamePlugin,
            DevToolsPlugin {
                screenshot: cli.screenshot,
            },
            StopSignalsPlugin,
        ));
    }

    if let Some(radius) = cli.radius {
        app.insert_resource(StreamingSettings::out_to(radius));
    }
    if let Some(simulation) = cli.simulation {
        let mut settings = app
            .world_mut()
            .get_resource_or_insert_with(StreamingSettings::default);
        settings.simulation = simulation.clamp(
            *defaria_core::settings::SIMULATION_DISTANCES.start(),
            *defaria_core::settings::SIMULATION_DISTANCES.end(),
        );
    }
    // Played in a window, without either: the player's settings say how
    // far.
    if windowed && cli.radius.is_none() && cli.simulation.is_none() {
        app.insert_resource(defaria::integrated::DistancesFromSettings);
    }
    if let Some(levels) = cli.far {
        app.insert_resource(defaria_client::far::FarOverride(levels));
    }

    let exit = app.run();
    // A headless run's data is its own, and goes with it.
    let _ = std::fs::remove_dir_all(run_data);
    exit
}
