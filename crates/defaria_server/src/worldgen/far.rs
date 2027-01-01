//! Distant land from the generator: tiles of coarse cells (see
//! `defaria_core::far`), each cell what the voxel at its middle is, worked
//! out straight from the density at that point rather than from the
//! chunks, so a tile far away costs about what a chunk does.
//!
//! The cells are layered as the voxels are, by how far under the air above
//! each is (in blocks, so a level's thick cells keep their soil only where
//! it's deeper than a cell), with the sea's fluid in the air under its
//! level. Caves are carved where they open to the sky: a cell whose middle
//! a cave takes, with nothing but air (or other such cells) over it, the
//! noise worked out at that point alone. Trees and structures show as the
//! cells their blocks fall in, where enough of a cell's voxels are theirs
//! ([`FEATURE_SHARE`]), out to [`FEATURE_LEVELS`]; ore, the cover and caves under the ground are left
//! out, too small or hidden. Where the world has chunks (loaded or saved),
//! `crate::far` takes cells from them instead.

use bevy::{platform::collections::HashMap, prelude::*};

use super::{Density, Terrain, density::Band};
use defaria_core::{
    content::{BlockState, FULL_FLUID},
    far::{Sides, Tile, TileCells, cell_fluid},
    world::{CHUNK_SIZE, Chunk, VoxelFluid},
};

const SIZE: i32 = CHUNK_SIZE as i32;

/// The share of a cell's voxels a tree's or a structure's blocks must take
/// for the cell to show them: any at level 1, so a tree there is its
/// trunk and crown, an eighth from level 2 on, so a lone tree doesn't
/// swell into a block 8 or more across but a forest's canopy shows.
pub const FEATURE_SHARE: u32 = 8;

/// The most levels trees and structures show at. Further out a cell is 8
/// blocks or more, a tree hardly fills one, and working out the trees of a
/// tile's 64 or more chunk columns costs more than the rest of the tile.
pub const FEATURE_LEVELS: u8 = 2;

// One further level keeps a single layer of crowns on exposed ground.
// Cost is bounded by the tile area even for dense, scripted forests.
const CANOPY_LEVEL: u8 = FEATURE_LEVELS + 1;

/// The most blocks trees and structures stand over the ground, for the
/// heights a column's tiles are made between.
const FEATURES_HIGH: i32 = 32;

/// What a column of tiles is made from: see [`Terrain::far_ground`].
pub struct FarGround {
    level: u8,
    columns: Vec<FarColumn>,
    trees: Vec<super::trees::Tree>,
    structures: Vec<super::structures::Placed>,
}

/// A column of a tile: where its middle's ground is.
struct FarColumn {
    /// Its middle's block position, `x` and `z`.
    at: IVec2,
    band: Band,
    /// Lowest solid floor here or beside this column, as in make_ground.
    lowest: i32,
    /// Bare rock: a cliff.
    steep: bool,
    /// Which of the planet's biomes it is.
    biome: u8,
}

impl Terrain {
    /// The column of a tile of `level` whose middle is at `at` (a block
    /// position, `x` and `z`): its ground.
    fn far_column(&self, at: IVec2) -> FarColumn {
        match &self.density {
            Density::Land { shape, .. } => {
                let here = shape.sample(at.x, at.y);
                let band = |s: super::Sample| Band::Land {
                    height: s.surface.round() as i32,
                    amount: self.density.amount(s.rugged),
                };
                let mut lowest = band(here).floor();
                let around = super::NEIGHBOURS.map(|(dx, dz)| {
                    let sample = shape.sample(at.x + dx, at.y + dz);
                    if self.galleries.is_some() {
                        lowest = lowest.min(band(sample).floor());
                    }
                    sample.surface
                });
                FarColumn {
                    at,
                    band: band(here),
                    lowest,
                    steep: shape.is_steep(around),
                    biome: here.surface_biome,
                }
            }
            Density::Masses { floor, ceiling, .. } => FarColumn {
                at,
                lowest: *floor,
                band: Band::Masses {
                    floor: *floor,
                    ceiling: *ceiling,
                },
                steep: false,
                biome: self.masses_biome(at.x, at.y).surface,
            },
        }
    }

