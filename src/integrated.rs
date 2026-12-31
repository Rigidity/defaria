//! A server in the game's own process, for single player: its own Bevy
//! app ([`ServerPlugin`]), held by the client app and stepped once a
//! client frame, connected to the client through a link in memory.
//!
//! It runs one of two ways:
//!
//! - **On its own thread** ([`ServerThread`], which the windowed game
//!   asks for): sixty frames a second in real time, as a dedicated server
//!   does, so what it simulates (a lake draining, terrain generating)
//!   never holds up the client's frames. The two only exchange messages
//!   through the link.
//! - **In step with the client** (headless runs and tests, so they stay
//!   deterministic): stepped at the end of each client frame, as long as
//!   it, so what the player does reaches the server the frame it does it.
//!   Only this way can the client reach into the server's world
//!   ([`with_server`], [`IntegratedServer::app`]).
//!
//! What the client app was set up with that the server needs (the world's
//! folder, the render distance, terrain and script settings, the content
//! already loaded) is copied over when the server starts, as play starts
//! (`GameState::Playing`), so settings given after the plugins count. When
//! play ends (back to the main menu), the server saves the world and goes.
//!
//! With a [`RemoteServer`] (joined from the Multiplayer screen or with
//! `--connect`, in the background: `connecting`), play is on that server
//! instead, over the network (`quic`), and no server starts here. The
//! client plays there with the content built from that server's mods
//! (`mod_transfer`), fetched into the data folder's cache as needed, and
//! its own again (single player's, [`SinglePlayerContent`]) once it
//! leaves.
//!
//! The player hosting may run server commands ([`Host`]); `/stop` saves
//! the world and goes back to the menu, as leaving does.
//!
//! Either way the player is this install's ([`local_identity`]): the
//! server in the game's own process takes its id as it is (there's no
//! handshake in memory), so a world played alone and then hosted keeps
//! the same player. A remote server's key is checked against the one
//! remembered for its address (`servers.json5`,
//! `defaria_core::server_list`), or remembered, the first time.

use std::{
    sync::mpsc,
    thread::JoinHandle,
    time::{Duration, Instant},
};

use bevy::{
    app::MainScheduleOrder, ecs::schedule::ScheduleLabel, prelude::*, time::TimeUpdateStrategy,
};
use defaria_client::{
    content_swap::swap_content,
    map::{CloseTheMap, SaveMapOnExit},
    net::ServerConnection,
    pause::Paused,
    session::GameState,
    settings::PlayerSettings,
};
use defaria_core::{
    content::Content,
    far::MAX_LEVELS,
    identity::PlayerId,
    net::{Backlog, link},
    save::{
        NewWorldPlanet, PlanetToPlay, WorldFolder, WorldLock, WorldRefused, WorldUnsaved,
        check_world,
    },
    script::ScriptSettings,
    server_list::{Fingerprint, ServerList, normalize_address},
    streaming::StreamingSettings,
};
use defaria_server::{
    command::Host,
    fluid::FluidSettings,
    inventory::player::NewPlayerMode,
    script::{hooks::HookSettings, random_tick::RandomTicks},
    server::{Joining, PauseWithPlayers},
    worldgen::TerrainSettings,
};

use crate::{
    connecting::{RemoteServer, leave_the_server},
    identity::{LocalIdentity, local_identity},
    mod_transfer::Library,
    planets::{BuildPlanet, Distances, Planets},
    quic::{ConnectError, ConnectOptions, Connected},
};

pub struct IntegratedServerPlugin;

impl Plugin for IntegratedServerPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(OnEnter(GameState::Playing), start_server)
            // Once the client's done writing in the world's folder, as the
            // lock on it goes with the server.
            .add_systems(OnExit(GameState::Playing), stop_server.after(CloseTheMap))
            .add_systems(
                Update,
                (
                    pause_with_the_player,
                    follow_the_distances.run_if(resource_exists::<DistancesFromSettings>),
                ),
            )
            .add_systems(Last, step_server.in_set(StepServer))
            .init_schedule(StopServerOnExit)
            .add_systems(
                StopServerOnExit,
                stop_server_on_exit.run_if(on_message::<AppExit>),
            );
        app.world_mut()
            .resource_mut::<MainScheduleOrder>()
            .insert_after(SaveMapOnExit, StopServerOnExit);
    }
}

