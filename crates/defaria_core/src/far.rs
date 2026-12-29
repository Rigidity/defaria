//! Distant land: the land beyond the loaded chunks, drawn at a lower
//! level of detail, out to the horizon.
//!
//! It's cut into [`Tile`]s, each a chunk's 16×16×16 voxels but at a level
//! of detail: a level `l` tile's cells are each 2^l blocks on a side, so it
//! covers 2^l chunks each way. Level `l`'s tiles are wanted around a
//! player out to [`radius`]`(l)` chunks, double the level before's,
//! starting from the land's own radius ([`StreamingSettings::surface`]):
//! each level reaches twice as far at half the detail
//! ([`wanted_columns`]). The server makes them from the terrain generator
//! and sends them (`ServerMessage::FarTile`); the client draws each in
//! eight pieces, one for each of its children (the chunk, or the
//! finer tile, its eighth covers), and hides a piece wherever its child is
//! drawn, so finer land replaces coarser as it comes, a piece at a time,
//! with nothing drawn twice and no gap between.
//!
//! [`StreamingSettings::surface`]: crate::streaming::StreamingSettings

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{
    content::FULL_FLUID,
    world::{CHUNK_SIZE, ChunkCoord, FLUID_STEPS},
};

/// Optional clock for the headless runner's `systems` report. The server
/// times generating columns and the client meshing tiles. Each task runs
/// synchronously on a worker, so only time inside it counts, not its wait.
#[derive(Resource, Clone)]
pub struct FarTaskTimer {
    pub cpu_now: fn() -> u64,
    pub record: std::sync::Arc<dyn Fn(u64, u64) + Send + Sync>,
}

impl FarTaskTimer {
    pub fn spawn<T: Send + 'static>(
        timer: Option<&Self>,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> bevy::tasks::Task<T> {
        let timer = timer.cloned();
        bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
            let Some(timer) = timer else { return work() };
            let wall = std::time::Instant::now();
            let cpu = (timer.cpu_now)();
            let result = work();
            (timer.record)(
                (timer.cpu_now)().saturating_sub(cpu),
                wall.elapsed().as_nanos() as u64,
            );
            result
        })
    }
}

/// The most levels of distant land.
pub const MAX_LEVELS: u8 = 5;

/// A tile of distant land: see the module docs.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Tile {
    /// 1 or more: its cells are 2^level blocks.
    pub level: u8,
    /// Its place, in tiles of its level: it starts at block
    /// `coord * 16 * 2^level`.
    pub coord: IVec3,
}

/// How much fluid a cell of `size` blocks with `amount` in it holds, of
/// [`FULL_FLUID`]: a height it's drawn at, the next one down, and at least
/// the lowest. So a coarser cell's surface is never over a finer one's of
/// the same sea, and the step between them faces away from the player
/// rather than drawing a line across it. (But for a finer tile kept from
/// before a jump, further off than a coarser one.)
pub fn cell_fluid(amount: u16, size: i32) -> u16 {
    if amount == 0 {
        return 0;
    }
    let (full, steps) = (FULL_FLUID as u32, FLUID_STEPS as u32);
    // (Not a step down for what rounding lost, or for the few thousandths
    // of a block flow leaves a sea off its level by.)
    let amount = amount as u32 + 1 + 4 / size as u32;
    let step = (amount * steps / full).clamp(1, steps);
    (step * full / steps) as u16
}

/// Which cells just outside a tile's six faces are solid: the land beside
/// it, so its faces against open land there (a cliff dropping away past
/// its edge) are drawn. By face (`-x`, `+x`, `-y`, `+y`, `-z`, `+z`),
/// each 16 rows of 16 bits, by the face's other two axes in order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sides(pub [[u16; 16]; 6]);