    /// The middle of cell column `cell` (in cells, from the tile's first)
    /// of the tiles of `level` at `column` (in tiles).
    fn far_middle(level: u8, column: IVec2, cell: IVec2) -> IVec2 {
        let size = 1 << level;
        column * SIZE * size + size / 2 + cell * size
    }

    /// The columns of tiles of `level` at `column` (in tiles): where its
    /// cells' middles are, and their ground.
    fn far_columns(&self, level: u8, column: IVec2) -> Vec<FarColumn> {
        (0..SIZE * SIZE)
            .map(|i| {
                self.far_column(Self::far_middle(
                    level,
                    column,
                    IVec2::new(i % SIZE, i / SIZE),
                ))
            })
            .collect()
    }

    /// What the tiles of `level` at `column` (in tiles) are made from,
    /// worked out once for all of them: its cells' columns, and the trees
    /// and structures reaching into it.
    pub fn far_ground(&self, level: u8, column: IVec2) -> FarGround {
        let size = SIZE << level;
        let (min, max) = (column * size, column * size + size - 1);
        let features = level <= FEATURE_LEVELS;
        FarGround {
            level,
            columns: self.far_columns(level, column),
            trees: if features {
                self.reaching(min, max)
            } else {
                Vec::new()
            },
            structures: if features {
                self.settled(min, max)
            } else {
                Vec::new()
            },
        }
    }

    /// The heights, in blocks, that the land of the tiles of `level` at
    /// `column` (in tiles) is between: see [`Self::far_band_of`].
    pub fn far_band(&self, level: u8, column: IVec2) -> (i32, i32) {
        self.far_band_of(&self.far_ground(level, column))
    }

    /// The heights, in blocks, that the land of `ground`'s tiles is
    /// between: from under its lowest ground to over its highest, and the
    /// sea's level, with room for trees and structures.
    pub fn far_band_of(&self, ground: &FarGround) -> (i32, i32) {
        let columns = &ground.columns;
        let cell = 1 << ground.level;
        let low = columns.iter().map(|c| c.band.floor()).min().unwrap_or(0);
        let high = columns.iter().map(|c| c.band.ceiling()).max().unwrap_or(0);
        let sea = self.blocks.sea.level;
        // Over the highest ground: the trees and structures on it, and a
        // cell either way to be sure of the cells on the band's edges. A
        // tree may stand higher.
        let trees = ground.trees.iter().map(|tree| tree.top() + 1).max();
        let features = (high.max(sea) + FEATURES_HIGH).max(trees.unwrap_or(i32::MIN));
        (low.min(sea) - cell, features + cell)
    }

    /// The cells of `tile` and what's beside it: see the module docs.
    pub fn far_tile(&self, tile: Tile) -> TileCells {
        self.far_tile_on(tile, &self.far_ground(tile.level, tile.coord.xz()))
    }

