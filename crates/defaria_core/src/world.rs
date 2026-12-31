//! The world's voxels: chunks, where they are, and reading and writing
//! them. What everything else depends on; `worldgen` decides what goes in
//! new chunks and `meshing` draws them.
//!
//! The world goes on forever in every direction, up and down too, in
//! 16×16×16 chunks ([`Chunk`]). Chunks are loaded and unloaded around the
//! player (see `streaming`), so [`ChunkMap`] only holds the loaded ones.
//! Editing a chunk through [`Voxels`] marks it, and the chunks that show
//! the voxel, changed, which is all it takes to update what's drawn.

use bevy::{
    platform::collections::{HashMap, HashSet},
    prelude::*,
};

use crate::content::BlockState;

mod chunk;
mod chunk_array;
pub mod fluid_fall;
mod fluid_top;
mod kept;
mod reader;
mod voxels;

#[cfg(any(test, feature = "test-support"))]
pub use chunk::split_fluid;
pub use chunk::{
    CHUNK_SIZE, CHUNK_VOLUME, Chunk, FLUID_STEPS, RainHad, SavedEntity, Stem, TreePiece,
    VoxelBlock, VoxelFluid, axis_of, filled, fluid_step, fluid_surface, offsets_within,
    sticky_step, touching_offsets,
};
pub use chunk_array::ChunkArray;
pub use fluid_top::FluidTop;
pub use kept::KeptVoxel;
pub use reader::ChunkReader;
pub use voxels::{MARGIN, Voxels};

/// Positions whose old block entity will be removed before the end of
/// this frame. Server only. Even another block of the same kind put back
/// before then must not transfer contents to or from the old one.
#[derive(Resource, Default)]
pub struct RetiringEntities(pub HashSet<IVec3>);

/// Where changed chunks are relit and redrawn. Systems that edit chunks
/// run before it, so their edits show on the same frame.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct RemeshChunks;

/// A chunk with a chunk around it that isn't loaded yet, so it isn't
/// drawn: its faces against the missing chunks would be wrong. Whatever
/// loads the chunks takes it off once they are. Chunks without it are
/// drawn as soon as they spawn.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct AwaitingNeighbours;

pub struct WorldPlugin;

impl Plugin for WorldPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ChunkMap>()
            // The server's streaming sets it as the world opens; the
            // client's sky as the server says it.
            .init_resource::<crate::day::WorldTime>()
            .register_type::<crate::day::WorldTime>()
            .add_message::<VoxelChanged>()
            .add_message::<FluidChanged>()
            .add_message::<PropertiesUpdated>()
            .add_message::<DamageChanged>()
            .add_systems(
                Last,
                chunk_array::compact_quiet_chunks.in_set(ChunkCompaction),
            );
    }
}

/// Where the chunks left alone for a while since they changed are
/// compacted (see [`ChunkArray::compact`] and
/// [`chunk_array::QUIET_FRAMES`]), in [`Last`]. Systems that measure chunk
/// storage go after it, to see the chunks that settled this frame
/// compacted.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ChunkCompaction;

/// Which chunk of the world grid this is. Chunk `c` covers voxels
/// `c * CHUNK_SIZE` up to (not including) `(c + 1) * CHUNK_SIZE`.
#[derive(
    Component,
    Reflect,
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
#[reflect(Component)]
pub struct ChunkCoord(pub IVec3);

impl ChunkCoord {
    /// The world position of the chunk's `(0, 0, 0)` voxel.
    pub fn origin(self) -> IVec3 {
        self.0 * CHUNK_SIZE as i32
    }

    /// The chunk holding world voxel `pos`, and `pos` within that chunk.
    pub fn split(pos: IVec3) -> (Self, IVec3) {
        let size = IVec3::splat(CHUNK_SIZE as i32);
        (Self(pos.div_euclid(size)), pos.rem_euclid(size))
    }

    /// The chunks whose meshes show world voxel `pos`: its own, and every
    /// chunk across the edges and corners it touches (a voxel shades the
    /// corners of faces next to it, and those can be in any of them).
    pub fn touching(pos: IVec3) -> impl Iterator<Item = ChunkCoord> {
        let (coord, local) = Self::split(pos);
        touching_offsets(local).map(move |offset| ChunkCoord(coord.0 + offset))
    }

    /// The chunks within `reach` voxels of the voxel at `pos`, its own
    /// among them: see [`offsets_within`].
    pub fn within(pos: IVec3, reach: i32) -> impl Iterator<Item = ChunkCoord> {
        let (coord, local) = Self::split(pos);
        offsets_within(local, reach).map(move |offset| ChunkCoord(coord.0 + offset))
    }