impl Sides {
    /// The face a position just outside a tile is beside, and its place
    /// on it; None inside the tile, or past an edge or corner.
    fn place(outside: IVec3) -> Option<(usize, usize, usize)> {
        let size = crate::world::CHUNK_SIZE as i32;
        let out: Vec<usize> = (0..3)
            .filter(|&axis| !(0..size).contains(&outside[axis]))
            .collect();
        let [axis] = out[..] else {
            return None;
        };
        let face = axis * 2 + (outside[axis] >= size) as usize;
        if outside[axis] != -1 && outside[axis] != size {
            return None;
        }
        let (a, b) = match axis {
            0 => (outside.y, outside.z),
            1 => (outside.x, outside.z),
            _ => (outside.x, outside.y),
        };
        Some((face, a as usize, b as usize))
    }

    /// Whether the cell at `outside`, just outside a face, is solid; None
    /// where that isn't known (inside the tile, or past an edge).
    pub fn solid(&self, outside: IVec3) -> Option<bool> {
        let (face, a, b) = Self::place(outside)?;
        Some(self.0[face][a] >> b & 1 == 1)
    }

    /// Records whether the cell at `outside`, just outside a face, is
    /// solid.
    pub fn set(&mut self, outside: IVec3, solid: bool) {
        if let Some((face, a, b)) = Self::place(outside) {
            self.0[face][a] = self.0[face][a] & !(1 << b) | (solid as u16) << b;
        }
    }
}

/// A tile as the server sends it: its cells and what's beside it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileCells {
    pub tile: Tile,
    pub cells: crate::world::Chunk,
    pub sides: Sides,
}

/// What covers an eighth of a tile at a finer level: a chunk (under a
/// level 1 tile) or a finer tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Child {
    Chunk(ChunkCoord),
    Tile(Tile),
}

impl Tile {
    /// The blocks along each side of one of its cells.
    pub fn cell(self) -> i32 {
        1 << self.level
    }

    /// The chunks along each side of it.
    pub fn chunks(self) -> i32 {
        1 << self.level
    }

    /// Its first block.
    pub fn origin(self) -> IVec3 {
        self.coord * CHUNK_SIZE as i32 * self.cell()
    }

    /// The tile of level `level` holding chunk `chunk`.
    pub fn of_chunk(level: u8, chunk: IVec3) -> Self {
        Self {
            level,
            coord: chunk.div_euclid(IVec3::splat(1 << level)),
        }
    }

    /// What covers its eighth `piece` (0 to 7: `x` the lowest bit, then
    /// `y`, then `z`) at the next level finer: its cells from
    /// `piece_min(piece)` to 8 more each way.
    pub fn child(self, piece: usize) -> Child {
        let offset = IVec3::new(
            piece as i32 & 1,
            piece as i32 >> 1 & 1,
            piece as i32 >> 2 & 1,
        );
        let coord = self.coord * 2 + offset;
        match self.level {
            1 => Child::Chunk(ChunkCoord(coord)),
            level => Child::Tile(Tile {
                level: level - 1,
                coord,
            }),
        }
    }

    /// Its first cell in its eighth `piece`.
    pub fn piece_min(piece: usize) -> IVec3 {
        IVec3::new(
            piece as i32 & 1,
            piece as i32 >> 1 & 1,
            piece as i32 >> 2 & 1,
        ) * (CHUNK_SIZE as i32 / 2)
    }
}

/// How far out level `level` reaches, in chunks sideways, for the land
/// loaded `surface` chunks out: twice the level before's.
pub fn radius(surface: i32, level: u8) -> i32 {
    surface << level
}

/// The columns of tiles (their `x` and `z`, by level) wanted around a
/// player in chunk column `center`, with the land loaded `surface` chunks
/// out and `levels` levels of distant land: every column of level `l`
/// that reaches within [`radius`]`(l)` of the center, but those wholly
/// within the reach of the level before (which covers them, finer), the
/// nearest first. Level 1 also leaves out the columns wholly within the
/// land's chunks that are drawn (a chunk in from the loaded edge).
pub fn wanted_columns(center: IVec2, surface: i32, levels: u8) -> Vec<(u8, IVec2)> {
    wanted_within(center, surface, levels, 0)
}

