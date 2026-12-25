//! A dedicated server: `defaria server [--port N] [--world DIR] [--radius
//! N] [--simulation N] [--data DIR]`. The server's apps on their own, one
//! for each planet played (`planets`), with no window, sixty frames a
//! second, listening for clients over the network (`quic`). It
//! plays the world in `--world`, or the `server-world` folder in the
//! game's data folder, and saves it as the game does: as chunks unload,
//! every so often, soon after a player leaves, and when it stops, its
//! players with it. Ctrl-C stops it, and so do `SIGTERM` and `SIGHUP`
//! (`signals`).
//!
//! Its standard input is a console: each line is a server command
//! (`defaria_server::command`; a `/` before it is fine), run as the
//! console, which may run any, on the planet the world starts on, and
//! what it answers is printed. `stop`
//! saves the world and stops it; `say` talks to the players; `op` lets a
//! player run commands too (the world's `ops.json5`).
//!
//! A world that can't be opened (its files are damaged or a newer
//! version's, no mod has the planet it's on, or another server or game has
//! it open) stops it from starting, with an error saying why, before it
//! writes anything there. One that can't all be saved as it stops makes it
//! exit with an error too.
//!
//! Its key is the world's `server.pem`, made the first time, so clients
//! that remember it know it's the same server after a restart.
//!
//! It sends its `both` mods to the clients that join (`mod_transfer`); a
//! mod that can't be sent (a file too big, or named oddly) stops it from
//! starting.
//!
//! It never pauses: unlike the server in the game's own process, it
//! doesn't pause with its players (`server::PauseWithPlayers`).

use std::{
    io::{BufRead, Write},
    net::SocketAddr,
    path::PathBuf,
    sync::{Mutex, mpsc},
};

use bevy::{app::TerminalCtrlCHandlerPlugin, log::LogPlugin, prelude::*};
use defaria_core::{
    content::{Content, ModsFolder},
    save::{PlanetToPlay, WorldFolder, WorldLock, check_world},
    streaming::StreamingSettings,
};
use defaria_server::{
    command,
    server::{Incoming, ReceiveSystems},
};

use crate::{
    identity::{Identity, SERVER_KEY_FILE},
    mod_transfer::Offer,
    planets::{BuildPlanet, Planets},
    quic::{self, DEFAULT_PORT, Listener},
    signals::StopSignalsPlugin,
};

/// How the server was asked to run.
pub struct DedicatedSettings {
    pub port: Option<u16>,
    pub world: Option<PathBuf>,
    pub radius: Option<i32>,
    /// How far around each player the world is simulated, in chunks, if
    /// not the default.
    pub simulation: Option<i32>,
    /// The game's data folder, where the default world is.
    pub data: Option<PathBuf>,
    /// The folder of `assets/` to load mods from, if not `mods`.
    pub mods: Option<String>,
}

/// Runs a dedicated server until it's stopped.
pub fn run(settings: DedicatedSettings) -> AppExit {
    let (mut planets, listener) = match start(settings) {
        Ok(started) => started,
        Err(error) => {
            error!("{error}");
            return AppExit::error();
        }
    };
    let console = console();
    let exit = loop {
        let start = std::time::Instant::now();
        for joining in listener.accept() {
            planets.join(joining);
        }
        // The console's commands run on the planet the world starts on.
        let first = planets.first_mut().world_mut();
        let lines = console.try_iter().filter(|line| !line.trim().is_empty());
        first.resource_mut::<command::Console>().lines.extend(lines);
        planets.update(None);
        let replies = std::mem::take(
            &mut planets
                .first_mut()
                .world_mut()
                .resource_mut::<command::Console>()
                .replies,
        );
        print_replies(replies);
        if let Some(exit) = planets.should_exit() {
            planets.stop();
            break exit;
        }
        std::thread::sleep(FRAME.saturating_sub(start.elapsed()));
    };
    // The world's saved; tell the players.
    listener.close();
    exit_with(&planets, exit)
}

/// What the program exits with once `planets` have stopped, with `exit`: an
/// error if the world wasn't all saved.
pub(crate) fn exit_with(planets: &Planets, exit: AppExit) -> AppExit {
    match planets.save_failure() {
        Some(failure) => {
            error!("the world wasn't all saved: {failure}");
            AppExit::error()
        }
        None => exit,
    }
}

