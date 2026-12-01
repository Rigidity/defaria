//! Distant land from the generator: tiles of coarse cells (see
//! `defaria_core::far`), each cell what the voxel at its middle is, worked
//! out straight from the density at that point rather than from the
//! chunks, so a tile far away costs about what a chunk does.
//!
//! The cells are layered as the voxels are, by how far under the air above
//! each is (in blocks, so a level's thick cells keep their soil only where
//! it's deeper than a cell), with the sea's fluid in the air under its
//! level. Trees show at level 1 as the cells their logs and leaves fall
//! in; further out they're left out, as are caves, ore, the cover and
//! structures, too small to see.

use bevy::prelude::*;

use super::{Density, Terrain, density::Band};
use defaria_core::{
    content::BlockState,
    far::Tile,
    world::{CHUNK_SIZE, Chunk},
};

const SIZE: i32 = CHUNK_SIZE as i32;

/// A column of a tile: where its middle's ground is.
struct FarColumn {
    /// Its middle's block position, `x` and `z`.
    at: IVec2,
    band: Band,
    /// Bare rock: a cliff.
    steep: bool,
}

impl Terrain {
    /// The columns of tiles of `level` at `column` (in tiles): where its
    /// cells' middles are, and their ground.
    fn far_columns(&self, level: u8, column: IVec2) -> Vec<FarColumn> {
        let cell = 1 << level;
        let origin = column * SIZE * cell + cell / 2;
        (0..SIZE * SIZE)
            .map(|i| {
                let at = origin + IVec2::new(i % SIZE, i / SIZE) * cell;
                match &self.density {
                    Density::Land { shape, .. } => {
                        let (surface, rugged) = shape.sample(at.x, at.y);
                        let around =
                            super::NEIGHBOURS.map(|(dx, dz)| shape.sample(at.x + dx, at.y + dz).0);
                        FarColumn {
                            at,
                            band: Band::Land {
                                height: surface.round() as i32,
                                amount: self.density.amount(rugged),
                            },
                            steep: shape.is_steep(around),
                        }
                    }
                    Density::Masses { floor, ceiling, .. } => FarColumn {
                        at,
                        band: Band::Masses {
                            floor: *floor,
                            ceiling: *ceiling,
                        },
                        steep: false,
                    },
                }
            })
            .collect()
    }

    /// The heights, in blocks, that the land of the tiles of `level` at
    /// `column` (in tiles) is between: from under its lowest ground to
    /// over its highest, and the sea's level, with room for trees.
    pub fn far_band(&self, level: u8, column: IVec2) -> (i32, i32) {
        let columns = self.far_columns(level, column);
        let cell = 1 << level;
        let low = columns.iter().map(|c| c.band.floor()).min().unwrap_or(0);
        let high = columns.iter().map(|c| c.band.ceiling()).max().unwrap_or(0);
        let sea = self.blocks.sea.level;
        // Over the highest ground: the trees on it (at level 1), and a cell
        // either way to be sure of the cells on the band's edges.
        let trees = if level == 1 { 32 } else { 0 };
        (low.min(sea) - cell, high.max(sea) + trees + cell)
    }

    /// The cells of `tile`: see the module docs.
    pub fn far_tile(&self, tile: Tile) -> Chunk {
        let columns = self.far_columns(tile.level, tile.coord.xz());
        let cell = tile.cell();
        let origin = tile.origin();
        let (ground, sea, depth) = (
            &self.blocks.ground,
            self.blocks.sea.level,
            self.blocks.ground.depth,
        );
        let mut chunk = Chunk::default();
        // A cell's middle, by its height in the tile (up to one past the
        // top, and as many as soil needs to be told).
        let middle = |y: i32| origin.y + y * cell + cell / 2;
        let above = depth / cell + 2;
        for (i, column) in columns.iter().enumerate() {
            let (x, z) = (i as i32 % SIZE, i as i32 / SIZE);
            let solid = |y: i32| {
                let pos = IVec3::new(column.at.x, middle(y), column.at.y);
                self.solid_at(column.band, pos)
            };
            // The solid cells right above, in blocks, as many as matter.
            let mut run = (depth + 1).max(cell);
            for y in (0..SIZE + above).rev() {
                let here = solid(y);
                if y < SIZE {
                    let local = IVec3::new(x, y, z);
                    if here {
                        let top = middle(y) + run;
                        let state = if run > depth || column.steep || top + 1 >= self.rock_line {
                            ground.rock
                        } else if top < sea {
                            ground.shore
                        } else if run == 0 {
                            ground.top
                        } else {
                            ground.soil
                        };
                        chunk.set_at(local, state);
                    } else if middle(y) < sea {
                        chunk.fill_fluid_at(local, self.blocks.sea.fluid);
                    }
                }
                run = if here {
                    (run + cell).min(depth + cell)
                } else {
                    0
                };
            }
        }
        if tile.level == 1 {
            self.far_trees(tile, &mut chunk);
        }
        chunk
    }

