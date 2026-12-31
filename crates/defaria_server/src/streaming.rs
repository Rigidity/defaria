//! Loading and unloading the world around the player, a chunk at a time,
//! and saving it.
//!
//! The world has no edges in any direction, so what's loaded around each
//! [`ChunkLoader`] (the local player has one, at its eyes) is two things
//! (see [`StreamingSettings`]): a cylinder of chunks around it, every chunk
//! within [`StreamingSettings::view_radius`] chunks sideways and from
//! [`StreamingSettings::below`] chunks below to
//! [`StreamingSettings::above`] above, and, for a player, the land in each
//! column within [`StreamingSettings::surface`] chunks, from just under its
//! surface to the top of what's on it, wherever that is: its band, from
//! the surface tracker (`light::surface`), worked out on tasks (`bands`).
//! What's above what's loaded still shades it: the surface tracker, which
//! the world's [`Sky`] is, knows where the sky stops in every column.
//! Chunks are loaded nearest first, and chunks that end up
//! further out than that plus [`StreamingSettings::unload_margin`] are
//! saved and unloaded, the furthest first and spread over frames (see
//! [`StreamingSettings::unload_frames`]): taking away a chunk's light
//! costs more than giving it, and a chunk border crossed puts a whole row
//! out of reach at once. The margin keeps a player wandering back and forth
//! over a chunk border from loading and unloading the same chunks over and
//! over.
//!
//! Loading happens on the async task pool, many chunks at once: each task
//! reads the chunk from the [`WorldStore`] or, if it's never been saved,
//! generates it from the terrain, and lights it as if it were alone
//! ([`light_alone`]). Finished chunks are spawned on the main thread,
//! nearest first, a limited number each frame (see [`Chunks::spawn_limit`]),
//! since settling the light across a new chunk's borders happens
//! there (see `light`). A chunk is meshed only once all 26 chunks around it
//! are loaded (until then it's [`AwaitingNeighbours`]), so it isn't meshed
//! again each time a neighbour arrives, and its faces against chunks that
//! aren't there yet are never drawn. So the edge of what's drawn is a chunk
//! inside the edge of what's loaded.
//!
//! A chunk is saved when it unloads, if it was edited or has never been
//! saved (so the world stays as it was first generated, even if the terrain
//! generator changes); edited chunks are also saved every
//! [`StreamingSettings::autosave_seconds`] and soon after a player leaves
//! ([`SaveNow`]), and everything is saved when the game exits. Saved chunks
//! are written to disk in the background by [`WorldStore::flush`].
//!
//! Before chunks are saved, [`ChunksSaving`] says which (the ones
//! unloading, and whether the loaded ones are being saved too), and
//! systems in [`BeforeChunkSave`] can write into their block entities what
//! they keep for them elsewhere, such as the fluid a network's pipes hold.

mod bands;

use std::sync::Arc;

use bevy::{
    app::MainScheduleOrder,
    ecs::schedule::ScheduleLabel,
    platform::collections::{HashMap, HashSet},
    prelude::*,
    tasks::{AsyncComputeTaskPool, IoTaskPool, Task, block_on, futures::check_ready},
};

use defaria_core::streaming::{Reach, StreamingSettings, StreamingStatus, StreamingStatusSystems};

use crate::{
    block_entity::{BlockEntityChanged, BlockEntitySystems, ChunkSaver},
    light::{
        LeafAtLoad, LightQueue, Prelit, Surface, SurfaceMoved, light_alone,
        sky::{Sky, SkyAtLoad, SkyMask, Snapshot},
        surface::{Leaf, SurfaceTracker},
    },
    save::{WorldStore, region},
    worldgen::{Terrain, TerrainSettings},
};
use bands::Bands;
use defaria_core::{
    content::Content,
    day::WorldTime,
    light::{ChunkLight, LightTable},
    player::{EYE_HEIGHT, Player},
    profile::{self, Area},
    save::{NewWorldPlanet, PlanetToPlay, SaveFailure, WorldFiles, WorldFolder, WorldRefused},
    weather::Soaked,
    world::{
        AwaitingNeighbours, Chunk, ChunkCoord, ChunkMap, DamageChanged, FluidCause, FluidChanged,
        PropertiesUpdated, RemeshChunks, VoxelChanged, spawn_chunk,
    },
};

pub struct StreamingPlugin;

impl Plugin for StreamingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<StreamingSettings>()
            .init_resource::<TerrainSettings>()
            .init_resource::<Chunks>()
            .init_resource::<StreamingStatus>()
            .init_resource::<ChunksSaving>()
            .init_resource::<SaveNow>()
            .init_resource::<WorldFiles>()
            .add_message::<BlockEntityChanged>()
            .add_message::<ChunkEdited>()
            .add_message::<ChunkUnloaded>()
            .add_message::<SurfaceMoved>()
            .add_observer(load_around_the_player)
            .add_systems(
                PostUpdate,
                track_player_chunks.after(bevy::transform::TransformSystems::Propagate),
            )
            .add_systems(Startup, open_world)
            .add_systems(
                Update,
                // After edits and meshing, so this frame's edits are marked
                // before their chunks can unload.
                (
                    (plan_chunks.in_set(PlanChunks), plan_saves)
                        .chain()
                        .before(BeforeChunkSave),
                    (
                        mark_edited_chunks,
                        unload_chunks.in_set(UnloadChunks),
                        start_loads,
                        spawn_loaded_chunks,
                        autosave,
                    )
                        .chain()
                        .after(BeforeChunkSave),
                )
                    .after(RemeshChunks)
                    .after(BlockEntitySystems),
            )
            .add_systems(PostUpdate, update_status.in_set(StreamingStatusSystems))
            .init_schedule(SaveOnExit)
            .add_systems(
                SaveOnExit,
                (
                    plan_exit_save.before(BeforeChunkSave),
                    save_on_exit.after(BeforeChunkSave),
                ),
            )
            .init_schedule(WriteFiles)
            .add_systems(WriteFiles, write_files);
        let mut order = app.world_mut().resource_mut::<MainScheduleOrder>();
        order.insert_after(Last, SaveOnExit);
        order.insert_after(SaveOnExit, WriteFiles);
    }
}

/// Runs after [`Last`], so it sees an [`AppExit`] sent anywhere in the
/// frame (it's the frame's end: the app stops after it).
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct SaveOnExit;

/// Runs after [`SaveOnExit`], so it sees every file put this frame.
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct WriteFiles;

/// While it's here, what's saved as the app exits is written in the
/// background instead of before it goes on, so a planet nobody's on stops
/// without holding up those played (`defaria::planets`). The app isn't to
/// go before that's done, which [`exit_saved`] says.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct ExitInBackground;

/// Has the files put in [`WorldFiles`] this frame written, in the
/// background, or, as the game exits, before it goes on.
fn write_files(
    mut exits: MessageReader<AppExit>,
    background: Option<Res<ExitInBackground>>,
    files: Res<WorldFiles>,
) {
    if exits.read().count() > 0 && background.is_none() {
        files.flush();
    } else {
        files.flush_in_background();
    }
}

/// How saving `world`, whose app exited with [`ExitInBackground`] and hasn't
/// run since, went: none while it's still being written, and an error if
/// something of the planet it plays couldn't be. (What's the whole world's,
/// such as players' files, the other planets' servers go on trying to
/// write.)
pub fn exit_saved(world: &World) -> Option<Result<(), SaveFailure>> {
    let files = world.resource::<WorldFiles>();
    if is_writing(world) {
        return None;
    }
    let source = world.resource::<WorldSource>();
    if let Some(failure) = source.store.failure() {
        return Some(Err(failure));
    }
    match &source.folder {
        Some(folder) if files.is_waiting_in(folder) => files.failure().map(Err),
        _ => Some(Ok(())),
    }
}

/// Whether what `world` saved is still being written, in the background.
fn is_writing(world: &World) -> bool {
    let regions = world.resource::<Chunks>().flush.as_ref();
    regions.is_some_and(|task| !task.is_finished()) || world.resource::<WorldFiles>().is_writing()
}

/// What the last save of the world `world` plays couldn't write, if there
/// was anything. It's kept, and tried again by the next.
pub fn save_failure(world: &World) -> Option<SaveFailure> {
    let store = world.get_resource::<WorldSource>().map(|w| &w.store);
    let files = world.get_resource::<WorldFiles>();
    (store.and_then(|store| store.failure())).or_else(|| files?.failure())
}

/// Whether to save before the next autosave is due. Cleared once a save
/// starts, which waits for one under way to be written.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum SaveNow {
    #[default]
    No,
    /// At least [`SECONDS_BETWEEN_SAVES`] after the last: a player left, for
    /// good or for another planet.
    Soon,
    /// Another of the world's planets is saved ([`ChunksSaving::leads`]).
    WithAnother,
    /// The `save` command.
    Now,
}

impl SaveNow {
    /// Asks for a save by `when`, or sooner if one's asked for already.
    pub fn ask(&mut self, when: Self) {
        *self = (*self).max(when);
    }
}

/// The least time between saves that players leaving ask for, so that those
/// who come and go can't have the server do nothing but save.
pub const SECONDS_BETWEEN_SAVES: f32 = 5.0;

/// Which chunks are saved this frame, worked out before they are, for the
/// systems in [`BeforeChunkSave`].
#[derive(Resource, Debug, Clone, Default)]
pub struct ChunksSaving {
    /// The chunks that unload (and are saved) this frame, by coordinate.
    pub unloading: Vec<IVec3>,
    /// Whether the loaded chunks are saved this frame too: an autosave
    /// (the edited ones) or the game exiting (all of them). What else the
    /// world keeps that items move to and from (its players, its scripts'
    /// `storage`) is saved in the same frames and no others, so what moved
    /// from one to the other is in just one.
    pub loaded: bool,
    /// Whether the world's other planets are to be saved with this one, which
    /// `defaria::planets` sees to: players go between them, and share the
    /// scripts' `storage`.
    pub leads: bool,
}

/// Something a chunk keeps beyond its voxels and block entities changed
/// at `pos` (a scheduled tick), so its chunk is saved.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkEdited {
    pub pos: IVec3,
}

/// Where features write what they keep for chunks outside them into the
/// chunks' block entities, just before the chunks in [`ChunksSaving`] are
/// saved. In [`Update`] for unloading and autosaves, and in [`SaveOnExit`]
/// when the game exits. A system here that changes a block entity writes
/// its [`SavedParts`](crate::block_entity::SavedParts) itself (the usual
/// noting of changes has already run) and sends [`BlockEntityChanged`], so
/// its chunk counts as edited and is saved.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct BeforeChunkSave;

/// Where chunks out of reach are saved and despawned, sending
/// [`ChunkUnloaded`]: what goes with them (dropped items) goes after.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct UnloadChunks;

/// The chunk a [`ChunkLoader`] at `transform` loads around.
pub fn loader_chunk(transform: &GlobalTransform, loader: &ChunkLoader) -> IVec3 {
    if let Some(chunk) = loader.player_chunk {
        return chunk;
    }
    ChunkCoord::split(transform.translation().floor().as_ivec3())
        .0
        .0
}

/// On a chunk loaded from the save: the world's time ([`WorldTime`]
/// ticks) it was simulated until, when it was last saved (never after
/// the world's time now). For a chunk
/// with block entities that's when it last unloaded (or the game last
/// stopped); others are saved again only when edited. What catching up
/// on load goes by (#129, see `docs/decisions.md`).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct SimulatedUntil(pub u64);

/// The entities (dropped items) to save with a loaded chunk, as features
/// last wrote them in [`BeforeChunkSave`]: each feature keeps its own
/// kind's up to date there, and sends
/// [`BlockEntityChanged`] for the chunk when they change, so it's saved.
#[derive(Component, Debug, Clone, Default, PartialEq)]
pub struct SavedEntities(pub Vec<defaria_core::world::SavedEntity>);

/// A chunk was unloaded (saved first, if it needed to be).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkUnloaded(pub ChunkCoord);

/// Loads the world around itself, using its [`GlobalTransform`]: a
/// player's, as far as [`StreamingSettings`] says, and drawn (sent to
/// its client), or a patch of its own [`Reach`] that nobody need see,
/// which keeps what's in it running.
///
/// A patch is loaded and simulated as any loaded chunk is (light, fluid,
/// networks, machines, scripts), but drawn only where a player's loader
/// reaches it: chunks go to a client only in its player's range. Nor
/// does [`StreamingStatus::settled`] wait for it.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
#[require(Transform)]
pub struct ChunkLoader {
    /// A player's exact chunk at transform propagation. Independent loaders
    /// have no player and go by their own transform.
    player_chunk: Option<IVec3>,
    /// How far it loads; none for the settings' reach, as a player's
    /// loader does (and follows them when they change).
    pub reach: Option<Reach>,
    /// Whether what it loads is drawn, so streaming isn't settled until
    /// it's all loaded.
    pub drawn: bool,
}