/// Where the server app's frame runs, in [`Last`]: what measures a whole
/// frame goes after it.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct StepServer;

/// Runs after [`Last`], so it sees an [`AppExit`] sent anywhere in the
/// frame (it's the frame's end: the app stops after it).
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct StopServerOnExit;

/// Run the server in the game's own process on its own thread, in real
/// time, rather than in step with the client's frames. The windowed game
/// has it; headless runs (but with `--server-thread`) and tests don't, so
/// they stay deterministic.
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct ServerThread;

/// The server this client plays on: an app for each of the world's
/// planets being played ([`Planets`]).
pub struct IntegratedServer {
    running: Running,
    /// The client's player.
    local: PlayerId,
    /// Keeps other games out of the world, if it's in a folder: until the
    /// client's left it, not only until the server's stopped, as the client
    /// writes there too (its map). Last, so the server's gone first.
    _lock: Option<WorldLock>,
}

enum Running {
    /// Stepped in step with the client.
    InStep(Box<Planets>),
    /// On its own thread.
    Thread(Threaded),
}

impl IntegratedServer {
    /// The app of the planet the client's player is on, when the server
    /// runs in step with the client (not on its own thread).
    pub fn app(&self) -> Option<&App> {
        match &self.running {
            Running::InStep(planets) => Some(planets.app_of(self.local)),
            Running::Thread(_) => None,
        }
    }

    /// [`Self::app`], to change.
    pub fn app_mut(&mut self) -> Option<&mut App> {
        match &mut self.running {
            Running::InStep(planets) => Some(planets.app_of_mut(self.local)),
            Running::Thread(_) => None,
        }
    }

    /// `planet`'s app, if it runs, when the server runs in step with the
    /// client.
    pub fn planet_mut(&mut self, planet: &str) -> Option<&mut App> {
        match &mut self.running {
            Running::InStep(planets) => planets.app_mut(planet),
            Running::Thread(_) => None,
        }
    }

    /// Every planet's app, when the server runs in step with the client.
    pub fn planets(&self) -> Option<&Planets> {
        match &self.running {
            Running::InStep(planets) => Some(planets),
            Running::Thread(_) => None,
        }
    }

    /// Whether it runs on its own thread.
    pub fn on_a_thread(&self) -> bool {
        matches!(self.running, Running::Thread(_))
    }

    /// Whether it ran on its own thread and has stopped.
    #[cfg(test)]
    pub fn thread_finished(&self) -> bool {
        matches!(&self.running, Running::Thread(thread) if thread.finished())
    }

    /// Saves the world and stops, waiting for it to. Returns how it went:
    /// for one on its own thread, only the first time.
    fn stop(&mut self) -> Ended {
        match &mut self.running {
            Running::InStep(planets) => {
                planets.stop();
                Ended {
                    // Heard of the frame it was ([`step_server`]).
                    refused: None,
                    ..Ended::of(planets)
                }
            }
            Running::Thread(thread) => thread.stop(),
        }
    }
}

/// How a server that's stopped went, for the player to be told.
#[derive(Debug, Default)]
struct Ended {
    /// Why it couldn't open the world, if it couldn't.
    refused: Option<String>,
    /// What of the world it couldn't save, if there was anything.
    unsaved: Option<String>,
}

impl Ended {
    fn of(planets: &Planets) -> Self {
        Self {
            refused: planets.refused().map(str::to_owned),
            unsaved: planets.save_failure().map(|failure| failure.to_string()),
        }
    }

