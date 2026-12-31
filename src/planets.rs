//! A world's planets: each one played is a server app of its own (built
//! by `server::build_server`, playing the planet in its
//! [`PlanetToPlay`]), with its own chunks, saves, light, fluids,
//! networks, loaders and weather (`defaria_server::planet`). [`Planets`]
//! holds them, steps them together, and does what's between them:
//!
//! - **Who's where.** A player joining goes to the planet their file
//!   names (or, this run, the one they were last on), and new players to
//!   the planet the world starts on. One sent to another planet
//!   (`defaria_server::planet::Departures`) joins that planet's app,
//!   once it's open: if it can't be opened (its files are damaged, say),
//!   they stay where they are and are told why.
//! - **Which run.** The planet the world starts on always runs (new
//!   players arrive there, and the console and tools talk to it). Others
//!   start when a player arrives, or as the world opens if they have
//!   chunk loaders, and stop (saving) once they've had neither players
//!   nor loaders for [`IDLE_SECONDS`]; their machines catch up when
//!   they're next loaded, as unloaded chunks' do. A planet stopping runs no
//!   more, but its app is kept until what it saved is on the disk, written
//!   in the background so those playing don't wait: if some of it can't be,
//!   or a player goes there meanwhile, it runs on. (In a world kept in
//!   memory they don't stop, or what's on them would be lost.)
//! - **The world's time** is one clock: the first planet's counts it,
//!   the others' follow, and one set on any planet (the `time` command)
//!   is set on all.
//! - **Saves** are of every planet at once, whichever one's is due (an
//!   autosave, the `save` command, a player leaving): what players took from
//!   one to another, or put in mods' `storage`, is then saved on both sides.
//! - **Mods' `storage`** is the world's: what a script changes on one
//!   planet is put in the others' copies.
//! - **Chat** said on one planet reaches the players on all.
//! - **Pausing** (single player): a planet with no players pauses while
//!   the players on the others are all paused.

mod ships;
use defaria_server::ship::flight::Flights;
use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use bevy::{platform::collections::HashMap, prelude::*, time::TimeUpdateStrategy};
use defaria_core::{
    content::Content,
    day::WorldTime,
    identity::PlayerId,
    profile::Tick,
    save::{
        NewWorldPlanet, SaveFailure, WorldFiles, WorldFolder, WorldLock, WorldRefused, check_world,
    },
    streaming::StreamingSettings,
};
use defaria_server::{
    chat::{ChatRelay, refusal},
    day::{ClockSet, FollowsClock},
    inventory::player::LeftPlayers,
    planet::{Arrivals, Departures, send_off},
    script::storage::{ScriptStorage, Table},
    server::{Connection, Incoming, Joining, PausedElsewhere},
    streaming::{ChunkLoader, ChunksSaving, ExitInBackground, SaveNow, exit_saved, save_failure},
    warnings::Warnings,
};

/// How long a planet other than the one the world starts on runs with
/// no players or chunk loaders on it before it stops.
pub const IDLE_SECONDS: f32 = 10.0;

/// Builds a planet's server app: the world's settings, the plugins (see
/// `server::build_server`) and, for a planet other than the one the
/// world starts on (`Some`), the [`PlanetToPlay`].
pub type BuildPlanet = Box<dyn Fn(&mut App, Option<&str>) + Send>;

/// A planet's app.
struct Planet {
    id: String,
    app: App,
    /// Seconds with no players or loaders.
    idle: f32,
    /// It's saved and runs no more, and goes once that's written.
    stopping: bool,
}

impl Planet {
    fn new(id: String, app: App) -> Self {
        Self {
            id,
            app,
            idle: 0.0,
            stopping: false,
        }
    }

    /// Runs its last frame, which saves it: [`exit_saved`] says how that
    /// goes.
    fn begin_to_stop(&mut self) {
        let world = self.app.world_mut();
        world.insert_resource(ExitInBackground);
        world.write_message(AppExit::Success);
        self.app.update();
        self.app.world_mut().remove_resource::<ExitInBackground>();
        // This planet's, not the world's.
        self.go_on();
        self.stopping = true;
    }

