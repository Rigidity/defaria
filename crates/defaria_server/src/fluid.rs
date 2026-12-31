//! Flowing fluid: water and lava fall and spread through the loaded world.
//!
//! A fluid is a block with `fluid` set (see `docs/modding.md`). A voxel
//! holds an amount of one, up to [`FULL_FLUID`], beside its block (see
//! [`Chunk`](defaria_core::world::Chunk)): all of its cell for air, some for a
//! block that leaves room for it (`fluid_room`, a slab's half), none for a
//! full block. Flow only moves those amounts between voxels, and
//! fluid is only made by rain ([`rain`]), and only destroyed when a block
//! is placed into it and nothing around has room for what no longer fits
//! (see [`fluid_displaced`]), when two fluids react where they meet
//! (`reactions/` in a mod: lava meeting water turns to stone, which is the
//! one way flow sets a block), or when a film of it evaporates
//! ([`evaporation`]). How it moves, and which voxels step when,
//! is in [`flow`]; this plugin runs that on the loaded chunks, in
//! [`FixedUpdate`].
//!
//! Fluid is woken (made active, so it steps) where it might move:
//!
//! - around every voxel set to another block, by anything (placing, or
//!   flow itself);
//! - around each voxel fluid a block took the place of was pushed into;
//! - in a chunk once it's loaded, where its fluid might move (see
//!   [`flow::might_move`]). The same goes for the fluid along the faces of
//!   the chunks next to it, which couldn't flow into it while it wasn't
//!   loaded. Chunks are looked at nearest a player first, a budget of them
//!   a frame ([`FluidSettings::wake_looks_per_frame`]), so a frame that
//!   loads many sea chunks doesn't look at all of them at once. Fluid never flows into or out of a
//!   chunk that isn't loaded; it waits at the edge.
//!
//! Generated seas and ponds are level, on solid ground and full below their
//! surface, so they load settled and stay put until something disturbs them.
//!
//! With the eyes inside a fluid, the fog is the fluid's color and short,
//! as the fluid's `view` says (see `docs/modding.md`).
//!
//! Placing a block into fluid pushes what no longer fits aside: half a
//! block for a slab, all of it for stone. It's pushed the frame the block
//! is placed, into voxels with room for it, and flow spreads it from there
//! over the steps after (see [`fluid_displaced`]): sideways first, the
//! nearest on its level reached through the same fluid, then up the stack
//! it was in to its top (raising a pond's surface, which levelling
//! spreads over the pond), then below. The sideways search looks at no
//! more than [`flow::PUSH_REACH`] voxels and the climb at no more than
//! [`flow::STACK_REACH`], so a block placed into a body of fluid costs
//! the same however big it is, and placing many blocks at once costs no
//! more than one each. What none of them has room for (a block placed at
//! the bottom of a full, sealed shaft) is deleted, and counted.

pub mod evaporation;
pub mod flow;
pub mod puddle;
pub mod quiet;
pub mod rain;
pub mod soak;

use bevy::{ecs::system::SystemParam, prelude::*};

use defaria_core::fluid::{FluidReader, FluidView};
use defaria_core::{
    content::{BlockState, Content, FULL_FLUID, Fluid},
    effect::ParticlesAt,
    weather::Soaked,
    world::{
        CHUNK_SIZE, Chunk, ChunkArray, ChunkCoord, FluidCause, FluidChanged, KeptVoxel,
        PropertiesUpdated, VoxelChanged, VoxelFluid, Voxels,
    },
};
use flow::{Cell, CellView, Cells, Simulation};

pub struct FluidPlugin;

impl Plugin for FluidPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(quiet::QuietPlugin)
            .add_message::<ParticlesAt>()
            .init_resource::<FluidSettings>()
            .init_resource::<FluidStats>()
            .init_resource::<FluidSim>()
            .init_resource::<LoadedToWake>()
            .init_resource::<SeaBalance>()
            .register_type::<SeaBalance>()
            .init_resource::<defaria_core::world::FlowRedraws>()
            .init_resource::<RedrawTimes>()
            .init_resource::<evaporation::Films>()
            .init_resource::<evaporation::EvaporationSpeed>()
            .register_type::<evaporation::EvaporationSpeed>()
            .init_resource::<rain::RainSettings>()
            .register_type::<rain::RainSettings>()
            .init_resource::<rain::Rainfall>()
            .init_resource::<Soaked>()
            .register_type::<Soaked>()
            .init_resource::<soak::Soaking>()
            .add_systems(
                Update,
                (
                    note_displaced_fluid,
                    push_displaced_fluid,
                    wake_around_edits,
                    note_loaded_chunks,
                    wake_loaded_chunks,
                    redraw_loaded_faces,
                    evaporation::note_films,
                    soak::note_loaded,
                    redraw_flowed_chunks,
                )
                    .chain()
                    // Chunks that load out of the simulation's reach are
                    // frozen first, so they aren't woken.
                    .after(crate::simulation::SimulationSystems),
            )
            .add_systems(
                FixedUpdate,
                (
                    soak::soak,
                    // The new rain is available to pipes this tick.
                    soak::collect.before(crate::fluid_network::FluidSystems),
                    soak::go_over_chunks,
                    rain::rain,
                    rain::wake_rained,
                    run_flow,
                    evaporation::evaporate,
                )
                    .chain(),
            );
    }
}

/// How much flow may do.
#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct FluidSettings {
    /// The most voxels that step in one fixed tick. Past it, flow slows
    /// down rather than taking longer each frame: the busiest areas first,
    /// which step a share of their voxels at a time, so quiet ones
    /// elsewhere flow on as fast (see `flow::fair_share`).
    pub cells_per_tick: usize,
    /// About how many cells waking the fluid of chunks that have loaded
    /// may look at a frame (see [`wake_loaded_chunks`]): past it, the
    /// chunks left wait for the next frame.
    pub wake_looks_per_frame: usize,
    /// The most chunks flow has drawn differently that are marked changed
    /// (remeshed and sent to clients) a frame, nearest a player first; the
    /// rest wait (see [`redraw_flowed_chunks`]).
    pub redraws_per_frame: usize,
    /// The least seconds between two markings of one chunk for flow, so a
    /// chunk flowing busily is remeshed and sent at most so often.
    pub redraw_interval: f32,
}

impl Default for FluidSettings {
    fn default() -> Self {
        Self {
            cells_per_tick: 4096,
            wake_looks_per_frame: 100_000,
            redraws_per_frame: 16,
            redraw_interval: 0.1,
        }
    }
}

/// What flow has done, for measuring it.
#[derive(Resource, Reflect, Debug, Clone, Default, PartialEq)]
#[reflect(Resource)]
pub struct FluidStats {
    /// Voxels stepped since the start.
    pub stepped: u64,
    /// Voxels active now: waiting to step.
    pub active: usize,
    /// The most voxels stepped in one fixed tick since the start.
    pub most_in_a_tick: usize,
    /// Wall-clock milliseconds spent stepping since the start.
    pub millis: f64,
    /// The most wall-clock milliseconds one fixed tick took.
    pub worst_millis: f64,
    /// Fluid that blocks placed into it, or another fluid poured over it,
    /// pushed aside since the start, in thousandths of a block.
    pub pushed_aside: u64,
    /// Fluid that blocks placed into it, or another fluid poured over it,
    /// deleted since the start, where nothing around had room for it, in
    /// thousandths of a block.
    pub deleted: u64,
    /// Fluid used up by reactions since the start, in thousandths of a
    /// block.
    pub reacted: u64,
    /// Fluid evaporated since the start, in thousandths of a block (see
    /// [`evaporation`]).
    pub evaporated: u64,
    /// Fluid rain has made since the start, in thousandths of a block
    /// (see [`soak`] and [`rain`]).
    pub rained: u64,
    /// Fluid the sea gave since the start (to a cut breached from it,
    /// a pump), and took in (poured into it), in thousandths of a block
    /// (see [`flow::pool`]): moved, not made or lost, since the sea keeps
    /// it ([`SeaBalance`]).
    pub from_seas: u64,
    pub into_seas: u64,
    /// Films waiting to evaporate: [`evaporation::Films`]'s length, kept
    /// here too so `inspect FluidStats` shows it.
    pub films: usize,
    /// Chunks flow drew differently, marked changed since the start (see
    /// [`redraw_flowed_chunks`]); the most in one frame; and how many wait.
    pub redrawn: u64,
    pub most_redrawn: usize,
    pub redraws_waiting: usize,
    /// The most chunks flow drew differently in one frame (before the
    /// budget), for measuring what it would remesh and send unbudgeted.
    pub most_flowed_chunks: usize,
}

/// The flow simulation over the loaded world.
#[derive(Resource, Debug, Default)]
pub struct FluidSim {
    pub sim: Simulation,
    /// Fluid that blocks were placed into, by where, which fluid and how
    /// much, waiting for [`fluid_displaced`].
    displaced: Vec<(IVec3, BlockState, u16)>,
}

/// The loaded world as cells for flow.
#[derive(SystemParam)]
pub struct WorldCells<'w, 's> {
    voxels: Voxels<'w, 's>,
    content: Res<'w, Content>,
    /// Where reactions show their particles; none in tests without it.
    particles: Option<ResMut<'w, Messages<ParticlesAt>>>,
    /// Chunks out of the simulation's reach, which flow sees as unloaded;
    /// none in tests without it.
    frozen: Option<Res<'w, crate::simulation::FrozenChunks>>,
}

impl CellView for WorldCells<'_, '_> {
    fn cell(&self, pos: IVec3) -> Option<Cell> {
        if let Some(frozen) = &self.frozen
            && !frozen.is_empty()
            && frozen.contains(ChunkCoord::split(pos).0.0)
        {
            return None;
        }
        let (state, fluid) = self.voxels.get_with_fluid(pos)?;
        Some(cell_of(&self.content, state, fluid))
    }

    fn reaction(&self, a: BlockState, b: BlockState) -> Option<flow::Reaction> {
        reaction_of(&self.content, a, b)
    }
}

impl CellView for FluidReader<'_, '_, '_> {
    fn cell(&self, pos: IVec3) -> Option<Cell> {
        let (state, fluid) = self.chunks.get_with_fluid(pos)?;
        Some(cell_of(self.content, state, fluid))
    }

    fn reaction(&self, a: BlockState, b: BlockState) -> Option<flow::Reaction> {
        reaction_of(self.content, a, b)
    }
}

impl CellView for FluidView<'_, '_> {
    fn cell(&self, pos: IVec3) -> Option<Cell> {
        let (state, fluid) = self.get_with_fluid(pos)?;
        Some(cell_of(&self.content, state, fluid))
    }

    fn reaction(&self, a: BlockState, b: BlockState) -> Option<flow::Reaction> {
        reaction_of(&self.content, a, b)
    }
}

impl Cells for WorldCells<'_, '_> {
    fn set(&mut self, pos: IVec3, cell: Cell) {
        let fluid = match cell {
            Cell::Open(_) => None,
            Cell::Fluid(kind, amount, _) => Some(VoxelFluid { kind, amount }),
            Cell::Closed => unreachable!("flow only opens and fills cells"),
        };
        self.voxels.flow_fluid(pos, fluid);
    }

    /// The block replaces the voxel's, a waterlogged slab's too. Flow has
    /// already cleared the voxel's fluid, the reaction using it up, so the
    /// block pushes none aside and nothing counts it as displaced. Where
    /// there's a block no mod defines or a grave, nothing forms. Replacing
    /// either would lose the missing block or the grave's items.
    fn place(&mut self, pos: IVec3, block: BlockState) {
        if let Some(state) = self.voxels.get(pos)
            && !self.content.is_grave(state)
            && !self.voxels.kept(pos).is_some_and(KeptVoxel::has_block)
        {
            self.voxels.set(pos, block);
        }
    }

    /// Shows the reaction's particles there, if it has any.
    fn reacted(&mut self, pos: IVec3, reaction: &flow::Reaction) {
        if let (Some(effect), Some(particles)) = (reaction.particles, &mut self.particles) {
            particles.write(ParticlesAt {
                at: pos.as_dvec3() + 0.5,
                effect,
            });
        }
    }
}

/// What fluids `a` and `b` do where they meet, as flow sees it, from the
/// mods' `reactions/`.
fn reaction_of(content: &Content, a: BlockState, b: BlockState) -> Option<flow::Reaction> {
    let reaction = content.reaction(a, b)?;
    Some(flow::Reaction {
        fluid: if content.state(a).block == reaction.fluid {
            a
        } else {
            b
        },
        makes: reaction.makes,
        at_least: reaction.at_least,
        uses: reaction.uses,
        particles: reaction.particles,
    })
}

/// What a voxel of block `state` holding `fluid` is to flow: its room is
/// the block's `fluid_room`, all of the voxel for air and none for a full
/// block. This decides where fluid can go.
pub fn cell_of(content: &Content, state: BlockState, fluid: Option<VoxelFluid>) -> Cell {
    let room = content.state(state).fluid_room;
    match fluid {
        Some(fluid) => Cell::Fluid(fluid.kind, fluid.amount, room),
        None if room > 0 => Cell::Open(room),
        None => Cell::Closed,
    }
}

/// What the world's sea has taken in, less what it's given, in thousandths
/// of a block: the fluid it holds beyond what it started with. The sea is
/// finite, but as big as its planet's `sea.area` says (far bigger than
/// what's loaded of it), so it keeps this rather than the fluid in voxels,
/// and its level moves by it, spread over that area: a cut breached from
/// it fills to its level, a hair lower for what it drew. Saved with the
/// world (`world.json5`'s `sea`). So fluid is never made or lost anywhere:
/// what's in voxels, pipes and tanks and this, together, only changes by
/// what's counted lost (`FluidStats`).
#[derive(Resource, Reflect, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[reflect(Resource)]
pub struct SeaBalance(pub i64);