    /// The chunks up to `reach` chunks from this one along each axis, itself
    /// among them.
    pub fn around(self, reach: i32) -> impl Iterator<Item = ChunkCoord> {
        let each = move || -reach..=reach;
        each()
            .flat_map(move |x| each().flat_map(move |y| each().map(move |z| IVec3::new(x, y, z))))
            .map(move |offset| ChunkCoord(self.0 + offset))
    }

    /// The 26 chunks around this one.
    pub fn neighbours(self) -> impl Iterator<Item = ChunkCoord> {
        self.around(1).filter(move |&coord| coord != self)
    }
}

/// Changes to leaf support, including growth without a block edit.
#[derive(Message, Debug, Clone)]
pub enum TreeChange {
    StemCut(Stem),
    LeafSupported(IVec3),
}

/// A voxel was set to a different block through [`Voxels`].
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoxelChanged {
    /// Its block entity moved with it. No placing or breaking effects.
    pub moved: bool,
    pub pos: IVec3,
    /// The block it was.
    pub before: BlockState,
    /// The block it is now.
    pub after: BlockState,
    /// The fluid it held before.
    pub fluid_before: Option<VoxelFluid>,
    /// The fluid it holds now: as much of `fluid_before` as the new block
    /// leaves room for.
    pub fluid_after: Option<VoxelFluid>,
}

impl VoxelChanged {
    /// How much fluid the new block took the place of: what it held
    /// before that it doesn't now.
    pub fn displaced(&self) -> Option<VoxelFluid> {
        let before = self.fluid_before?;
        let left = self
            .fluid_after
            .filter(|after| after.kind == before.kind)
            .map_or(0, |after| after.amount);
        VoxelFluid::of(before.kind, before.amount.saturating_sub(left))
    }
}

/// The chunks whose fluid flow has drawn differently, not yet marked
/// changed (so not yet remeshed or sent to clients). Where this resource
/// is (the server's world), [`Voxels`] notes them here rather than marking
/// them at once, and the server marks them within a budget a frame,
/// nearest a player first (`defaria_server::fluid::redraw_flowed_chunks`),
/// so however busy the water is, what's remeshed and sent stays bounded.
/// The voxels themselves always hold what flow left in them: only showing
/// it waits.
#[derive(Resource, Debug, Default)]
pub struct FlowRedraws {
    pub chunks: HashSet<ChunkCoord>,
    /// Pending occlusion and filter changes that must accompany an
    /// earlier relight. Otherwise they wait for the normal flow budget.
    pub with_light: HashSet<ChunkCoord>,
}

/// The fluid in a voxel changed, without its block changing, through
/// [`Voxels::set_fluid`] or flow.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FluidChanged {
    pub pos: IVec3,
    pub cause: FluidCause,
    pub before: Option<VoxelFluid>,
    pub after: Option<VoxelFluid>,
}

/// What changed the fluid in a voxel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FluidCause {
    /// Something set it: a bucket, a pump, a command.
    Set,
    /// Flow moved it, and wakes the fluid around what it moves itself.
    Flowed,
    /// It thinned where it lies, drying up, and nothing around it moves.
    Dried,
    /// Rain left it, or what rain left dried up. A chunk that hasn't been
    /// saved since has it left there again as it loads
    /// ([`RainHad`]), so it's no edit.
    Rained,
}

/// The engine set some of a voxel's properties from the world around it,
/// through [`Voxels::update`], such as which sides a pipe joins (see
/// `connections`) or the corner a stair turns. The block is the same one,
/// so this isn't an edit: a fluid in the voxel stays, as much as the new
/// state leaves room for.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct PropertiesUpdated {
    pub pos: IVec3,
    pub before: BlockState,
    /// Another state of the same block.
    pub after: BlockState,
    /// The fluid the new state left no room for, taken out of the voxel:
    /// flow pushes it aside, as it does what a placed block displaces.
    pub displaced: Option<VoxelFluid>,
}

/// The block in a voxel was left more or less damaged than it was, or is to
/// mend later, through [`Voxels::hit`] or [`Voxels::set_damage`] (see
/// `mining`). Not sent as it mends (see `mending`), nor when its damage
/// goes with the block, which [`VoxelChanged`] says.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DamageChanged {
    pub pos: IVec3,
}

/// Every loaded chunk's entity, by its coordinate.
#[derive(Resource, Debug)]
pub struct ChunkMap {
    chunks: HashMap<ChunkCoord, Entity>,
    /// Which change to a map this is, so a chunk's entity remembered with
    /// it is still its entity while it's the same (see [`ChunkCache`]).
    /// Unique across every map, so a map put in place of another (leaving
    /// a world) doesn't count back to what a cache remembers.
    generation: u64,
}

/// The next [`ChunkMap::generation`].
fn next_generation() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Default for ChunkMap {
    fn default() -> Self {
        Self {
            chunks: default(),
            generation: next_generation(),
        }
    }
}

impl ChunkMap {
    pub fn get(&self, coord: ChunkCoord) -> Option<Entity> {
        self.chunks.get(&coord).copied()
    }