    /// Has the menu say what went wrong, if anything did.
    fn note(self, world: &mut World) {
        if let Some(unsaved) = self.unsaved {
            error!("the world wasn't all saved: {unsaved}");
            world.insert_resource(WorldUnsaved(unsaved));
        }
        if let Some(reason) = self.refused {
            note_refusal(world, reason);
        }
    }
}

/// Headless runs, which have nobody to read why at the menu: a world that
/// can't be opened exits the game with an error.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct ExitOnRefusal;

/// How long a frame of the server on its own thread takes at least: sixty
/// a second, as a dedicated server's.
const THREAD_FRAME: Duration = Duration::from_nanos(1_000_000_000 / 60);

/// How long the player's distances have to have been as they are before
/// they're passed on: not at every stop of a slider that's dragged.
const SETTLED: Duration = Duration::from_millis(400);

/// A server app running on its own thread, built there (an app holds
/// what may only be used on the thread that made it).
struct Threaded {
    /// Tells the server the distances the player's changed to. Dropping it
    /// tells it to save and stop: a channel rather than a flag, so the
    /// server's wait between frames ends at once.
    orders: Option<mpsc::Sender<Distances>>,
    /// It returns how it went.
    thread: Option<JoinHandle<Ended>>,
}

impl Threaded {
    fn spawn(build: BuildPlanet, joining: Joining) -> Self {
        let (orders, ordered) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("integrated server".into())
            .spawn(move || {
                let mut planets = Planets::start(build);
                let backlog = joining.link.backlog().clone();
                planets.join(joining);
                run_until_stopped(&mut planets, &ordered, &backlog);
                Ended::of(&planets)
            })
            .expect("a thread for the server");
        Self {
            orders: Some(orders),
            thread: Some(thread),
        }
    }

    /// Has the server load and simulate the land that far out.
    fn set_distances(&self, distances: Distances) {
        if let Some(orders) = &self.orders {
            // It may have stopped, when there's nothing to tell.
            let _ = orders.send(distances);
        }
    }

    /// Whether the server has stopped on its own (the host's `/stop`), or
    /// panicked.
    fn finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Tells the server to save and stop, and waits for it; a panic on
    /// its thread goes on here, as it would have with the server stepped
    /// here. Returns how it went, the first time.
    fn stop(&mut self) -> Ended {
        self.orders = None;
        let Some(thread) = self.thread.take() else {
            return Ended::default();
        };
        (thread.join()).unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }
}