    /// [`Self::far_tile`], on its column's `far` ground.
    pub fn far_tile_on(&self, tile: Tile, far: &FarGround) -> TileCells {
        let columns = &far.columns;
        let cell = tile.cell();
        let origin = tile.origin();
        let (sea, deepest) = (self.blocks.sea.level, self.blocks.deepest);
        let surface = self.blocks.sea.surface();
        let mut chunk = Chunk::default();
        // A cell's middle, by its height in the tile (up to one past the
        // top, and as many as soil needs to be told).
        let middle = |y: i32| origin.y + y * cell + cell / 2;
        let above = deepest / cell + 2;
        for (i, column) in columns.iter().enumerate() {
            let ground = self.blocks.ground_of(column.biome);
            let depth = ground.depth;
            let region = std::cell::OnceCell::new();
            let (x, z) = (i as i32 % SIZE, i as i32 / SIZE);
            let solid = |y: i32| {
                let pos = IVec3::new(column.at.x, middle(y), column.at.y);
                self.solid_at(column.band, pos)
            };
            // The solid cells right above, in blocks, as many as matter.
            let mut run = (depth + 1).max(cell);
            // Whether the cells above are open to the sky: air, or carved
            // out of the ground by a cave opening there.
            let mut open = true;
            for y in (0..SIZE + above).rev() {
                let here = solid(y);
                let at = IVec3::new(column.at.x, middle(y), column.at.y);
                let carved = here && open && self.far_cave(column, at);
                open = !here || carved;
                if y < SIZE {
                    let local = IVec3::new(x, y, z);
                    if carved {
                        // The cave's mouth: air, layered past as ground.
                    } else if here {
                        let top = middle(y) + run;
                        let state = if run > depth || column.steep || top + 1 >= self.rock_line {
                            self.strata.as_ref().map_or(ground.rock, |g| {
                                g.distant(
                                    ground.rock,
                                    at,
                                    region.get_or_init(|| g.region(&self.density, column.at)),
                                )
                            })
                        } else if top + 1 < sea {
                            self.bed_patch(column.at).map_or(ground.bed, |s| {
                                self.strata.as_ref().map_or(s, |g| {
                                    g.distant(
                                        s,
                                        at,
                                        region.get_or_init(|| g.region(&self.density, column.at)),
                                    )
                                })
                            })
                        } else if top < sea {
                            ground.shore
                        } else if run == 0 {
                            ground.top
                        } else {
                            ground.soil
                        };
                        chunk.set_at(local, state);
                    } else if tile.level == CANOPY_LEVEL
                        && open
                        && !column.steep
                        && middle(y - 1) >= sea
                        && middle(y - 1) < self.rock_line
                        && middle(y - 1) < column.band.ceiling()
                        && solid(y - 1)
                        && !self.far_cave(column, at - IVec3::Y * cell)
                        && let Some(leaves) = self.forests.iter().find_map(|(forest, biome, _)| {
                            if biome.is_some_and(|id| id != column.biome) {
                                return None;
                            }
                            forest.canopy(column.at, at.y - cell / 2, cell)
                        })
                    {
                        chunk.set_at(local, leaves);
                    } else if origin.y + y * cell < sea {
                        // Up to the sea's surface, at every level of detail,
                        // or the height it's drawn at under it.
                        let full = i64::from(FULL_FLUID);
                        let deep = surface - i64::from(origin.y + y * cell) * full;
                        let amount = (deep / i64::from(cell)).min(full) as u16;
                        let fluid = VoxelFluid::of(self.blocks.sea.fluid, cell_fluid(amount, cell));
                        chunk.start_fluid_at(local, fluid, FULL_FLUID);
                    }
                }
                run = if here {
                    (run + cell).min(depth + cell)
                } else {
                    0
                };
            }
        }
        self.far_features(tile, far, &mut chunk);
        TileCells {
            tile,
            cells: chunk,
            sides: self.far_sides(tile, columns),
        }
    }

