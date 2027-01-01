//! Veins in the ground: where the planet's `depth` placements say, a
//! cluster of one block (an ore) in place of what it replaces (rock).
//!
//! As with structures, the world is split into square columns of cells
//! (each placement's `cell` blocks across), each with the placement's
//! count of veins. Everything about one (where in its cell, how deep,
//! how big and its shape) comes from the seed, the placement and its
//! cell alone, so any chunk can work out every vein reaching into it,
//! and one split across chunks is the same on both sides. A vein starts
//! its depth under the top of the ground in its column and grows a block
//! at a time from there, within [`VEIN_REACH`] of its start each way.
//! It goes only where the generated ground is a block it replaces.

use bevy::prelude::*;

use defaria_core::{
    content::{VEIN_REACH, Veins},
    perlin::splitmix64,
};

/// One vein, placed.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedVein {
    /// Which of the planet's `depth` placements it's of.
    pub kind: usize,
    /// Where it starts.
    pub start: IVec3,
    /// Its blocks, by world position, the start first.
    pub blocks: Vec<IVec3>,
}

impl PlacedVein {
    /// Whether it may reach the columns from `min` to `max`.
    fn reaches(&self, min: IVec2, max: IVec2) -> bool {
        let start = self.start.xz();
        (start - IVec2::splat(VEIN_REACH)).cmple(max).all()
            && (start + IVec2::splat(VEIN_REACH)).cmpge(min).all()
    }
}

/// Where a planet's veins are.
pub struct Lodes {
    seed: u64,
    veins: Vec<Veins>,
}

impl Lodes {
    pub fn new(seed: u64, veins: Vec<Veins>) -> Self {
        Self {
            // Not the trees' or structures' cells.
            seed: seed ^ 0x0e1e_5ee5_d00d,
            veins,
        }
    }

    /// The placements' veins.
    pub fn veins(&self) -> &[Veins] {
        &self.veins
    }

    /// Whether the planet has any veins.
    pub fn is_empty(&self) -> bool {
        self.veins.is_empty()
    }

    /// The veins that may reach into the columns from `min` to `max`,
    /// both included, in the order they're placed: by placement, then
    /// cell, then within the cell. `height` gives the ground's height in
    /// a column (its top voxel is at `height - 1`).
    pub fn reaching(
        &self,
        min: IVec2,
        max: IVec2,
        sea: i32,
        // Inclusive vertical window. Inspection without a window sees the first band.
        window: Option<(i32, i32)>,
        height: impl Fn(i32, i32) -> i32,
        biome: impl Fn(i32, i32) -> u8,
    ) -> Vec<PlacedVein> {
        let mut placed = Vec::new();
        let (low, high) = (
            min - IVec2::splat(VEIN_REACH),
            max + IVec2::splat(VEIN_REACH),
        );
        for (kind, veins) in self.veins.iter().enumerate() {
            let cell = veins.cell;
            let (start, end) = veins.depth;
            let period = end - start + 1;
            let (first, last) = match window {
                Some((bottom, top)) if veins.repeat_below => (
                    (sea - start - top - VEIN_REACH).div_euclid(period).max(0),
                    (sea - start - bottom + VEIN_REACH).div_euclid(period),
                ),
                _ => (0, 0),
            };
            for band in first..=last {
                for cx in low.x.div_euclid(cell)..=high.x.div_euclid(cell) {
                    for cz in low.y.div_euclid(cell)..=high.y.div_euclid(cell) {
                        self.in_cell(
                            kind,
                            cx,
                            cz,
                            band,
                            sea - band * period,
                            window,
                            &height,
                            &biome,
                            &mut placed,
                            min,
                            max,
                        );
                    }
                }
            }
        }
        placed
    }