/// The world's sea, from its planet and what it holds: its fluid, the
/// height its surface is generated at, and the height it's at now, moved by
/// its balance spread over its area.
fn sea_level(content: &Content, balance: SeaBalance) -> Option<flow::pool::SeaLevel> {
    content.planet().map(|planet| {
        let sea = planet.sea;
        let base = sea.surface();
        flow::pool::SeaLevel {
            fluid: sea.fluid,
            base,
            surface: base + balance.0.div_euclid(sea.area as i64),
        }
    })
}

/// Steps the fluid, at most [`FluidSettings::cells_per_tick`] voxels a tick.
pub fn run_flow(
    time: Res<Time>,
    settings: Res<FluidSettings>,
    mut sim: ResMut<FluidSim>,
    mut stats: ResMut<FluidStats>,
    mut balance: ResMut<SeaBalance>,
    content: Res<Content>,
    mut cells: WorldCells,
) {
    sim.sim.sea = sea_level(&content, *balance);
    let start = std::time::Instant::now();
    let report = sim.sim.tick(
        &mut cells,
        |state| content.state(state).fluid.as_ref(),
        time.delta_secs(),
        settings.cells_per_tick,
    );
    stats.reacted += report.reacted;
    stats.from_seas += report.from_seas;
    stats.into_seas += report.into_seas;
    balance.0 += report.into_seas as i64 - report.from_seas as i64;
    if report.stepped > 0 || stats.active != report.active {
        let millis = start.elapsed().as_secs_f64() * 1000.0;
        stats.stepped += report.stepped as u64;
        stats.active = report.active;
        stats.most_in_a_tick = stats.most_in_a_tick.max(report.stepped);
        stats.millis += millis;
        stats.worst_millis = stats.worst_millis.max(millis);
    }
}

/// When each chunk was last marked changed for flow, and since when each
/// waiting has waited, by real time (see [`redraw_flowed_chunks`]).
#[derive(Resource, Debug, Default)]
pub struct RedrawTimes {
    marked: bevy::platform::collections::HashMap<ChunkCoord, std::time::Duration>,
    waiting: bevy::platform::collections::HashMap<ChunkCoord, std::time::Duration>,
}

/// How long a chunk flow redrew may wait before it's marked ahead of
/// nearer ones, so a busy flood near one player can't hold another's
/// water still for as long as it runs.
pub const REDRAW_PATIENCE: std::time::Duration = std::time::Duration::from_secs(1);

/// Marks changed (so remeshed and sent to clients) the chunks flow has
/// drawn differently ([`FlowRedraws`](defaria_core::world::FlowRedraws)),
/// at most [`FluidSettings::redraws_per_frame`] a frame, those that have
/// waited longer than [`REDRAW_PATIENCE`] and then the nearest a player
/// first, each at most once every [`FluidSettings::redraw_interval`] of
/// real time; the rest wait for the frames after (#259). The voxels hold what flow left
/// in them all along, so everything that reads them (buckets, pumps,
/// saving, `fluids`) reads it exactly; only drawing it waits.
fn redraw_flowed_chunks(
    time: Res<Time<Real>>,
    settings: Res<FluidSettings>,
    mut pending: ResMut<defaria_core::world::FlowRedraws>,
    mut times: ResMut<RedrawTimes>,
    mut stats: ResMut<FluidStats>,
    mut left_before: Local<usize>,
    players: Query<&Transform, With<defaria_core::player::Player>>,
    map: Res<defaria_core::world::ChunkMap>,
    mut chunks: Query<&mut Chunk>,
) {
    stats.most_flowed_chunks = stats
        .most_flowed_chunks
        .max(pending.chunks.len().saturating_sub(*left_before));
    let now = time.elapsed();
    let interval = std::time::Duration::from_secs_f32(settings.redraw_interval);
    times
        .marked
        .retain(|_, &mut at| now.saturating_sub(at) < interval);
    // Gone since: nothing to show.
    pending.chunks.retain(|&coord| map.get(coord).is_some());
    times
        .waiting
        .retain(|coord, _| pending.chunks.contains(coord));
    for &coord in &pending.chunks {
        times.waiting.entry(coord).or_insert(now);
    }
    let size = CHUNK_SIZE as f32;
    let distance = |coord: ChunkCoord| {
        let centre = (coord.0.as_vec3() + 0.5) * size;
        players
            .iter()
            .map(|player| player.translation.distance_squared(centre))
            .fold(f32::INFINITY, f32::min)
    };
    let mut ready: Vec<(bool, u32, [i32; 3])> = (pending.chunks.iter())
        .filter(|&coord| !times.marked.contains_key(coord))
        .map(|&coord| {
            let patient = now.saturating_sub(times.waiting[&coord]) < REDRAW_PATIENCE;
            (patient, distance(coord).to_bits(), coord.0.to_array())
        })
        .collect();
    ready.sort_unstable();
    let marked = ready.len().min(settings.redraws_per_frame);
    for &(_, _, at) in &ready[..marked] {
        let coord = ChunkCoord(IVec3::from_array(at));
        pending.chunks.remove(&coord);
        times.waiting.remove(&coord);
        times.marked.insert(coord, now);
        if let Some(mut chunk) = map.get(coord).and_then(|e| chunks.get_mut(e).ok()) {
            chunk.set_changed();
        }
    }
    let pending = &mut *pending;
    pending
        .with_light
        .retain(|coord| pending.chunks.contains(coord));
    *left_before = pending.chunks.len();
    stats.redrawn += marked as u64;
    stats.most_redrawn = stats.most_redrawn.max(marked);
    stats.redraws_waiting = pending.chunks.len();
}

/// Wakes the fluid that might move because a voxel was set to another
/// block, or its amount of fluid was set by something other than flow: see
/// [`flow::affected_by`].
fn wake_around_edits(
    mut changes: MessageReader<VoxelChanged>,
    mut fluid_changes: MessageReader<FluidChanged>,
    mut sim: ResMut<FluidSim>,
    cells: FluidView,
) {
    let set = fluid_changes
        .read()
        .filter(|change| change.cause == FluidCause::Set)
        .map(|change| change.pos);
    // Edits come in runs (a `fill`, an explosion): looked up a chunk at a
    // time.
    let cells = cells.reader();
    for pos in changes.read().map(|change| change.pos).chain(set) {
        sim.sim.wake_around(&cells, pos);
    }
}

/// Notes the fluid each block (or other fluid) was put in place of, for
/// [`push_displaced_fluid`] to pass to [`fluid_displaced`]: what a new block, or a
/// block's new properties, leave no room for, and fluid that another fluid
/// was poured over. It's read from the edit itself, not the voxel now, so
/// fluid that had already flowed away isn't counted.
fn note_displaced_fluid(
    mut changes: MessageReader<VoxelChanged>,
    mut updates: MessageReader<PropertiesUpdated>,
    mut fluid_changes: MessageReader<FluidChanged>,
    mut sim: ResMut<FluidSim>,
) {
    let edits = changes
        .read()
        .map(|change| (change.pos, change.displaced()))
        .chain(updates.read().map(|update| (update.pos, update.displaced)));
    let replaced = fluid_changes.read().map(|change| {
        let replaced = match (change.before, change.after) {
            (Some(before), Some(after))
                if change.cause == FluidCause::Set && before.kind != after.kind =>
            {
                Some(before)
            }
            _ => None,
        };
        (change.pos, replaced)
    });
    for (pos, displaced) in edits.chain(replaced) {
        if let Some(fluid) = displaced {
            sim.displaced.push((pos, fluid.kind, fluid.amount));
        }
    }
}

/// Pushes aside the fluid each block noted this frame took the place of
/// (see [`fluid_displaced`]), the frame it's placed, before anything else
/// is: a pillar built up through a pond pushes each block's water up past
/// the blocks below it, never into one placed since. Blocks placed the
/// same frame into the same fluid (a fill) are gone through, placed
/// together.
fn push_displaced_fluid(
    mut sim: ResMut<FluidSim>,
    mut stats: ResMut<FluidStats>,
    mut cells: WorldCells,
) {
    let displaced = std::mem::take(&mut sim.displaced);
    // Each fluid's voxels blocks took the place of, together: what's
    // pushed up a stack goes through them.
    let mut placed: std::collections::HashMap<
        BlockState,
        bevy::platform::collections::HashSet<IVec3>,
    > = default();
    for &(pos, fluid, _) in &displaced {
        placed.entry(fluid).or_default().insert(pos);
    }
    for (pos, fluid, amount) in displaced {
        let deleted = fluid_displaced(
            &mut cells,
            &mut sim.sim,
            pos,
            fluid,
            amount,
            &placed[&fluid],
        );
        stats.pushed_aside += (amount - deleted) as u64;
        stats.deleted += deleted as u64;
    }
}

/// A block was placed at `pos`, taking the place of `amount` of the fluid
/// `fluid`, which is gone from there already. Pushes it into the voxels
/// around with room for it (see [`flow::push_aside`]), and wakes the fluid
/// around where it went, to spread it on. Returns what none of them had
/// room for, which is deleted.
fn fluid_displaced(
    cells: &mut WorldCells,
    sim: &mut Simulation,
    pos: IVec3,
    fluid: BlockState,
    amount: u16,
    placed: &bevy::platform::collections::HashSet<IVec3>,
) -> u16 {
    let (deleted, into) = flow::push_aside(cells, pos, fluid, amount, placed);
    for at in into {
        sim.wake_around(cells, at);
    }
    deleted
}

/// Skip voxel scans only when the storage itself says the chunk is dry.
/// Checking uniformity in a palette or dense layer could scan the whole
/// chunk just to decide whether to visit one face.
fn known_dry(chunk: &Chunk) -> bool {
    matches!(chunk.fluid_layer(), ChunkArray::Uniform((kind, _)) if kind.is_air())
}

/// Draws again the fluid where each chunk that's just loaded meets the
/// chunks below and above it: its bottom layer, which may lie on a full
/// voxel of its fluid in the chunk below, and the bottom layer of the
/// chunk above, which may lie on its top (see [`Voxels::redraw_loaded`];
/// within the chunk, loading it drew them).
fn redraw_loaded_faces(mut chunks: ParamSet<(Query<&ChunkCoord, Added<Chunk>>, Voxels)>) {
    let added: Vec<ChunkCoord> = chunks.p0().iter().copied().collect();
    let mut voxels = chunks.p1();
    for coord in added {
        for layer in [coord, ChunkCoord(coord.0 + IVec3::Y)] {
            if voxels.chunk(layer).is_none_or(known_dry) {
                continue;
            }
            let bottom = layer.origin();
            for x in 0..CHUNK_SIZE as i32 {
                for z in 0..CHUNK_SIZE as i32 {
                    let pos = bottom + IVec3::new(x, 0, z);
                    if voxels.fluid_amount(pos) > 0 {
                        voxels.redraw_loaded(pos);
                    }
                }
            }
        }
    }
}

/// Chunks loaded whose fluid hasn't been woken yet (see
/// [`wake_loaded_chunks`]).
#[derive(Resource, Debug, Default)]
pub(crate) struct LoadedToWake(Vec<ChunkCoord>);

/// Notes each chunk that's just loaded, or thawed (see `simulation`), for
/// [`wake_loaded_chunks`].
pub(crate) fn note_loaded_chunks(
    added: Query<&ChunkCoord, Added<Chunk>>,
    thawed: Option<MessageReader<crate::simulation::ChunkThawed>>,
    mut waiting: ResMut<LoadedToWake>,
) {
    waiting.0.extend(added.iter().copied());
    if let Some(mut thawed) = thawed {
        waiting.0.extend(thawed.read().map(|thawed| thawed.0));
    }
}