impl Default for ChunkLoader {
    /// A player's: the settings' reach, drawn.
    fn default() -> Self {
        Self {
            reach: None,
            drawn: true,
            player_chunk: None,
        }
    }
}

impl ChunkLoader {
    /// A loader of its own `reach` that isn't drawn.
    pub fn patch(reach: Reach) -> Self {
        Self {
            reach: Some(reach),
            drawn: false,
            player_chunk: None,
        }
    }

    /// What it loads with `settings`: its own reach, or a player's.
    pub fn reach_with(&self, settings: &StreamingSettings) -> Reach {
        self.reach.unwrap_or_else(|| settings.reach())
    }
}

/// Where a loader is and what it loads, as the plan was last made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Center {
    chunk: IVec3,
    reach: Reach,
    drawn: bool,
}

impl Center {
    fn key(&self) -> ([i32; 3], [i32; 4], bool) {
        let Reach {
            radius,
            above,
            below,
            surface,
        } = self.reach;
        (
            self.chunk.to_array(),
            [radius, above, below, surface],
            self.drawn,
        )
    }

    fn reaches(&self, chunk: IVec3, extra: i32, bands: &Bands) -> bool {
        reaches(self.reach, self.chunk, chunk, extra, bands)
    }

    /// The chunk columns whose land it loads.
    fn surface_columns(&self, extra: i32) -> impl Iterator<Item = IVec2> + use<> {
        surface_columns(self.reach, self.chunk, extra)
    }
}

/// How far out a player has what it loads ([`Chunks::player_complete`]),
/// in chunks sideways.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Complete {
    /// The surface and the cylinder inside its vertical prefetch layers.
    pub radius: f32,
    /// The entire window including its outer layers.
    pub full: bool,
}

/// Whether `chunk` is within `reach` of a loader in chunk `center`,
/// `extra` chunks further out than what's loaded: in its box, or in the
/// land of a column within its surface's radius, as far as `bands` know.
fn reaches(reach: Reach, center: IVec3, chunk: IVec3, extra: i32, bands: &Bands) -> bool {
    if reach.reaches(chunk - center, extra) {
        return true;
    }
    if reach.surface <= 0 || !within(chunk.xz() - center.xz(), reach.surface + extra) {
        return false;
    }
    match bands.levels(chunk.xz()) {
        Some(Some((low, high))) => (low..=high + extra).contains(&chunk.y),
        _ => false,
    }
}

/// Whether `offset` is within a circle of `radius` chunks.
fn within(offset: IVec2, radius: i32) -> bool {
    // In i64: a long jump makes the offset too big to square in i32.
    let (x, z, r) = (offset.x as i64, offset.y as i64, radius as i64);
    x * x + z * z <= r * r
}

/// The chunk columns whose land a loader in chunk `center` with `reach`
/// loads, `extra` further out, nearest first.
fn surface_columns(reach: Reach, center: IVec3, extra: i32) -> impl Iterator<Item = IVec2> {
    let radius = if reach.surface > 0 {
        reach.surface + extra
    } else {
        -1
    };
    let mut columns: Vec<IVec2> = (-radius..=radius)
        .flat_map(|x| (-radius..=radius).map(move |z| IVec2::new(x, z)))
        .filter(|&offset| within(offset, radius))
        .collect();
    columns.sort_by_key(|offset| offset.length_squared());
    columns.into_iter().map(move |offset| center.xz() + offset)
}

/// The chunks a loader in chunk `center` with `reach` loads, as far as
/// `bands` know: its box and the land around it.
fn extend_window(chunks: &mut Vec<IVec3>, reach: Reach, center: IVec3, bands: &Bands) {
    chunks.extend(reach.window(center));
    for column in surface_columns(reach, center, 0) {
        if let Some(Some((low, high))) = bands.levels(column) {
            // Most columns overlap the cylinder. Avoid sorting and
            // testing those chunks twice, especially on the network.
            chunks.extend(
                (low..=high)
                    .map(|y| IVec3::new(column.x, y, column.y))
                    .filter(|&chunk| !reach.reaches(chunk - center, 0)),
            );
        }
    }
}

/// Each player loads the world around its eyes (not its feet, so the
/// levels above and below are counted from what it sees), with a loader
/// that's its child at eye height.
fn load_around_the_player(add: On<Add<Player>>, mut commands: Commands) {
    commands.spawn((
        Name::new("Chunk Loader"),
        ChunkLoader::default(),
        Transform::from_xyz(0.0, EYE_HEIGHT as f32, 0.0),
        ChildOf(add.entity),
    ));
}

/// Keep the same frame as GlobalTransform for all the streaming systems,
/// but split before rounding. A position just shy of a chunk edge can
/// round into the next chunk in a single-precision transform.
fn track_player_chunks(
    players: Query<&defaria_core::physics::Body, With<Player>>,
    mut loaders: Query<(&ChildOf, &mut ChunkLoader)>,
) {
    for (parent, mut loader) in &mut loaders {
        let chunk = players
            .get(parent.parent())
            .ok()
            .map(defaria_core::player::eye_chunk);
        if loader.player_chunk != chunk {
            loader.player_chunk = chunk;
        }
    }
}

/// Where chunks come from: the save, and the terrain for chunks that have
/// never been saved, and how to light them. Shared with the loading tasks.
#[derive(Resource, Clone)]
pub struct WorldSource {
    pub store: Arc<WorldStore>,
    /// The planet's terrain; none without a planet, and then the world is
    /// air.
    pub terrain: Option<Arc<Terrain>>,
    pub light: Arc<LightTable>,
    pub sky: Sky,
    /// Where the land is, loaded or not: the same as `sky`.
    pub surface: Arc<SurfaceTracker>,
    /// The folder of the planet this app plays, if it's saved: where its
    /// regions, `planet.json5` and the rest of what's saved of the planet
    /// alone go (`defaria_core::save::planet_folder`).
    pub folder: Option<std::path::PathBuf>,
    /// The world's folder, if it's saved: where `world.json5` goes.
    pub world: Option<std::path::PathBuf>,
    /// The planet the world starts on, by id (`world.json5`'s `planet`):
    /// none without a planet.
    pub start: Option<String>,
    /// Preserve the world’s terrain version on every save.
    pub generator: u32,
}

/// The chunks that are loaded or on their way.
#[derive(Resource, Default)]
pub struct Chunks {
    /// Consecutive light ticks reported by the threaded single-player server.
    light_ticks: u8,
    loaded: HashMap<IVec3, LoadedChunk>,
    /// Goes up when chunks are loaded or unloaded, or what the loaders reach
    /// changes: until then, what a look through every loaded chunk for those
    /// in reach found still holds (but for the margin, which is the
    /// settings').
    changes: u64,
    loading: HashMap<IVec3, Task<NewChunk>>,
    /// Loaded and waiting to be spawned.
    ready: Vec<(IVec3, NewChunk)>,
    /// Wanted chunks that aren't loaded or loading, furthest first.
    queue: Vec<IVec3>,
    /// The loaders when the queue was last worked out.
    centers: Vec<Center>,
    /// Where the land is in the chunk columns around them.
    bands: Bands,
    /// Bands came in this frame, so the players' windows grew.
    banded: bool,
    /// The bands around every loader that draws are known.
    bands_complete: bool,
    /// Chunks out of reach left to unload on later frames.
    waiting_to_unload: usize,
    /// Chunks were spawned this frame, so their light is still to settle:
    /// it's queued when they're seen next frame (see `light`).
    spawned_this_frame: bool,
    flush: Option<Task<()>>,
    since_save: f32,
}

#[derive(Debug)]
struct LoadedChunk {
    entity: Entity,
    /// Changed since it was last saved.
    edited: bool,
    /// The store has a copy (maybe older, if `edited`).
    saved: bool,
    /// All 26 chunks around it are loaded.
    complete: bool,
}

/// A chunk ready to spawn.
struct NewChunk {
    chunk: Chunk,
    light: ChunkLight,
    /// The outside sky's answers its light was worked out with.
    sky: SkyMask,
    /// Its surface leaf.
    leaf: Leaf,
    /// If it came from the save, the world's time it was simulated until.
    simulated_until: Option<u64>,
}

impl Chunks {
    /// Count only ticks with at least half the frame to spare, including
    /// time spent on other planets. A single busy tick ends the boost.
    pub fn note_spare_time(&mut self, spare: bool) {
        self.light_ticks = if spare {
            self.light_ticks.saturating_add(1)
        } else {
            0
        };
    }

    fn spawn_limit(&self, settings: &StreamingSettings) -> usize {
        let usual = settings.spawns_per_frame;
        // Only boost a lone player with the normal budget, after four
        // light ticks. start_loads runs before we drain the ready list,
        // so keep half the slots for the following tick's loads.
        // A row exposed when crossing a chunk boundary normally fits
        // well inside this. Save the extra work for large jumps and joins.
        if self.light_ticks >= 4
            && self.queue.len() >= 1024
            && matches!(self.centers.as_slice(), [Center { drawn: true, .. }])
            && usual == StreamingSettings::default().spawns_per_frame
        {
            usual.max((usual + usual / 3).min(settings.max_loading / 2))
        } else {
            usual
        }
    }

    /// Whether the chunks wanted were last worked out with a loader in
    /// `center`, so [`StreamingStatus`] covers the world around it.
    pub fn plans_around(&self, center: IVec3) -> bool {
        (self.centers.iter()).any(|c| c.drawn && c.chunk == center)
    }

    /// A different view can still be loading while this one is ready.
    pub(crate) fn plans_elsewhere(&self, center: IVec3) -> bool {
        self.centers.iter().any(|c| c.drawn && c.chunk != center)
    }

    /// Whether a player's loader in chunk `center` (with the settings'
    /// `reach`) loads `chunk`, `extra` chunks further out than it does:
    /// what the server sends its client.
    pub fn player_reaches(&self, reach: Reach, center: IVec3, chunk: IVec3, extra: i32) -> bool {
        reaches(reach, center, chunk, extra, &self.bands)
    }

    /// Whether where the land is came in this frame, so what players'
    /// loaders load grew where they are: chunks already loaded (for
    /// another loader) may be in their windows now.
    pub fn banded(&self) -> bool {
        self.banded
    }

    /// The chunks a player's loader in chunk `center` (with the settings'
    /// `reach`) loads, as far as is known yet.
    pub fn player_window(&self, reach: Reach, center: IVec3) -> Vec<IVec3> {
        let mut window = Vec::new();
        extend_window(&mut window, reach, center, &self.bands);
        window
    }

    /// Distance to the first incomplete column, or one past the radius.
    /// The outer vertical neighbour layers affect settlement only: crossing
    /// a level queues a whole disk and shouldn't obscure the horizon.
    pub fn player_complete(
        &self,
        reach: Reach,
        center: IVec3,
        has: impl Fn(IVec3) -> bool,
    ) -> Complete {
        let radius = reach.radius.max(reach.surface);
        let mut full = true;
        // Visit the centre first. Once a gap is found, skip every
        // column at least as far away without sorting the whole disk.
        let mut nearest = (radius + 1).pow(2);
        let axis = || (0..=radius).chain(-radius..0);
        for x in axis() {
            for z in axis() {
                let d = x * x + z * z;
                if d >= nearest || d > radius * radius {
                    continue;
                }
                let column = center.xz() + IVec2::new(x, z);
                let at = |y| IVec3::new(column.x, y, column.y);
                let land = if reach.surface > 0 && d <= reach.surface.pow(2) {
                    match self.bands.levels(column) {
                        None => {
                            nearest = d;
                            continue;
                        }
                        Some(band) => band,
                    }
                } else {
                    None
                };
                if let Some((low, high)) = land
                    && !(low..=high).all(|y| has(at(y)))
                {
                    nearest = d;
                    continue;
                }
                if d > reach.radius.pow(2) {
                    continue;
                }
                for dy in -reach.below..=reach.above {
                    let y = center.y + dy;
                    if land.is_some_and(|(low, high)| (low..=high).contains(&y)) || has(at(y)) {
                        continue;
                    }
                    full = false;
                    let outer = reach.surface > 0
                        && ((dy == -reach.below && reach.below > 2)
                            || (dy == reach.above && reach.above > 2));
                    if !outer {
                        nearest = d;
                        break;
                    }
                }
            }
        }
        Complete {
            radius: (nearest as f32).sqrt(),
            full: full && nearest > radius * radius,
        }
    }