    /// Has it run, for a player on their way, if it was stopping.
    fn wake(&mut self) {
        self.stopping = false;
        self.idle = 0.0;
    }

    /// Has it saved as another planet is, but for one that's just been as it
    /// stops.
    fn save_with_another(&mut self) {
        if !self.stopping
            && let Some(mut save) = self.app.world_mut().get_resource_mut::<SaveNow>()
        {
            save.ask(SaveNow::WithAnother);
        }
    }

    /// Has it go on after a frame that saved and stopped it: that exit isn't
    /// a new one.
    fn go_on(&mut self) {
        if let Some(mut exits) = (self.app.world_mut()).get_resource_mut::<Messages<AppExit>>() {
            exits.clear();
        }
    }
}

/// How far out the land is loaded and simulated around a player, in chunks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Distances {
    pub surface: i32,
    pub simulation: i32,
}

impl Distances {
    /// Those in `streaming`.
    pub fn of(streaming: &StreamingSettings) -> Self {
        Self {
            surface: streaming.surface,
            simulation: streaming.simulation,
        }
    }

    /// Puts them in `streaming`.
    pub fn set(self, streaming: &mut StreamingSettings) {
        streaming.surface = self.surface;
        streaming.simulation = self.simulation;
    }

    /// Has the server app `app` go by them.
    fn set_in(self, app: &mut App) {
        self.set(&mut (app.world_mut()).get_resource_or_insert_with(StreamingSettings::default));
    }
}

/// The server apps of the planets of a world being played.
pub struct Planets {
    /// The planet the world starts on first.
    planets: Vec<Planet>,
    checking: Vec<ships::Checking>,
    build: BuildPlanet,
    /// How far out the land is loaded and simulated, if that's changed since
    /// they were built to.
    distances: Option<Distances>,
    /// The planet each player who's joined since the server started is
    /// on, by id.
    on: HashMap<PlayerId, String>,
    /// The world's folder, if it's saved.
    folder: Option<PathBuf>,
    /// The world's time, as last put in step.
    time: Option<u64>,
    /// The mods' storage, as last put in step: none before the first
    /// frame, which reads it.
    storage: Option<BTreeMap<String, Table>>,
    /// The planets with chunk loaders, to start after the first frame (once
    /// the world's time and storage are known).
    loading: Vec<String>,
    /// Whether [`Self::stop`] stopped them.
    stopped: bool,
    /// Keeps other games out of the world. Last, so it's let go of only once
    /// the planets are gone.
    lock: Option<WorldLock>,
}

impl Planets {
    /// Builds the app of the planet the world starts on, and those of the
    /// planets with chunk loaders.
    pub fn start(build: BuildPlanet) -> Self {
        let mut app = App::new();
        build(&mut app, None);
        let id = starting_planet(app.world()).unwrap_or_default();
        let folder = (app.world().get_resource::<WorldFolder>()).map(|f| f.0.clone());
        let loading: Vec<String> = folder
            .iter()
            .flat_map(|folder| defaria_core::save::played_planets(folder))
            .filter(|(planet, folder)| {
                *planet != id
                    && defaria_server::loader_block::read(folder).is_ok_and(|l| !l.is_empty())
            })
            .map(|(id, _)| id)
            .collect();
        if let Some(content) = app.world().get_resource::<Content>() {
            let registry = app
                .world()
                .get_resource::<defaria_server::block_entity::BlockEntityParts>();
            match Flights::open(
                folder.as_deref(),
                content,
                registry.unwrap_or(&Default::default()),
            ) {
                Ok(log) => {
                    app.insert_resource(log);
                }
                Err(reason) => {
                    app.world_mut().remove_resource::<WorldFolder>();
                    app.insert_resource(WorldRefused(reason));
                    app.world_mut().write_message(AppExit::error());
                }
            }
        }
        Self {
            checking: vec![],
            planets: vec![Planet::new(id, app)],
            build,
            distances: None,
            on: HashMap::new(),
            folder,
            time: None,
            storage: None,
            loading,
            stopped: false,
            lock: None,
        }
    }