/// Wakes the fluid that might move in chunks that have loaded, and along
/// the faces of the loaded chunks next to them, which couldn't flow into
/// them while they weren't loaded: those nearest a player first, as many
/// a frame as [`FluidSettings::wake_looks_per_frame`] allows (at least
/// one), the rest waiting for the next frames. Telling whether a sea's
/// voxels at the edge of what's loaded would level looks through a region
/// of the sea, and a frame that loaded a row of sea chunks did that for
/// each of them at once (#185). Most of a sea's voxels are full ones
/// between others like them, which [`flow::might_move`] rules out from
/// their neighbours alone: those are read straight from the chunks around
/// (see [`NearChunks`]), not looked up by position.
fn wake_loaded_chunks(
    mut waiting: ResMut<LoadedToWake>,
    players: Query<&Transform, With<defaria_core::player::Player>>,
    settings: Res<FluidSettings>,
    mut sim: ResMut<FluidSim>,
    balance: Res<SeaBalance>,
    frozen: Option<Res<crate::simulation::FrozenChunks>>,
    cells: FluidView,
) {
    if waiting.0.is_empty() {
        return;
    }
    let content = &cells.content;
    let sea = sea_level(content, *balance);
    // Furthest first, so the nearest are taken off the end.
    let size = CHUNK_SIZE as f32;
    let distance = |coord: &ChunkCoord| {
        let centre = (coord.0.as_vec3() + 0.5) * size;
        players
            .iter()
            .map(|player| player.translation.distance_squared(centre))
            .fold(f32::INFINITY, f32::min)
    };
    // (Distances are never negative, so their bits sort as they do.)
    waiting.0.sort_by_cached_key(|coord| {
        use std::cmp::Reverse;
        (
            Reverse(distance(coord).to_bits()),
            Reverse(coord.0.to_array()),
        )
    });
    waiting.0.dedup();
    // A plan for each fluid, shared by all its cells this frame, so each
    // stack is worked out once.
    let mut plans: std::collections::HashMap<BlockState, flow::Plan> = default();
    // The world is read-only for this pass. Discard all cached cells
    // before another system can edit, unload or thaw a chunk.
    let cache = WakeCache::default();
    let mut looked = 0;
    while looked < settings.wake_looks_per_frame
        && let Some(coord) = waiting.0.pop()
    {
        // Frozen (see `simulation`): it's woken when it thaws.
        if frozen
            .as_ref()
            .is_some_and(|frozen| frozen.contains(coord.0))
        {
            continue;
        }
        let near = NearChunks::around(&cells, coord, &cache);
        let Some(chunk) = near.chunk(coord) else {
            // Unloaded again.
            continue;
        };
        let counted = flow::stack::Counted::new(&near);
        let mut wake = |chunk: &Chunk, origin: IVec3, local: IVec3| {
            let Some(kind) = chunk.fluid_at(local).map(|fluid| fluid.kind) else {
                return;
            };
            let Some(fluid) = content.state(kind).fluid.as_ref() else {
                return;
            };
            let pos = origin + local;
            if sea_at_rest(&counted, sea, fluid, pos) {
                return;
            }
            let plan = plans
                .entry(kind)
                .or_insert_with(|| flow::Plan::with_sea(sea));
            if flow::might_move(&counted, fluid, pos, plan) {
                sim.sim.wake(&near, pos);
            }
        };
        let origin = coord.origin();
        if !known_dry(chunk) {
            for (index, _) in chunk.fluids() {
                wake(chunk, origin, Chunk::position_of(index));
            }
        }
        // Even a dry chunk can give neighbouring fluid somewhere to go.
        // Check the fluid of the chunks around it that its voxels reach (see
        // `flow::affected_by`): the layer against each face, and up to two
        // voxels to the sides, level with it or a voxel above, where a film
        // may run off an edge into it.
        let size = CHUNK_SIZE as i32;
        for index in 0..near.chunks.len() {
            let offset = NearChunks::offset_of(index);
            let below = offset.y < 0;
            if offset == IVec3::ZERO || below && offset != IVec3::NEG_Y {
                continue;
            }
            let next = ChunkCoord(coord.0 + offset);
            let Some(neighbour) = near.chunk(next).filter(|chunk| !known_dry(chunk)) else {
                continue;
            };
            let within = |offset: i32, reach: i32| match offset {
                -1 => size - reach..size,
                0 => 0..size,
                _ => 0..reach,
            };
            for y in within(offset.y, 1) {
                for z in within(offset.z, 2) {
                    for x in within(offset.x, 2) {
                        let local = IVec3::new(x, y, z);
                        // (Two away, only what isn't full may be a film.)
                        let beside = local + offset * size;
                        let next_to = beside.cmpge(IVec3::NEG_ONE).all()
                            && beside.cmple(IVec3::splat(size)).all();
                        if next_to || neighbour.fluid_amount_at(local) < FULL_FLUID {
                            wake(neighbour, next.origin(), local);
                        }
                    }
                }
            }
        }
        looked += counted.looked.get();
    }
}

/// Whether the fluid at `pos` is in the still surface of the sea, where the
/// land is made with it, between more of it or walls. Its neighbours say so
/// alone: [`flow::might_move`] would too, but it knows only a full surface
/// by them, and looks through a region of the sea for one short of its brim
/// (a `fill`), for each chunk of it that loads. Where the sea's surface
/// isn't at one height, the cells beside the difference are asked themselves.
fn sea_at_rest(
    cells: &impl CellView,
    sea: Option<flow::pool::SeaLevel>,
    fluid: &Fluid,
    pos: IVec3,
) -> bool {
    let Some(sea) = sea else {
        return false;
    };
    let amount = sea.base - pos.y as i64 * FULL_FLUID as i64;
    // (A film runs off edges further away than its neighbours.)
    if !(fluid.film as i64..=FULL_FLUID as i64).contains(&amount) {
        return false;
    }
    let is_surface = |at: IVec3| {
        cells.cell(at) == Some(Cell::Fluid(sea.fluid, amount as u16, FULL_FLUID))
            && matches!(
                cells.cell(at + IVec3::Y),
                Some(Cell::Open(_) | Cell::Closed) | None
            )
    };
    let wall = |at: IVec3| matches!(cells.cell(at), Some(Cell::Closed) | None);
    let below = pos - IVec3::Y;
    is_surface(pos)
        && (wall(below)
            || cells.cell(below) == Some(Cell::Fluid(sea.fluid, FULL_FLUID, FULL_FLUID)))
        && [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z]
            .into_iter()
            .all(|side| wall(pos + side) || is_surface(pos + side))
}

/// Nearby stacks and their side checks repeatedly read the same cells.
/// Keep one per slot, checking the full position so collisions only
/// cost a miss. This sits inside `Counted`: even a hit uses one look
/// from the wake budget, so chunks wake in the same order and frame.
type WakeSlot = std::cell::Cell<Option<(IVec3, Option<Cell>)>>;
struct WakeCache([WakeSlot; 256]);

impl Default for WakeCache {
    fn default() -> Self {
        Self([const { std::cell::Cell::new(None) }; 256])
    }
}

impl WakeCache {
    fn slot(&self, pos: IVec3) -> &WakeSlot {
        // One chunk layer fits. Offset each successive layer by an odd
        // stride so a vertical stack doesn't keep evicting itself.
        let index = (pos.x as u8)
            .wrapping_add((pos.z as u8) << 4)
            .wrapping_add((pos.y as u8).wrapping_mul(73));
        &self.0[index as usize]
    }
}

/// The world's cells as flow sees them, read straight from the 27 chunks
/// around one (it and every chunk touching it, found once), so reading a
/// cell near it costs no lookup by position; anywhere further is read
/// through a [`FluidReader`](defaria_core::fluid::FluidReader).
struct NearChunks<'a, 'w, 's> {
    cache: &'a WakeCache,
    view: &'a FluidView<'w, 's>,
    /// Further away: a chunk at a time, as runs of voxels go.
    far: defaria_core::fluid::FluidReader<'a, 'w, 's>,
    center: ChunkCoord,
    chunks: [Option<&'a Chunk>; 27],
}

impl<'a, 'w, 's> NearChunks<'a, 'w, 's> {
    fn around(view: &'a FluidView<'w, 's>, center: ChunkCoord, cache: &'a WakeCache) -> Self {
        let mut chunks = [None; 27];
        for (index, chunk) in chunks.iter_mut().enumerate() {
            let coord = ChunkCoord(center.0 + Self::offset_of(index));
            *chunk = view.map.get(coord).and_then(|e| view.chunks.get(e).ok());
        }
        Self {
            view,
            cache,
            far: view.reader(),
            center,
            chunks,
        }
    }

    fn offset_of(index: usize) -> IVec3 {
        let i = index as i32;
        IVec3::new(i % 3 - 1, i / 3 % 3 - 1, i / 9 - 1)
    }

    /// The index of the chunk `offset` from the centre, if it's one of
    /// those kept.
    fn index_of(offset: IVec3) -> Option<usize> {
        let o = offset + IVec3::ONE;
        (o.cmpge(IVec3::ZERO).all() && o.cmple(IVec3::splat(2)).all())
            .then(|| (o.x + o.y * 3 + o.z * 9) as usize)
    }

    /// The chunk at `coord`, if it's loaded and one of those kept.
    fn chunk(&self, coord: ChunkCoord) -> Option<&'a Chunk> {
        Self::index_of(coord.0 - self.center.0).and_then(|index| self.chunks[index])
    }
}