    pub fn insert(&mut self, coord: ChunkCoord, chunk: Entity) {
        self.generation = next_generation();
        self.chunks.insert(coord, chunk);
    }

    /// The entity of the chunk at `coord`, through `cache`: the last chunk
    /// looked up through it, if that's the one and the map hasn't changed
    /// since, without hashing `coord`.
    #[inline]
    pub fn get_cached(&self, coord: ChunkCoord, cache: &ChunkCache) -> Option<Entity> {
        if let Some((generation, last, entity)) = cache.0.get()
            && last == coord
            && generation == self.generation
        {
            return Some(entity);
        }
        let entity = self.get(coord)?;
        cache.0.set(Some((self.generation, coord, entity)));
        Some(entity)
    }

    /// How many chunks are loaded.
    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    pub fn remove(&mut self, coord: ChunkCoord) -> Option<Entity> {
        self.generation = next_generation();
        self.chunks.remove(&coord)
    }

    /// The state of the voxel at world position `pos`, if its chunk is
    /// loaded: for a system that reads a voxel or two beside others that
    /// read chunks (where [`Voxels`], which may write them, can't be).
    pub fn state_at(&self, chunks: &Query<&Chunk>, pos: IVec3) -> Option<BlockState> {
        let (coord, local) = ChunkCoord::split(pos);
        let chunk = chunks.get(self.get(coord)?).ok()?;
        Some(chunk.voxels().get(Chunk::index_of(local)))
    }
}

/// The last chunk looked up by coordinate through [`ChunkMap::get_cached`],
/// so reading voxel after voxel in one chunk hashes its coordinate once:
/// the voxels a system reads by world position are mostly next to each
/// other. Kept in a system's [`Local`] (as [`Voxels`] does), it's
/// remembered between its runs, and checked against the map's changes.
#[derive(Debug, Default)]
pub struct ChunkCache(std::cell::Cell<Option<(u64, ChunkCoord, Entity)>>);

/// Spawns a chunk entity at its place in the world and adds it to `map`.
pub fn spawn_chunk(
    commands: &mut Commands,
    map: &mut ChunkMap,
    coord: ChunkCoord,
    chunk: Chunk,
    extra: impl Bundle,
) -> Entity {
    let IVec3 { x, y, z } = coord.0;
    let entity = commands
        .spawn((
            Name::new(format!("Chunk ({x}, {y}, {z})")),
            Transform::from_translation(coord.origin().as_vec3()),
            // Its parts (see `ChunkParts`) inherit it.
            Visibility::default(),
            coord,
            chunk,
            extra,
        ))
        .id();
    map.insert(coord, entity);
    entity
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cached lookup gives the map's entity, and is looked up again once
    /// the map changes: a chunk unloaded and another loaded in its place
    /// isn't read through the old entity.
    #[test]
    fn cached_lookups_follow_the_map() {
        let mut map = ChunkMap::default();
        let cache = ChunkCache::default();
        let (here, there) = (ChunkCoord(IVec3::ZERO), ChunkCoord(IVec3::X));
        let (a, b) = (
            Entity::from_raw_u32(1).unwrap(),
            Entity::from_raw_u32(2).unwrap(),
        );
        assert_eq!(map.get_cached(here, &cache), None);
        map.insert(here, a);
        assert_eq!(map.get_cached(here, &cache), Some(a));
        assert_eq!(map.get_cached(here, &cache), Some(a));
        assert_eq!(map.get_cached(there, &cache), None);
        map.remove(here);
        assert_eq!(map.get_cached(here, &cache), None);
        map.insert(here, b);
        assert_eq!(map.get_cached(here, &cache), Some(b));
        map.insert(there, a);
        assert_eq!(map.get_cached(there, &cache), Some(a));
        assert_eq!(map.get_cached(here, &cache), Some(b));

        // A new map in place of this one (leaving a world), filled as many
        // times: the cache doesn't take it for the old one.
        let changes = 5;
        let mut map = ChunkMap::default();
        let mut cached = ChunkMap::default();
        for _ in 0..changes {
            cached.insert(here, a);
        }
        assert_eq!(cached.get_cached(here, &cache), Some(a));
        for _ in 0..changes {
            map.insert(here, b);
        }
        assert_eq!(map.get_cached(here, &cache), Some(b));
    }

    #[test]
    fn split_finds_the_chunk_and_local_position() {
        assert_eq!(
            ChunkCoord::split(IVec3::new(17, 0, 15)),
            (ChunkCoord(IVec3::new(1, 0, 0)), IVec3::new(1, 0, 15))
        );
        assert_eq!(
            ChunkCoord::split(IVec3::new(-1, 0, 0)),
            (ChunkCoord(IVec3::new(-1, 0, 0)), IVec3::new(15, 0, 0))
        );
    }
}