    /// Keeps the world locked, by `lock`, until these are gone: for a
    /// dedicated server's. (The game's own has a client, which holds it.)
    pub fn hold(&mut self, lock: WorldLock) {
        self.lock = Some(lock);
    }

    /// Has the land loaded and simulated `distances` out from now on, on
    /// every planet.
    pub fn set_distances(&mut self, distances: Distances) {
        self.distances = Some(distances);
        for planet in &mut self.planets {
            distances.set_in(&mut planet.app);
        }
    }

    /// Give each planet the same signal from the whole single-player tick.
    pub fn note_spare_time(&mut self, spare: bool) {
        for planet in &mut self.planets {
            if let Some(mut chunks) = planet
                .app
                .world_mut()
                .get_resource_mut::<defaria_server::streaming::Chunks>()
            {
                chunks.note_spare_time(spare);
            }
        }
    }

    /// Whether `planet` is stopping: saved, and written in the background.
    #[cfg(test)]
    pub fn stopping(&self, planet: &str) -> bool {
        (self.planets.iter()).any(|running| running.id == planet && running.stopping)
    }

    /// The app of the planet the world starts on.
    pub fn first(&self) -> &App {
        &self.planets[0].app
    }

    /// [`Self::first`], to change.
    pub fn first_mut(&mut self) -> &mut App {
        &mut self.planets[0].app
    }

    /// The app of the planet player `id` is on (that the world starts on
    /// if they haven't joined).
    pub fn app_of(&self, id: PlayerId) -> &App {
        let planet = self.on.get(&id);
        let index = self.index(planet.map(String::as_str)).unwrap_or(0);
        &self.planets[index].app
    }

    /// [`Self::app_of`], to change.
    pub fn app_of_mut(&mut self, id: PlayerId) -> &mut App {
        let planet = self.on.get(&id).cloned();
        let index = self.index(planet.as_deref()).unwrap_or(0);
        &mut self.planets[index].app
    }

    /// The planets running, by id, the one the world starts on first.
    pub fn running(&self) -> impl Iterator<Item = &str> {
        self.planets.iter().map(|planet| planet.id.as_str())
    }

    /// The app of `planet`, if it runs.
    pub fn app(&self, planet: &str) -> Option<&App> {
        let index = self.index(Some(planet))?;
        Some(&self.planets[index].app)
    }

    /// [`Self::app`], to change.
    pub fn app_mut(&mut self, planet: &str) -> Option<&mut App> {
        let index = self.index(Some(planet))?;
        Some(&mut self.planets[index].app)
    }

    fn index(&self, planet: Option<&str>) -> Option<usize> {
        let planet = planet?;
        self.planets.iter().position(|p| p.id == planet)
    }

    /// Why the world couldn't be opened, if it couldn't: its planets then
    /// stop after their first frame, and nothing in its folder is written.
    pub fn refused(&self) -> Option<&str> {
        let refused = self.first().world().get_resource::<WorldRefused>()?;
        Some(&refused.0)
    }

    /// `reason` as players are told it: files by where they are in the
    /// world's folder, as where that is on the server isn't theirs to know.
    fn for_players(&self, reason: &str) -> String {
        match &self.folder {
            Some(folder) => reason.replace(&folder.join("").display().to_string(), ""),
            None => reason.to_owned(),
        }
    }