impl CellView for NearChunks<'_, '_, '_> {
    fn cell(&self, pos: IVec3) -> Option<Cell> {
        let slot = self.cache.slot(pos);
        if let Some((at, cell)) = slot.get()
            && at == pos
        {
            return cell;
        }
        let (coord, local) = ChunkCoord::split(pos);
        let cell = match Self::index_of(coord.0 - self.center.0) {
            Some(index) => self.chunks[index]
                .map(|chunk| cell_of(&self.view.content, chunk.at(local), chunk.fluid_at(local))),
            None => self.far.cell(pos),
        };
        slot.set(Some((pos, cell)));
        cell
    }

    fn reaction(&self, a: BlockState, b: BlockState) -> Option<flow::Reaction> {
        reaction_of(&self.view.content, a, b)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};

    use super::*;
    use defaria_core::{
        content::{FULL_FLUID, block, block_with, fixture},
        testing::{chunk_app, insert_chunk},
        world::{ChunkMap, FLUID_STEPS},
    };

    /// The flow systems alone, on chunks spawned by the test.
    fn app() -> App {
        let mut app = chunk_app(fixture().clone(), Duration::from_millis(50));
        app.add_message::<ParticlesAt>()
            .init_resource::<FluidSettings>()
            .init_resource::<FluidStats>()
            .init_resource::<FluidSim>()
            .init_resource::<SeaBalance>()
            .init_resource::<LoadedToWake>()
            .add_systems(
                Update,
                (wake_around_edits, note_loaded_chunks, wake_loaded_chunks).chain(),
            )
            .add_systems(FixedUpdate, run_flow);
        app
    }

    /// Noting and pushing aside what blocks take the place of, as the
    /// plugin does.
    fn displacing() -> bevy::ecs::schedule::ScheduleConfigs<bevy::ecs::system::ScheduleSystem> {
        (note_displaced_fluid, push_displaced_fluid).chain()
    }

    fn amount(app: &App, pos: IVec3) -> u16 {
        let (coord, local) = ChunkCoord::split(pos);
        let entity = app.world().resource::<ChunkMap>().get(coord).unwrap();
        let chunk = app.world().get::<Chunk>(entity).unwrap();
        chunk.fluid_amount_at(local)
    }

    fn run(app: &mut App, seconds: f32) {
        for _ in 0..(seconds / 0.05) as usize {
            app.update();
        }
    }

    /// Water running along a tunnel over a pocket of lava in its floor
    /// turns the lava to stone, as the fixture's reaction says: the water
    /// left and what the reaction used up add up to what there was.
    #[test]
    fn water_running_into_lava_makes_stone() {
        let mut app = app();
        // Stone made by a reaction isn't counted as displacing fluid.
        app.add_systems(Update, displacing());
        let mut chunk = Chunk::filled(block("stone"));
        for x in 0..16 {
            chunk.set(x, 1, 8, BlockState::AIR);
        }
        chunk.set_to_fluid(IVec3::new(1, 1, 8), block("water"));
        chunk.set_to_fluid(IVec3::new(2, 1, 8), block("water"));
        chunk.set_to_fluid(IVec3::new(10, 0, 8), block("lava"));
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        run(&mut app, 40.0);
        let (coord, local) = ChunkCoord::split(IVec3::new(10, 0, 8));
        let entity = app.world().resource::<ChunkMap>().get(coord).unwrap();
        let chunk = app.world().get::<Chunk>(entity).unwrap();
        assert_eq!(chunk.at(local), block("stone"));
        let water: u64 = (0..16)
            .map(|x| amount(&app, IVec3::new(x, 1, 8)) as u64)
            .sum();
        let stats = app.world().resource::<FluidStats>();
        // All of the lava, and up to a quarter of a block of water.
        let lava = FULL_FLUID as u64;
        assert!(
            (lava + 1..=lava + 250).contains(&stats.reacted),
            "{stats:?}"
        );
        assert_eq!(water + stats.reacted, 3 * FULL_FLUID as u64, "{stats:?}");
        assert_eq!((stats.pushed_aside, stats.deleted), (0, 0));
    }

    /// What a reaction makes doesn't take the place of a block no mod
    /// defines, though the lava that ran in there is used up.
    #[test]
    fn a_reaction_makes_nothing_where_a_missing_block_is() {
        let mut app = app();
        let mut chunk = Chunk::filled(block("stone"));
        for x in 0..16 {
            chunk.set(x, 1, 8, BlockState::AIR);
        }
        chunk.set_to_fluid(IVec3::new(1, 1, 8), block("water"));
        let at = IVec3::new(4, 0, 8);
        chunk.set_to_fluid(at, block("lava"));
        let missing = KeptVoxel {
            block: vec!["gone:wall".into()],
            ..default()
        };
        chunk.keep_at(at, missing.clone());
        let chunk = insert_chunk(&mut app, IVec3::ZERO, chunk);
        run(&mut app, 20.0);
        assert!(app.world().resource::<FluidStats>().reacted > 0);
        let chunk = app.world().get::<Chunk>(chunk).unwrap();
        assert_eq!(
            (chunk.at(at), chunk.kept_at(at)),
            (BlockState::AIR, Some(&missing))
        );
    }

    #[test]
    fn a_reaction_cannot_replace_a_grave() {
        let mut app = app();
        let mut chunk = Chunk::filled(block("stone"));
        let at = IVec3::new(4, 1, 8);
        let grave = fixture().grave().unwrap();
        chunk.set_at(at, grave);
        chunk.fill_fluid_at(at, block("lava"));
        chunk.set_to_fluid(at + IVec3::Y, block("water"));
        let chunk = insert_chunk(&mut app, IVec3::ZERO, chunk);
        run(&mut app, 1.0);
        assert!(app.world().resource::<FluidStats>().reacted > 0);
        assert_eq!(app.world().get::<Chunk>(chunk).unwrap().at(at), grave);
    }

    /// Every particle effect shown so far.
    #[derive(Resource, Default)]
    struct Shown(Vec<ParticlesAt>);

    fn note_particles(mut shown: ResMut<Shown>, mut particles: MessageReader<ParticlesAt>) {
        shown.0.extend(particles.read().copied());
    }

    /// A reaction shows its particles where the fluid it used up was: the
    /// fixture's lava and water, steam, once, at the lava's voxel.
    #[test]
    fn a_reaction_shows_its_steam() {
        let mut app = app();
        app.init_resource::<Shown>()
            .add_systems(Last, note_particles);
        let mut chunk = Chunk::filled(block("stone"));
        for x in 0..16 {
            chunk.set(x, 1, 8, BlockState::AIR);
        }
        chunk.set_to_fluid(IVec3::new(1, 1, 8), block("water"));
        chunk.set_to_fluid(IVec3::new(10, 0, 8), block("lava"));
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        run(&mut app, 40.0);
        let steam = fixture()
            .particles
            .iter()
            .position(|effect| effect.id == "fixture:steam")
            .unwrap() as u32;
        let shown = &app.world().resource::<Shown>().0;
        assert_eq!(
            shown,
            &[ParticlesAt {
                at: bevy::math::DVec3::new(10.5, 0.5, 8.5),
                effect: steam,
            }]
        );
    }

    /// Lava in a waterlogged slab's half of its voxel reacts like any
    /// other: water running along a tunnel over a slab sunk in its floor
    /// turns the slab's voxel to stone, its fluid gone, and the totals
    /// still add up.
    #[test]
    fn lava_in_a_slab_reacts() {
        let mut app = app();
        app.add_systems(Update, displacing());
        let mut chunk = Chunk::filled(block("stone"));
        for x in 0..16 {
            chunk.set(x, 1, 8, BlockState::AIR);
        }
        chunk.set_to_fluid(IVec3::new(1, 1, 8), block("water"));
        chunk.set_to_fluid(IVec3::new(2, 1, 8), block("water"));
        let slab = IVec3::new(10, 0, 8);
        let room = fixture().state(block("slab(stone)")).fluid_room;
        assert_eq!(room, FULL_FLUID / 2);
        chunk.set_at(slab, block("slab(stone)"));
        let lava = VoxelFluid {
            kind: block("lava"),
            amount: room,
        };
        chunk.start_fluid_at(slab, Some(lava), room);
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        run(&mut app, 20.0);
        let entity = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(IVec3::ZERO))
            .unwrap();
        let chunk = app.world().get::<Chunk>(entity).unwrap();
        assert_eq!(chunk.at(slab), block("stone"));
        assert_eq!(chunk.fluid_at(slab), None);
        let water: u64 = (0..16)
            .map(|x| amount(&app, IVec3::new(x, 1, 8)) as u64)
            .sum();
        let stats = app.world().resource::<FluidStats>();
        // Half a block of lava, and up to a quarter of that of water (the
        // water's voxel gives what it holds).
        assert!(
            (room as u64 + 1..=(room + room / 4) as u64).contains(&stats.reacted),
            "{stats:?}"
        );
        assert_eq!(water + stats.reacted, (2 * FULL_FLUID + room) as u64);
        assert_eq!((stats.pushed_aside, stats.deleted), (0, 0));
    }

    /// The simulation's sea is the planet's: its fluid, with its surface at
    /// the planet's sea level (air below it is the sea), set as flow runs.
    #[test]
    fn the_sea_is_the_planets() {
        let mut app = app();
        for _ in 0..3 {
            app.update();
        }
        let planet = fixture().planet().unwrap();
        let base = planet.sea.level as i64 * FULL_FLUID as i64;
        let expected = flow::pool::SeaLevel {
            fluid: planet.sea.fluid,
            base,
            surface: base,
        };
        assert_eq!(app.world().resource::<FluidSim>().sim.sea, Some(expected));
        assert_eq!(sea_level(fixture(), SeaBalance(0)), Some(expected));
        // What the sea has given lowers it, spread over its area; what it
        // has taken in raises it.
        let area = planet.sea.area as i64;
        let level = |balance| sea_level(fixture(), SeaBalance(balance)).unwrap().surface;
        assert_eq!(level(-3 * area), base - 3);
        assert_eq!(level(-1), base - 1);
        assert_eq!(level(5 * area + 1), base + 5);
    }

    /// A planet whose seas stop short of the brim has them kept there,
    /// where they're generated.
    #[test]
    fn the_sea_stands_where_the_generator_puts_it() {
        let mut content = fixture().clone();
        content.set_planet("fixture:pools").unwrap();
        let brim = content.planet().unwrap().sea.level as i64 * FULL_FLUID as i64;
        let sea = sea_level(&content, SeaBalance(0)).unwrap();
        assert_eq!((sea.base, sea.surface), (brim - 125, brim - 125));
    }

    /// A sliver on a chunk's bottom layer, lying on a pond's surface at the
    /// top of the chunk below, is drawn at no height once both have
    /// loaded, whichever loads first, as it is within a chunk; and the
    /// chunk it's in is redrawn for it, though it loaded first.
    #[test]
    fn a_sliver_across_a_chunk_face_is_drawn_as_it_lies() {
        let water = block("water");
        let sliver = IVec3::new(8, CHUNK_SIZE as i32, 8);
        for lower_first in [true, false] {
            let mut app = chunk_app(fixture().clone(), Duration::from_millis(50));
            app.add_systems(Update, redraw_loaded_faces);
            let mut lower = Chunk::filled(block("stone"));
            lower.set_to_fluid(sliver - IVec3::Y, water);
            let mut upper = Chunk::filled(block("stone"));
            upper.set(8, 0, 8, BlockState::AIR);
            upper.start_fluid_at(IVec3::new(8, 0, 8), VoxelFluid::of(water, 4), FULL_FLUID);
            let chunks = [(IVec3::ZERO, lower), (IVec3::Y, upper)];
            let order = if lower_first { [0, 1] } else { [1, 0] };
            let mut chunks = chunks.map(Some);
            let upper_changed =
                app.world_mut()
                    .register_system(|chunks: Query<(&ChunkCoord, Ref<Chunk>)>| {
                        chunks
                            .iter()
                            .any(|(coord, chunk)| coord.0 == IVec3::Y && chunk.is_changed())
                    });
            for i in order {
                let (coord, chunk) = chunks[i].take().unwrap();
                insert_chunk(&mut app, coord, chunk);
                app.world_mut().run_system(upper_changed).unwrap();
                app.update();
            }
            assert!(
                app.world_mut().run_system(upper_changed).unwrap(),
                "the upper chunk is redrawn, lower chunk first: {lower_first}"
            );
            let entity = app
                .world()
                .resource::<ChunkMap>()
                .get(ChunkCoord(IVec3::Y))
                .unwrap();
            let chunk = app.world().get::<Chunk>(entity).unwrap();
            assert_eq!(
                chunk.fluid_step_at(IVec3::new(8, 0, 8)),
                0,
                "lower chunk first: {lower_first}"
            );
        }
    }

    /// Lava stopped at the face of a chunk that wasn't loaded, which loads
    /// with water against it: the two touch without flowing, and react
    /// once it loads, rather than staying side by side.
    #[test]
    fn fluids_touching_across_a_loaded_face_react() {
        let mut app = app();
        let mut chunk = Chunk::filled(block("stone"));
        chunk.set_to_fluid(IVec3::new(15, 1, 8), block("lava"));
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        run(&mut app, 1.0);
        assert_eq!(app.world().resource::<FluidStats>().active, 0, "settled");
        let mut next = Chunk::filled(block("stone"));
        next.set_to_fluid(IVec3::new(0, 1, 8), block("water"));
        insert_chunk(&mut app, IVec3::X, next);
        run(&mut app, 2.0);
        let entity = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(IVec3::ZERO))
            .unwrap();
        let chunk = app.world().get::<Chunk>(entity).unwrap();
        assert_eq!(chunk.at(IVec3::new(15, 1, 8)), block("stone"));
        assert_eq!(
            amount(&app, IVec3::new(16, 1, 8)),
            FULL_FLUID - FULL_FLUID / 4
        );
    }

    /// Fluid against the face of a chunk that isn't loaded waits there,
    /// and flows into it once it loads.
    #[test]
    fn fluid_waits_for_the_next_chunk_to_load() {
        let mut app = app();
        // Stone, but for a tunnel along X at y 1, z 8: water fills the end
        // of the first chunk's, against its +X face.
        let tunnel = || {
            let mut chunk = Chunk::filled(block("stone"));
            for x in 0..16 {
                chunk.set(x, 1, 8, BlockState::AIR);
            }
            chunk
        };
        let mut chunk = Chunk::filled(block("stone"));
        chunk.set_to_fluid(IVec3::new(15, 1, 8), block("water"));
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        run(&mut app, 2.0);
        let near = IVec3::new(15, 1, 8);
        assert_eq!(amount(&app, near), FULL_FLUID, "nowhere to go");
        assert_eq!(app.world().resource::<FluidStats>().active, 0, "settled");

        insert_chunk(&mut app, IVec3::X, tunnel());
        run(&mut app, 3.0);
        let along: Vec<u16> = (15..32)
            .map(|x| amount(&app, IVec3::new(x, 1, 8)))
            .collect();
        assert!(along[1] > 0, "flowed into the new chunk: {along:?}");
        assert_eq!(along.iter().map(|&a| a as u32).sum::<u32>(), 1000);
    }

    /// A film by the edge of a chunk runs off it once the chunk it drops
    /// into loads: diagonally below, or beside it, and from a voxel back
    /// too, whichever of the four sides it's on.
    #[test]
    fn a_film_runs_off_a_ledge_into_a_chunk_that_loads() {
        // Stone `height` high, and air above it.
        let floor = |height: i32| {
            let mut chunk = Chunk::filled(BlockState::AIR);
            for (x, y, z) in Chunk::positions().filter(|&(_, y, _)| (y as i32) < height) {
                chunk.set(x, y, z, block("stone"));
            }
            chunk
        };
        for side in flow::SIDES {
            for back in [0, 1] {
                for height in [0, 8] {
                    let case = format!("{side}, {back} back, {height} up");
                    let mut app = app();
                    // On a floor `height` up the chunk above the first,
                    // seven along the edge, and only air past the edge.
                    let edge = IVec3::new(8, height, 8) + side * 8;
                    let film = edge.min(IVec3::splat(15)) - side * back;
                    let mut chunk = floor(height);
                    let water = VoxelFluid::of(block("water"), 60);
                    chunk.start_fluid_at(film, water, FULL_FLUID);
                    insert_chunk(&mut app, IVec3::ZERO, Chunk::filled(block("stone")));
                    insert_chunk(&mut app, IVec3::Y, chunk);
                    // The one it drops into last.
                    let (first, last) = if height == 0 {
                        (IVec3::Y + side, side)
                    } else {
                        (side, IVec3::Y + side)
                    };
                    let film = film + IVec3::Y * 16;
                    insert_chunk(&mut app, first, Chunk::filled(BlockState::AIR));
                    run(&mut app, 2.0);
                    assert_eq!(amount(&app, film), 60, "{case}: nowhere to go");
                    insert_chunk(&mut app, last, Chunk::filled(BlockState::AIR));
                    run(&mut app, 3.0);
                    let left = amount(&app, film);
                    assert!(left < 60, "{case}: still on the edge");
                }
            }
        }
        // And round a corner: the drop is past the corner of the chunk.
        let mut app = app();
        let film = IVec3::new(15, 8, 15);
        let mut chunk = floor(8);
        chunk.start_fluid_at(film, VoxelFluid::of(block("water"), 60), FULL_FLUID);
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        insert_chunk(&mut app, IVec3::X, floor(8));
        insert_chunk(&mut app, IVec3::Z, floor(8));
        run(&mut app, 2.0);
        assert_eq!(amount(&app, film), 60, "nowhere to go");
        insert_chunk(&mut app, IVec3::X + IVec3::Z, floor(0));
        run(&mut app, 3.0);
        assert!(amount(&app, film) < 60, "still at the corner");
    }

    /// A full chunk can also have a uniform fluid layer. Its water
    /// must wake whether it loads into open space or the space opens
    /// below it when a dry chunk loads.
    #[test]
    fn uniform_water_flows_into_a_dry_chunk_in_either_load_order() {
        let water = block("water");
        let mut full = Chunk::default();
        for (x, y, z) in Chunk::positions() {
            full.fill_fluid_at(IVec3::new(x as i32, y as i32, z as i32), water);
        }
        full.compact();
        assert!(matches!(full.fluid_layer(), ChunkArray::Uniform(_)));
        let mut dry = Chunk::filled(block("stone"));
        let hole = IVec3::new(8, CHUNK_SIZE as i32 - 1, 8);
        dry.set_at(hole, BlockState::AIR);
        assert!(known_dry(&dry));

        for first in [0, 1] {
            let mut app = app();
            let chunks = [(IVec3::ZERO, &dry), (IVec3::Y, &full)];
            for index in [first, 1 - first] {
                let (coord, chunk) = chunks[index];
                insert_chunk(&mut app, coord, chunk.clone());
                run(&mut app, 0.5);
            }
            assert_eq!(amount(&app, hole), FULL_FLUID, "first chunk {first}");
        }
    }

    /// A chunk full of settled water, like the sea's, loads with nothing
    /// active.
    #[test]
    fn settled_water_loads_asleep() {
        let mut app = app();
        // A floor, and walls all round, as the sea's neighbours would be.
        let mut sea = Chunk::default();
        for (x, y, z) in Chunk::positions() {
            if y == 0 || x == 0 || x == 15 || z == 0 || z == 15 {
                sea.set(x, y, z, block("stone"));
            } else {
                sea.fill_fluid_at(IVec3::new(x as i32, y as i32, z as i32), block("water"));
            }
        }
        insert_chunk(&mut app, IVec3::ZERO, sea);
        run(&mut app, 0.5);
        let stats = app.world().resource::<FluidStats>();
        assert_eq!((stats.active, stats.stepped), (0, 0));
    }

    /// A chunk that loads with fluid in mid-flow, as saved during a flood,
    /// carries on flowing: its own unsettled fluid wakes.
    #[test]
    fn fluid_saved_mid_flow_flows_on_when_it_loads() {
        let mut app = app();
        let mut chunk = Chunk::filled(block("stone"));
        for x in 0..4 {
            chunk.set(x, 1, 1, BlockState::AIR);
        }
        chunk.set_to_fluid(IVec3::new(0, 1, 1), block("water"));
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        app.update();
        assert!(app.world().resource::<FluidSim>().sim.active() > 0);
        run(&mut app, 2.0);
        assert!(amount(&app, IVec3::new(3, 1, 1)) > 0, "it spread");
    }

    /// Water flows into the room a slab and a plant leave in their voxels,
    /// beside it and below it, never more than that room, and keeps all of
    /// itself. The blocks stay as they are.
    #[test]
    fn water_fills_the_room_blocks_leave() {
        let mut app = app();
        // A sealed trench along X at y 1: water, a slab, a tuft, and a
        // slab under the water's end.
        let mut chunk = Chunk::filled(block("stone"));
        for x in 1..=5 {
            chunk.set(x, 1, 1, BlockState::AIR);
        }
        for x in 1..=3 {
            chunk.set_to_fluid(IVec3::new(x, 1, 1), block("water"));
        }
        chunk.set(4, 1, 1, block("slab(stone)"));
        chunk.set(5, 1, 1, block("tuft"));
        chunk.set(1, 0, 1, block("slab(stone)"));
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        run(&mut app, 6.0);
        let at = |x, y| amount(&app, IVec3::new(x, y, 1));
        assert_eq!(at(1, 0), 500, "the slab below fills");
        assert!(at(4, 1) > 0 && at(4, 1) <= 500, "{}", at(4, 1));
        assert!(at(5, 1) > 0 && at(5, 1) <= FULL_FLUID, "{}", at(5, 1));
        let total: u16 = (1..=5).map(|x| at(x, 1)).sum::<u16>() + at(1, 0);
        assert_eq!(total, 3 * FULL_FLUID);
        let entity = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(IVec3::ZERO));
        let chunk = app.world().get::<Chunk>(entity.unwrap()).unwrap();
        assert_eq!(chunk.at(IVec3::new(4, 1, 1)), block("slab(stone)"));
        assert_eq!(chunk.at(IVec3::new(5, 1, 1)), block("tuft"));
    }

    /// Plants take up no room, so water flows into them as it would into
    /// air, however shallow: a tenth of a block beside each plant spreads
    /// into its voxel, and the plant stays.
    #[test]
    fn shallow_water_flows_into_plants() {
        let mut app = app();
        let plants = [
            "tuft",
            "daisy",
            "tulip",
            "bluebell",
            "fern",
            "mushroom",
            "dead_bush",
        ];
        // A sealed trench along X at y 1 for each plant, two voxels long:
        // the water, then the plant.
        let mut chunk = Chunk::filled(block("stone"));
        for (i, plant) in plants.iter().enumerate() {
            let z = 1 + 2 * i;
            chunk.set(1, 1, z, BlockState::AIR);
            chunk.set(2, 1, z, block(plant));
            chunk.start_fluid_at(
                IVec3::new(1, 1, z as i32),
                VoxelFluid::of(block("water"), FULL_FLUID / 10),
                FULL_FLUID,
            );
        }
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        run(&mut app, 4.0);
        let entity = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(IVec3::ZERO));
        let chunk = app.world().get::<Chunk>(entity.unwrap()).unwrap();
        for (i, plant) in plants.iter().enumerate() {
            let at = IVec3::new(2, 1, 1 + 2 * i as i32);
            assert!(chunk.fluid_amount_at(at) > 0, "{plant} took no water");
            assert_eq!(chunk.at(at), block(plant), "{plant} stays");
        }
    }

    /// A sealed pond of water, `size` wide and `depth` deep, full, in a
    /// chunk of stone, with `air` blocks of air above it inside its rim.
    fn pond(size: i32, depth: i32, air: i32) -> Chunk {
        let mut chunk = Chunk::filled(block("stone"));
        for x in 1..=size {
            for z in 1..=size {
                for y in 1..=depth {
                    chunk.set_to_fluid(IVec3::new(x, y, z), block("water"));
                }
                for y in depth + 1..=depth + air {
                    chunk.set_at(IVec3::new(x, y, z), BlockState::AIR);
                }
            }
        }
        chunk
    }

    /// A cut breached from a sea bigger than a region fills from it, and
    /// the sea keeps what it gave: the water in the world and the sea's
    /// balance together never change. A sea made short of its brim fills
    /// it no further than it stands itself.
    #[test]
    fn the_sea_keeps_what_a_cut_draws_from_it() {
        a_cut_draws_from_the_sea_of("fixture:home");
        a_cut_draws_from_the_sea_of("fixture:pools");
    }

    fn a_cut_draws_from_the_sea_of(planet: &str) {
        let mut app = app();
        let mut content = fixture().clone();
        content.set_planet(planet).unwrap();
        let fill = content.planet().unwrap().sea.fill;
        app.insert_resource(content);
        // The fixture's sea stands at y 12: a sea 130 across and 2 deep on
        // a stone bed at y 9, and east of it a dry cut 10 by 10, breached.
        let water = |p: IVec3| p.y >= 10 && p.y <= 11 && p.x < 130 && p.z < 130;
        let air = |p: IVec3| {
            let sea = p.x < 130 && p.z < 130;
            let cut = (130..=140).contains(&p.x) && (60..70).contains(&p.z) && p.y <= 11;
            p.y >= 10 && (sea || cut)
        };
        for cx in 0..9 {
            for cz in 0..9 {
                let origin = IVec3::new(cx * 16, 0, cz * 16);
                let mut chunk = Chunk::filled(block("stone"));
                for x in 0..16 {
                    for y in 0..16 {
                        for z in 0..16 {
                            let (local, pos) = (IVec3::new(x, y, z), origin + IVec3::new(x, y, z));
                            if water(pos) {
                                chunk.set_to_fluid(local, block("water"));
                                if pos.y == 11 {
                                    let water = VoxelFluid::of(block("water"), fill);
                                    chunk.start_fluid_at(local, water, FULL_FLUID);
                                }
                            } else if air(pos) {
                                chunk.set_at(local, BlockState::AIR);
                            }
                        }
                    }
                }
                insert_chunk(&mut app, IVec3::new(cx, 0, cz), chunk);
            }
        }
        let total = |app: &mut App| -> i64 {
            app.world_mut()
                .query::<&Chunk>()
                .iter(app.world())
                .flat_map(|chunk| chunk.fluids().map(|(_, fluid)| fluid.amount as i64))
                .sum()
        };
        let before = total(&mut app);
        run(&mut app, 10.0);
        let balance = app.world().resource::<SeaBalance>().0;
        assert_eq!(total(&mut app) + balance, before, "kept, by the sea");
        let cut: u32 = (131..=140)
            .flat_map(|x| (60..70).flat_map(move |z| [IVec3::new(x, 10, z), IVec3::new(x, 11, z)]))
            .map(|pos| amount(&app, pos) as u32)
            .sum();
        let full = 100 * (FULL_FLUID + fill) as u32;
        assert!(
            (full * 9 / 10..=full).contains(&cut),
            "the cut fills: {cut}"
        );
        for z in (5..125).step_by(10) {
            let level = amount(&app, IVec3::new(20, 11, z));
            assert!(
                level.abs_diff(fill) <= 5,
                "the sea at {z}: {level} of {fill}"
            );
        }
        assert!(balance < 0, "the sea gave: {balance}");
    }

    /// A still sea loads with nothing woken, and in as few frames short of
    /// its brim as full. A dip in it wakes as little of either.
    #[test]
    fn a_still_sea_loads_asleep_however_full() {
        let across = 9;
        let load = |fill: Option<u16>, dip: bool| {
            let mut app = app();
            let mut content = fixture().clone();
            content.set_planet("fixture:pools").unwrap();
            for planet in &mut content.planets {
                planet.sea.fill = fill.unwrap_or(planet.sea.fill);
            }
            let sea = content.planet().unwrap().sea;
            app.insert_resource(content);
            for cx in 0..across {
                for cz in 0..across {
                    let mut chunk = Chunk::filled(block("stone"));
                    for x in 0..16 {
                        for z in 0..16 {
                            for y in 10..16 {
                                chunk.set_at(IVec3::new(x, y, z), BlockState::AIR);
                            }
                            chunk.fill_fluid_at(IVec3::new(x, 10, z), sea.fluid);
                            let middle = (cx, cz, x, z) == (4, 4, 8, 8);
                            let amount = sea.fill - (dip && middle) as u16;
                            let water = VoxelFluid::of(sea.fluid, amount);
                            chunk.start_fluid_at(IVec3::new(x, 11, z), water, FULL_FLUID);
                        }
                    }
                    insert_chunk(&mut app, IVec3::new(cx, 0, cz), chunk);
                }
            }
            let mut frames = 0;
            while frames == 0 || !app.world().resource::<LoadedToWake>().0.is_empty() {
                app.update();
                frames += 1;
            }
            let active = app.world().resource::<FluidSim>().sim.active();
            (frames, active)
        };
        let full = load(Some(FULL_FLUID), false);
        assert_eq!(full.1, 0);
        assert_eq!(load(None, false), full, "frames, and cells awake");
        let (full, short) = (load(Some(FULL_FLUID), true).1, load(None, true).1);
        assert!(full < 10 && short < 10, "{full} and {short} cells awake");
    }

    /// Only the still surface of the sea, at the height it's made at, is
    /// told by its neighbours: not beside a lower or higher cell of it, a
    /// drop or open air, on or under anything it may fall or flow into, nor
    /// at another height. What it says is still, flow says so too.
    #[test]
    fn the_sea_is_at_rest_only_between_more_of_it() {
        use flow::tests::{Grid, LAVA, WATER, fluids};
        let sea = Some(flow::pool::SeaLevel {
            fluid: WATER,
            base: 1875,
            surface: 1875,
        });
        let at = IVec3::new(4, 1, 4);
        let water = |amount| Cell::Fluid(WATER, amount, FULL_FLUID);
        let lake = || {
            let mut grid = Grid::default();
            grid.open(IVec3::ZERO, IVec3::new(8, 2, 8));
            for x in 0..9 {
                for z in 0..9 {
                    grid.set(IVec3::new(x, 0, z), water(FULL_FLUID));
                    grid.set(IVec3::new(x, 1, z), water(875));
                }
            }
            grid
        };
        let fluid = fluids(WATER).unwrap();
        let rests = |grid: &Grid, pos| {
            let rests = sea_at_rest(grid, sea, fluid, pos);
            let mut plan = flow::Plan::with_sea(sea);
            assert!(
                !rests || !flow::might_move(grid, fluid, pos, &mut plan),
                "{pos}"
            );
            rests
        };
        let still = lake();
        assert!(rests(&still, at) && rests(&still, IVec3::new(0, 1, 0)));
        assert!(!rests(&still, at - IVec3::Y), "not under its surface");
        assert!(!sea_at_rest(&still, None, fluid, at));
        for (offset, cell) in [
            (IVec3::X, water(870)),
            (IVec3::NEG_X, water(FULL_FLUID)),
            (IVec3::Z, Cell::OPEN),
            (IVec3::NEG_Z, Cell::Fluid(LAVA, 875, FULL_FLUID)),
            (IVec3::NEG_Z, Cell::Fluid(WATER, 875, 900)),
            (IVec3::NEG_Y, water(900)),
            (IVec3::NEG_Y, Cell::OPEN),
            (IVec3::Y, water(10)),
            (IVec3::new(1, 1, 0), water(10)),
            (IVec3::ZERO, water(874)),
        ] {
            let mut grid = lake();
            grid.set(at + offset, cell);
            assert!(!rests(&grid, at), "{cell:?} at {offset}");
        }
        // Nor in a sea whose surface is a film, which looks further.
        let film = fluid.film - 1;
        let level = (FULL_FLUID + film) as i64;
        let mut shallow = lake();
        for x in 0..9 {
            for z in 0..9 {
                shallow.set(IVec3::new(x, 1, z), water(film));
            }
        }
        let sea = Some(flow::pool::SeaLevel {
            fluid: WATER,
            base: level,
            surface: level,
        });
        assert!(!sea_at_rest(&shallow, sea, fluid, at));
    }

    /// Places `state` at each of `at` in one frame, as an edit.
    fn place(app: &mut App, at: Vec<IVec3>, state: BlockState) {
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                for &pos in &at {
                    voxels.set(pos, state);
                }
            })
            .unwrap();
    }

    fn total(app: &App, size: i32, height: i32) -> u32 {
        let mut total = 0;
        for x in 1..=size {
            for z in 1..=size {
                for y in 1..=height {
                    total += amount(app, IVec3::new(x, y, z)) as u32;
                }
            }
        }
        total
    }

    /// A bucket poured onto a full pond shows no patch: it spreads over
    /// the pond a few units a column, and what lies on the pond's water is
    /// drawn as its surface, so you swim at the pond's top there too. The
    /// same poured on dry ground still shows.
    #[test]
    fn water_poured_on_a_pond_shows_no_patch() {
        let mut app = app();
        let mut chunk = pond(8, 2, 3);
        // A dry floor beside the pond, walled off from it.
        for x in 1..=8 {
            chunk.set_at(IVec3::new(x, 3, 11), BlockState::AIR);
        }
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        run(&mut app, 0.5);
        let water = block("water");
        let pour = |app: &mut App, pos: IVec3| {
            app.world_mut()
                .run_system_once(move |mut voxels: Voxels| voxels.pour(pos, water, FULL_FLUID))
                .unwrap();
        };
        pour(&mut app, IVec3::new(4, 3, 4));
        pour(&mut app, IVec3::new(4, 3, 11));
        run(&mut app, 8.0);
        let step_at = |app: &App, pos: IVec3| {
            let entity = app
                .world()
                .resource::<ChunkMap>()
                .get(ChunkCoord(IVec3::ZERO))
                .unwrap();
            app.world().get::<Chunk>(entity).unwrap().fluid_step_at(pos)
        };
        let over_pond: Vec<IVec3> = (1..=8)
            .flat_map(|x| (1..=8).map(move |z| IVec3::new(x, 3, z)))
            .collect();
        assert!(
            over_pond.iter().any(|&pos| amount(&app, pos) > 0),
            "it spread over the pond"
        );
        let drawn: Vec<(IVec3, u16)> = over_pond
            .iter()
            .map(|&pos| (pos, step_at(&app, pos)))
            .filter(|&(_, step)| step > 0)
            .collect();
        assert!(drawn.is_empty(), "drawn over the pond: {drawn:?}");
        let surface = app
            .world_mut()
            .run_system_once(|fluids: FluidView| fluids.fluid_at(Vec3::new(4.5, 3.05, 4.5)))
            .unwrap();
        assert_eq!(surface, None, "above the pond's top is out of the water");
        let puddle = (1..=8)
            .filter(|&x| step_at(&app, IVec3::new(x, 3, 11)) > 0)
            .count();
        assert!(puddle > 0, "the puddle on the floor shows");
    }

    /// A block placed into a pond's surface pushes the water it takes the
    /// place of up onto the surface, and it spreads over the pond, raising
    /// it: none is lost. A slab placed there pushes only the half it takes.
    #[test]
    fn a_block_in_a_ponds_surface_raises_it() {
        let mut app = app();
        app.add_systems(Update, displacing().before(wake_around_edits));
        insert_chunk(&mut app, IVec3::ZERO, pond(6, 2, 3));
        run(&mut app, 0.5);
        let before = total(&app, 6, 5);
        assert_eq!(before, 72_000);
        place(&mut app, vec![IVec3::new(3, 2, 3)], block("stone"));
        place(&mut app, vec![IVec3::new(5, 2, 5)], block("slab(stone)"));
        run(&mut app, 8.0);
        let stats = app.world().resource::<FluidStats>().clone();
        assert_eq!((stats.pushed_aside, stats.deleted), (1500, 0));
        assert_eq!(total(&app, 6, 5), before, "none lost");
        // Spread over the pond: a thin layer above the old surface, over
        // many more voxels than the two it came up into.
        let spread = (1..=6)
            .flat_map(|x| (1..=6).map(move |z| IVec3::new(x, 3, z)))
            .filter(|&pos| amount(&app, pos) > 0)
            .count();
        assert!(spread > 10, "{spread}");
        assert_eq!(stats.active, 0, "settled");
    }

    /// A stair in a pond turned into a corner (by a stair set beside it)
    /// has less room for water: what no longer fits is pushed aside, as a
    /// block placed there would push it, and none is lost.
    #[test]
    fn a_stair_turning_a_corner_in_a_pond_pushes_its_water_aside() {
        let mut app = app();
        app.add_systems(Update, displacing().before(wake_around_edits));
        let mut chunk = pond(6, 2, 3);
        let water = VoxelFluid::of(block("water"), 500);
        for x in 1..=6 {
            for z in 1..=6 {
                chunk.set_fluid_at(IVec3::new(x, 2, z), water, FULL_FLUID);
            }
        }
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        run(&mut app, 0.5);
        let stair =
            |shape: &str| block_with("stairs(planks)", &[("facing", "north"), ("shape", shape)]);
        let at = IVec3::new(3, 1, 3);
        place(&mut app, vec![at], stair("straight"));
        run(&mut app, 4.0);
        let before = total(&app, 6, 5);
        let room = |shape| fixture().state(stair(shape)).fluid_room;
        assert!(room("inner_left") < room("straight"));
        assert_eq!(amount(&app, at), room("straight"), "full of water");
        let placed = app.world().resource::<FluidStats>().clone();
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| voxels.update(at, stair("inner_left")))
            .unwrap();
        assert_eq!(amount(&app, at), room("inner_left"), "what fits stays");
        run(&mut app, 8.0);
        let stats = app.world().resource::<FluidStats>().clone();
        let over = (room("straight") - room("inner_left")) as u64;
        assert_eq!(stats.deleted, placed.deleted, "none deleted");
        assert_eq!(stats.pushed_aside - placed.pushed_aside, over);
        assert_eq!(total(&app, 6, 5), before, "none lost");
    }

    /// A block dropped into a pond whose top layer isn't full pushes its
    /// water sideways through the pond, raising that layer, rather than up
    /// onto it: nothing stands above the old surface, and none is lost.
    #[test]
    fn a_block_in_a_pond_that_isnt_full_raises_it_sideways() {
        let mut app = app();
        app.add_systems(Update, displacing().before(wake_around_edits));
        let mut chunk = pond(6, 2, 3);
        let water = VoxelFluid::of(block("water"), 400);
        for x in 1..=6 {
            for z in 1..=6 {
                chunk.set_fluid_at(IVec3::new(x, 2, z), water, FULL_FLUID);
            }
        }
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        run(&mut app, 0.5);
        let before = total(&app, 6, 5);
        place(&mut app, vec![IVec3::new(3, 2, 3)], block("stone"));
        run(&mut app, 4.0);
        let stats = app.world().resource::<FluidStats>().clone();
        assert_eq!((stats.pushed_aside, stats.deleted), (400, 0));
        assert_eq!(total(&app, 6, 5), before, "none lost");
        let above: u32 = (1..=6)
            .flat_map(|x| (1..=6).map(move |z| IVec3::new(x, 3, z)))
            .map(|pos| amount(&app, pos) as u32)
            .sum();
        assert_eq!(above, 0, "nothing piled on top");
    }

    /// How much water is in the voxels of a pond `size` across at height
    /// `y`.
    fn layer(app: &App, size: i32, y: i32) -> u32 {
        (1..=size)
            .flat_map(|x| (1..=size).map(move |z| IVec3::new(x, y, z)))
            .map(|pos| amount(app, pos) as u32)
            .sum()
    }

    /// A block placed deep in a full pond pushes its water up the stack it
    /// was in, raising the pond's surface by what it took, spread over the
    /// pond: none is deleted or lost (#177).
    #[test]
    fn a_block_deep_in_a_pond_raises_its_surface() {
        let mut app = app();
        app.add_systems(Update, displacing().before(wake_around_edits));
        insert_chunk(&mut app, IVec3::ZERO, pond(6, 4, 3));
        run(&mut app, 0.5);
        let before = total(&app, 6, 7);
        place(&mut app, vec![IVec3::new(3, 1, 3)], block("stone"));
        run(&mut app, 8.0);
        let stats = app.world().resource::<FluidStats>().clone();
        assert_eq!((stats.pushed_aside, stats.deleted), (1000, 0));
        assert_eq!(total(&app, 6, 7), before, "none lost");
        assert_eq!(layer(&app, 6, 5), 1000, "the surface rose by the block");
        let spread = (1..=6)
            .flat_map(|x| (1..=6).map(move |z| IVec3::new(x, 5, z)))
            .filter(|&pos| amount(&app, pos) > 0)
            .count();
        assert!(spread > 20, "spread over the pond: {spread}");
        assert_eq!(stats.active, 0, "settled");
    }

    /// A pillar built up from a pond's floor, a block a frame or all at
    /// once, raises the pond by every block: none of its water is deleted.
    #[test]
    fn a_pillar_up_from_a_ponds_floor_raises_it() {
        // (A block a frame, or at once, up to the surface or out of it,
        // and three wide, whose inner column is walled in by the rest.)
        for (at_once, top, wide) in [
            (false, 5, 1),
            (false, 7, 1),
            (true, 5, 1),
            (true, 7, 1),
            (true, 7, 3),
        ] {
            let mut app = app();
            app.add_systems(Update, displacing().before(wake_around_edits));
            insert_chunk(&mut app, IVec3::ZERO, pond(8, 5, 4));
            run(&mut app, 0.5);
            let before = total(&app, 8, 9);
            let pillar: Vec<IVec3> = (1..=top)
                .flat_map(|y| {
                    (0..wide)
                        .flat_map(move |dx| (0..wide).map(move |dz| IVec3::new(3 + dx, y, 3 + dz)))
                })
                .collect();
            if at_once {
                place(&mut app, pillar, block("stone"));
            } else {
                for pos in pillar {
                    place(&mut app, vec![pos], block("stone"));
                    app.update();
                }
            }
            run(&mut app, 8.0);
            let stats = app.world().resource::<FluidStats>().clone();
            // (A block placed into the mound the last one raised, before
            // it spread, pushes that too.)
            let took = 5000 * (wide * wide) as u32;
            assert_eq!(stats.deleted, 0, "{at_once} {top} {wide}");
            assert!(stats.pushed_aside >= took as u64, "{at_once} {top} {wide}");
            assert_eq!(total(&app, 8, 9), before, "none lost");
            let risen: u32 = (6..=9).map(|y| layer(&app, 8, y)).sum();
            assert_eq!(risen, took, "the pond rose by the pillar");
        }
    }

    /// A block placed in a sealed, flooded room has nowhere for its water:
    /// it's deleted, never pushed out through the roof, even with the roof
    /// above it changed the same frame, or a column of blocks set at once
    /// from the floor up through the roof.
    #[test]
    fn a_sealed_rooms_water_never_climbs_through_its_roof() {
        let column = |top: i32| (1..=top).map(|y| IVec3::new(3, y, 3)).collect::<Vec<_>>();
        for case in ["roof changed", "column through"] {
            let mut app = app();
            app.add_systems(Update, displacing().before(wake_around_edits));
            // Flooded 4 deep, a roof at 5, open air over it.
            let mut chunk = pond(6, 4, 0);
            for x in 1..=6 {
                for z in 1..=6 {
                    for y in 6..=9 {
                        chunk.set_at(IVec3::new(x, y, z), BlockState::AIR);
                    }
                }
            }
            insert_chunk(&mut app, IVec3::ZERO, chunk);
            run(&mut app, 0.5);
            if case == "roof changed" {
                place(&mut app, vec![IVec3::new(3, 1, 3)], block("stone"));
                place(&mut app, vec![IVec3::new(3, 5, 3)], block("cobblestone"));
            } else {
                place(&mut app, column(7), block("glass"));
            }
            run(&mut app, 4.0);
            let above: u32 = (6..=9).map(|y| layer(&app, 6, y)).sum();
            let stats = app.world().resource::<FluidStats>().clone();
            assert_eq!(above, 0, "{case}: none above the roof");
            assert_eq!(stats.pushed_aside, 0, "{case}");
        }
    }

    /// Mining a block under water opens room the pond fills from its
    /// volume, lowering its surface, and none is made or lost.
    #[test]
    fn mining_under_water_lowers_the_surface() {
        let mut app = app();
        app.add_systems(Update, displacing().before(wake_around_edits));
        let mut chunk = pond(6, 4, 3);
        let water = VoxelFluid::of(block("water"), 600);
        for x in 1..=6 {
            for z in 1..=6 {
                chunk.set_fluid_at(IVec3::new(x, 5, z), water, FULL_FLUID);
                chunk.set_at(IVec3::new(x, 5, z), BlockState::AIR);
            }
        }
        // A block in its bed.
        chunk.set_at(IVec3::new(3, 0, 3), BlockState::AIR);
        chunk.set_at(IVec3::new(3, 0, 3), block("stone"));
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        run(&mut app, 0.5);
        let before = total(&app, 6, 7);
        let surface = layer(&app, 6, 5);
        assert_eq!(surface, 36 * 600);
        // Dug out of the bed: a hole below the pond.
        place(&mut app, vec![IVec3::new(3, 0, 3)], BlockState::AIR);
        run(&mut app, 8.0);
        let hole = amount(&app, IVec3::new(3, 0, 3));
        assert_eq!(hole, FULL_FLUID, "filled");
        assert_eq!(total(&app, 6, 7) + hole as u32, before, "none lost");
        assert_eq!(layer(&app, 6, 5), surface - 1000, "the surface fell by it");
        assert_eq!(app.world().resource::<FluidStats>().active, 0, "settled");
    }

    /// A block placed where nothing around has room for the fluid it takes
    /// the place of (deep in a full, sealed pond) deletes it and counts it.
    /// Placing many at once, they wake only the fluid around each, never
    /// the whole pond, however big it is.
    #[test]
    fn blocks_deep_in_a_full_pond_delete_and_wake_little() {
        let mut app = app();
        app.add_systems(Update, displacing().before(wake_around_edits));
        insert_chunk(&mut app, IVec3::ZERO, pond(14, 14, 0));
        run(&mut app, 0.5);
        assert_eq!(app.world().resource::<FluidStats>().active, 0);
        let cube: Vec<IVec3> = (6..9)
            .flat_map(|x| (6..9).flat_map(move |y| (6..9).map(move |z| IVec3::new(x, y, z))))
            .collect();
        let placed = cube.len() as u64;
        place(&mut app, cube, block("stone"));
        app.update();
        let woken = app.world().resource::<FluidSim>().sim.active();
        assert!(woken < 300, "{woken} woken by {placed} blocks");
        run(&mut app, 2.0);
        let stats = app.world().resource::<FluidStats>().clone();
        assert_eq!((stats.pushed_aside, stats.deleted), (0, placed * 1000));
        assert!(stats.stepped < 1000, "{} stepped", stats.stepped);
        assert_eq!(total(&app, 14, 14), (14 * 14 * 14 - placed as u32) * 1000);
    }

    /// Blocks placed across a wide, full pond's surface push their water
    /// up, and wake only the fluid around each block and where its water
    /// went, not the pond.
    #[test]
    fn pushing_aside_wakes_little() {
        let mut app = app();
        app.add_systems(Update, displacing().before(wake_around_edits));
        insert_chunk(&mut app, IVec3::ZERO, pond(14, 13, 2));
        run(&mut app, 0.5);
        let row: Vec<IVec3> = (1..=14).map(|x| IVec3::new(x, 13, 7)).collect();
        place(&mut app, row, block("stone"));
        // The edit's frame, then the fixed tick that pushes the water.
        app.update();
        app.update();
        let stats = app.world().resource::<FluidStats>().clone();
        assert_eq!((stats.pushed_aside, stats.deleted), (14_000, 0));
        let woken = app.world().resource::<FluidSim>().sim.active();
        assert!(woken < 600, "{woken} woken in a pond of {}", 14 * 14 * 13);
    }

    /// Water falling and spreading across chunk borders keeps all of itself.
    #[test]
    fn falling_and_spreading_across_chunks_loses_nothing() {
        let mut app = app();
        // Eight chunks around the origin: a floor at y -8, open above.
        for x in -1..=0 {
            for y in -1..=0 {
                for z in -1..=0 {
                    let mut chunk = Chunk::default();
                    if y == -1 {
                        for i in 0..16 {
                            for k in 0..16 {
                                for j in 0..8 {
                                    chunk.set(i, j, k, block("stone"));
                                }
                            }
                        }
                    }
                    insert_chunk(&mut app, IVec3::new(x, y, z), chunk);
                }
            }
        }
        // A tower of water on the corner where all eight meet.
        let mut poured = 0;
        for y in 0..6 {
            for (x, z) in [(-1, -1), (0, 0), (-1, 0), (0, -1)] {
                let pos = IVec3::new(x, y, z);
                app.world_mut()
                    .run_system_once(move |mut voxels: Voxels| {
                        voxels.set(pos, block("water"));
                    })
                    .unwrap();
                poured += FULL_FLUID as u32;
            }
        }
        run(&mut app, 4.0);
        let mut total = 0;
        for x in -16..16 {
            for y in -8..16 {
                for z in -16..16 {
                    total += amount(&app, IVec3::new(x, y, z)) as u32;
                }
            }
        }
        assert_eq!(total, poured);
        for corner in [
            IVec3::new(-3, -8, -3),
            IVec3::new(2, -8, 2),
            IVec3::new(-3, -8, 2),
        ] {
            assert!(
                amount(&app, corner) > 0,
                "it spread into each chunk: {corner}"
            );
        }
    }

    /// Flow steps at most `cells_per_tick` voxels a tick, however many
    /// are active (counting what working out a stack's links looks at,
    /// so a tick's last visit can go over by that).
    #[test]
    fn flow_keeps_to_its_budget() {
        let mut app = app();
        app.insert_resource(FluidSettings {
            cells_per_tick: 7,
            ..default()
        });
        let mut chunk = Chunk::default();
        for x in 0..16 {
            for z in 0..16 {
                chunk.set(x, 0, z, block("stone"));
            }
        }
        for x in 4..12 {
            chunk.set_to_fluid(IVec3::new(x, 3, 8), block("water"));
        }
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        run(&mut app, 2.0);
        let stats = app.world().resource::<FluidStats>();
        assert!(stats.stepped > 0);
        // A visit planning a stack's links counts what it looked at, so a
        // tick goes over by its last visit's planning, but not by much.
        assert!(
            (8..7 + 32).contains(&stats.most_in_a_tick),
            "{}",
            stats.most_in_a_tick
        );
    }

    /// Fluid that a block or another fluid takes the place of is passed to
    /// `fluid_displaced`, and deleted and counted where nothing it can
    /// reach has room for it (here, a trench of water sealed in stone);
    /// fluid emptied to air or topped up isn't.
    #[test]
    fn fluid_replaced_by_anything_else_is_displaced() {
        let mut app = app();
        app.add_systems(Update, displacing().before(wake_around_edits));
        let mut chunk = Chunk::filled(block("stone"));
        for x in 0..4 {
            chunk.set_to_fluid(IVec3::new(x, 1, 1), block("water"));
        }
        chunk.set_fluid_at(
            IVec3::new(3, 1, 1),
            VoxelFluid::of(block("water"), 300),
            FULL_FLUID,
        );
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        // How much was there before each edit, and how much it displaced.
        let set = |app: &mut App, x: i32, state: BlockState| {
            let pos = IVec3::new(x, 1, 1);
            let displaced = |app: &App| {
                let stats = app.world().resource::<FluidStats>();
                stats.pushed_aside + stats.deleted
            };
            let (before, was) = (amount(app, pos), displaced(app));
            app.world_mut()
                .run_system_once(move |mut voxels: Voxels| {
                    voxels.set(pos, state);
                })
                .unwrap();
            run(app, 0.1);
            (before as u64, displaced(app) - was)
        };
        let (before, displaced) = set(&mut app, 0, block("stone"));
        assert_eq!((before, displaced), (1000, 1000));
        // Along the trench to its part-full end, through the water: what
        // that had room for went there, and the rest had nowhere to go.
        let deleted = app.world().resource::<FluidStats>().deleted;
        assert_eq!(deleted, 300, "the end had room for 700");
        let (before, displaced) = set(&mut app, 1, block("lava"));
        assert!(before > 0);
        assert_eq!(displaced, before, "the lava took the water's place");
        assert_eq!(set(&mut app, 2, BlockState::AIR).1, 0, "emptied");
        assert_eq!(set(&mut app, 3, block("water")).1, 0, "topped up");
    }

    /// Swimming and the fog find the surface where it's drawn: sloping
    /// from a full voxel down to a quarter-full one beside it, and full
    /// height beside a falling column.
    #[test]
    fn the_surface_you_swim_at_slopes_as_drawn() {
        let mut app = app();
        // A channel along X in stone: full water, a quarter, then air,
        // with air above them all.
        let mut chunk = Chunk::filled(block("stone"));
        let (full, quarter) = (IVec3::new(4, 4, 4), IVec3::new(5, 4, 4));
        for x in 4..7 {
            for y in 4..7 {
                chunk.set_at(IVec3::new(x, y, 4), BlockState::AIR);
            }
        }
        chunk.set_to_fluid(full, block("water"));
        chunk.set_to_fluid(quarter, block("water"));
        let water = VoxelFluid::of(block("water"), FULL_FLUID / 4);
        chunk.set_fluid_at(quarter, water, FULL_FLUID);
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        let at = |app: &mut App, point: Vec3| {
            app.world_mut()
                .run_system_once(move |fluids: FluidView| fluids.fluid_at(point))
                .unwrap()
        };
        let water = Some(block("water"));
        let q = quarter.as_vec3();
        // Beside the full voxel the quarter's surface is 0.625 high; at its
        // far side, 0.25.
        assert_eq!(at(&mut app, q + Vec3::new(0.02, 0.6, 0.5)), water);
        assert_eq!(at(&mut app, q + Vec3::new(0.98, 0.3, 0.5)), None);
        assert_eq!(at(&mut app, q + Vec3::new(0.98, 0.2, 0.5)), water);
        let top = app
            .world_mut()
            .run_system_once(move |fluids: FluidView| fluids.surface(quarter).unwrap().1)
            .unwrap();
        assert_eq!(top.corner(0, 0), 0.625);
        assert_eq!(top.corner(1, 1), 0.25);
        // Swimming measures the same slope: how much of a block-high body
        // standing on the floor is under water.
        let depth = |app: &mut App, x: f64| {
            app.world_mut()
                .run_system_once(move |fluids: FluidView| {
                    fluids.immersion(x, 4.5, 4.0, 5.0).map(|(_, depth)| depth)
                })
                .unwrap()
                .unwrap()
        };
        assert!((depth(&mut app, 5.02) - (0.625 - 0.375 * 0.02)).abs() < 1e-4);
        assert!((depth(&mut app, 5.98) - (0.625 - 0.375 * 0.98)).abs() < 1e-4);

        // Water falling into the quarter's other side raises that edge to
        // a full block.
        let (beside, above) = (IVec3::new(6, 4, 4), IVec3::new(6, 5, 4));
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                voxels.set(beside, block("water"));
                voxels.set(above, block("water"));
            })
            .unwrap();
        let top = app
            .world_mut()
            .run_system_once(move |fluids: FluidView| fluids.surface(quarter).unwrap().1)
            .unwrap();
        assert_eq!(top.corner(1, 0), 1.0);
        assert_eq!(at(&mut app, q + Vec3::new(0.98, 0.9, 0.5)), water);
    }

    /// A column of water reaching down from a chunk that's already loaded
    /// into one that loads later, with a dry tunnel off it there: the
    /// column's cells beside the tunnel wake, and water runs into it.
    #[test]
    fn a_column_from_the_chunk_above_flows_out_of_a_breach_below() {
        let mut app = app();
        let mut upper = Chunk::filled(block("stone"));
        for y in 0..4 {
            upper.set(8, y, 8, BlockState::AIR);
            upper.set_to_fluid(IVec3::new(8, y as i32, 8), block("water"));
        }
        insert_chunk(&mut app, IVec3::Y, upper);
        run(&mut app, 1.0);
        assert_eq!(app.world().resource::<FluidStats>().active, 0, "settled");
        let mut lower = Chunk::filled(block("stone"));
        for y in 10..16 {
            lower.set(8, y, 8, BlockState::AIR);
            lower.set_to_fluid(IVec3::new(8, y as i32, 8), block("water"));
        }
        for x in 9..15 {
            lower.set(x, 10, 8, BlockState::AIR);
        }
        insert_chunk(&mut app, IVec3::ZERO, lower);
        run(&mut app, 3.0);
        let tunnel: u32 = (9..15)
            .map(|x| amount(&app, IVec3::new(x, 10, 8)) as u32)
            .sum();
        assert!(tunnel > 0, "nothing flowed into the tunnel");
    }

    /// Chunks that load are woken as far as the budget goes a frame, at
    /// least one, nearest a player first; the rest the frames after.
    #[test]
    fn loaded_chunks_wake_over_frames_nearest_first() {
        let mut app = chunk_app(fixture().clone(), Duration::from_millis(50));
        app.insert_resource(FluidSettings {
            wake_looks_per_frame: 1,
            ..default()
        })
        .init_resource::<FluidSim>()
        .init_resource::<SeaBalance>()
        .init_resource::<LoadedToWake>()
        .add_systems(Update, (note_loaded_chunks, wake_loaded_chunks).chain());
        app.world_mut().spawn((
            defaria_core::player::Player::default(),
            Transform::from_xyz(40.0, 8.0, 8.0),
        ));
        // Water over a hole in each, which falls.
        for x in 0..3 {
            let mut chunk = Chunk::filled(block("stone"));
            chunk.set(5, 4, 5, BlockState::AIR);
            chunk.set_to_fluid(IVec3::new(5, 5, 5), block("water"));
            insert_chunk(&mut app, IVec3::new(x, 0, 0), chunk);
        }
        let woken = |app: &App| -> Vec<i32> {
            let sim = &app.world().resource::<FluidSim>().sim;
            let mut chunks: Vec<i32> = (sim.active_cells().iter())
                .map(|&pos| ChunkCoord::split(pos).0.0.x)
                .collect();
            chunks.sort();
            chunks
        };
        app.update();
        assert_eq!(woken(&app), [2]);
        app.update();
        assert_eq!(woken(&app), [1, 2]);
        app.update();
        assert_eq!(woken(&app), [0, 1, 2]);
    }

    /// A chunk unloaded while it waits to be woken is passed over, and
    /// loaded again it's woken, once.
    #[test]
    fn a_chunk_reloaded_while_it_waits_is_woken() {
        let mut app = chunk_app(fixture().clone(), Duration::from_millis(50));
        app.insert_resource(FluidSettings {
            wake_looks_per_frame: 1,
            ..default()
        })
        .init_resource::<FluidSim>()
        .init_resource::<SeaBalance>()
        .init_resource::<LoadedToWake>()
        .add_systems(Update, (note_loaded_chunks, wake_loaded_chunks).chain());
        let falling = || {
            let mut chunk = Chunk::filled(block("stone"));
            chunk.set(5, 4, 5, BlockState::AIR);
            chunk.set_to_fluid(IVec3::new(5, 5, 5), block("water"));
            chunk
        };
        for x in 0..3 {
            insert_chunk(&mut app, IVec3::new(x, 0, 0), falling());
        }
        app.update();
        // One was woken; take one that waits away, and put it back.
        let woken = app.world().resource::<FluidSim>().sim.active_cells();
        assert_eq!(woken.len(), 1);
        let gone = if ChunkCoord::split(woken[0]).0.0.x == 1 {
            2
        } else {
            1
        };
        let coord = ChunkCoord(IVec3::new(gone, 0, 0));
        let entity = app
            .world_mut()
            .resource_mut::<ChunkMap>()
            .remove(coord)
            .unwrap();
        app.world_mut().despawn(entity);
        app.update();
        insert_chunk(&mut app, coord.0, falling());
        for _ in 0..4 {
            app.update();
        }
        let mut woken: Vec<i32> = (app.world().resource::<FluidSim>().sim.active_cells())
            .iter()
            .map(|&pos| ChunkCoord::split(pos).0.0.x)
            .collect();
        woken.sort();
        assert_eq!(woken, [0, 1, 2]);
        assert!(app.world().resource::<LoadedToWake>().0.is_empty());
    }

    /// The chunks marked changed this frame, by x.
    #[derive(Resource, Default)]
    struct Marked(Vec<i32>);

    fn record_marked(chunks: Query<&ChunkCoord, Changed<Chunk>>, mut marked: ResMut<Marked>) {
        marked.0 = chunks.iter().map(|coord| coord.0.x).collect();
        marked.0.sort();
    }

    /// Chunks flow drew differently are marked changed (to be remeshed
    /// and sent) at most the budget a frame, nearest a player first, each
    /// at most once an interval; the rest wait, and unloaded ones are
    /// dropped (#259).
    #[test]
    fn flowed_chunks_are_redrawn_within_a_budget() {
        let mut app = chunk_app(fixture().clone(), Duration::from_millis(20));
        app.insert_resource(FluidSettings {
            redraws_per_frame: 2,
            redraw_interval: 0.1,
            ..default()
        })
        .init_resource::<FluidStats>()
        .init_resource::<defaria_core::world::FlowRedraws>()
        .init_resource::<RedrawTimes>()
        .init_resource::<Marked>()
        .add_systems(Update, (redraw_flowed_chunks, record_marked).chain());
        app.world_mut().spawn((
            defaria_core::player::Player::default(),
            Transform::from_xyz(8.0, 8.0, 8.0),
        ));
        let at = IVec3::splat(8);
        for x in 0..4 {
            let mut chunk = Chunk::filled(block("stone"));
            chunk.put(at, BlockState::AIR);
            chunk.set_fluid_at(at, VoxelFluid::of(block("water"), 249), FULL_FLUID);
            insert_chunk(&mut app, IVec3::new(x, 0, 0), chunk);
        }
        app.update();
        let changed = |app: &mut App| -> Vec<i32> { app.world().resource::<Marked>().0.clone() };
        let note = |app: &mut App, xs: &[i32]| {
            let mut redraws = app
                .world_mut()
                .resource_mut::<defaria_core::world::FlowRedraws>();
            redraws
                .chunks
                .extend(xs.iter().map(|&x| ChunkCoord(IVec3::new(x, 0, 0))));
        };
        // Four filter changes within the same drawn height, and one
        // unloaded chunk. Even the filter changes wait for their turn.
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                for x in 0..4 {
                    let pos = ChunkCoord(IVec3::X * x).origin() + at;
                    assert!(voxels.flow_fluid(pos, VoxelFluid::of(block("water"), 250)));
                }
            })
            .unwrap();
        note(&mut app, &[9]);
        app.update();
        assert_eq!(changed(&mut app), [0, 1]);
        app.update();
        assert_eq!(changed(&mut app), [2, 3]);
        assert_eq!(app.world().resource::<FluidStats>().redraws_waiting, 0);
        // Noted again at once: they wait out the interval (20 ms a frame
        // here, real time included).
        note(&mut app, &[0]);
        let origin = ChunkCoord(IVec3::ZERO);
        app.world_mut()
            .resource_mut::<defaria_core::world::FlowRedraws>()
            .with_light
            .insert(origin);
        let light_pending = |app: &App| {
            app.world()
                .resource::<defaria_core::world::FlowRedraws>()
                .with_light
                .contains(&origin)
        };
        app.update();
        assert!(light_pending(&app));
        assert_eq!(changed(&mut app), Vec::<i32>::new());
        let mut frames = 1;
        while changed(&mut app).is_empty() {
            app.update();
            frames += 1;
            assert!(frames < 20, "never marked again");
        }
        assert_eq!(changed(&mut app), [0]);
        assert!(frames >= 4, "{frames} frames");
        assert!(!light_pending(&app));
        let stats = app.world().resource::<FluidStats>().clone();
        assert_eq!((stats.redrawn, stats.redraws_waiting), (5, 0));
        // Nearer ones noted every frame don't keep a far one waiting longer
        // than the patience.
        app.world_mut()
            .resource_mut::<FluidSettings>()
            .redraw_interval = 0.0;
        note(&mut app, &[3]);
        let mut frames = 0;
        loop {
            note(&mut app, &[0, 1]);
            app.update();
            frames += 1;
            if changed(&mut app).contains(&3) {
                break;
            }
            assert!(frames < 60, "the far one starved");
        }
        // A second, at 20 ms a frame.
        assert!(frames >= 49, "it waited its turn first: {frames} frames");
    }

    /// Reading through the chunks around one gives what reading by
    /// position does, near it (across each face, edge and corner) and
    /// past the chunks it keeps, loaded or not.
    #[test]
    fn near_chunks_read_as_the_world() {
        let mut app = app();
        for (i, offset) in [
            IVec3::ZERO,
            IVec3::X,
            IVec3::new(-1, 1, 1),
            IVec3::new(0, -1, 0),
            IVec3::new(2, 0, 0),
        ]
        .into_iter()
        .enumerate()
        {
            let mut chunk = pond(4 + i as i32, 3, 2);
            chunk.set(i, 1, 2 * i, block("stone"));
            insert_chunk(&mut app, offset, chunk);
        }
        app.world_mut()
            .run_system_once(|cells: FluidView| {
                let cache = WakeCache::default();
                let near = NearChunks::around(&cells, ChunkCoord(IVec3::ZERO), &cache);
                let counted = flow::stack::Counted::new(&near);
                let size = CHUNK_SIZE as i32;
                // Same slot, different positions. Alternate a loaded
                // voxel with an unloaded one and repeat each read.
                for pos in [IVec3::ZERO, IVec3::NEG_Z * size, IVec3::ZERO] {
                    for _ in 0..2 {
                        assert_eq!(counted.cell(pos), cells.cell(pos));
                    }
                }
                assert_eq!(counted.looked.get(), 6);
                for x in -size - 2..3 * size + 2 {
                    for y in -size - 2..2 * size + 2 {
                        for z in [-size - 1, -3, 0, 5, size - 1, size, 2 * size + 1] {
                            let pos = IVec3::new(x, y, z);
                            assert_eq!(near.cell(pos), cells.cell(pos), "{pos}");
                        }
                    }
                }
            })
            .unwrap();
    }

    /// Loading a chunk wakes only the stacks in it that would flow: a
    /// settled sea beside two small pockets that do stays asleep, though
    /// the pockets are looked at first and their links flow.
    #[test]
    fn only_the_flowing_stacks_of_a_loaded_chunk_wake() {
        let mut app = app();
        let mut chunk = Chunk::filled(block("stone"));
        for x in 1..15 {
            for z in 1..15 {
                for y in 4..12 {
                    chunk.set(x, y, z, BlockState::AIR);
                    chunk.set_to_fluid(IVec3::new(x as i32, y as i32, z as i32), block("water"));
                }
            }
        }
        for (a, b) in [((1, 1, 1), (2, 1, 1)), ((13, 1, 13), (12, 1, 13))] {
            chunk.set(a.0, a.1, a.2, BlockState::AIR);
            chunk.set(b.0, b.1, b.2, BlockState::AIR);
            chunk.set_to_fluid(
                IVec3::new(a.0 as i32, a.1 as i32, a.2 as i32),
                block("water"),
            );
        }
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        app.update();
        let active = app.world().resource::<FluidSim>().sim.active();
        assert!(active < 10, "{active} woken");
    }

    /// A pond draining through a gap in its side goes down steadily as it's
    /// drawn: no voxel's drawn height, nor any corner of its sloped top,
    /// ever goes back up, so nothing blinks.
    #[test]
    fn a_pond_draining_through_its_side_never_blinks() {
        let mut app = app();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            1.0 / 60.0,
        )));
        // A floor at y 0; a 6×6 basin two deep, its south wall open at the
        // water, onto the floor a block lower outside.
        let mut chunk = Chunk::default();
        for x in 0..16 {
            for z in 0..16 {
                chunk.set(x, 0, z, block("stone"));
            }
        }
        for x in 2..10 {
            for z in 2..10 {
                for y in 1..4 {
                    chunk.set(x, y, z, block("stone"));
                }
            }
        }
        let pond: Vec<IVec3> = (3..9)
            .flat_map(|x| (3..9).flat_map(move |z| [IVec3::new(x, 2, z), IVec3::new(x, 3, z)]))
            .collect();
        for &pos in &pond {
            chunk.set_to_fluid(pos, block("water"));
        }
        for x in 3..9 {
            for y in 2..4 {
                chunk.set(x, y, 9, BlockState::AIR);
            }
        }
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        let steps = |app: &App| -> Vec<u16> {
            let entity = app
                .world()
                .resource::<ChunkMap>()
                .get(ChunkCoord(IVec3::ZERO))
                .unwrap();
            let chunk = app.world().get::<Chunk>(entity).unwrap();
            // As drawn: none, full under the same fluid, or its height.
            pond.iter()
                .map(|&pos| match chunk.fluid_at(pos) {
                    None => 0,
                    Some(_) if chunk.fluid_at(pos + IVec3::Y).is_some() => FLUID_STEPS,
                    Some(_) => chunk.fluid_step_at(pos),
                })
                .collect()
        };
        // The drawn corners of every pond voxel's top, by corner, each with
        // which of the four voxels around it are water, and which have
        // water above them.
        let corners = |app: &mut App| -> Vec<Option<(f32, u8)>> {
            let pond = pond.clone();
            app.world_mut()
                .run_system_once(move |fluids: FluidView| {
                    let water =
                        |pos: IVec3| fluids.voxel(pos).is_some_and(|(b, _)| b == block("water"));
                    pond.iter()
                        .flat_map(|&pos| {
                            let top = fluids.surface(pos).map(|(_, top)| top);
                            [(0, 0), (0, 1), (1, 0), (1, 1)].map(|(x, z)| {
                                let top = top?;
                                let mut around = 0;
                                for (bit, (dx, dz)) in
                                    [(0, 0), (0, 1), (1, 0), (1, 1)].into_iter().enumerate()
                                {
                                    let at = pos + IVec3::new(x + dx - 1, 0, z + dz - 1);
                                    around |= (water(at) as u8) << bit;
                                    around |= (water(at + IVec3::Y) as u8) << (bit + 4);
                                }
                                Some((top.corner(x as usize, z as usize), around))
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap()
        };
        let mut drawn = corners(&mut app);
        let mut last = steps(&app);
        for frame in 0..900 {
            app.update();
            let now = steps(&app);
            for (i, (&before, &after)) in last.iter().zip(&now).enumerate() {
                assert!(
                    after <= before,
                    "frame {frame}: {} rose from {before} to {after}",
                    pond[i]
                );
            }
            last = now;
            // Nor does any corner of the drawn surface, while the same
            // voxels around it hold water: averaging heights that don't rise
            // never raises a corner. (One that empties stops counting,
            // which can.) Corners beside the gap are left
            // out: the water pouring out through it sloshes by more than a
            // step, so its own height goes back and forth.
            let now = corners(&mut app);
            for (i, (before, after)) in drawn.iter().zip(&now).enumerate() {
                let (pos, corner) = (pond[i / 4], i % 4);
                if let (Some((before, around)), Some((after, around_now))) = (before, after)
                    && around == around_now
                    && pos.z + (corner % 2) as i32 <= 8
                {
                    assert!(
                        after <= before,
                        "frame {frame}: corner {corner} of {pos} rose from {before} to {after}",
                    );
                }
            }
            drawn = now;
        }
        assert!(last.iter().sum::<u16>() < 72 * FLUID_STEPS, "it drained");
    }

    /// Generated pools sit still: the pools planet's chunks around lava
    /// pools sunk into the top and the pockets under them, loaded
    /// together, leave nothing to flow, and hold as much lava, every voxel
    /// as full as it was made, for seconds after they load. One filled up
    /// to its brim stays so.
    #[test]
    fn generated_pools_sit_still() {
        let mut content = fixture().clone();
        content.set_planet("fixture:pools").unwrap();
        let planet = content.planet().unwrap();
        let terrain = crate::worldgen::Terrain::new(0x0DEF_A41A, planet);
        let pools = terrain.pools(IVec2::new(-16, -16), IVec2::new(63, 63));
        assert!(pools.iter().any(|pool| pool.open) && pools.iter().any(|pool| !pool.open));
        let mut app = app();
        app.insert_resource(content.clone());
        let mut coords = Vec::new();
        for x in -1..4 {
            for y in -3..2 {
                for z in -1..4 {
                    let coord = IVec3::new(x, y, z);
                    insert_chunk(&mut app, coord, terrain.chunk(ChunkCoord(coord)));
                    coords.push(coord);
                }
            }
        }
        // How much lava, and in how many voxels that aren't full: those at
        // the pools' surfaces.
        let lava = |app: &App| -> (u64, usize) {
            let map = app.world().resource::<ChunkMap>();
            let mut found = (0, 0);
            for &coord in &coords {
                let chunk = app
                    .world()
                    .get::<Chunk>(map.get(ChunkCoord(coord)).unwrap());
                for (_, fluid) in chunk.unwrap().fluids() {
                    if fluid.kind == block("lava") {
                        found.0 += fluid.amount as u64;
                        found.1 += (fluid.amount < FULL_FLUID) as usize;
                    }
                }
            }
            found
        };
        let before = lava(&app);
        assert!(before.0 > 50 * FULL_FLUID as u64, "{before:?}");
        assert!(before.1 > 20, "{before:?}");
        // A leak can start slowly, a pocket levelling into a cave over its
        // edge: none, all the while.
        for second in 1..=6 {
            run(&mut app, 1.0);
            let active = app.world().resource::<FluidStats>().active;
            assert_eq!((active, lava(&app)), (0, before), "after {second} s");
        }
        // A whole pool sunk into the top, filled to its brim by hand.
        let inside = |pos: &IVec3| coords.contains(&ChunkCoord::split(*pos).0.0);
        let pool = (pools.iter())
            .find(|pool| pool.open && pool.fluid.iter().all(inside))
            .unwrap();
        let surface: Vec<IVec3> = (pool.fluid.iter().copied())
            .filter(|pos| pos.y == pool.surface)
            .collect();
        let brim = surface.clone();
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                for &pos in &brim {
                    voxels.pour(pos, block("lava"), FULL_FLUID);
                }
            })
            .unwrap();
        run(&mut app, 3.0);
        for &pos in &surface {
            assert_eq!(amount(&app, pos), FULL_FLUID, "{pos}");
        }
        let added = surface.len() * 125;
        assert_eq!(
            lava(&app),
            (before.0 + added as u64, before.1 - surface.len())
        );
    }
}