impl Drop for Threaded {
    /// Gone without being stopped (the client app dropped): the server
    /// still saves before the game goes.
    fn drop(&mut self) {
        self.orders = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The server's frames, sixty a second at most, until it stops on its own
/// or is told to (or its client goes), when it saves the world.
fn run_until_stopped(
    planets: &mut Planets,
    ordered: &mpsc::Receiver<Distances>,
    backlog: &Backlog,
) {
    loop {
        let start = Instant::now();
        planets.update(None);
        // A fast server can still outrun its client. Fall back to the
        // normal rate at the same backlog that slows a network transfer.
        planets.note_spare_time(
            start.elapsed() < THREAD_FRAME / 2
                && backlog.waiting() < crate::quic::Limits::default().bulk_budget,
        );
        if planets.should_exit().is_some() {
            planets.stop();
            return;
        }
        loop {
            let rest = THREAD_FRAME.saturating_sub(start.elapsed());
            match ordered.recv_timeout(rest) {
                Ok(distances) => planets.set_distances(distances),
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    planets.stop();
                    return;
                }
            }
        }
    }
}

/// Copies one of the client's settings to a server app as it's built.
type Forward = Box<dyn Fn(&mut App) + Send>;

/// The client's own content, while it plays with a server's: put back
/// when it leaves.
#[derive(Resource)]
pub struct SinglePlayerContent(pub Content);

/// The windowed game, run without `--radius` or `--simulation`: the
/// player's settings (`settings.json5`) say how far the world is loaded
/// and drawn, and simulated, in single player.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct DistancesFromSettings;

/// The distances `settings` have.
fn distances_of(settings: &PlayerSettings) -> Distances {
    Distances {
        surface: settings.0.render_distance,
        simulation: settings.0.simulation_distance,
    }
}

/// Puts the player's distances in the streaming settings the server is built
/// with, if they're to be gone by.
fn apply_distance_settings(world: &mut World) {
    if !world.contains_resource::<DistancesFromSettings>() {
        return;
    }
    if let Some(distances) = world.get_resource::<PlayerSettings>().map(distances_of) {
        distances.set(&mut world.get_resource_or_insert_with(StreamingSettings::default));
    }
}

/// Passes the player's distances on to their own server, and to the client,
/// as they change them, once they've settled on them ([`SETTLED`]): each
/// change loads land or drops it. (At the menu, the next world starts with
/// them, and someone else's server has its own.)
fn follow_the_distances(
    settings: Res<PlayerSettings>,
    mut streaming: ResMut<StreamingSettings>,
    server: Option<NonSendMut<IntegratedServer>>,
    mut last: Local<Option<(Distances, Instant)>>,
) {
    let wanted = distances_of(&settings);
    let since = match *last {
        Some((distances, since)) if distances == wanted => since,
        _ => last.insert((wanted, Instant::now())).1,
    };
    let Some(mut server) = server else {
        return;
    };
    if Distances::of(&streaming) == wanted || since.elapsed() < SETTLED {
        return;
    }
    match &mut server.running {
        Running::InStep(planets) => planets.set_distances(wanted),
        Running::Thread(thread) => thread.set_distances(wanted),
    }
    wanted.set(&mut streaming);
}

/// Builds the server, connects to it, and lets its first frame run;
/// unless the client is playing on a [`RemoteServer`], already connected.
/// With [`ServerThread`], it's built and runs on a thread of its own. A
/// world that can't be opened, or that another game has open, goes back to
/// the menu instead, which says why.
pub fn start_server(world: &mut World) {
    if world.contains_resource::<RemoteServer>() {
        return;
    }
    let mut lock = None;
    if let Some(folder) = world.get_resource::<WorldFolder>() {
        let first = world.get_resource::<NewWorldPlanet>();
        let checked = check_world(
            &folder.0,
            world.resource::<Content>(),
            first.map(|planet| planet.0.as_str()),
            None,
        );
        match checked.and_then(|()| WorldLock::take(&folder.0)) {
            Ok(taken) => lock = Some(taken),
            Err(reason) => {
                refuse_world(world, reason);
                return;
            }
        }
    }
    let local = local_identity(world);
    apply_distance_settings(world);
    let mut forwarded: Vec<Forward> = Vec::new();
    forward::<Content>(world, &mut forwarded);
    forward::<WorldFolder>(world, &mut forwarded);
    forward::<NewWorldPlanet>(world, &mut forwarded);
    forward::<StreamingSettings>(world, &mut forwarded);
    forward::<TerrainSettings>(world, &mut forwarded);
    forward::<ScriptSettings>(world, &mut forwarded);
    forward::<HookSettings>(world, &mut forwarded);
    forward::<RandomTicks>(world, &mut forwarded);
    forward::<FluidSettings>(world, &mut forwarded);
    forward::<NewPlayerMode>(world, &mut forwarded);
    let (client, server) = link();
    let threaded = world.contains_resource::<ServerThread>();
    let host = local.identity.id;
    let build: BuildPlanet = Box::new(move |app: &mut App, planet: Option<&str>| {
        for forward in &forwarded {
            forward(app);
        }
        if let Some(planet) = planet {
            app.insert_resource(PlanetToPlay(planet.into()));
        }
        crate::server::build_server(app);
        // The player's own server makes as much distant land as they ask
        // for (see `defaria_server::far`).
        if let Some(mut settings) = app.world_mut().get_resource_mut::<StreamingSettings>() {
            settings.far = MAX_LEVELS;
        }
        app.insert_resource(match threaded {
            true => TimeUpdateStrategy::Automatic,
            false => TimeUpdateStrategy::ManualDuration(Duration::ZERO),
        });
        // In single player, pausing pauses the game, and the player may run
        // commands.
        app.insert_resource(PauseWithPlayers(true))
            .insert_resource(Host(host));
    });
    let joining = Joining {
        id: host,
        name: local.name,
        link: server,
        in_process: true,
    };
    let running = if threaded {
        Running::Thread(Threaded::spawn(build, joining))
    } else {
        let mut planets = Planets::start(build);
        planets.join(joining);
        Running::InStep(Box::new(planets))
    };
    world.insert_resource(ServerConnection(client));
    world.insert_non_send(IntegratedServer {
        running,
        local: host,
        _lock: lock,
    });
}

/// The world couldn't be opened: back to the menu, which says why
/// ([`WorldRefused`]), or, with [`ExitOnRefusal`], out of the game.
fn refuse_world(world: &mut World, reason: String) {
    note_refusal(world, reason);
    back_to_the_menu(world);
}

fn back_to_the_menu(world: &mut World) {
    if let Some(mut next) = world.get_resource_mut::<NextState<GameState>>() {
        next.set(GameState::Menu);
    }
}

/// [`refuse_world`], for a client on its way to the menu already.
fn note_refusal(world: &mut World, reason: String) {
    error!("can't open the world: {reason}");
    if world.contains_resource::<ExitOnRefusal>() {
        world.write_message(AppExit::error());
    }
    world.insert_resource(WorldRefused(reason));
}

/// Connects to the server at `address` (normalized, as the server list
/// keeps addresses) as `local`, taking its mods from `library` where it
/// has them, checking the server's key against the one the saved servers
/// in `folder` remember for it, and remembering it if there's none yet
/// (the file read again just before it's written, so what another copy of
/// the game added meanwhile is kept). A key that can't be saved fails the
/// connection: otherwise every connection would be a first visit, trusting
/// any key. An install whose key couldn't be read doesn't connect: on a
/// server its stand-in would be a stray player, not them.
pub fn connect_remembering(
    address: &str,
    library: Library,
    local: &LocalIdentity,
    folder: Option<&std::path::Path>,
) -> Result<Connected, ConnectError> {
    connect_remembering_with(
        address,
        library,
        local,
        folder,
        None,
        ConnectOptions::default(),
    )
}

/// [`connect_remembering`], as `options` say (`quic::connect_with`). With
/// `trust_key`, the server's key must be that one rather than the one
/// remembered (the player chose to trust it, seeing it), and replaces the
/// remembered one once the connection shows the server holds it, if the
/// remembered one is still what it was. Called off (`options`), it never
/// remembers anything.
pub fn connect_remembering_with(
    address: &str,
    library: Library,
    local: &LocalIdentity,
    folder: Option<&std::path::Path>,
    trust_key: Option<Fingerprint>,
    options: ConnectOptions,
) -> Result<Connected, ConnectError> {
    let address = &normalize_address(address)?;
    if let Some(error) = &local.damaged {
        return Err(ConnectError::Failed(format!(
            "not joining {address}: this game's key couldn't be read ({error}), so the \
             server wouldn't know you. Fix or move that file and start the game again"
        )));
    }
    let mut known = ServerList::load(folder)?;
    let remembered = known.fingerprint(address);
    let expected = trust_key.or(remembered);
    let cancelled = options.cancelled.clone();
    let connected = crate::quic::connect_with(
        address,
        library,
        &local.identity,
        &local.name,
        expected,
        options,
    )?;
    if cancelled.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::SeqCst)) {
        return Err(ConnectError::Failed(crate::quic::CANCELLED.to_string()));
    }
    let saved = match (remembered, trust_key) {
        (None, _) => {
            info!(
                "trusting {address}, the first time, as the server with fingerprint {}",
                connected.fingerprint
            );
            known.remember(address, connected.fingerprint)
        }
        (Some(old), Some(new)) if old != new => {
            info!("trusting {address}'s new key {new}, in place of {old}");
            known.replace_key(address, old, new)
        }
        _ => Ok(()),
    };
    if let Err(error) = saved {
        return Err(ConnectError::Failed(format!(
            "connected, but couldn't save the server's key, so it couldn't be checked next \
             time; not joining ({error})"
        )));
    }
    Ok(connected)
}