    /// The index of `planet`'s app, for a player going there or its chunk
    /// loaders: started if it isn't running, or why it can't be opened.
    fn planet(&mut self, planet: &str) -> Result<usize, String> {
        if let Some(index) = self.index(Some(planet)) {
            self.planets[index].wake();
            return Ok(index);
        }
        let content = self.first().world().resource::<Content>();
        if !content.planets.iter().any(|known| known.id == planet) {
            return Err("no mod that loaded has it".into());
        }
        // Before its app is built, which takes a while.
        if let Some(folder) = &self.folder {
            check_world(folder, content, None, Some(planet))?;
        }
        info!("starting planet {planet}");
        let mut app = App::new();
        (self.build)(&mut app, Some(planet));
        if let Some(distances) = self.distances {
            distances.set_in(&mut app);
        }
        // The first planet counts the world's time; this one follows.
        app.insert_resource(FollowsClock);
        // Both write the world's files, such as the players'.
        if let Some(files) = self.first().world().get_resource::<WorldFiles>() {
            app.insert_resource(files.clone());
        }
        // Its first frame opens the planet, with the time and storage it
        // read: the world's are put in their place.
        app.update();
        let world = app.world_mut();
        if let Some(WorldRefused(reason)) = world.remove_resource::<WorldRefused>() {
            return Err(reason);
        }
        if let (Some(ticks), Some(mut time)) = (self.time, world.get_resource_mut::<WorldTime>()) {
            time.ticks = ticks;
        }
        if let (Some(shared), Some(mut storage)) =
            (&self.storage, world.get_resource_mut::<ScriptStorage>())
        {
            storage.0 = shared.clone();
        }
        self.planets.push(Planet::new(planet.into(), app));
        Ok(self.planets.len() - 1)
    }

    /// Has `joining` join the planet they're on: the one they were last
    /// on this run, or the one their file names, or the world's first
    /// (which they're told if theirs can't be opened).
    pub fn join(&mut self, joining: Joining) {
        // An integrated server joins before its first update. Don't
        // open a second planet (or write there) after refusing a log.
        if self.refused().is_some() {
            return;
        }
        let joining =
            if let Some(mut log) = self.first_mut().world_mut().get_resource_mut::<Flights>() {
                let Some(joining) = log.rejoin(joining) else {
                    return;
                };
                joining
            } else {
                joining
            };
        let planet = self.on.get(&joining.id).cloned().or_else(|| {
            let folder = self.folder.as_ref()?;
            let file = defaria_server::save::player::read(folder, joining.id).ok()??;
            file.planet
        });
        let index = match planet.map(|planet| (self.planet(&planet), planet)) {
            Some((Ok(index), _)) => index,
            Some((Err(reason), planet)) => {
                let (name, id) = (&joining.name, joining.id);
                warn!("{name} ({id}) was on {planet}, which can't be opened: {reason}");
                let reason = self.for_players(&reason);
                let first = &mut self.planets[0];
                let text = format!(
                    "You were on {planet}, which can't be opened ({reason}), so you're on {} now",
                    first.id
                );
                if let Some(mut warnings) = first.app.world_mut().get_resource_mut::<Warnings>() {
                    warnings.tell(joining.id, text);
                }
                0
            }
            None => 0,
        };
        let planet = &mut self.planets[index];
        self.on.insert(joining.id, planet.id.clone());
        let world = planet.app.world_mut();
        // A reconnect can beat the destination's first update after a
        // transfer. The player file stays, but visit and hotbar sequence
        // numbers belonged to the connection this new one replaces.
        if let Some(mut arrivals) = world.get_resource_mut::<Arrivals>() {
            arrivals.0.remove(&joining.id);
        }
        world.resource_mut::<Incoming>().0.push(joining);
    }

    /// Runs a frame of every planet's app, `delta` long (or as long as
    /// they each measure, with `None`), then does what's between them.
    pub fn update(&mut self, delta: Option<Duration>) {
        let _tick = Tick::begin();
        if std::mem::take(&mut self.stopped) {
            self.planets.iter_mut().for_each(Planet::go_on);
        }
        for planet in self.planets.iter_mut().filter(|planet| !planet.stopping) {
            if let Some(delta) = delta {
                planet
                    .app
                    .insert_resource(TimeUpdateStrategy::ManualDuration(delta));
            }
            planet.app.update();
        }
        if self.refused().is_some() {
            return;
        }
        let seconds = delta.map_or_else(
            || {
                (self.planets[0].app.world())
                    .resource::<Time<Real>>()
                    .delta_secs()
            },
            |delta| delta.as_secs_f32(),
        );
        if self.storage.is_none() {
            // The first frame read the world's.
            let world = self.planets[0].app.world();
            self.storage = Some(
                (world.get_resource::<ScriptStorage>())
                    .map(|storage| storage.0.clone())
                    .unwrap_or_default(),
            );
            self.time = world.get_resource::<WorldTime>().map(|time| time.ticks);
            for planet in std::mem::take(&mut self.loading) {
                if let Err(reason) = self.planet(&planet) {
                    error!("not running {planet}, which has chunk loaders: {reason}");
                }
            }
        }
        self.move_players();
        self.ships(seconds);
        self.keep_time();
        self.keep_storage();
        self.pass_chat();
        self.save_everywhere();
        self.pause();
        self.stop_idle(seconds);
        self.pass_failures();
    }