/// [`wanted_columns`], `margin` chunks looser each way: reaching further,
/// and leaving out only what's further inside the finer level's reach.
/// What a player has is kept while it's wanted this way, so walking back
/// and forth over a chunk's edge doesn't drop land and send it again.
pub fn wanted_within(center: IVec2, surface: i32, levels: u8, margin: i32) -> Vec<(u8, IVec2)> {
    let mut wanted = Vec::new();
    if surface <= 0 {
        return wanted;
    }
    for level in 1..=levels.min(MAX_LEVELS) {
        let size = 1 << level;
        let reach = radius(surface, level) + margin;
        let inner = match level {
            1 => surface - 2,
            _ => radius(surface, level - 1),
        } - margin;
        // Chunk offsets from the center to a tile column's nearest and
        // furthest chunk.
        let first = (center - reach).div_euclid(IVec2::splat(size));
        let last = (center + reach).div_euclid(IVec2::splat(size));
        for x in first.x..=last.x {
            for z in first.y..=last.y {
                let column = IVec2::new(x, z);
                let (min, max) = (column * size, column * size + size - 1);
                let nearest = center.clamp(min, max) - center;
                let furthest = (min - center).abs().max((max - center).abs());
                if nearest.length_squared() > reach * reach {
                    continue;
                }
                if furthest.length_squared() <= inner * inner {
                    continue;
                }
                wanted.push((level, column));
            }
        }
    }
    wanted.sort_by_key(|&(level, column)| {
        let size = 1 << level;
        let middle = column * size + size / 2;
        (middle - center).length_squared()
    });
    wanted
}

#[cfg(test)]
mod tests {
    use super::*;

    use bevy::platform::collections::HashSet;

    /// Cells of each level are drawn no higher than those of the finer one,
    /// for a sea at any height a sixteenth of a block apart, and at the
    /// first level where the sea is, though flow left it a little lower.
    #[test]
    fn coarser_water_is_never_higher() {
        use crate::world::fluid_step;
        // The surface's height in a column of 64 blocks, in thousandths.
        let drawn = |surface: u32, level: u8| {
            let cell = 1u32 << level;
            let bottom = (surface - 1) / 1000 / cell * cell;
            let amount = cell_fluid(((surface - bottom * 1000) / cell) as u16, cell as i32);
            assert!((1..=FULL_FLUID).contains(&amount));
            bottom * 16 + fluid_step(amount) as u32 * cell
        };
        for sixteenths in 8..1024 {
            let surface = sixteenths * 1000 / 16;
            for level in 2..=MAX_LEVELS {
                let (fine, coarse) = (drawn(surface, level - 1), drawn(surface, level));
                // (A cell with any in it is drawn a sixteenth full at least.)
                let lowest = coarse % (16 << level) == 1 << level;
                assert!(coarse <= fine || lowest, "{surface} at {level}: {coarse}");
            }
        }
        for left in [11_870, 11_875] {
            assert_eq!(drawn(left, 1), 190, "11.875 blocks");
        }
        assert_eq!((cell_fluid(0, 2), cell_fluid(1, 2)), (0, 62));
        assert_eq!(cell_fluid(FULL_FLUID, 2), FULL_FLUID);
    }