/// Copies the client's `R`, if it has one, to each server app, as it's
/// built.
fn forward<R: Resource + Clone>(client: &World, server: &mut Vec<Forward>) {
    if let Some(resource) = client.get_resource::<R>() {
        let resource = resource.clone();
        server.push(Box::new(move |app: &mut App| {
            app.insert_resource(resource.clone());
        }));
    }
}

/// Runs a server frame as long as the client's, at the end of the
/// client's: it takes what the client sent this frame and sends what
/// changed, which the client applies at the start of its next. A server
/// on its own thread runs by itself; this only sees whether it stopped.
fn step_server(world: &mut World) {
    let delta = world.resource::<Time>().delta();
    let Some(mut server) = world.remove_non_send::<IntegratedServer>() else {
        return;
    };
    let (stopped, refused) = match &mut server.running {
        Running::InStep(planets) => {
            planets.update(Some(delta));
            let refused = planets.refused().map(str::to_owned);
            (planets.should_exit().is_some(), refused)
        }
        // How it went is [`stop_server`]'s to take, as it's told once.
        Running::Thread(thread) => (thread.finished(), None),
    };
    world.insert_non_send(server);
    if let Some(reason) = refused {
        refuse_world(world, reason);
        return;
    }
    // Stopped (the host's `/stop`): back to the menu, which saves the
    // world as leaving does.
    if stopped {
        info!("the server stopped");
        back_to_the_menu(world);
    }
}