    /// Whether the world's server has stopped (a planet's app was told
    /// to: `/stop`, or the console's).
    pub fn should_exit(&self) -> Option<AppExit> {
        self.planets
            .iter()
            .find_map(|planet| planet.app.should_exit())
    }

    /// What the last saves of the planets running couldn't write, if there
    /// was anything.
    pub fn save_failure(&self) -> Option<SaveFailure> {
        (self.planets.iter()).find_map(|planet| save_failure(planet.app.world()))
    }

    /// Saves every planet and stops them. What couldn't be saved is
    /// [`Self::save_failure`].
    /// (A test may go on updating it, as the game does after an exit it
    /// ignores; the planets go on with it.)
    pub fn stop(&mut self) {
        // The first last: its frame counts the time the others' saved.
        for planet in self.planets.iter_mut().rev() {
            planet.app.world_mut().write_message(AppExit::Success);
            planet.app.update();
        }
        self.keep_time();
        self.stopped = true;
    }

    /// Hands the players going to another planet to that one's app. If it
    /// can't be opened, they stay, and are told why.
    fn move_players(&mut self) {
        let mut leaving = Vec::new();
        for (from, planet) in self.planets.iter_mut().enumerate() {
            if let Some(mut asked) = planet.app.world_mut().get_resource_mut::<Departures>() {
                let asked = std::mem::take(&mut asked.0);
                leaving.extend(asked.into_iter().map(|(player, to)| (from, player, to)));
            }
        }
        for (from, player, to) in leaving {
            let index = match self.planet(&to) {
                Ok(index) => index,
                Err(reason) => {
                    warn!("can't open {to}: {reason}");
                    let reason = self.for_players(&reason);
                    let text = format!("Can't go to {to}: {reason}");
                    let world = self.planets[from].app.world_mut();
                    if let Some(mut connection) = world.get_mut::<Connection>(player) {
                        connection.send(refusal(text));
                    }
                    continue;
                }
            };
            let Some(departure) = send_off(self.planets[from].app.world_mut(), player, to) else {
                continue;
            };
            let planet = &mut self.planets[index];
            let world = planet.app.world_mut();
            let id = departure.joining.id;
            world
                .resource_mut::<LeftPlayers>()
                .0
                .insert(id, departure.player);
            world
                .resource_mut::<Arrivals>()
                .0
                .insert(id, departure.arrival);
            world.resource_mut::<Incoming>().0.push(departure.joining);
            self.on.insert(id, planet.id.clone());
        }
    }

    /// Keeps the world's time the same on every planet: what one changed
    /// by more than the others (set by a command, or run on while the
    /// others were paused) is everyone's.
    fn keep_time(&mut self) {
        // Only the first planet counts it (the others follow:
        // `day::FollowsClock`); one set by a command anywhere this frame
        // is everyone's.
        let set = (self.planets.iter_mut()).find_map(|planet| {
            let world = planet.app.world_mut();
            let mut set = world.get_resource_mut::<ClockSet>()?;
            std::mem::take(&mut set.0).then_some(())?;
            Some(world.get_resource::<WorldTime>()?.ticks)
        });
        let first = (self.planets[0].app.world().get_resource::<WorldTime>()).map(|t| t.ticks);
        // Never back: a follower's time is the first's of a frame ago.
        let now = match (set, first) {
            (Some(set), Some(first)) => Some(set.max(first)),
            (set, first) => set.or(first),
        };
        let Some(now) = now else {
            return;
        };
        self.time = Some(now);
        for planet in &mut self.planets {
            if let Some(mut time) = planet.app.world_mut().get_resource_mut::<WorldTime>()
                && time.ticks != now
            {
                time.ticks = now;
            }
        }
    }