    /// Which cells just outside `tile`'s faces are solid, from the
    /// density at their middles; `columns` are the tile's own.
    fn far_sides(&self, tile: Tile, columns: &[FarColumn]) -> Sides {
        let (cell, origin) = (tile.cell(), tile.origin());
        let mut sides = Sides::default();
        let middle = |pos: IVec3| origin + pos * cell + cell / 2;
        for a in 0..SIZE {
            for b in 0..SIZE {
                // Above and below: the tile's own columns.
                let column = columns[(b * SIZE + a) as usize].band;
                for y in [-1, SIZE] {
                    let pos = IVec3::new(a, y, b);
                    sides.set(pos, self.solid_at(column, middle(pos)));
                }
                // Beside: the columns next to the tile's.
                for (x, z, y) in [(-1, b, a), (SIZE, b, a), (a, -1, b), (a, SIZE, b)] {
                    let pos = IVec3::new(x, y, z);
                    let at = Self::far_middle(tile.level, tile.coord.xz(), IVec2::new(x, z));
                    sides.set(pos, self.solid_at(self.far_column(at).band, middle(pos)));
                }
            }
        }
        sides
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

    /// Whether a cave takes the voxel at `pos`, in `column`, worked out
    /// at that point alone: only over the sea's level and under land,
    /// where caves are dry (see `caves`).
    fn far_cave(&self, column: &FarColumn, pos: IVec3) -> bool {
        if let Some(network) = &self.galleries {
            return network.far_mouth(pos, column.lowest);
        }
        let (Some(carver), Band::Land { height, .. }) = (&self.carver, column.band) else {
            return false;
        };
        let sea = self.blocks.sea.level;
        height > sea && pos.y >= sea && carver.carved_at(pos, height - pos.y)
    }

    /// Puts the trees and structures reaching into `tile` in the cells
    /// their blocks fall in, where they take enough of a cell
    /// ([`FEATURE_SHARE`]): a cell takes the block most of theirs in it
    /// are. Trees only where nothing else is; structures over anything, as
    /// they're placed in the chunks.
    fn far_features(&self, tile: Tile, ground: &FarGround, chunk: &mut Chunk) {
        let (origin, cell) = (tile.origin(), tile.cell());
        let least = match tile.level {
            1 => 1,
            _ => (cell * cell * cell) as u32 / FEATURE_SHARE,
        };
        let local = |pos: IVec3| {
            let local = (pos - origin).div_euclid(IVec3::splat(cell));
            (local.cmpge(IVec3::ZERO).all() && local.cmplt(IVec3::splat(SIZE)).all())
                .then_some(local)
        };
        // How many of each block fall in each cell, trees' and structures'
        // apart.
        type Tally = HashMap<IVec3, HashMap<BlockState, u32>>;
        let count = |tally: &mut Tally, pos: IVec3, state: BlockState| {
            if let Some(local) = local(pos) {
                *tally.entry(local).or_default().entry(state).or_default() += 1;
            }
        };
        let (mut trees, mut structures) = (Tally::new(), Tally::new());
        for tree in &ground.trees {
            for &(pos, part) in &tree.parts {
                count(&mut trees, pos, self.blocks.tree_part(tree.kind, part));
            }
        }
        for structure in &ground.structures {
            for (pos, state) in structure.blocks() {
                count(&mut structures, pos, state);
            }
        }
        let most = |states: &HashMap<BlockState, u32>| {
            let total: u32 = states.values().sum();
            (total >= least).then(|| {
                // The commonest, the lowest state on a tie, so it's the
                // same every time.
                let (state, _) = (states.iter())
                    .max_by_key(|&(state, n)| (*n, std::cmp::Reverse(*state)))
                    .unwrap();
                *state
            })
        };
        for (local, states) in &trees {
            if let Some(state) = most(states)
                && chunk.at(*local) == BlockState::AIR
                && chunk.fluid_at(*local).is_none()
            {
                chunk.set_at(*local, state);
            }
        }
        for (local, states) in &structures {
            if let Some(state) = most(states) {
                chunk.set_at(*local, state);
                chunk.start_fluid_at(*local, None, 0);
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
        world::{ChunkCoord, FLUID_STEPS, fluid_step},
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
        let cells = terrain.far_tile(tile).cells;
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
            assert_eq!(terrain.far_tile(tile(top)).cells, Chunk::default());
            let rock = terrain.far_tile(tile(bottom)).cells;
            assert!((0..4096).all(|i| rock.at(Chunk::position_of(i)) == block("stone")));
            let land = (bottom + 1..top).map(|y| terrain.far_tile(tile(y)).cells);
            assert!(land.into_iter().any(|cells| (0..4096).any(|i| {
                let state = cells.at(Chunk::position_of(i));
                state == grass() || state == block("soil")
            })));
        }
    }

    /// What's beside a tile is what the tiles beside it hold at their
    /// edges: a cliff dropping away past its edge reads as open there.
    #[test]
    fn sides_are_the_neighbours_edges() {
        let terrain = terrain();
        let tile = Tile {
            level: 1,
            coord: IVec3::new(2, 0, 1),
        };
        let here = terrain.far_tile(tile);
        // The ground, not trees' leaves (which a tile's sides leave out).
        let solid = |state: BlockState| terrain.blocks.rank(state) == 3;
        let (mut open, mut ground) = (0, 0);
        type Place = fn(i32, i32) -> IVec3;
        let faces: [(IVec3, Place, Place); 4] = [
            (
                IVec3::X,
                |a, b| IVec3::new(0, a, b),
                |a, b| IVec3::new(16, a, b),
            ),
            (
                IVec3::NEG_X,
                |a, b| IVec3::new(15, a, b),
                |a, b| IVec3::new(-1, a, b),
            ),
            (
                IVec3::Z,
                |a, b| IVec3::new(a, b, 0),
                |a, b| IVec3::new(a, b, 16),
            ),
            (
                IVec3::Y,
                |a, b| IVec3::new(a, 0, b),
                |a, b| IVec3::new(a, 16, b),
            ),
        ];
        for (step, inside, outside) in faces {
            let next = terrain.far_tile(Tile {
                coord: tile.coord + step,
                ..tile
            });
            for a in 0..16 {
                for b in 0..16 {
                    let beside = solid(next.cells.at(inside(a, b)));
                    assert_eq!(
                        here.sides.solid(outside(a, b)),
                        Some(beside),
                        "{step} {a} {b}"
                    );
                    open += !beside as u32;
                    ground += beside as u32;
                }
            }
        }
        assert!(open > 0 && ground > 0, "{open} open, {ground} ground");
    }

    /// The cells of the tiles of `level` in the columns around the start.
    fn cells_around(terrain: &Terrain, level: u8) -> Vec<(Tile, Chunk)> {
        let mut tiles = Vec::new();
        for x in -2..2 {
            for z in -2..2 {
                let column = IVec2::new(x, z);
                let (low, high) = terrain.far_band(level, column);
                let size = SIZE << level;
                for y in low.div_euclid(size)..=high.div_euclid(size) {
                    let tile = Tile {
                        level,
                        coord: IVec3::new(x, y, z),
                    };
                    tiles.push((tile, terrain.far_tile(tile).cells));
                }
            }
        }
        tiles
    }

    /// Far water is drawn where the near water is, short of the brim as the
    /// sea's `fill` says, or by less than one of the heights it's drawn at
    /// below it, never above; and full below.
    #[test]
    fn far_water_stands_where_the_sea_does() {
        let planet = (fixture().planets.iter())
            .find(|planet| planet.id == "fixture:pools")
            .unwrap();
        let seed = TerrainSettings::default().seed;
        let steps = i64::from(FLUID_STEPS);
        let terrain = Terrain::new(seed, planet);
        // In sixteenths of a block, as fluid is drawn.
        let surface = planet.sea.surface() * steps / i64::from(FULL_FLUID);
        for level in 1..=3 {
            let mut tops = 0;
            for (tile, cells) in cells_around(&terrain, level) {
                for (index, fluid) in cells.fluids() {
                    let cell = i64::from(tile.cell());
                    let bottom = tile.origin().y + Chunk::position_of(index).y * tile.cell();
                    let bottom = i64::from(bottom) * steps;
                    let top = bottom + i64::from(fluid_step(fluid.amount)) * cell;
                    assert!(top <= surface, "level {level}: {top} over {surface}");
                    if bottom + steps * cell >= surface {
                        assert!(top > surface - cell, "level {level}: {top} of {surface}");
                        tops += 1;
                    }
                }
            }
            assert!(tops > 0, "level {level}");
        }
    }

    /// Trees show past level 1 too: a level 2 tile's cells hold leaves
    /// where the forests are.
    #[test]
    fn trees_show_past_level_one() {
        let content = defaria_core::content::Content::load(defaria_core::content::MODS_DIR);
        let terrain = Terrain::new(TerrainSettings::default().seed, content.planet().unwrap());
        // The planet's and its biomes' trees.
        let leaves: Vec<BlockState> = terrain
            .blocks
            .trees
            .iter()
            .map(|tree| tree.leaves)
            .collect();
        assert!(!leaves.is_empty());
        for level in 2..=CANOPY_LEVEL {
            let cells = cells_around(&terrain, level);
            let leafy = (cells.iter())
                .flat_map(|(_, cells)| (0..4096).map(|i| cells.at(Chunk::position_of(i))))
                .filter(|state| leaves.contains(state))
                .count();
            assert!(leafy > 0, "level {level}: no trees");
        }
    }

    #[test]
    fn distant_gallery_mouths_use_the_same_shoreline_as_chunks() {
        let mut planet = fixture()
            .planets
            .iter()
            .find(|p| p.id == "fixture:underground")
            .unwrap()
            .clone();
        let land = planet.shape.land_mut().unwrap();
        land.height = planet.sea.level as f32;
        for knot in land
            .continental_height
            .iter_mut()
            .chain(&mut land.peak_height)
        {
            knot.y = 0.;
            knot.slope = 0.;
        }
        let terrain = Terrain::new(17, &planet);
        let net = terrain.galleries.as_ref().unwrap();
        let mut shore = 0;
        for x in -64..64 {
            for z in -64..64 {
                let c = terrain.far_column(IVec2::new(x, z));
                if c.band.floor() >= planet.sea.level && c.lowest < planet.sea.level {
                    let near = terrain.column_at(x, z).caves.unwrap();
                    assert_eq!(net.roof(c.at, c.lowest), near.gallery_roof);
                    assert!(!terrain.far_cave(&c, IVec3::new(x, c.band.floor(), z)));
                    shore += 1;
                }
            }
        }
        assert!(shore > 0);
    }

    /// Caves open where they reach the sky: every cell a cave takes has
    /// nothing over it but air, and most are open in the chunks too.
    #[test]
    fn caves_open_to_the_sky() {
        // Change only the caves. Older generators also change the relief,
        // and trees reaching over a mouth can change the tile's height band.
        let mut planet = super::super::tests::caved();
        planet.trees = None;
        let seed = TerrainSettings::default().seed;
        let terrain = Terrain::new(seed, &planet);
        planet.shape.land_mut().unwrap().caves = None;
        let without = Terrain::new(seed, &planet);
        let (mut mouths, mut open) = (0, 0);
        for ((tile, cells), (other, before)) in cells_around(&terrain, 1)
            .into_iter()
            .zip(cells_around(&without, 1))
        {
            assert_eq!(tile, other);
            for i in 0..4096 {
                let at = Chunk::position_of(i);
                let (now, then) = (cells.at(at), before.at(at));
                if now == then || !now.is_air() || terrain.blocks.rank(then) != 3 {
                    continue;
                }
                mouths += 1;
                let above = at + IVec3::Y;
                if above.y < SIZE {
                    assert!(cells.at(above).is_air(), "{tile:?} {at}: buried");
                }
                let middle = tile.origin() + at * tile.cell() + tile.cell() / 2;
                let (coord, local) = defaria_core::world::ChunkCoord::split(middle);
                open += terrain.chunk(coord).at(local).is_air() as u32;
            }
        }
        assert!(mouths > 0, "no cave mouths");
        assert!(open * 2 > mouths, "{open} of {mouths} open in the chunks");
    }
}