/// Builds the server's apps and listens for clients, or says why it can't:
/// for a world that can't be opened, before anything is written in its
/// folder.
pub(crate) fn start(settings: DedicatedSettings) -> Result<(Planets, Listener), String> {
    let folder = settings
        .world
        .clone()
        .or_else(|| Some(settings.data.clone()?.join("server-world")));
    let world = folder.clone();
    let port = settings.port;
    let build: BuildPlanet = Box::new(move |app: &mut App, planet: Option<&str>| {
        if let Some(mods) = &settings.mods {
            app.insert_resource(ModsFolder(mods.clone()));
        }
        match planet {
            Some(planet) => {
                app.insert_resource(PlanetToPlay(planet.into()));
            }
            // Once a process: the log, and Ctrl-C and the signals, which
            // stop every planet's app with the first's.
            None => {
                app.add_plugins((
                    LogPlugin::default(),
                    TerminalCtrlCHandlerPlugin,
                    StopSignalsPlugin,
                ));
                match &folder {
                    Some(folder) => info!("the world is {}", folder.display()),
                    None => warn!(
                        "there's no folder to save the world in; it's kept in memory, and \
                         the server's key is new"
                    ),
                }
            }
        }
        if let Some(folder) = &folder {
            app.insert_resource(WorldFolder(folder.clone()));
        }
        if let Some(radius) = settings.radius {
            app.insert_resource(StreamingSettings::out_to(radius));
        }
        if let Some(simulation) = settings.simulation {
            app.world_mut()
                .get_resource_or_insert_with(StreamingSettings::default)
                .simulation = simulation.clamp(
                *defaria_core::settings::SIMULATION_DISTANCES.start(),
                *defaria_core::settings::SIMULATION_DISTANCES.end(),
            );
        }
        crate::server::build_server(app);
    });
    let mut planets = Planets::start(build);
    // Before anything is written in its folder, the server's key included.
    let content = planets.first().world().resource::<Content>();
    if let Some(folder) = &world {
        let lock = check_world(folder, content, None, None)
            .and_then(|()| WorldLock::take(folder))
            .map_err(|error| format!("can't open the world in {}: {error}", folder.display()))?;
        planets.hold(Some(lock));
    }
    let content = planets.first().world().resource::<Content>();
    let identity = server_identity(world.as_deref())?;
    let address = SocketAddr::from(([0, 0, 0, 0], port.unwrap_or(DEFAULT_PORT)));
    // What clients are sent: every `both` mod. One that can't be sent
    // (too big, a file with an odd name) stops the server, rather than
    // turn every client away.
    // No planet has run a frame yet, so there's nothing to save.
    let offer = Offer::new(content)?;
    let listener = quic::listen(address, offer, &identity)
        .map_err(|error| format!("can't listen on {address}: {error}"))?;
    Ok((planets, listener))
}

/// How long a frame of the dedicated server takes at least: sixty a
/// second.
const FRAME: std::time::Duration = std::time::Duration::from_nanos(1_000_000_000 / 60);

/// The key of the server for the world in `folder`: its `server.pem`,
/// made the first time. A world in memory has a new one each time.
pub fn server_identity(folder: Option<&std::path::Path>) -> Result<Identity, String> {
    match folder {
        Some(folder) => Identity::load_or_create(&folder.join(SERVER_KEY_FILE)),
        None => Ok(Identity::generate()),
    }
}

/// Has the server app `app` take the clients that connect to `listener` as
/// players.
pub fn take_clients_from(app: &mut App, listener: Listener) {
    app.insert_resource(Network(Mutex::new(listener)))
        .add_systems(PreUpdate, accept_clients.before(ReceiveSystems));
}

/// Where clients connect.
#[derive(Resource)]
pub(crate) struct Network(Mutex<Listener>);

impl Network {
    /// The address it listens at.
    #[cfg(test)]
    pub(crate) fn address(&self) -> SocketAddr {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).address
    }

    /// Closes every connection (see [`Listener::close`]), and returns the
    /// address it listened at.
    #[cfg(test)]
    pub(crate) fn close(self) -> SocketAddr {
        let listener = self.0.into_inner().unwrap_or_else(|e| e.into_inner());
        listener.close();
        listener.address
    }
}

/// Reads the console's lines on a thread of their own.
fn console() -> mpsc::Receiver<String> {
    let (send, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if send.send(line).is_err() {
                break;
            }
        }
    });
    lines
}

/// Clients that connected join, as players.
fn accept_clients(network: Res<Network>, mut incoming: ResMut<Incoming>) {
    let listener = network.0.lock().unwrap_or_else(|e| e.into_inner());
    incoming.0.extend(listener.accept());
}

/// Prints what the console's commands answered. (Nobody may be reading: a
/// terminal that closed is no reason to stop without saving.)
fn print_replies(replies: Vec<defaria_core::chat::CommandReply>) {
    for reply in replies {
        if reply.text.is_empty() {
            continue;
        }
        let _ = match reply.ok {
            true => writeln!(std::io::stdout(), "{}", reply.text),
            false => writeln!(std::io::stderr(), "{}", reply.text),
        };
    }
}