    /// Whether a chunk is below the surface that can be drawn with just
    /// its immediate neighbours. Keep this classification independent
    /// of the extra cave layers so the map still tracks the surface.
    /// `None` while the land there isn't known yet.
    pub fn under_the_land(&self, chunk: IVec3) -> Option<bool> {
        Some(chunk.y <= self.bands.underground_limit(chunk.xz())?)
    }

    /// Reclassify already sent chunks only when edits moved the surface.
    pub fn land_changes(&self, sent: &HashSet<IVec3>) -> Vec<(IVec3, bool)> {
        if self.bands.changes.is_empty() {
            return Vec::new();
        }
        sent.iter()
            .filter_map(|&coord| {
                let &(old, new) = self.bands.changes.get(&coord.xz())?;
                ((coord.y <= old) != (coord.y <= new)).then_some((coord, coord.y <= new))
            })
            .collect()
    }

    fn rebuild_queue(&mut self) {
        // Reuse the previous plan's storage as the land comes in. Most
        // chunks are already present when the player moves one chunk.
        let mut queue = std::mem::take(&mut self.queue);
        queue.clear();
        for center in &self.centers {
            extend_window(&mut queue, center.reach, center.chunk, &self.bands);
        }
        queue.retain(|&c| !self.has(c));
        // Furthest first, so the nearest pops off the end. Keep the
        // coordinate tie-break even when there's only one loader.
        if let [center] = self.centers.as_slice() {
            queue.sort_unstable_by_key(|&c| {
                (
                    std::cmp::Reverse((c - center.chunk).as_i64vec3().length_squared()),
                    c.to_array(),
                )
            });
        } else {
            // Overlapping windows: deduplicate before comparing distances
            // to every loader.
            queue.sort_unstable_by_key(|c| c.to_array());
            queue.dedup();
            queue.sort_by_key(|&c| std::cmp::Reverse(distance_squared(&self.centers, c)));
        }
        self.queue = queue;
    }

    /// Whether `chunk` is loaded, loading, or loaded and waiting to spawn.
    fn has(&self, chunk: IVec3) -> bool {
        self.loaded.contains_key(&chunk)
            || self.loading.contains_key(&chunk)
            || self.ready.iter().any(|(c, _)| *c == chunk)
    }
}

impl LoadedChunk {
    /// Copies the chunk into the store, simulated until `ticks` of the
    /// world's time, if it has changes the store doesn't have: edits, or
    /// (unless `edits_only`, when it's unloading or the game is stopping)
    /// never having been saved. Then too a chunk with block entities is
    /// saved, edited or not, so the time it was simulated until is when it
    /// stopped, for its machines to catch up from.
    fn save(
        &mut self,
        coord: IVec3,
        store: &WorldStore,
        data: &ChunkSaver,
        edits_only: bool,
        ticks: u64,
    ) {
        let stopping = !edits_only && data.has_block_entities(self.entity);
        if !self.edited && (self.saved || edits_only) && !stopping {
            return;
        }
        if let Some(chunk) = data.chunk(self.entity) {
            store.save(coord, chunk, data.simulated_until(self.entity, ticks));
        }
        self.edited = false;
        self.saved = true;
    }
}

/// Whether `chunk` is within reach of one of `centers`, `extra` chunks
/// further out than what's loaded.
fn wanted(centers: &[Center], bands: &Bands, chunk: IVec3, extra: i32) -> bool {
    centers
        .iter()
        .any(|center| center.reaches(chunk, extra, bands))
}

/// Whether `chunk` is within reach of a loader that draws.
fn drawn(centers: &[Center], bands: &Bands, chunk: IVec3) -> bool {
    (centers.iter()).any(|center| center.drawn && center.reaches(chunk, 0, bands))
}

/// How far a chunk is from the nearest of `centers`, for loading the
/// nearest first.
fn distance_squared(centers: &[Center], chunk: IVec3) -> i64 {
    centers
        .iter()
        .map(|center| (chunk - center.chunk).as_i64vec3().length_squared())
        .min()
        .unwrap_or(i64::MAX)
}

/// Opens the world in [`WorldFolder`] (keeping its seed and time) and the
/// planet of it this app plays ([`PlanetToPlay`], or the world's first),
/// keeping that one's sea balance, weather and how wet its land is; or one
/// in memory without a folder, which starts at its planet's `start`, its
/// sea where its planet puts it.
///
/// A world that can't be opened isn't played: nothing in its folder is
/// written ([`WorldFolder`] goes, so nothing else saves there either), the
/// app stops, and [`WorldRefused`] says why.
fn open_world(
    mut commands: Commands,
    folder: Option<Res<WorldFolder>>,
    new_planet: Option<Res<NewWorldPlanet>>,
    to_play: Option<Res<PlanetToPlay>>,
    mut settings: ResMut<TerrainSettings>,
    mut content: ResMut<Content>,
    light: Res<LightTable>,
    mut exit: MessageWriter<AppExit>,
) {
    // Chunks generated without a planet would be saved as air for good,
    // so a world isn't opened unless one loaded. A new world is on the
    // first planet loaded, or the one asked for.
    let asked = new_planet.and_then(|planet| {
        let found = content.planets.iter().any(|p| p.id == planet.0);
        if !found {
            error!(
                "there's no planet `{}`: a new world is on the first",
                planet.0
            );
        }
        found.then(|| planet.0.clone())
    });
    let first = asked.or_else(|| content.planets.first().map(|planet| planet.id.clone()));
    if first.is_none() {
        error!("no mod has a planet that loaded: the world is air");
    }
    let to_play = to_play.map(|planet| planet.0.clone());
    // The content may come from a client that played on another planet:
    // a world that names none (one in memory) is on the first, or the one
    // this app plays.
    if let Some(playing) = to_play.as_ref().or(first.as_ref())
        && let Err(error) = content.bypass_change_detection().set_planet(playing)
    {
        error!("{error}");
    }
    let mut start = first.clone();
    let mut generator = defaria_core::save::GENERATOR;
    let mut time = None;
    let mut sea = 0;
    let mut weather = None;
    let mut soaked = None;
    let mut world = None;
    let folder = folder.and_then(|folder| {
        // Checked before anything is written.
        let opened = defaria_core::save::check_world(
            &folder.0,
            &content,
            first.as_deref(),
            to_play.as_deref(),
        )
        .and_then(|()| {
            let first = first.unwrap_or_default();
            // Another planet of a world that's open: its first's server
            // writes the file, and may be about to.
            let open = match &to_play {
                Some(_) => defaria_core::save::read_world(&folder.0)?,
                None => None,
            };
            let info = match open {
                Some(info) => info,
                None => defaria_core::save::open_world(&folder.0, settings.seed, &first)?,
            };
            // A world is on its own planets, or isn't played.
            let begins = info.planet.clone();
            let playing = to_play.clone().unwrap_or_else(|| begins.clone());
            content.bypass_change_detection().set_planet(&playing)?;
            let planet = defaria_core::save::open_planet(&folder.0, &playing)?;
            Ok((info, begins, planet))
        });
        match opened {
            Ok((info, begins, (planet_folder, planet))) => {
                info!(
                    "playing planet {} of the world in {}",
                    planet.planet,
                    folder.0.display()
                );
                settings.seed = info.seed;
                generator = info.generator;
                time = info.time;
                sea = planet.sea.unwrap_or(0);
                weather = planet.weather;
                soaked = planet.soaked;
                start = Some(begins);
                world = Some(folder.0.clone());
                Some(planet_folder)
            }
            Err(error) => {
                error!("can't open the world in {}: {error}", folder.0.display());
                commands.remove_resource::<WorldFolder>();
                commands.insert_resource(WorldRefused(error));
                exit.write(AppExit::error());
                None
            }
        }
    });
    let planet = content.planet();
    let time = time.or(planet.map(|planet| planet.sky.start_ticks()));
    let store = Arc::new(WorldStore::new(folder.as_deref(), &content));
    let terrain =
        planet.map(|planet| Arc::new(Terrain::for_generator(settings.seed, planet, generator)));
    let light = Arc::new(light.clone());
    // Where the sky stops, loaded or not: the light's outside sky.
    let surface = Arc::new(SurfaceTracker::new(
        store.clone(),
        terrain.clone(),
        light.clone(),
    ));
    let sky = Sky(surface.clone());
    commands.insert_resource(sky.clone());
    commands.insert_resource(Surface(surface.clone()));
    commands.insert_resource(WorldSource {
        store,
        terrain,
        light,
        sky,
        surface,
        folder,
        world,
        start,
        generator,
    });
    commands.insert_resource(WorldTime {
        ticks: time.unwrap_or(0),
    });
    commands.insert_resource(crate::fluid::SeaBalance(sea));
    commands.insert_resource(weather.unwrap_or_default());
    commands.insert_resource::<Soaked>(soaked.unwrap_or_default());
}

/// Marks the chunks of edited voxels for saving, including those whose
/// fluid has moved (but not what rain left, which they'd be given again),
/// whose properties the engine updated, which are more or less damaged or
/// whose block entities have changed.
fn mark_edited_chunks(
    mut changes: MessageReader<VoxelChanged>,
    mut fluid_changes: MessageReader<FluidChanged>,
    mut updates: MessageReader<PropertiesUpdated>,
    mut damages: MessageReader<DamageChanged>,
    mut block_entity_changes: MessageReader<BlockEntityChanged>,
    mut edits: MessageReader<ChunkEdited>,
    mut chunks: ResMut<Chunks>,
) {
    let changed = changes
        .read()
        .map(|change| change.pos)
        .chain(
            (fluid_changes.read())
                .filter(|change| change.cause != FluidCause::Rained)
                .map(|change| change.pos),
        )
        .chain(updates.read().map(|update| update.pos))
        .chain(damages.read().map(|change| change.pos))
        .chain(block_entity_changes.read().map(|change| change.pos))
        .chain(edits.read().map(|edit| edit.pos));
    for pos in changed {
        let (coord, _) = ChunkCoord::split(pos);
        if let Some(chunk) = chunks.loaded.get_mut(&coord.0) {
            chunk.edited = true;
        }
    }
}

/// Where the chunks loaders want are worked out, in [`Update`].
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PlanChunks;

/// Works out which chunks to load, when a loader has moved to another
/// chunk (or come, gone or changed its reach), or where the land is
/// around one has come in, and asks where the land is in the columns
/// around them that aren't known yet.
fn plan_chunks(
    loaders: Query<(&GlobalTransform, &ChunkLoader)>,
    settings: Res<StreamingSettings>,
    source: Option<Res<WorldSource>>,
    mut surface_moved: MessageReader<SurfaceMoved>,
    mut chunks: ResMut<Chunks>,
) {
    let mut centers: Vec<Center> = loaders
        .iter()
        .map(|(transform, loader)| Center {
            chunk: loader_chunk(transform, loader),
            reach: loader.reach_with(&settings),
            drawn: loader.drawn,
        })
        .collect();
    centers.sort_by_key(Center::key);
    centers.dedup();
    let chunks = &mut *chunks;
    let banded = chunks.bands.collect();
    // Where the land moved (built up or dug down), its bands are asked
    // again.
    if let Some(source) = &source {
        let moved = surface_moved.read().map(|moved| moved.0);
        chunks.bands.refresh(moved, &source.surface);
    }
    let moved = centers != chunks.centers;
    if moved {
        chunks.centers = centers;
        // What's far beyond every loader is asked again when it's wanted:
        // it may have changed.
        let centers = &chunks.centers;
        let margin = settings.unload_margin + 3;
        chunks.bands.forget(|column| {
            centers.iter().any(|center| {
                center.reach.surface > 0
                    && within(column - center.chunk.xz(), center.reach.surface + margin)
            })
        });
    }
    chunks.banded = banded;
    // The columns of land around each loader, and the ones next to them
    // (diagonally too, so two more out on the circle), nearest first:
    // until they're all known, not every frame.
    if let Some(source) = source
        .as_ref()
        .filter(|_| moved || banded || !chunks.bands_complete)
    {
        let wanted: Vec<IVec2> = (chunks.centers.iter())
            .flat_map(|center| center.surface_columns(2))
            .collect();
        chunks.bands.request(wanted, &source.surface);
    }
    if moved || banded || !chunks.bands_complete {
        // Bands asked again where the land moved don't count: what's
        // known of them is in the plan already.
        let bands = &chunks.bands;
        chunks.bands_complete = (chunks.centers.iter().filter(|center| center.drawn))
            .all(|center| center.surface_columns(0).all(|column| bands.known(column)))
            && !bands.requesting();
    }
    if !moved && !banded {
        return;
    }
    chunks.changes += 1;
    chunks.rebuild_queue();
    if !moved {
        return;
    }
    // Loads that aren't wanted any more are dropped, which cancels them.
    let Chunks {
        loading,
        ready,
        centers,
        bands,
        ..
    } = chunks;
    loading.retain(|&c, _| wanted(centers, bands, c, 0));
    ready.retain(|(c, _)| wanted(centers, bands, *c, 0));
}