/// When the client exits, so does the server, saving the world. (A test
/// may go on updating an app whose script has ended, as the game does
/// after an exit it ignores; the server goes on with it.)
fn stop_server_on_exit(world: &mut World) {
    if let Some(mut server) = world.remove_non_send::<IntegratedServer>() {
        server.stop().note(world);
        world.insert_non_send(server);
    }
}

/// Leaving the world: the server saves it (as it does when the game
/// exits) and goes, and so does the connection to it. One on its own
/// thread may have stopped already (the host's `/stop`, or a world it
/// couldn't open): this is where the client hears how it went.
fn stop_server(world: &mut World) {
    if let Some(mut server) = world.remove_non_send::<IntegratedServer>() {
        let ended = server.stop();
        // What a reload left unsaved (`mod_reload`) was told in the chat,
        // unless the world then couldn't be opened, when the menu says both.
        if ended.refused.is_none() && !world.contains_resource::<WorldRefused>() {
            world.remove_resource::<WorldUnsaved>();
        }
        ended.note(world);
    }
    leave_the_server(world);
    world.remove_resource::<ServerConnection>();
    world.remove_resource::<WorldFolder>();
    // Off a server: single player's content again.
    if let Some(SinglePlayerContent(own)) = world.remove_resource::<SinglePlayerContent>() {
        swap_content(world, own);
    }
    if let Some(mut time) = world.get_resource_mut::<Time<Virtual>>() {
        time.unpause();
    }
}

/// In single player the client pauses with its player too, so its own
/// player stops where it is.
fn pause_with_the_player(
    paused: Res<Paused>,
    server: Option<NonSend<IntegratedServer>>,
    mut time: ResMut<Time<Virtual>>,
) {
    let pause = paused.0 && server.is_some();
    if pause != time.is_paused() {
        if pause {
            time.pause();
        } else {
            time.unpause();
        }
    }
}

/// Runs `f` on the integrated server's world, if there is one running in
/// step with the client (one on its own thread can't be reached).
pub fn with_server<R>(world: &mut World, f: impl FnOnce(&mut World) -> R) -> Option<R> {
    let mut server = world.remove_non_send::<IntegratedServer>()?;
    let result = server.app_mut().map(|app| f(app.world_mut()));
    world.insert_non_send(server);
    result
}