    /// Keeps the mods' storage the same on every planet: a mod's that a
    /// planet's scripts changed is everyone's.
    fn keep_storage(&mut self) {
        let Some(shared) = &mut self.storage else {
            return;
        };
        // Each planet's changes since the last frame, against what they
        // all had then.
        let before = shared.clone();
        for planet in &self.planets {
            let Some(storage) = planet.app.world().get_resource::<ScriptStorage>() else {
                continue;
            };
            let mods = (storage.0.keys()).chain(before.keys());
            let changed = mods.filter(|id| storage.0.get(*id) != before.get(*id));
            for id in changed {
                match storage.0.get(id) {
                    Some(table) => shared.insert(id.clone(), table.clone()),
                    None => shared.remove(id),
                };
            }
        }
        for planet in &mut self.planets {
            if let Some(mut storage) = planet.app.world_mut().get_resource_mut::<ScriptStorage>()
                && storage.0 != *shared
            {
                storage.0 = shared.clone();
            }
        }
    }

    /// Has every planet saved with one that is.
    fn save_everywhere(&mut self) {
        let leads: Vec<bool> = (self.planets.iter())
            .map(|planet| planet.app.world().get_resource::<ChunksSaving>())
            .map(|saving| saving.is_some_and(|saving| saving.leads))
            .collect();
        if !leads.contains(&true) {
            return;
        }
        // Not those due in the same frame, which are saved already.
        let others = (self.planets.iter_mut().zip(leads)).filter(|(_, leads)| !leads);
        others.for_each(|(planet, _)| planet.save_with_another());
    }

    /// Passes what was said on each planet to the others.
    fn pass_chat(&mut self) {
        let said: Vec<_> = (self.planets.iter_mut())
            .map(|planet| {
                (planet.app.world_mut().get_resource_mut::<ChatRelay>())
                    .map(|mut relay| std::mem::take(&mut relay.out))
                    .unwrap_or_default()
            })
            .collect();
        if self.planets.len() < 2 {
            return;
        }
        for (from, lines) in said.into_iter().enumerate() {
            for (to, planet) in self.planets.iter_mut().enumerate() {
                // One that's stopping has nobody to hear it: whoever wakes it
                // heard it where they were.
                if from != to
                    && !planet.stopping
                    && let Some(mut relay) = planet.app.world_mut().get_resource_mut::<ChatRelay>()
                {
                    relay.incoming.extend(lines.iter().cloned());
                }
            }
        }
    }

    /// Tells each planet whether the players on the others are all paused.
    fn pause(&mut self) {
        let mut players: Vec<Option<bool>> = (self.planets.iter_mut())
            .map(|planet| {
                let world = planet.app.world_mut();
                let mut connections = world.query::<&Connection>();
                let mut any = false;
                let mut all = true;
                for connection in connections.iter(world) {
                    any = true;
                    all &= connection.paused();
                }
                any.then_some(all)
            })
            .collect();
        if let Some(log) = self
            .first()
            .world()
            .get_resource::<defaria_server::ship::flight::Flights>()
        {
            players.extend(log.ships.iter().map(|ship| ship.paused()));
        }
        for (index, planet) in self.planets.iter_mut().enumerate() {
            let others: Vec<bool> = (players.iter().enumerate())
                .filter(|(other, _)| *other != index)
                .filter_map(|(_, paused)| *paused)
                .collect();
            let paused = !others.is_empty() && others.iter().all(|paused| *paused);
            if let Some(mut elsewhere) =
                planet.app.world_mut().get_resource_mut::<PausedElsewhere>()
                && elsewhere.0 != paused
            {
                elsewhere.0 = paused;
            }
        }
    }