    /// Adds the veins of placement `kind` in cell `(cx, cz)` reaching the
    /// columns from `min` to `max` to `placed`.
    fn in_cell(
        &self,
        kind: usize,
        cx: i32,
        cz: i32,
        band: i32,
        datum: i32,
        window: Option<(i32, i32)>,
        height: &impl Fn(i32, i32) -> i32,
        biome: &impl Fn(i32, i32) -> u8,
        placed: &mut Vec<PlacedVein>,
        min: IVec2,
        max: IVec2,
    ) {
        let veins = &self.veins[kind];
        let mut rng = self.seed
            ^ (kind as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (cx as u32 as u64) << 32
            ^ cz as u32 as u64
            ^ (band as u64).wrapping_mul(0xD1B5_4A32_D192_ED03);
        splitmix64(&mut rng);
        let (whole, per_thousand) = veins.count;
        let count = whole + u32::from(below(&mut rng, 1000) < per_thousand);
        for _ in 0..count {
            // Each vein's own numbers, so whether one reaches doesn't
            // change the next.
            let mut own = splitmix64(&mut rng);
            let cell = veins.cell;
            let x = cx * cell + below(&mut own, cell as u64) as i32;
            let z = cz * cell + below(&mut own, cell as u64) as i32;
            let (shallow, deep) = veins.depth;
            let depth = shallow + below(&mut own, (deep - shallow + 1) as u64) as i32;
            let (small, big) = veins.vein.size;
            let size = small + below(&mut own, (big - small + 1) as u64) as i32;
            let start = IVec2::new(x, z);
            // Far ones are left out before working out the ground's
            // height, which is most of the cost.
            if (start - IVec2::splat(VEIN_REACH)).cmpgt(max).any()
                || (start + IVec2::splat(VEIN_REACH)).cmplt(min).any()
            {
                continue;
            }
            let y = if veins.repeat_below {
                datum - depth
            } else {
                height(x, z) - 1 - depth
            };
            if window.is_some_and(|(low, high)| y < low - VEIN_REACH || y > high + VEIN_REACH) {
                continue;
            }
            // A biome's, only where it starts in that biome.
            if veins.biome.is_some_and(|only| biome(x, z) != only) {
                continue;
            }
            let start = IVec3::new(x, y, z);
            let vein = PlacedVein {
                kind,
                start,
                blocks: grow(start, size, &mut own),
            };
            debug_assert!(vein.reaches(min, max));
            placed.push(vein);
        }
    }
}

/// A cluster of `size` blocks from `start`: each a step from one before
/// it, at random, within [`VEIN_REACH`] of `start`.
fn grow(start: IVec3, size: i32, rng: &mut u64) -> Vec<IVec3> {
    const STEPS: [IVec3; 6] = [
        IVec3::X,
        IVec3::NEG_X,
        IVec3::Y,
        IVec3::NEG_Y,
        IVec3::Z,
        IVec3::NEG_Z,
    ];
    let mut blocks = vec![start];
    // Always enough: the box has room for far more than the largest vein.
    for _ in 0..size * 32 {
        if blocks.len() >= size as usize {
            break;
        }
        let from = blocks[below(rng, blocks.len() as u64) as usize];
        let at = from + STEPS[below(rng, 6) as usize];
        if (at - start).abs().max_element() <= VEIN_REACH && !blocks.contains(&at) {
            blocks.push(at);
        }
    }
    blocks
}

/// A random number below `n` (more than 0).
fn below(rng: &mut u64, n: u64) -> u64 {
    splitmix64(rng) % n.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vein_grows_to_its_size_within_its_reach() {
        for seed in 0..200u64 {
            let mut rng = seed;
            let size = 1 + (seed % 64) as i32;
            let start = IVec3::new(5, -20, -7);
            let blocks = grow(start, size, &mut rng);
            assert_eq!(blocks.len(), size as usize, "seed {seed}");
            assert_eq!(blocks[0], start);
            for (i, pos) in blocks.iter().enumerate() {
                assert!((*pos - start).abs().max_element() <= VEIN_REACH);
                assert!(!blocks[..i].contains(pos), "{pos} twice");
                // Each touches one before it.
                assert!(
                    i == 0
                        || blocks[..i]
                            .iter()
                            .any(|other| (*pos - *other).abs().element_sum() == 1)
                );
            }
        }
    }
}
