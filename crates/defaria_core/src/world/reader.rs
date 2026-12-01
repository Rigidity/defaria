//! Reading voxels by world position a run at a time: [`ChunkReader`]
//! remembers the chunk it last read, so voxel after voxel in one chunk
//! costs what reading the chunk directly does, rather than a hash and a
//! query each (#317).

use std::cell::Cell;

use bevy::prelude::*;

use super::{Chunk, ChunkCoord, ChunkMap, VoxelFluid};
use crate::content::BlockState;

/// Reads the loaded chunks by world position, looking each chunk up once
/// per run of voxels in it: it keeps the chunk it last found (or that it
/// wasn't loaded), and looks again only for a voxel in another chunk.
/// Borrows the chunks for as long as it lives, so it's for reading; a
/// system that writes as it goes reads through [`Voxels`](super::Voxels),
/// which keeps the last chunk's entity instead ([`ChunkCache`](super::ChunkCache)).
pub struct ChunkReader<'a, 'w, 's> {
    map: &'a ChunkMap,
    chunks: &'a Query<'w, 's, &'static Chunk>,
    last: Cell<Option<(ChunkCoord, Option<&'a Chunk>)>>,
}

impl<'a, 'w, 's> ChunkReader<'a, 'w, 's> {
    pub fn new(map: &'a ChunkMap, chunks: &'a Query<'w, 's, &'static Chunk>) -> Self {
        Self {
            map,
            chunks,
            last: Cell::new(None),
        }
    }

    /// The chunk at `coord`, if it's loaded.
    #[inline]
    pub fn chunk(&self, coord: ChunkCoord) -> Option<&'a Chunk> {
        if let Some((last, chunk)) = self.last.get()
            && last == coord
        {
            return chunk;
        }
        let chunk = self
            .map
            .get(coord)
            .and_then(|entity| self.chunks.get(entity).ok());
        self.last.set(Some((coord, chunk)));
        chunk
    }

    /// The block at a world position, if it's loaded.
    #[inline]
    pub fn get(&self, pos: IVec3) -> Option<BlockState> {
        let (coord, local) = ChunkCoord::split(pos);
        Some(self.chunk(coord)?.at(local))
    }

    /// The block at a world position and the fluid in it, if it's loaded.
    #[inline]
    pub fn get_with_fluid(&self, pos: IVec3) -> Option<(BlockState, Option<VoxelFluid>)> {
        let (coord, local) = ChunkCoord::split(pos);
        let chunk = self.chunk(coord)?;
        Some((chunk.at(local), chunk.fluid_at(local)))
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;
    use crate::{
        content::{FULL_FLUID, block, fixture},
        testing::{ChunkMapPlugin, insert_chunk},
    };

    /// It reads what's in each chunk, across chunk borders and back, sees
    /// unloaded chunks as unloaded, and the fluid in a voxel.
    #[test]
    fn reads_across_chunks_as_they_are() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, ChunkMapPlugin))
            .insert_resource(fixture().clone());
        let stone = block("stone");
        let water = block("water");
        let mut here = Chunk::filled(stone);
        here.set_fluid_at(
            IVec3::new(1, 2, 3),
            VoxelFluid::of(water, FULL_FLUID),
            FULL_FLUID,
        );
        insert_chunk(&mut app, IVec3::ZERO, here);
        insert_chunk(&mut app, IVec3::X, Chunk::filled(BlockState::AIR));
        app.world_mut()
            .run_system_once(move |map: Res<ChunkMap>, chunks: Query<&'static Chunk>| {
                let reader = ChunkReader::new(&map, &chunks);
                for x in [0, 15, 16, 31, 15, 0] {
                    let expected = if x < 16 { stone } else { BlockState::AIR };
                    assert_eq!(reader.get(IVec3::new(x, 4, 4)), Some(expected), "{x}");
                }
                assert_eq!(reader.get(IVec3::new(32, 4, 4)), None);
                assert_eq!(reader.get(IVec3::new(-1, 4, 4)), None);
                assert_eq!(reader.get(IVec3::new(-2, 4, 4)), None);
                assert_eq!(reader.get(IVec3::new(4, 4, 4)), Some(stone));
                assert_eq!(
                    reader.get_with_fluid(IVec3::new(1, 2, 3)),
                    Some((stone, VoxelFluid::of(water, FULL_FLUID)))
                );
                assert_eq!(
                    reader.get_with_fluid(IVec3::new(1, 2, 4)),
                    Some((stone, None))
                );
            })
            .unwrap();
    }
}