/// Works out which chunks are saved this frame: those gone out of reach,
/// which unload, and the edited ones if an autosave is due.
///
/// Looking for those out of reach goes through every loaded chunk (half a
/// millisecond of them), so it's done only when one may have gone out of
/// reach. Unloading a frame's worth counts as a change, so those left
/// waiting are found again the next frame.
pub(crate) fn plan_saves(
    time: Res<Time>,
    real_time: Res<Time<Real>>,
    settings: Res<StreamingSettings>,
    mut chunks: ResMut<Chunks>,
    mut saving: ResMut<ChunksSaving>,
    mut save_now: ResMut<SaveNow>,
    mut looked_at: Local<Option<u64>>,
) {
    let look = *looked_at != Some(chunks.changes) || settings.is_changed();
    *looked_at = Some(chunks.changes);
    let mut unloading: Vec<IVec3> = Vec::new();
    if look {
        let kept = |&c: &IVec3| wanted(&chunks.centers, &chunks.bands, c, settings.unload_margin);
        unloading.extend(chunks.loaded.keys().filter(|c| !kept(c)));
    }
    // Furthest first, a frame's worth: crossing a chunk border leaves a
    // whole row out of reach at once, and taking its light away all on one
    // frame (see `light`) is most of what crossing used to cost.
    unloading.sort_by_key(|&c| {
        (
            std::cmp::Reverse(distance_squared(&chunks.centers, c)),
            c.to_array(),
        )
    });
    let unloads = settings.unloads_this_frame(unloading.len());
    chunks.waiting_to_unload = unloading.len().saturating_sub(unloads);
    unloading.truncate(unloads);
    unloading.sort_by_key(|c| c.to_array());
    // What's asked for doesn't wait for a paused game to go on.
    chunks.since_save += match *save_now {
        SaveNow::No => time.delta_secs(),
        _ => real_time.delta_secs(),
    };
    let due = match *save_now {
        SaveNow::No => settings.autosave_seconds,
        SaveNow::Soon => settings.autosave_seconds.min(SECONDS_BETWEEN_SAVES),
        SaveNow::WithAnother | SaveNow::Now => 0.0,
    };
    let autosave = chunks.since_save >= due && chunks.flush.is_none();
    let leads = autosave && *save_now != SaveNow::WithAnother;
    if autosave {
        chunks.since_save = 0.0;
        *save_now = SaveNow::No;
    }
    *saving = ChunksSaving {
        unloading,
        loaded: autosave,
        leads,
    };
}

/// Saves and despawns the chunks that have gone out of reach.
fn unload_chunks(
    mut commands: Commands,
    time: Res<WorldTime>,
    mut unloaded: MessageWriter<ChunkUnloaded>,
    source: Res<WorldSource>,
    saving: Res<ChunksSaving>,
    mut chunks: ResMut<Chunks>,
    mut map: ResMut<ChunkMap>,
    data: ChunkSaver,
) {
    let gone = &saving.unloading;
    if gone.is_empty() {
        return;
    }
    for &coord in gone {
        let Some(mut loaded) = chunks.loaded.remove(&coord) else {
            continue;
        };
        loaded.save(coord, &source.store, &data, false, time.ticks);
        map.remove(ChunkCoord(coord));
        commands.entity(loaded.entity).despawn();
        unloaded.write(ChunkUnloaded(ChunkCoord(coord)));
    }
    chunks.changes += 1;
    let around: HashSet<IVec3> = gone.iter().flat_map(|&c| around(c)).collect();
    update_completeness(&mut commands, &mut chunks, around);
}

/// Starts loading the nearest wanted chunks, up to the limit.
fn start_loads(
    settings: Res<StreamingSettings>,
    source: Res<WorldSource>,
    mut chunks: ResMut<Chunks>,
) {
    let pool = AsyncComputeTaskPool::get();
    while chunks.loading.len() + chunks.ready.len() < settings.max_loading {
        let Some(coord) = chunks.queue.pop() else {
            break;
        };
        if chunks.has(coord) {
            continue;
        }
        let source = source.clone();
        let task = pool.spawn(async move {
            let _time = profile::task("loading a chunk", Area::Chunks);
            load_chunk(&source, coord)
        });
        chunks.loading.insert(coord, task);
    }
}

/// Reads a chunk from the store, or generates it, and lights it. Runs on
/// the task pool.
fn load_chunk(source: &WorldSource, coord: IVec3) -> NewChunk {
    let (chunk, simulated_until) = match source.store.load(coord) {
        Some((chunk, ticks)) => (chunk, Some(ticks)),
        None => {
            let chunk = (source.terrain.as_ref())
                .map_or_else(Chunk::default, |terrain| terrain.chunk(ChunkCoord(coord)));
            (chunk, None)
        }
    };
    // The outside sky's answers are taken once, and the chunk lit by
    // them, so the ones that change before it spawns are put right then.
    let sky = SkyMask::of(&*source.sky, coord);
    let snapshot = Snapshot {
        chunk: coord,
        mask: sky,
        sky: &*source.sky,
    };
    let light = light_alone(&[(coord, &chunk)], &source.light, &snapshot)
        .pop()
        .expect("one chunk in, one light out");
    let leaf = Leaf::of(&chunk, &source.light);
    NewChunk {
        chunk,
        light,
        sky,
        leaf,
        simulated_until,
    }
}

/// Spawns the nearest chunks that have finished loading, and takes the
/// [`AwaitingNeighbours`] mark off the chunks they complete.
fn spawn_loaded_chunks(
    mut commands: Commands,
    time: Res<WorldTime>,
    settings: Res<StreamingSettings>,
    mut chunks: ResMut<Chunks>,
    mut map: ResMut<ChunkMap>,
) {
    let chunks = &mut *chunks;
    chunks.spawned_this_frame = false;
    chunks
        .loading
        .retain(|&coord, task| match check_ready(task) {
            Some(new) => {
                chunks.ready.push((coord, new));
                false
            }
            None => true,
        });
    if chunks.ready.is_empty() {
        return;
    }
    // Nearest last, to pop.
    let centers = &chunks.centers;
    chunks
        .ready
        .sort_by_key(|(c, _)| std::cmp::Reverse(distance_squared(centers, *c)));
    let mut spawned = HashSet::new();
    for _ in 0..chunks.spawn_limit(&settings) {
        let Some((coord, mut new)) = chunks.ready.pop() else {
            break;
        };
        if chunks.loaded.contains_key(&coord) {
            continue;
        }
        let extra = (
            new.light,
            Prelit,
            SkyAtLoad(new.sky),
            LeafAtLoad(new.leaf),
            AwaitingNeighbours,
        );
        // Never after now: after a crash, a chunk can have been written later
        // than `world.json5`'s time.
        let saved = new.simulated_until.map(|ticks| {
            new.chunk.mend_sooner(ticks.saturating_sub(time.ticks));
            ticks.min(time.ticks)
        });
        let entity = spawn_chunk(&mut commands, &mut map, ChunkCoord(coord), new.chunk, extra);
        if let Some(ticks) = saved {
            commands.entity(entity).insert(SimulatedUntil(ticks));
        }
        chunks.loaded.insert(
            coord,
            LoadedChunk {
                entity,
                edited: false,
                saved: new.simulated_until.is_some(),
                complete: false,
            },
        );
        spawned.insert(coord);
    }
    chunks.changes += 1;
    // Only what's drawn holds up settling.
    chunks.spawned_this_frame = (spawned.iter()).any(|&c| drawn(&chunks.centers, &chunks.bands, c));
    let candidates: HashSet<IVec3> = spawned.iter().flat_map(|&c| around(c).chain([c])).collect();
    update_completeness(&mut commands, chunks, candidates);
}

/// The 26 chunks around one.
fn around(coord: IVec3) -> impl Iterator<Item = IVec3> {
    ChunkCoord(coord).neighbours().map(|c| c.0)
}

/// Marks or unmarks these chunks as [`AwaitingNeighbours`], by whether the
/// chunks around each one are all loaded.
fn update_completeness(
    commands: &mut Commands,
    chunks: &mut Chunks,
    candidates: impl IntoIterator<Item = IVec3>,
) {
    for coord in candidates {
        let complete = around(coord).all(|c| chunks.loaded.contains_key(&c));
        let Some(loaded) = chunks.loaded.get_mut(&coord) else {
            continue;
        };
        if loaded.complete == complete {
            continue;
        }
        loaded.complete = complete;
        if complete {
            commands
                .entity(loaded.entity)
                .remove::<AwaitingNeighbours>();
        } else {
            commands.entity(loaded.entity).insert(AwaitingNeighbours);
        }
    }
}

/// Every so often, saves the edited chunks and writes the store to disk.
fn autosave(
    saving: Res<ChunksSaving>,
    time: Res<WorldTime>,
    source: Res<WorldSource>,
    mut chunks: ResMut<Chunks>,
    data: ChunkSaver,
) {
    if let Some(task) = &mut chunks.flush
        && check_ready(task).is_some()
    {
        chunks.flush = None;
        let in_use: HashSet<IVec3> = chunks
            .loaded
            .keys()
            .chain(chunks.loading.keys())
            .chain(chunks.ready.iter().map(|(c, _)| c))
            .map(|&c| region::split(c).0)
            .collect();
        source.store.evict(|region| in_use.contains(&region));
    }
    if !saving.loaded {
        return;
    }
    for (&coord, loaded) in chunks.loaded.iter_mut() {
        loaded.save(coord, &source.store, &data, true, time.ticks);
    }
    flush_in_background(&mut chunks, &source);
}

/// Writes the store to disk on another thread, after the flush under way
/// if there's one.
fn flush_in_background(chunks: &mut Chunks, source: &WorldSource) {
    let before = chunks.flush.take();
    let store = source.store.clone();
    chunks.flush = Some(IoTaskPool::get().spawn(async move {
        if let Some(before) = before {
            before.await;
        }
        let start = std::time::Instant::now();
        let _time = profile::task("writing regions", Area::Saving);
        let written = store.flush();
        debug!("wrote {written} regions in {:?}", start.elapsed());
    }));
}

/// When the game exits, notes that every loaded chunk is about to be saved.
pub(crate) fn plan_exit_save(mut exits: MessageReader<AppExit>, mut saving: ResMut<ChunksSaving>) {
    saving.unloading.clear();
    saving.loaded = exits.read().count() > 0;
    // Each planet is saved as it stops. In other frames, whether this one's
    // save led is still to be read.
    saving.leads &= !saving.loaded;
}

/// Saves everything when the game exits, and waits for it to be written
/// (but with [`ExitInBackground`]).
fn save_on_exit(
    saving: Res<ChunksSaving>,
    background: Option<Res<ExitInBackground>>,
    time: Res<WorldTime>,
    mut block_entity_changes: MessageReader<BlockEntityChanged>,
    source: Option<Res<WorldSource>>,
    mut chunks: ResMut<Chunks>,
    data: ChunkSaver,
) {
    if !saving.loaded {
        return;
    }
    let Some(source) = source else {
        return;
    };
    // What changed just now, in `BeforeChunkSave`.
    for change in block_entity_changes.read() {
        let (coord, _) = ChunkCoord::split(change.pos);
        if let Some(chunk) = chunks.loaded.get_mut(&coord.0) {
            chunk.edited = true;
        }
    }
    for (&coord, loaded) in chunks.loaded.iter_mut() {
        loaded.save(coord, &source.store, &data, false, time.ticks);
    }
    if background.is_some() {
        flush_in_background(&mut chunks, &source);
        return;
    }
    if let Some(task) = chunks.flush.take() {
        block_on(task);
    }
    let written = source.store.flush();
    info!("saved the world ({written} regions written)");
}