    /// Has each planet's players told what couldn't be saved on the others.
    fn pass_failures(&mut self) {
        let failures: Vec<Option<SaveFailure>> = (self.planets.iter())
            .map(|planet| save_failure(planet.app.world()))
            .collect();
        for (index, planet) in self.planets.iter_mut().enumerate() {
            let elsewhere = (failures.iter().enumerate())
                .filter(|(other, _)| *other != index)
                .find_map(|(_, failure)| failure.clone());
            if let Some(mut warnings) = planet.app.world_mut().get_resource_mut::<Warnings>() {
                warnings.elsewhere = elsewhere;
            }
        }
    }

    /// Stops the planets (but the first) that have had no players or
    /// chunk loaders for [`IDLE_SECONDS`], over a few frames. One that can't
    /// be saved runs on, holding what couldn't be, and is tried again after
    /// as long. The others are saved with one that stops.
    fn stop_idle(&mut self, seconds: f32) {
        // A world in memory keeps a planet's chunks only while it runs.
        if self.folder.is_none() {
            return;
        }
        let mut saved = false;
        let mut index = 1;
        while index < self.planets.len() {
            let planet = &mut self.planets[index];
            index += 1;
            let world = planet.app.world_mut();
            if planet.stopping {
                match exit_saved(world) {
                    None => {}
                    Some(Ok(())) => {
                        info!("stopped planet {}, with nobody on it", planet.id);
                        index -= 1;
                        self.planets.remove(index);
                    }
                    Some(Err(failure)) => {
                        warn!(
                            "not stopping {}, which can't be saved ({failure})",
                            planet.id
                        );
                        planet.wake();
                    }
                }
                continue;
            }
            let busy = world.query::<&ChunkLoader>().iter(world).next().is_some()
                || !world.resource::<Incoming>().0.is_empty();
            planet.idle = if busy { 0.0 } else { planet.idle + seconds };
            if planet.idle >= IDLE_SECONDS {
                planet.begin_to_stop();
                saved = true;
            }
        }
        if saved {
            (self.planets.iter_mut()).for_each(Planet::save_with_another);
        }
    }
}

/// The planet the world a server app (not yet run) opens starts on, by
/// id, as it will open it (`defaria_server::streaming`): the one its
/// `world.json5` names, or for a new world the one asked for
/// ([`NewWorldPlanet`]) or the first loaded.
fn starting_planet(world: &World) -> Option<String> {
    let content = world.get_resource::<Content>()?;
    let saved = (world.get_resource::<WorldFolder>())
        .and_then(|folder| Some(defaria_core::save::read_world_info(&folder.0)?.planet));
    let asked = (world.get_resource::<NewWorldPlanet>())
        .map(|planet| planet.0.clone())
        .filter(|planet| content.planets.iter().any(|p| p.id == *planet));
    saved
        .or(asked)
        .or_else(|| content.planets.first().map(|planet| planet.id.clone()))
}

#[test]
fn reconnecting_between_landing_and_accept_starts_a_fresh_visit() {
    use defaria_server::planet::Arrival;
    let mut planets = Planets::start(Box::new(|app, _| {
        app.init_resource::<Incoming>().init_resource::<Arrivals>();
    }));
    let id = PlayerId([1; 32]);
    let joining = |link| Joining {
        id,
        name: "Crew".into(),
        link,
        in_process: false,
    };
    let (_old, first) = defaria_core::net::link();
    let (_new, second) = defaria_core::net::link();
    let world = planets.first_mut().world_mut();
    world.resource_mut::<Incoming>().0.push(joining(first));
    world.resource_mut::<Arrivals>().0.insert(
        id,
        Arrival {
            visit: 1,
            hand: 4,
            ..default()
        },
    );
    planets.join(joining(second));
    let world = planets.first().world();
    assert_eq!(world.resource::<Incoming>().0.len(), 2);
    assert!(!world.resource::<Arrivals>().0.contains_key(&id));
}