    /// Every chunk column out to the furthest level's reach is covered by
    /// a wanted tile of some level or is one of the land's drawn chunks,
    /// and no tile is wanted wholly inside the finer level's reach.
    #[test]
    fn the_levels_cover_out_to_the_horizon() {
        let (surface, levels) = (6, 3);
        for center in [IVec2::ZERO, IVec2::new(13, -7), IVec2::new(-100, 3)] {
            let wanted: HashSet<(u8, IVec2)> = wanted_columns(center, surface, levels)
                .into_iter()
                .collect();
            let reach = radius(surface, levels);
            for x in -reach..=reach {
                for z in -reach..=reach {
                    let offset = IVec2::new(x, z);
                    if offset.length_squared() > reach * reach {
                        continue;
                    }
                    let chunk = center + offset;
                    let drawn = offset.length_squared() <= (surface - 2) * (surface - 2);
                    let tiled = (1..=levels).any(|level| {
                        wanted.contains(&(level, chunk.div_euclid(IVec2::splat(1 << level))))
                    });
                    assert!(drawn || tiled, "{chunk} around {center}");
                }
            }
            // Each level's wanted tiles reach its radius and no further.
            for &(level, column) in &wanted {
                let size = 1 << level;
                let nearest = center.clamp(column * size, column * size + size - 1) - center;
                assert!(nearest.length_squared() <= radius(surface, level).pow(2));
            }
        }
    }

    /// With a margin, every column wanted without it is still wanted, and
    /// more.
    #[test]
    fn a_margin_keeps_more() {
        let center = IVec2::new(7, -3);
        let tight: HashSet<_> = wanted_columns(center, 8, 3).into_iter().collect();
        let loose: HashSet<_> = wanted_within(center, 8, 3, 2).into_iter().collect();
        assert!(tight.is_subset(&loose) && loose.len() > tight.len());
    }

    /// The nearest columns come first, and there are none without the
    /// land loaded beyond the box around the player.
    #[test]
    fn nearest_first_and_none_without_the_land() {
        let wanted = wanted_columns(IVec2::ZERO, 8, 2);
        let distance = |&(level, column): &(u8, IVec2)| {
            let size = 1 << level;
            (column * size + size / 2).length_squared()
        };
        assert!(
            wanted
                .windows(2)
                .all(|w| distance(&w[0]) <= distance(&w[1]))
        );
        assert!(wanted.iter().any(|&(level, _)| level == 2));
        assert!(wanted_columns(IVec2::ZERO, 0, 3).is_empty());
    }

    /// What's beside a tile is read back as it was set, on each face.
    #[test]
    fn sides_keep_whats_beside_each_face() {
        let mut sides = Sides::default();
        for outside in [
            IVec3::new(-1, 3, 4),
            IVec3::new(16, 0, 15),
            IVec3::new(5, 16, 9),
            IVec3::new(2, 7, -1),
        ] {
            assert_eq!(sides.solid(outside), Some(false));
            sides.set(outside, true);
            assert_eq!(sides.solid(outside), Some(true), "{outside}");
        }
        assert_eq!(sides.solid(IVec3::new(-1, 3, 5)), Some(false));
        assert_eq!(sides.solid(IVec3::new(3, 3, 3)), None);
        assert_eq!(sides.solid(IVec3::new(-1, -1, 3)), None);
    }

    /// A tile's eighths are covered by its children: chunks under level
    /// 1, finer tiles above, each over its own eighth.
    #[test]
    fn a_tiles_children_cover_its_eighths() {
        let tile = Tile {
            level: 2,
            coord: IVec3::new(-1, 0, 3),
        };
        assert_eq!(tile.origin(), IVec3::new(-64, 0, 192));
        for piece in 0..8 {
            let Child::Tile(child) = tile.child(piece) else {
                panic!("a level 2 tile's children are tiles");
            };
            assert_eq!(child.level, 1);
            let cell = Tile::piece_min(piece) * tile.cell();
            assert_eq!(child.origin(), tile.origin() + cell);
        }
        let one = Tile {
            level: 1,
            coord: IVec3::new(2, -1, 0),
        };
        assert_eq!(one.child(7), Child::Chunk(ChunkCoord(IVec3::new(5, -1, 1))));
        assert_eq!(Tile::of_chunk(1, IVec3::new(5, -1, 1)), one);
    }
}