/// Whether a save asked for ([`SaveNow`]) hasn't started, or one is still
/// being written to disk, in the background. For tests that read the
/// files.
#[cfg(any(test, feature = "test-support"))]
pub fn is_saving(world: &World) -> bool {
    is_writing(world) || *world.resource::<SaveNow>() != SaveNow::No
}

/// Blocks until every chunk load started so far has finished, so the
/// next update picks them all up, as if the background threads always
/// kept up. For tests whose answer shouldn't depend on how fast the
/// machine is.
#[cfg(any(test, feature = "test-support"))]
pub fn finish_loads(world: &mut World) {
    world.resource::<Chunks>().bands.finish();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let loads_done = world
            .resource::<Chunks>()
            .loading
            .values()
            .all(Task::is_finished);
        if loads_done {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "background work never finished"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// Works out [`StreamingStatus`]. Settled includes the light: chunks
/// spawned this frame are lit across their borders next frame, and
/// chunks unloaded this frame have queued the light they take away, so
/// streaming isn't settled until a frame after the last of them. Chunks
/// only loaders that don't draw want aren't waited for.
fn update_status(
    chunks: Res<Chunks>,
    light: Option<Res<LightQueue>>,
    mut status: ResMut<StreamingStatus>,
    mut counted_at: Local<Option<u64>>,
) {
    let centers = &chunks.centers;
    let all_drawn = centers.iter().all(|center| center.drawn);
    let bands = &chunks.bands;
    let drawn = |chunk: IVec3| all_drawn || drawn(centers, bands, chunk);
    status.loaded_chunks = chunks.loaded.len();
    // Through every loaded chunk, so only when the answer may have changed.
    if *counted_at != Some(chunks.changes) {
        *counted_at = Some(chunks.changes);
        status.undrawn_chunks = match all_drawn {
            true => 0,
            false => chunks.loaded.keys().filter(|&&c| !drawn(c)).count(),
        };
    }
    let pending = chunks.queue.iter().copied().any(drawn)
        || chunks.loading.keys().copied().any(drawn)
        || chunks.ready.iter().any(|(c, _)| drawn(*c));
    // Nor until where the land is around them is known, so all of it is
    // in the plan.
    let banding = || !chunks.bands_complete;
    status.settled = !pending
        && chunks.waiting_to_unload == 0
        && !chunks.spawned_this_frame
        && light.is_none_or(|light| light.chunks().all(|c| !drawn(c)))
        && centers.iter().any(|center| center.drawn)
        && !banding();
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use bevy::ecs::system::RunSystemOnce;

    use super::*;
    use crate::{
        testing::{move_loader, patch_app, settle, world_app},
        worldgen::testing::PATCH,
    };
    use defaria_core::{
        content::{BlockState, block, fixture},
        light::MAX_LIGHT,
        streaming::SETTLE_TIMEOUT_FRAMES,
        testing::temp_folder,
        world::Voxels,
    };

    fn settings() -> StreamingSettings {
        StreamingSettings {
            radius: 3,
            above: 2,
            below: 2,
            surface: 0,
            ..default()
        }
    }

    /// The terrain, light and streaming with no rendering, loading around
    /// a loader at `at`, saving to `folder` if there is one.
    fn app(folder: Option<&Path>, at: Vec3) -> App {
        app_with_seed(folder, at, TerrainSettings::default().seed)
    }

    fn app_with_seed(folder: Option<&Path>, at: Vec3, seed: u64) -> App {
        world_app(fixture().clone())
            .resource(settings())
            .resource(TerrainSettings { seed })
            .folder(folder)
            .home(at)
            .build()
    }

    fn loaded(app: &App) -> HashSet<IVec3> {
        app.world()
            .resource::<Chunks>()
            .loaded
            .keys()
            .copied()
            .collect()
    }

    /// The chunks within reach of a loader in chunk `center`.
    fn cylinder(center: IVec3, extra: i32) -> HashSet<IVec3> {
        let settings = settings();
        let r = settings.radius + extra + settings.above + settings.below;
        let mut chunks = HashSet::new();
        for x in -r..=r {
            for y in -r..=r {
                for z in -r..=r {
                    let offset = IVec3::new(x, y, z);
                    if settings.reaches(offset, extra) {
                        chunks.insert(center + offset);
                    }
                }
            }
        }
        chunks
    }

    fn get(app: &mut App, pos: IVec3) -> Option<BlockState> {
        app.world_mut()
            .run_system_once(move |voxels: Voxels| voxels.get(pos))
            .unwrap()
    }

    fn set(app: &mut App, pos: IVec3, state: BlockState) {
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| assert!(voxels.set(pos, state)))
            .unwrap();
        app.update();
    }

    fn light(app: &App, coord: IVec3) -> ChunkLight {
        let entity = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(coord))
            .unwrap();
        app.world().get::<ChunkLight>(entity).unwrap().clone()
    }

    /// How far out a player has everything: up to the nearest column
    /// missing a chunk of its box, or whose land isn't known yet.
    #[test]
    fn how_far_a_player_has_everything() {
        let chunks = Chunks::default();
        let reach = Reach {
            radius: 3,
            above: 1,
            below: 1,
            surface: 0,
        };
        let center = IVec3::new(10, -4, 2);
        let all: HashSet<IVec3> = reach.window(center).collect();
        let complete = |reach: Reach, has: &dyn Fn(IVec3) -> bool| {
            let complete = chunks.player_complete(reach, center, has);
            (complete.radius, complete.full)
        };
        assert_eq!(complete(reach, &|c| all.contains(&c)), (4.0, true));
        // Without land loaded wherever it is, the box is the land.
        let gap = center + IVec3::new(-2, 1, 0);
        assert_eq!(
            complete(reach, &|c| c != gap && all.contains(&c)),
            (2.0, false)
        );
        assert_eq!(complete(reach, &|_| false), (0.0, false));
        // The land's columns: none known yet, so nothing is there for sure.
        let land = Reach {
            surface: 5,
            ..reach
        };
        assert_eq!(complete(land, &|_| true), (0.0, false));
    }

    /// Sideways a circle, and up and down the set number of chunks, around
    /// the loader's chunk, wherever that is: the world has no edges.
    #[test]
    fn chunks_within_reach_load() {
        let app = app(None, Vec3::new(8.0, 40.0, 8.0));
        assert_eq!(loaded(&app), cylinder(IVec3::new(0, 2, 0), 0));
        // 29 columns, 5 chunks tall.
        let status = app.world().resource::<StreamingStatus>();
        assert_eq!(status.loaded_chunks, 29 * 5);
        let map = app.world().resource::<ChunkMap>();
        assert!(map.get(ChunkCoord(IVec3::new(-3, 4, 0))).is_some());
        assert!(map.get(ChunkCoord(IVec3::new(-3, 5, 0))).is_none());
        assert!(map.get(ChunkCoord(IVec3::new(0, -1, 0))).is_none());

        let deep = self::app(None, Vec3::new(8.0, -100_000.0, 8.0));
        assert!(loaded(&deep).contains(&IVec3::new(0, -6250, 0)));
    }

    /// A new world is on the planet asked for (a scenario's `planet`), and
    /// on the first loaded when there's no such planet; generated by it.
    #[test]
    fn a_new_world_is_on_the_planet_asked_for() {
        let content = defaria_core::content::fixture().clone();
        for (asked, on) in [
            ("fixture:masses", "fixture:masses"),
            ("fixture:nowhere", "fixture:home"),
        ] {
            let app = world_app(content.clone())
                .resource(NewWorldPlanet(asked.into()))
                .build();
            let planet = app
                .world()
                .resource::<Content>()
                .planet()
                .unwrap()
                .id
                .clone();
            assert_eq!(planet, on);
            let source = app.world().resource::<WorldSource>();
            let expected = Terrain::new(
                TerrainSettings::default().seed,
                content.planets.iter().find(|p| p.id == on).unwrap(),
            );
            let coord = ChunkCoord(IVec3::new(0, 1, 0));
            assert_eq!(
                source.terrain.as_ref().unwrap().chunk(coord),
                expected.chunk(coord)
            );
        }
    }

    /// Only chunks with all 26 chunks around them loaded are ready to
    /// draw; the rest await their neighbours.
    #[test]
    fn the_edge_waits_for_its_neighbours() {
        let mut app = app(None, Vec3::new(8.0, 40.0, 8.0));
        let all = cylinder(IVec3::new(0, 2, 0), 0);
        let mut chunks = app
            .world_mut()
            .query::<(&ChunkCoord, Has<AwaitingNeighbours>)>();
        let mut ready = 0;
        for (coord, awaiting) in chunks.iter(app.world()) {
            let inner = around(coord.0).all(|c| all.contains(&c));
            assert_eq!(awaiting, !inner, "{coord:?}");
            ready += !awaiting as usize;
        }
        assert!(ready > 0);
    }

    /// Moving away unloads what's out of reach (past the margin) and loads
    /// what's come into it; chunks within the margin stay. Up and down too.
    #[test]
    fn moving_loads_ahead_and_unloads_behind() {
        let mut app = app(None, Vec3::new(8.0, 40.0, 8.0));
        let margin = settings().unload_margin;
        for center in [IVec3::new(4, 2, 0), IVec3::new(4, -3, 0)] {
            move_loader(&mut app, (center * 16).as_vec3() + 8.0);
            let now = loaded(&app);
            assert!(now.is_superset(&cylinder(center, 0)));
            assert!(now.is_subset(&cylinder(center, margin)));
            // The chunk entities went with them.
            let mut chunks = app.world_mut().query::<&ChunkCoord>();
            assert_eq!(chunks.iter(app.world()).count(), now.len());
        }
        let now = loaded(&app);
        assert!(now.contains(&IVec3::new(4, -5, 0)), "below, newly loaded");
        assert!(
            !now.contains(&IVec3::new(4, 2, 0)),
            "above, past the margin"
        );
        assert!(
            !now.contains(&IVec3::new(-1, -3, 0)),
            "behind, past the margin"
        );
    }

    /// A smaller margin unloads what it no longer keeps, with nothing moving.
    #[test]
    fn a_smaller_margin_unloads_what_it_kept() {
        let mut app = app(None, Vec3::new(8.0, 40.0, 8.0));
        move_loader(&mut app, Vec3::new(24.0, 40.0, 8.0));
        let center = IVec3::new(1, 2, 0);
        assert!(!loaded(&app).is_subset(&cylinder(center, 0)), "some kept");
        app.world_mut()
            .resource_mut::<StreamingSettings>()
            .unload_margin = 0;
        settle(&mut app);
        assert_eq!(loaded(&app), cylinder(center, 0));
    }

    /// Chunks out of reach unload a few a frame, the furthest first, so a
    /// border crossed doesn't unload a whole row (and take its light away)
    /// on one frame.
    #[test]
    fn chunks_out_of_reach_unload_a_few_a_frame_furthest_first() {
        let mut app = app(None, Vec3::new(8.0, 40.0, 8.0));
        {
            let mut settings = app.world_mut().resource_mut::<StreamingSettings>();
            settings.unloads_per_frame = 2;
            settings.unload_frames = 1000;
        }
        let center = IVec3::new(6, 2, 0);
        let mut loaders = app
            .world_mut()
            .query_filtered::<&mut Transform, With<ChunkLoader>>();
        loaders.single_mut(app.world_mut()).unwrap().translation = (center * 16).as_vec3() + 8.0;
        let margin = settings().unload_margin;
        let out_of_reach = |app: &App| -> HashSet<IVec3> {
            loaded(app)
                .difference(&cylinder(center, margin))
                .copied()
                .collect()
        };
        let distance = |c: &IVec3| (*c - center).as_i64vec3().length_squared();
        let mut waiting = out_of_reach(&app);
        assert!(waiting.len() > 4, "{waiting:?}");
        let mut frames = 0;
        while !waiting.is_empty() {
            app.update();
            frames += 1;
            let now = out_of_reach(&app);
            let gone: Vec<&IVec3> = waiting.difference(&now).collect();
            assert!(gone.len() <= 2, "{gone:?}");
            let nearest_gone = gone.iter().map(|c| distance(c)).min();
            let furthest_left = now.iter().map(distance).max();
            if let (Some(gone), Some(left)) = (nearest_gone, furthest_left) {
                assert!(gone >= left, "unloaded {gone} before {left}");
            }
            waiting = now;
            assert!(frames < 1000, "never unloaded");
        }
        assert!(frames >= 3, "spread over frames: {frames}");
    }

    /// The share of the chunks waiting to unload that go each frame.
    #[test]
    fn unloads_keep_up_with_what_waits() {
        let settings = StreamingSettings {
            unloads_per_frame: 16,
            unload_frames: 30,
            ..default()
        };
        assert_eq!(settings.unloads_this_frame(0), 16);
        assert_eq!(settings.unloads_this_frame(100), 16);
        assert_eq!(settings.unloads_this_frame(1000), 34);
        assert_eq!(settings.unloads_this_frame(30_000), 1000);
    }

    #[test]
    fn spare_time_only_boosts_the_default_lone_view_with_room_for_more_loads() {
        let mut chunks = Chunks::default();
        let mut settings = StreamingSettings::default();
        let player = Center {
            chunk: IVec3::ZERO,
            reach: settings.reach(),
            drawn: true,
        };
        chunks.centers.push(player);
        chunks.queue.resize(1024, IVec3::ZERO);
        for _ in 0..4 {
            assert_eq!(chunks.spawn_limit(&settings), 24);
            chunks.note_spare_time(true);
        }
        assert_eq!(chunks.spawn_limit(&settings), 32);
        settings.max_loading = 56;
        assert_eq!(chunks.spawn_limit(&settings), 28);
        settings.max_loading = 32;
        assert_eq!(chunks.spawn_limit(&settings), 24);
        settings.max_loading = 128;
        assert_eq!(chunks.spawn_limit(&settings), 32);
        settings.spawns_per_frame = 1;
        assert_eq!(chunks.spawn_limit(&settings), 1);
        settings.spawns_per_frame = 24;
        chunks.centers.push(Center {
            chunk: IVec3::X,
            ..player
        });
        assert_eq!(chunks.spawn_limit(&settings), 24);
        chunks.centers.remove(0);
        chunks.centers[0].drawn = false;
        assert_eq!(chunks.spawn_limit(&settings), 24);
        chunks.centers[0].drawn = true;
        chunks.queue.pop();
        assert_eq!(chunks.spawn_limit(&settings), 24);
        chunks.queue.push(IVec3::ZERO);
        chunks.note_spare_time(false);
        assert_eq!(chunks.spawn_limit(&settings), 24);
    }

    #[test]
    fn a_boosted_load_stays_bounded_and_settles_to_the_same_chunks() {
        let mut app = app(None, Vec3::new(8.0, 40.0, 8.0));
        let mut loaders = app
            .world_mut()
            .query_filtered::<&mut Transform, With<ChunkLoader>>();
        loaders.single_mut(app.world_mut()).unwrap().translation.x += 1600.0;
        app.world_mut().resource_mut::<StreamingSettings>().radius = 10;
        let mut most = 0;
        for step in 0..10 {
            app.world_mut()
                .resource_mut::<Chunks>()
                .note_spare_time(step < 6);
            let before = loaded(&app);
            app.update();
            finish_loads(app.world_mut());
            let chunks = app.world().resource::<Chunks>();
            assert!(chunks.ready.len() + chunks.loading.len() <= 64);
            let spawned = loaded(&app).difference(&before).count();
            assert!(spawned <= if (3..6).contains(&step) { 32 } else { 24 });
            most = most.max(spawned);
        }
        assert_eq!(most, 32);
        settle(&mut app);
        let reach = app.world().resource::<StreamingSettings>().reach();
        assert_eq!(loaded(&app), reach.window(IVec3::new(100, 2, 0)).collect());
    }

    #[test]
    fn replanning_preserves_the_exact_pop_order_for_one_and_overlapping_loaders() {
        let mut chunks = Chunks::default();
        let loaded = IVec3::new(0, 0, 2);
        chunks.loaded.insert(
            loaded,
            LoadedChunk {
                entity: Entity::PLACEHOLDER,
                edited: false,
                saved: false,
                complete: true,
            },
        );
        for chunk in [IVec3::new(-2, 1, 3), IVec3::new(1, 0, 2)] {
            chunks.centers.push(Center {
                chunk,
                reach: Reach::round(4),
                drawn: true,
            });
            let mut expected: Vec<_> = chunks
                .centers
                .iter()
                .flat_map(|center| center.reach.window(center.chunk))
                .collect();
            expected.sort_by_key(|c| c.to_array());
            expected.dedup();
            expected.retain(|&c| c != loaded);
            expected.sort_by_key(|&c| std::cmp::Reverse(distance_squared(&chunks.centers, c)));
            chunks.rebuild_queue();
            assert_eq!(chunks.queue, expected);
            chunks.queue.pop();
        }
    }

    /// Moving while loaded chunks are still waiting to be spawned doesn't
    /// load them a second time: every chunk has one entity.
    #[test]
    fn moving_mid_load_loads_each_chunk_once() {
        let mut app = app(None, Vec3::new(8.0, 40.0, 8.0));
        app.world_mut()
            .resource_mut::<StreamingSettings>()
            .spawns_per_frame = 1;
        let mut loaders = app
            .world_mut()
            .query_filtered::<&mut Transform, With<ChunkLoader>>();
        for step in 1..=6 {
            loaders.single_mut(app.world_mut()).unwrap().translation =
                Vec3::new(8.0 + 16.0 * step as f32, 40.0, 8.0);
            for _ in 0..3 {
                app.update();
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
        app.world_mut()
            .resource_mut::<StreamingSettings>()
            .spawns_per_frame = 24;
        settle(&mut app);
        let mut chunks = app.world_mut().query::<&ChunkCoord>();
        let coords: Vec<ChunkCoord> = chunks.iter(app.world()).copied().collect();
        let unique: HashSet<ChunkCoord> = coords.iter().copied().collect();
        assert_eq!(coords.len(), unique.len(), "a chunk was spawned twice");
        assert_eq!(coords.len(), loaded(&app).len());
    }

    #[test]
    fn edits_survive_unloading() {
        let mut app = app(None, Vec3::new(8.0, 40.0, 8.0));
        let pos = IVec3::new(3, 50, -5);
        set(&mut app, pos, block("lamp"));
        move_loader(&mut app, Vec3::new(8.0, 5000.0, 8.0));
        assert_eq!(get(&mut app, pos), None, "unloaded");
        move_loader(&mut app, Vec3::new(8.0, 40.0, 8.0));
        assert_eq!(get(&mut app, pos), Some(block("lamp")));
    }

    /// A chunk that came from the save keeps an edit made to it through
    /// unloading too, not only one that was generated.
    #[test]
    fn edits_to_saved_chunks_survive_unloading() {
        let mut app = app(None, Vec3::new(8.0, 40.0, 8.0));
        let pos = IVec3::new(3, 50, -5);
        let coord = ChunkCoord::split(pos).0.0;
        // Away and back, so the chunk comes back from the save.
        move_loader(&mut app, Vec3::new(8.0, 5000.0, 8.0));
        move_loader(&mut app, Vec3::new(8.0, 40.0, 8.0));
        assert!(app.world().resource::<Chunks>().loaded[&coord].saved);
        set(&mut app, pos, block("lamp"));
        move_loader(&mut app, Vec3::new(8.0, 5000.0, 8.0));
        move_loader(&mut app, Vec3::new(8.0, 40.0, 8.0));
        assert_eq!(get(&mut app, pos), Some(block("lamp")));
    }

    /// A change to only the amount of fluid in a voxel marks its chunk
    /// edited, so it's saved and comes back after unloading.
    #[test]
    fn fluid_amounts_survive_unloading() {
        let mut app = app(None, Vec3::new(8.0, 40.0, 8.0));
        let pos = IVec3::new(3, 50, -5);
        let coord = ChunkCoord::split(pos).0.0;
        set(&mut app, pos, block("water"));
        // Away and back, so the chunk comes back from the save.
        move_loader(&mut app, Vec3::new(8.0, 5000.0, 8.0));
        move_loader(&mut app, Vec3::new(8.0, 40.0, 8.0));
        assert!(app.world().resource::<Chunks>().loaded[&coord].saved);
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                let fluid = defaria_core::world::VoxelFluid::of(block("water"), 321);
                assert!(voxels.set_fluid(pos, fluid));
            })
            .unwrap();
        app.update();
        move_loader(&mut app, Vec3::new(8.0, 5000.0, 8.0));
        move_loader(&mut app, Vec3::new(8.0, 40.0, 8.0));
        let (coord, local) = ChunkCoord::split(pos);
        let entity = app.world().resource::<ChunkMap>().get(coord).unwrap();
        let chunk = app.world().get::<Chunk>(entity).unwrap();
        assert_eq!(chunk.fluid_amount_at(local), 321);
    }

    /// What rain leaves doesn't mark its chunk edited: it's left again when
    /// the chunk loads. But an edit after saves both.
    #[test]
    fn what_rain_leaves_isnt_an_edit() {
        let mut app = app(None, Vec3::new(8.0, 40.0, 8.0));
        let pos = IVec3::new(3, 50, -5);
        let coord = ChunkCoord::split(pos).0.0;
        let edited = |app: &App| app.world().resource::<Chunks>().loaded[&coord].edited;
        assert!(!edited(&app));
        let water = |amount| defaria_core::world::VoxelFluid::of(block("water"), amount);
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                assert!(voxels.rain_fluid(pos, water(61)));
            })
            .unwrap();
        app.update();
        assert!(!edited(&app));
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                assert!(voxels.set_fluid(pos, None));
            })
            .unwrap();
        app.update();
        assert!(edited(&app));
    }

    /// Damage to a block survives unloading as an edit.
    #[test]
    fn damage_survives_unloading() {
        let mut app = app(None, Vec3::new(8.0, 40.0, 8.0));
        let pos = IVec3::new(3, 50, -5);
        let (coord, local) = ChunkCoord::split(pos);
        set(&mut app, pos, block("stone"));
        move_loader(&mut app, Vec3::new(8.0, 5000.0, 8.0));
        move_loader(&mut app, Vec3::new(8.0, 40.0, 8.0));
        assert!(app.world().resource::<Chunks>().loaded[&coord.0].saved);
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                assert!(voxels.set_damage(pos, [321, 0]));
            })
            .unwrap();
        app.update();
        move_loader(&mut app, Vec3::new(8.0, 5000.0, 8.0));
        move_loader(&mut app, Vec3::new(8.0, 40.0, 8.0));
        let entity = app.world().resource::<ChunkMap>().get(coord).unwrap();
        let chunk = app.world().get::<Chunk>(entity).unwrap();
        assert_eq!(chunk.damage_at(local).map(|part| part.share), [321, 0]);
    }

    /// A damaged block mends while its chunk is unloaded, and in one saved
    /// at a later time than the world's now is (it crashed, say) it doesn't
    /// wait for that to come.
    #[test]
    fn damage_mends_while_unloaded() {
        use defaria_core::mending::Mending;
        let mut app = app(None, Vec3::new(8.0, 40.0, 8.0));
        let pos = IVec3::new(3, 50, -5);
        let Mending { delay, time } = fixture().mending().unwrap();
        let damage = |app: &mut App| {
            app.world_mut()
                .run_system_once(move |voxels: Voxels| voxels.damage(pos)[0])
                .unwrap()
        };
        let set_time = |app: &mut App, ticks| {
            app.world_mut().resource_mut::<WorldTime>().ticks = ticks;
        };
        let away = |app: &mut App, back_at| {
            move_loader(app, Vec3::new(8.0, 5000.0, 8.0));
            set_time(app, back_at);
            move_loader(app, Vec3::new(8.0, 40.0, 8.0));
        };
        set(&mut app, pos, block("stone"));
        set_time(&mut app, 50_000);
        let hit = |app: &mut App| {
            app.world_mut()
                .run_system_once(move |mut voxels: Voxels| voxels.set_damage(pos, [60_000, 0]))
                .unwrap();
            app.update();
        };
        hit(&mut app);
        away(&mut app, 50_000 + delay + time / 2);
        let left = damage(&mut app);
        assert!((26_000..28_000).contains(&left), "{left}");
        away(&mut app, 60_000);
        assert_eq!(damage(&mut app), 0);
        hit(&mut app);
        away(&mut app, 100);
        assert_eq!(damage(&mut app), 60_000);
        set_time(&mut app, 100 + delay + time);
        assert_eq!(damage(&mut app), 0);
    }

    /// Generated chunks are saved when they unload, edited or not, so the
    /// world stays as it was first generated.
    #[test]
    fn untouched_generated_chunks_are_saved_on_unloading() {
        let mut app = app(None, Vec3::new(8.0, 40.0, 8.0));
        let coord = IVec3::new(0, 2, 0);
        let store = app.world().resource::<WorldSource>().store.clone();
        assert!(store.load(coord).is_none(), "not saved while loaded");
        move_loader(&mut app, Vec3::new(8.0, 5000.0, 8.0));
        assert!(store.load(coord).is_some());
    }

    /// The world is just as there far away; distances that would overflow
    /// when squared in `i32` don't.
    #[test]
    fn very_long_jumps_work() {
        let mut app = app(None, Vec3::new(8.0, 40.0, 8.0));
        move_loader(&mut app, Vec3::new(1.0e7, 40.0, -1.0e7));
        let center = ChunkCoord::split(IVec3::new(10_000_000, 40, -10_000_000))
            .0
            .0;
        assert_eq!(loaded(&app), cylinder(center, 0));
    }

    /// A world on disk keeps its edits and its seed through a restart, and
    /// saves the chunks it generated.
    #[test]
    fn worlds_on_disk_survive_a_restart() {
        let folder = temp_folder("restart");
        let pos = IVec3::new(-20, 50, 30);
        {
            let mut app = app(Some(&folder), Vec3::new(8.0, 40.0, 8.0));
            set(&mut app, pos, block("red_lamp"));
            app.world_mut().write_message(AppExit::Success);
            app.update();
        }
        let info = std::fs::read_to_string(folder.join("world.json5")).unwrap();
        assert!(info.contains(&format!("seed: {}", TerrainSettings::default().seed)));
        let regions: Vec<_> =
            std::fs::read_dir(crate::testing::planet_folder(&folder).join("regions"))
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
        // Chunks -3..=3 sideways and 0..=4 up straddle four regions.
        assert_eq!(regions.len(), 4, "{regions:?}");

        // A different seed in the settings doesn't change a saved world.
        let mut app = app_with_seed(Some(&folder), Vec3::new(8.0, 40.0, 8.0), 1);
        assert_eq!(get(&mut app, pos), Some(block("red_lamp")));
        let seed = app.world().resource::<TerrainSettings>().seed;
        assert_eq!(seed, TerrainSettings::default().seed);
    }

    /// An exit in the background saves everything without waiting for the
    /// disk, and says when it has it; any other exit waits.
    #[test]
    fn an_exit_in_the_background_doesnt_wait_for_the_disk() {
        let folder = temp_folder("exit-background");
        let mut app = app(Some(&folder), Vec3::new(8.0, 40.0, 8.0));
        let pos = IVec3::new(5, 50, 5);
        let exit = |app: &mut App| {
            app.world_mut().write_message(AppExit::Success);
            app.update();
            app.world().resource::<Chunks>().flush.is_some()
        };
        let on_disk = || {
            let (coord, local) = ChunkCoord::split(pos);
            let folder = crate::testing::planet_folder(&folder);
            let (saved, _) = WorldStore::new(Some(&folder), fixture()).load(coord.0)?;
            Some(saved.at(local))
        };
        set(&mut app, pos, block("blue_lamp"));
        app.insert_resource(ExitInBackground);
        assert!(exit(&mut app), "handed to another thread");
        let start = std::time::Instant::now();
        let saved = loop {
            match exit_saved(app.world()) {
                Some(saved) => break saved,
                None => assert!(start.elapsed().as_secs() < 60, "never written"),
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        assert_eq!(saved, Ok(()));
        assert_eq!(on_disk(), Some(block("blue_lamp")));

        app.world_mut().remove_resource::<ExitInBackground>();
        set(&mut app, pos, block("red_lamp"));
        assert!(!exit(&mut app), "written before it goes on");
        assert_eq!(on_disk(), Some(block("red_lamp")));
    }

    /// Without the terrain's blocks, nothing is written to the world: what
    /// was generated would be saved as air.
    #[test]
    fn worlds_arent_saved_without_the_terrains_blocks() {
        let folder = temp_folder("no-blocks");
        let mut app = world_app(defaria_core::content::test_mod(&[]))
            .resource(settings())
            .folder(Some(&folder))
            .home(Vec3::splat(8.0))
            .build();
        app.world_mut().write_message(AppExit::Success);
        app.update();
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
    }

    /// Edits reach the disk while the game runs, not only when it exits.
    #[test]
    fn edits_are_saved_as_the_game_runs() {
        let folder = temp_folder("autosave");
        let mut app = app(Some(&folder), Vec3::new(8.0, 40.0, 8.0));
        app.world_mut()
            .resource_mut::<StreamingSettings>()
            .autosave_seconds = 0.0;
        let pos = IVec3::new(5, 50, 5);
        set(&mut app, pos, block("blue_lamp"));
        let on_disk = || {
            let (coord, local) = ChunkCoord::split(pos);
            let (saved, _) =
                WorldStore::new(Some(&crate::testing::planet_folder(&folder)), fixture())
                    .load(coord.0)?;
            Some(saved.at(local))
        };
        // The write is on the IO pool, which other tests share: wait for
        // it, with a deadline only against a hang.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while on_disk() != Some(block("blue_lamp")) {
            assert!(
                std::time::Instant::now() < deadline,
                "the edit never reached the disk: {:?}",
                on_disk()
            );
            app.update();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// Chunks lit on their loading tasks and joined to the world end up
    /// with the same light as chunks lit in place, all at once.
    #[test]
    fn streamed_light_matches_light_worked_out_in_place() {
        let streamed = app(None, Vec3::new(4.0 * 16.0, 40.0, 4.0 * 16.0));
        let patch = patch_app(fixture().clone());
        // Chunks in the middle of both, away from either's edge.
        for x in 3..=5 {
            for y in 0..PATCH.y {
                let coord = IVec3::new(x, y, 4);
                assert!(light(&streamed, coord) == light(&patch, coord), "{coord}");
            }
        }
    }

    /// Streaming isn't settled until the light of the chunks it spawned
    /// last has spread, the next frame: here a lamp's chunk spawns on the
    /// same frame as every other, the last, and the moment streaming says
    /// it's settled the lamp already lights what's beside it. Loads are
    /// finished before each frame, so the last frame always spawns
    /// something, however fast the machine is.
    #[test]
    fn settled_includes_the_light_of_the_last_chunks_spawned() {
        let mut app = app(None, Vec3::new(8.0, 20.5 * 16.0, 8.0));
        set(&mut app, IVec3::new(8, 22 * 16 + 1, 8), block("red_lamp"));
        let (probe, local) = (IVec3::new(0, 21, 0), IVec3::new(8, 14, 8));
        let red = |app: &App| light(app, probe).at(local).block()[0];
        move_loader(&mut app, Vec3::new(8.0, 17.5 * 16.0, 8.0));
        assert_eq!(red(&app), 0, "the lamp's chunk unloaded");
        app.world_mut()
            .resource_mut::<StreamingSettings>()
            .spawns_per_frame = 1000;
        let mut loaders = app
            .world_mut()
            .query_filtered::<&mut Transform, With<ChunkLoader>>();
        loaders.single_mut(app.world_mut()).unwrap().translation = Vec3::new(8.0, 20.5 * 16.0, 8.0);
        app.update();
        app.update();
        let mut frames = 0;
        loop {
            finish_loads(app.world_mut());
            app.update();
            if app.world().resource::<StreamingStatus>().settled {
                break;
            }
            frames += 1;
            assert!(frames < SETTLE_TIMEOUT_FRAMES, "never settled");
        }
        assert!(red(&app) > 0, "the lamp's light hadn't spread");
    }

    /// A roof over the whole of chunk column (0, 0), in chunk 22, high in
    /// the air with no terrain about.
    fn build_roof(app: &mut App) {
        for x in 0..16 {
            for z in 0..16 {
                set(app, IVec3::new(x, 22 * 16 + 8, z), block("stone"));
            }
        }
    }

    /// Halfway between the roof's edges, in chunk 18: its sky light.
    fn under_roof(app: &App) -> u8 {
        light(app, IVec3::new(0, 18, 0))
            .at(IVec3::new(8, 12, 8))
            .sky()
    }

    /// A roof shades what's under it whether it's loaded or not: the
    /// surface tracker knows it's there. See `light::surface`.
    #[test]
    fn a_roof_shades_whats_under_it_unloaded() {
        let mut app = app(None, Vec3::new(8.0, 20.5 * 16.0, 8.0));
        build_roof(&mut app);
        assert!(under_roof(&app) < MAX_LIGHT, "shaded: {}", under_roof(&app));
        // Down, so the roof unloads but the probe doesn't.
        move_loader(&mut app, Vec3::new(8.0, 17.5 * 16.0, 8.0));
        assert_eq!(get(&mut app, IVec3::new(8, 22 * 16 + 8, 8)), None);
        assert!(under_roof(&app) < MAX_LIGHT, "lit: {}", under_roof(&app));
        // Away and back from somewhere else: still shaded, the roof
        // having loaded from the save, not the tracker's memory.
        move_loader(&mut app, Vec3::new(8.0 + 30.0 * 16.0, 17.5 * 16.0, 8.0));
        move_loader(&mut app, Vec3::new(8.0, 17.5 * 16.0, 8.0));
        assert!(under_roof(&app) < MAX_LIGHT);
    }

    /// The same after the game restarts: the roof never loads, and the
    /// save's record of where the sky stops shades what's under it.
    #[test]
    fn a_saved_roof_shades_whats_under_it_after_a_restart() {
        let folder = temp_folder("saved-roof");
        let mut first = app(Some(&folder), Vec3::new(8.0, 20.5 * 16.0, 8.0));
        build_roof(&mut first);
        first.world_mut().write_message(AppExit::Success);
        first.update();
        drop(first);
        let again = app(Some(&folder), Vec3::new(8.0, 17.5 * 16.0, 8.0));
        assert!(
            under_roof(&again) < MAX_LIGHT,
            "lit: {}",
            under_roof(&again)
        );
    }

    /// A roof built by someone else, far above what's loaded around the
    /// player, shades the chunks at the top of the player's area as it
    /// goes up, and lights them again when it's taken down.
    #[test]
    fn building_above_whats_loaded_shades_it() {
        // From higher up first, so chunks above the probe's have loaded and
        // gone again: what's loaded is known as it is now.
        let mut app = app(None, Vec3::new(8.0, 23.5 * 16.0, 8.0));
        move_loader(&mut app, Vec3::new(8.0, 17.5 * 16.0, 8.0));
        // The top of what's loaded: chunk 21, kept in the margin, with 22
        // gone.
        assert!(get(&mut app, IVec3::new(8, 21 * 16, 8)).is_some());
        assert!(get(&mut app, IVec3::new(8, 22 * 16, 8)).is_none());
        let probe = |app: &App| {
            light(app, IVec3::new(0, 21, 0))
                .at(IVec3::new(8, 15, 8))
                .sky()
        };
        assert_eq!(probe(&app), MAX_LIGHT);
        let builder = spawn_patch(&mut app, IVec3::new(0, 40, 0));
        load_all(&mut app, &patch(IVec3::new(0, 40, 0)));
        let roof = |app: &mut App, state| {
            for x in 0..16 {
                for z in 0..16 {
                    set(app, IVec3::new(x, 40 * 16 + 8, z), state);
                }
            }
            crate::testing::settle_light(app);
        };
        roof(&mut app, block("stone"));
        assert!(probe(&app) < MAX_LIGHT, "lit: {}", probe(&app));
        roof(&mut app, BlockState::AIR);
        assert_eq!(probe(&app), MAX_LIGHT);
        app.world_mut().despawn(builder);
    }

    /// A shaft dug from deep underground up to the top of what's loaded
    /// isn't lit by the sky: the rock above it, never loaded, stops it.
    #[test]
    fn a_shaft_to_the_top_of_whats_loaded_stays_dark() {
        let mut app = app(None, Vec3::new(8.0, -30.5 * 16.0, 8.0));
        // Chunks -33 to -29 are loaded.
        for y in -33 * 16..-28 * 16 {
            set(&mut app, IVec3::new(8, y, 8), BlockState::AIR);
        }
        crate::testing::settle_light(&mut app);
        for chunk in -33..=-29 {
            let sky = light(&app, IVec3::new(0, chunk, 0))
                .at(IVec3::new(8, 15, 8))
                .sky();
            assert_eq!(sky, 0, "chunk {chunk}");
        }
    }

    /// The settings with the land loaded: a small box and the land three
    /// columns out.
    fn surface_settings() -> StreamingSettings {
        StreamingSettings {
            radius: 1,
            above: 1,
            below: 1,
            surface: 3,
            ..default()
        }
    }

    fn surface_app(at: Vec3) -> App {
        world_app(fixture().clone())
            .resource(surface_settings())
            .home(at)
            .build()
    }

    /// The chunk holding the ground's top at the middle of chunk column
    /// `column`.
    fn ground_chunk(column: IVec2) -> IVec3 {
        let planet = fixture().planets.first().unwrap();
        let terrain = Terrain::new(TerrainSettings::default().seed, planet);
        let middle = column * 16 + 8;
        let top = terrain.height(middle.x, middle.y) - 1;
        IVec3::new(column.x, top.div_euclid(16), column.y)
    }

    /// The land around a loader loads wherever the loader is, high above
    /// it or deep under it, as well as the box around the loader; the sky
    /// and the rock between aren't loaded.
    #[test]
    fn the_land_loads_wherever_the_loader_is() {
        let columns = [
            IVec2::ZERO,
            IVec2::new(2, 1),
            IVec2::new(-3, 0),
            IVec2::new(0, -2),
        ];
        for height in [40.5, -30.5] {
            let mut app = surface_app(Vec3::new(8.0, height * 16.0, 8.0));
            let loaded = loaded(&app);
            for column in columns {
                let ground = ground_chunk(column);
                for chunk in [ground, ground + IVec3::Y, ground - IVec3::Y] {
                    assert!(loaded.contains(&chunk), "{chunk} from {height}");
                }
            }
            let between = IVec3::new(0, (ground_chunk(IVec2::ZERO).y + height as i32) / 2, 0);
            assert!(!loaded.contains(&between), "{between} from {height}");
            let center = IVec3::new(0, height.floor() as i32, 0);
            assert!(
                surface_settings()
                    .reach()
                    .window(center)
                    .all(|c| loaded.contains(&c))
            );
            // Columns beyond the land's radius aren't loaded at all.
            let far = ground_chunk(IVec2::new(5, 0));
            assert!(!loaded.contains(&far));
            // Settled, it stays as it is.
            let before = loaded.len();
            settle(&mut app);
            assert_eq!(super::tests::loaded(&app).len(), before);
        }
    }

    #[test]
    fn surface_and_player_windows_overlap_only_once() {
        let app = surface_app(Vec3::new(8., 8., 8.));
        let chunks = app.world().resource::<Chunks>();
        let window = chunks.player_window(surface_settings().reach(), IVec3::ZERO);
        assert_eq!(window.len(), window.iter().collect::<HashSet<_>>().len());
    }

    fn column_chunk(column: IVec2, y: i32) -> IVec3 {
        IVec3::new(column.x, y, column.y)
    }

    /// Gaps in the player cylinder limit the view even below the surface.
    #[test]
    fn the_box_under_the_land_isnt_the_land() {
        let app = surface_app(Vec3::new(8.0, -30.5 * 16.0, 8.0));
        let chunks = app.world().resource::<Chunks>();
        let center = IVec3::new(0, -31, 0);
        assert_eq!(chunks.under_the_land(center), Some(true));
        assert_eq!(
            chunks.under_the_land(center + IVec3::new(1, -1, 0)),
            Some(true)
        );
        for column in [IVec2::ZERO, IVec2::new(2, 1)] {
            let ground = ground_chunk(column);
            assert_eq!(chunks.under_the_land(ground), Some(false), "{ground}");
            assert_eq!(chunks.under_the_land(ground + IVec3::Y * 3), Some(false));
            // Down to where the land of the columns around starts, a
            // chunk can't be drawn without the box.
            let low = (-1..=1)
                .flat_map(|dx| (-1..=1).map(move |dz| column + IVec2::new(dx, dz)))
                .map(|around| match chunks.bands.levels(around) {
                    Some(Some((low, _))) => low + bands::CAVE_DEPTH,
                    other => panic!("the land at {around} is {other:?}"),
                })
                .max()
                .unwrap();
            assert!(low < ground.y);
            assert_eq!(chunks.under_the_land(column_chunk(column, low)), Some(true));
            assert_eq!(
                chunks.under_the_land(column_chunk(column, low + 1)),
                Some(false)
            );
        }
        let reach = surface_settings().reach();
        let loaded = loaded(&app);
        let gap = center + IVec3::X;
        let has = |c: IVec3| c != gap && loaded.contains(&c);
        let complete = chunks.player_complete(reach, center, has);
        assert_eq!(complete.radius, 1.0);
        let whole = chunks.player_complete(reach, center, |c| loaded.contains(&c));
        assert!(!complete.full);
        assert!(whole.full && whole.radius > 3.0);
        let tall = Reach { below: 4, ..reach };
        let outer = chunks.player_complete(tall, center, |c| c != center - IVec3::Y * 4);
        assert_eq!(outer.radius, whole.radius);
        assert!(!outer.full);
    }

    /// A tower built up from the land stays loaded once the player walks
    /// off a little: its column's band is asked again as it goes up.
    #[test]
    fn a_tower_built_on_the_land_stays_loaded() {
        let ground = ground_chunk(IVec2::ZERO);
        let mut app = surface_app(((ground + IVec3::Y) * 16 + 8).as_vec3());
        // Loaded up there by a patch while it's built.
        let builder = spawn_patch(&mut app, ground + IVec3::Y * 4);
        load_all(&mut app, &patch(ground + IVec3::Y * 4));
        let (bottom, top) = (ground.y * 16 + 15, (ground.y + 5) * 16 + 8);
        for y in bottom..=top {
            set(&mut app, IVec3::new(8, y, 8), block("stone"));
        }
        app.world_mut().despawn(builder);
        move_loader(
            &mut app,
            Vec3::new(2.5 * 16.0, (ground.y as f32 + 1.5) * 16.0, 8.0),
        );
        settle(&mut app);
        let tower_top = IVec3::new(0, ground.y + 5, 0);
        assert!(
            loaded(&app).contains(&tower_top),
            "the tower's top unloaded"
        );
    }

    /// Streaming isn't settled while where the land is around a loader
    /// that draws isn't all known, though nothing is left to load.
    #[test]
    fn settling_waits_for_where_the_land_is() {
        let mut app = App::new();
        app.init_resource::<StreamingStatus>()
            .insert_resource(Chunks {
                centers: vec![Center {
                    chunk: IVec3::ZERO,
                    reach: surface_settings().reach(),
                    drawn: true,
                }],
                ..default()
            })
            .add_systems(Update, update_status);
        app.update();
        assert!(!app.world().resource::<StreamingStatus>().settled);
        app.world_mut().resource_mut::<Chunks>().bands_complete = true;
        app.update();
        assert!(app.world().resource::<StreamingStatus>().settled);
    }

    /// The land the loader moves away from unloads, past the margin, and
    /// the land it moves to loads.
    #[test]
    fn the_land_follows_the_loader() {
        let mut app = surface_app(Vec3::new(8.0, 40.5 * 16.0, 8.0));
        move_loader(&mut app, Vec3::new(8.0 + 20.0 * 16.0, 40.5 * 16.0, 8.0));
        let loaded = loaded(&app);
        assert!(!loaded.contains(&ground_chunk(IVec2::ZERO)));
        assert!(loaded.contains(&ground_chunk(IVec2::new(20, 0))));
        assert!(loaded.contains(&ground_chunk(IVec2::new(22, 1))));
    }

    /// The chunks a patch loader of reach 1 in chunk `center` loads: 5
    /// columns, 3 chunks tall.
    fn patch(center: IVec3) -> HashSet<IVec3> {
        Reach::round(1).window(center).collect()
    }

    fn spawn_patch(app: &mut App, center: IVec3) -> Entity {
        let at = (center * 16 + 8).as_vec3();
        app.world_mut()
            .spawn((
                ChunkLoader::patch(Reach::round(1)),
                Transform::from_translation(at),
                // Where it is from the first frame, not at the origin.
                GlobalTransform::from_translation(at),
            ))
            .id()
    }

    /// Steps the app until every chunk of `chunks` has loaded.
    fn load_all(app: &mut App, chunks: &HashSet<IVec3>) {
        for _ in 0..SETTLE_TIMEOUT_FRAMES {
            finish_loads(app.world_mut());
            app.update();
            if loaded(app).is_superset(chunks) {
                return;
            }
        }
        panic!("never loaded");
    }

    fn status(app: &App) -> StreamingStatus {
        app.world().resource::<StreamingStatus>().clone()
    }

    /// A loader of its own reach far from the player's loads just that
    /// patch, counted apart as undrawn, and streaming stays settled
    /// while the patch loads, spawns and lights: only what's drawn is
    /// waited for.
    #[test]
    fn a_patch_loads_its_own_reach_undrawn_without_holding_up_settling() {
        let home = IVec3::new(0, 2, 0);
        let mut app = app(None, Vec3::new(8.0, 40.0, 8.0));
        let far = IVec3::new(100, 2, -30);
        spawn_patch(&mut app, far);
        // Every frame while the patch is queued, loaded, spawned and lit.
        let mut frames = 0;
        while !loaded(&app).is_superset(&patch(far)) {
            finish_loads(app.world_mut());
            app.update();
            assert!(status(&app).settled, "waited for the patch");
            frames += 1;
            assert!(frames < SETTLE_TIMEOUT_FRAMES, "never loaded");
        }
        for _ in 0..3 {
            app.update();
            assert!(status(&app).settled, "waited for the patch's light");
        }
        let all: HashSet<IVec3> = cylinder(home, 0).union(&patch(far)).copied().collect();
        assert_eq!(loaded(&app), all);
        let status = status(&app);
        assert_eq!(status.undrawn_chunks, 15);
        assert_eq!(status.loaded_chunks, 29 * 5 + 15);
    }

    /// A chunk stays loaded while any loader reaches it (with its margin),
    /// and unloads once none does.
    #[test]
    fn a_chunk_unloads_only_once_no_loader_reaches_it() {
        let mut app = app(None, Vec3::new(8.0, 40.0, 8.0));
        // On the edge of the player's reach, partly beyond it.
        let edge = IVec3::new(3, 2, 0);
        let loader = spawn_patch(&mut app, edge);
        load_all(&mut app, &patch(edge));
        let before = loaded(&app);
        // The player goes far away: what the patch reaches stays, with
        // what was loaded within its margin.
        let away = Vec3::new(8.0 + 40.0 * 16.0, 40.0, 8.0);
        move_loader(&mut app, away);
        let kept: HashSet<IVec3> = before
            .into_iter()
            .filter(|&c| Reach::round(1).reaches(c - edge, settings().unload_margin))
            .chain(patch(edge))
            .chain(cylinder(IVec3::new(40, 2, 0), 0))
            .collect();
        let got = loaded(&app);
        assert_eq!(
            got.difference(&kept).collect::<Vec<_>>(),
            Vec::<&IVec3>::new(),
            "extra"
        );
        assert_eq!(
            kept.difference(&got).collect::<Vec<_>>(),
            Vec::<&IVec3>::new(),
            "missing"
        );
        assert!(status(&app).undrawn_chunks > 0);
        // The patch goes too: only the player's chunks are left.
        app.world_mut().despawn(loader);
        settle(&mut app);
        assert_eq!(loaded(&app), cylinder(IVec3::new(40, 2, 0), 0));
        assert_eq!(status(&app).undrawn_chunks, 0);
    }

    /// The local player's loader is at its eyes, not its feet, so the
    /// levels loaded above and below count from what it sees.
    #[test]
    fn the_player_loads_around_its_eyes() {
        use defaria_core::player::{Eyes, tests::local_player_at};

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin))
            .add_observer(load_around_the_player)
            .add_systems(
                PostUpdate,
                track_player_chunks.after(bevy::transform::TransformSystems::Propagate),
            );
        let at = Vec3::new(3.5, 40.0, -7.5);
        app.world_mut()
            .spawn(local_player_at(Transform::from_translation(at)));
        app.update();
        let world = app.world_mut();
        let eyes = world
            .query_filtered::<Eyes, With<defaria_core::player::LocalPlayer>>()
            .single(world)
            .unwrap()
            .transform();
        assert!(eyes.translation.distance(at.as_dvec3()) < 1e-4, "{eyes:?}");
        let loader = *world
            .query_filtered::<&GlobalTransform, With<ChunkLoader>>()
            .single(world)
            .unwrap();
        assert!(
            loader.translation().as_dvec3().distance(eyes.translation) < 1e-4,
            "{loader:?} {eyes:?}"
        );
    }
}