    /// Whether the voxel at `pos`, in a column of `band`, is solid: the
    /// density there, worked out alone (not from a lattice).
    fn solid_at(&self, band: Band, pos: IVec3) -> bool {
        if pos.y <= band.floor() {
            return true;
        }
        if pos.y >= band.ceiling() {
            return false;
        }
        let noise = || self.density.field().map_or(0.0, |field| field.at(pos));
        match (band, &self.density) {
            (Band::Land { height, amount }, _) => {
                height as f32 - pos.y as f32 - 0.5 + amount * noise() > 0.0
            }
            (Band::Masses { .. }, Density::Masses { curve, floor, .. }) => {
                noise() + curve[(pos.y - floor - 1) as usize] > 0.0
            }
            (Band::Masses { .. }, Density::Land { .. }) => false,
        }
    }

    /// Puts the trees reaching into a level 1 tile in the cells their
    /// parts' middles fall in, where nothing else is.
    fn far_trees(&self, tile: Tile, chunk: &mut Chunk) {
        let (origin, cell) = (tile.origin(), tile.cell());
        let size = SIZE * cell;
        let (min, max) = (origin.xz(), origin.xz() + size - 1);
        for tree in self.reaching(min, max) {
            for &(pos, part) in &tree.parts {
                let local = (pos - origin).div_euclid(IVec3::splat(cell));
                if local.cmplt(IVec3::ZERO).any() || local.cmpge(IVec3::splat(SIZE)).any() {
                    continue;
                }
                if chunk.at(local) == BlockState::AIR && chunk.fluid_at(local).is_none() {
                    chunk.set_at(local, self.blocks.tree_part(tree.kind, part));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::worldgen::TerrainSettings;
    use defaria_core::{
        content::{block, fixture, grass},
        world::ChunkCoord,
    };

    fn terrain() -> Terrain {
        Terrain::new(TerrainSettings::default().seed, fixture().planet().unwrap())
    }

    /// A level 1 tile's cells are what the voxels at their middles are, in
    /// the chunks: solid where they're solid, and the same block where
    /// the ground is all of one (in the rock, the sea, the sky).
    #[test]
    fn cells_are_the_voxels_at_their_middles() {
        let terrain = terrain();
        let tile = Tile {
            level: 1,
            coord: IVec3::new(1, 0, 2),
        };
        let cells = terrain.far_tile(tile);
        let (mut same, mut checked) = (0, 0);
        for (x, y, z) in Chunk::positions() {
            let local = IVec3::new(x as i32, y as i32, z as i32);
            let middle = tile.origin() + local * 2 + 1;
            let (coord, at) = ChunkCoord::split(middle);
            let chunk = terrain.chunk(coord);
            let (voxel, cell) = (chunk.at(at), cells.at(local));
            let solid = |state: BlockState| !state.is_air() && terrain.blocks.rank(state) == 3;
            if terrain.blocks.rank(voxel) == 3 || voxel.is_air() && chunk.fluid_at(at).is_none() {
                assert_eq!(
                    solid(voxel),
                    solid(cell),
                    "{middle}: {voxel:?} and {cell:?}"
                );
            }
            checked += 1;
            same += (voxel == cell) as u32;
        }
        assert!(same * 10 > checked * 9, "{same} of {checked} the same");
        assert!((0..4096).any(|i| cells.at(Chunk::position_of(i)) == grass()));
        assert!((0..4096).any(|i| cells.at(Chunk::position_of(i)) == block("stone")));
    }

    /// Far out, a tile's band holds its land: under it all rock, over it
    /// all air.
    #[test]
    fn bands_hold_the_land() {
        let terrain = terrain();
        for level in 1..=3u8 {
            let column = IVec2::new(3, -2);
            let (low, high) = terrain.far_band(level, column);
            let size = SIZE << level;
            let (bottom, top) = (low.div_euclid(size) - 1, high.div_euclid(size) + 1);
            let tile = |y| Tile {
                level,
                coord: column.extend(y).xzy(),
            };
            assert_eq!(terrain.far_tile(tile(top)), Chunk::default());
            let rock = terrain.far_tile(tile(bottom));
            assert!((0..4096).all(|i| rock.at(Chunk::position_of(i)) == block("stone")));
            let land = (bottom + 1..top).map(|y| terrain.far_tile(tile(y)));
            assert!(land.into_iter().any(|cells| (0..4096).any(|i| {
                let state = cells.at(Chunk::position_of(i));
                state == grass() || state == block("soil")
            })));
        }
    }
}
