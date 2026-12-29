//! Pools in the ground: where the planet's `pools` placements say, a
//! body of one fluid (lava, oil), still from the moment it's generated.
//!
//! As with veins, the world is split into square columns of cells (each
//! placement's `cell` blocks across), each with the placement's count of
//! pools, and everything about one comes from the seed, the placement
//! and its cell alone, so every chunk a pool reaches works out the same
//! pool. A pool is a few overlapping lobes (squashed balls) around its
//! middle, so no two look alike:
//!
//! - **sunk into the top** (no `depth`): the lobes' lower halves, filled
//!   to the lowest top of the ground over them, and the ground above
//!   that cleared to the sky, a basin. Left out on a slope steeper than
//!   [`MAX_SLOPE`], or at or under the sea's level.
//! - **a pocket under the ground** (`depth`): the whole lobes, filled
//!   but for the pool's `gap` of air at the top, and left out if it would
//!   come within [`ROOF`] of the top of the ground.
//!
//! Generating it (`Terrain::chunk`) closes it: where the ground beside
//! or under its fluid isn't solid (a cave, air down a slope), or over it
//! below its surface (a cave over a pocket's lower edge, which the fluid
//! would rise into to level with the rest), and wherever another fluid
//! touches it, that voxel becomes the pool's `rim`, so nothing flows when
//! it loads. Pools that would come near an earlier one
//! (in placement, cell and count order, placed or not), or near a
//! structure, are left out, so no two meet.

use std::collections::HashSet;

use bevy::prelude::*;

use defaria_core::{
    content::{MAX_POOL_SIZE, POOL_REACH, Pools},
    perlin::splitmix64,
};

/// The most the ground's top may rise across a pool sunk into it.
pub const MAX_SLOPE: i32 = 4;
/// The least ground a pocket keeps over it.
pub const ROOF: i32 = 3;
/// How far apart, at least, two pools' voxels are, so their rims never
/// meet the other's fluid.
const APART: i32 = 2;

/// One pool, placed.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedPool {
    /// Which of the planet's `pools` placements it's of.
    pub kind: usize,
    /// Its middle: for a pool sunk into the top, at its fluid's surface.
    pub middle: IVec3,
    /// The voxels of its fluid.
    pub fluid: HashSet<IVec3>,
    /// The voxels it clears: over a pocket's fluid, and over a basin's to
    /// the sky.
    pub air: HashSet<IVec3>,
    /// Whether it's sunk into the top, open to the sky.
    pub open: bool,
    /// The height of its fluid's top: only there may anything but more
    /// of it or the ground be over its fluid.
    pub surface: i32,
}

impl PlacedPool {
    /// Whether `pos` is one of its voxels, fluid or air.
    pub fn contains(&self, pos: IVec3) -> bool {
        self.fluid.contains(&pos) || self.air.contains(&pos)
    }

    /// Whether its voxels reach the column at `(x, z)`.
    pub fn covers(&self, x: i32, z: i32) -> bool {
        (self.fluid.iter().chain(&self.air)).any(|pos| pos.x == x && pos.z == z)
    }
}

/// Where a planet's pools are.
pub struct Ponds {
    seed: u64,
    pools: Vec<Pools>,
}

/// One lobe of a pool: a ball squashed to its radii.
#[derive(Debug, Clone, Copy)]
struct Lobe {
    middle: IVec3,
    radii: Vec3,
}

impl Lobe {
    fn contains(&self, pos: IVec3) -> bool {
        let d = (pos - self.middle).as_vec3() / self.radii;
        d.length_squared() <= 1.0
    }
}

/// A pool worked out from its cell, before the ground is asked about.
struct Candidate {
    /// Where it is in the order pools are placed: placement, cell, count.
    order: (usize, i32, i32, u32),
    kind: usize,
    middle: IVec3,
    lobes: Vec<Lobe>,
    gap: i32,
}

impl Candidate {
    /// The columns its lobes may reach, both included.
    fn footprint(&self) -> (IVec2, IVec2) {
        let mut min = IVec2::MAX;
        let mut max = IVec2::MIN;
        for lobe in &self.lobes {
            let reach = lobe.radii.xz().floor().as_ivec2();
            min = min.min(lobe.middle.xz() - reach);
            max = max.max(lobe.middle.xz() + reach);
        }
        (min, max)
    }

    /// The heights its voxels may reach, both included, if it's placed:
    /// a pocket's lobes around its middle, or a basin from under its
    /// fluid's deepest to the top of the steepest ground it's placed on.
    fn heights(&self, open: bool, top: &impl Fn(i32, i32) -> i32) -> (i32, i32) {
        let top = top(self.middle.x, self.middle.z);
        if open {
            (top - 2 - MAX_SLOPE - MAX_POOL_SIZE, top + MAX_SLOPE)
        } else {
            let y = top - 1 + self.middle.y;
            let reach = MAX_POOL_SIZE / 2 + 2;
            (y - reach, y + reach)
        }
    }
}

impl Ponds {
    pub fn new(seed: u64, pools: Vec<Pools>) -> Self {
        Self {
            // Not the trees', structures' or veins' cells.
            seed: seed ^ 0x9001_5ea1_1a7a,
            pools,
        }
    }

    /// The placements' pools.
    pub fn pools(&self) -> &[Pools] {
        &self.pools
    }

    /// Whether the planet has any pools.
    pub fn is_empty(&self) -> bool {
        self.pools.is_empty()
    }

    /// The pools reaching into the columns from `min` to `max`, both
    /// included, in the order they're placed. `top` gives the height of
    /// the ground's top in a column (its top voxel is at `top - 1`),
    /// `sea` the sea's level, and `blocked` whether a structure stands in
    /// the columns between two corners.
    pub fn reaching(
        &self,
        min: IVec2,
        max: IVec2,
        top: impl Fn(i32, i32) -> i32,
        sea: i32,
        start: IVec2,
        biome: impl Fn(i32, i32) -> u8,
        blocked: impl Fn(IVec2, IVec2) -> bool,
    ) -> Vec<PlacedPool> {
        if self.pools.is_empty() {
            return Vec::new();
        }
        // Pools near enough to one reaching in to rule it out: its
        // middle is within a reach of the columns, its voxels within
        // another, and those of one near it within APART and a reach more.
        let far = IVec2::splat(3 * POOL_REACH + APART);
        let mut candidates = self.candidates(min - far, max + far);
        // Discard foreign anchors before they compete with nearby pools.
        candidates.retain(|c| {
            self.pools[c.kind]
                .biome
                .is_none_or(|b| biome(c.middle.x, c.middle.z) == b)
        });
        let heights = |candidate: &Candidate| {
            candidate.heights(self.pools[candidate.kind].depth.is_none(), &top)
        };
        let near = |a: &Candidate, b: &Candidate| {
            let ((a0, a1), (b0, b1)) = (a.footprint(), b.footprint());
            let apart = IVec2::splat(APART);
            if (a0 - apart).cmpgt(b1).any() || (a1 + apart).cmplt(b0).any() {
                return false;
            }
            let ((low, high), (other_low, other_high)) = (heights(a), heights(b));
            low - APART <= other_high && high + APART >= other_low
        };
        let mut placed = Vec::new();
        for candidate in &candidates {
            let (low, high) = candidate.footprint();
            if low.cmpgt(max).any() || high.cmplt(min).any() {
                continue;
            }
            // Earlier ones count whether or not they're placed, so this
            // depends on nothing but the pools around it.
            let crowded = (candidates.iter())
                .take_while(|other| other.order < candidate.order)
                .any(|other| near(other, candidate));
            // The nearest its footprint comes to the start, sideways.
            let distance = |at: IVec2| (at - at.clamp(low, high)).as_vec2().length();
            let clearing = self.pools[candidate.kind].clearing as f32;
            let apart = IVec2::splat(APART);
            if crowded
                || (clearing > 0.0 && distance(IVec2::ZERO).min(distance(start)) <= clearing)
                || blocked(low - apart, high + apart)
            {
                continue;
            }
            if let Some(pool) = self.place(candidate, &top, sea) {
                placed.push(pool);
            }
        }
        placed
    }

    /// Every pool whose middle is in the columns from `min` to `max`, in
    /// the order they're placed.
    fn candidates(&self, min: IVec2, max: IVec2) -> Vec<Candidate> {
        let mut found = Vec::new();
        for (kind, pools) in self.pools.iter().enumerate() {
            let cell = pools.cell;
            for cx in min.x.div_euclid(cell)..=max.x.div_euclid(cell) {
                for cz in min.y.div_euclid(cell)..=max.y.div_euclid(cell) {
                    self.in_cell(kind, cx, cz, &mut found);
                }
            }
        }
        found.retain(|candidate| {
            let at = candidate.middle.xz();
            at.cmpge(min).all() && at.cmple(max).all()
        });
        found.sort_by_key(|candidate| candidate.order);
        found
    }

    /// Adds the pools of placement `kind` in cell `(cx, cz)` to `found`.
    fn in_cell(&self, kind: usize, cx: i32, cz: i32, found: &mut Vec<Candidate>) {
        let pools = &self.pools[kind];
        let mut rng = self.seed
            ^ (kind as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (cx as u32 as u64) << 32
            ^ cz as u32 as u64;
        splitmix64(&mut rng);
        let (whole, per_thousand) = pools.count;
        let count = whole + u32::from(below(&mut rng, 1000) < per_thousand);
        let pool = &pools.pool;
        for i in 0..count {
            // Each pool's own numbers, so one doesn't change the next.
            let mut own = splitmix64(&mut rng);
            let cell = pools.cell;
            let x = cx * cell + below(&mut own, cell as u64) as i32;
            let z = cz * cell + below(&mut own, cell as u64) as i32;
            // How deep its middle is; for one sunk into the top, worked
            // out from the ground later.
            let depth = pools
                .depth
                .map_or(0, |(shallow, deep)| between(&mut own, shallow, deep));
            let open = pools.depth.is_none();
            let lobes = between(&mut own, pool.lobes.0, pool.lobes.1);
            let reach = pool.size.1;
            let lobes = (0..lobes)
                .map(|n| {
                    let r = between(&mut own, pool.size.0, pool.size.1) as f32;
                    // A little longer one way than the other.
                    let (rx, rz) = if below(&mut own, 2) == 0 {
                        (r, (r - 1.0).max(1.0))
                    } else {
                        ((r - 1.0).max(1.0), r)
                    };
                    let deep = between(&mut own, pool.depth.0, pool.depth.1) as f32;
                    // The first lobe at the middle, the rest around it,
                    // overlapping it.
                    let offset = if n == 0 {
                        IVec3::ZERO
                    } else {
                        let spread = (reach + 1) / 2;
                        IVec3::new(
                            between(&mut own, -spread, spread),
                            if open { 0 } else { between(&mut own, -1, 1) },
                            between(&mut own, -spread, spread),
                        )
                    };
                    let ry = if open { deep } else { deep / 2.0 };
                    Lobe {
                        middle: offset,
                        radii: Vec3::new(rx, ry, rz) + 0.5,
                    }
                })
                .collect::<Vec<_>>();
            let gap = between(&mut own, pool.gap.0, pool.gap.1);
            found.push(Candidate {
                order: (kind, cx, cz, i),
                kind,
                // Relative to the middle for now: its height comes from
                // the ground.
                middle: IVec3::new(x, -depth, z),
                lobes: (lobes.into_iter())
                    .map(|lobe| Lobe {
                        middle: lobe.middle + IVec3::new(x, 0, z),
                        ..lobe
                    })
                    .collect(),
                gap,
            });
        }
    }

    /// The pool `candidate` makes where the ground is as `top` says, if
    /// it goes there.
    fn place(
        &self,
        candidate: &Candidate,
        top: &impl Fn(i32, i32) -> i32,
        sea: i32,
    ) -> Option<PlacedPool> {
        let open = self.pools[candidate.kind].depth.is_none();
        let (low, high) = candidate.footprint();
        let columns =
            || (low.x..=high.x).flat_map(move |x| (low.y..=high.y).map(move |z| IVec2::new(x, z)));
        let (x, z) = (candidate.middle.x, candidate.middle.z);
        // Its middle's height, and the lobes put at it.
        let y = if open {
            0
        } else {
            top(x, z) - 1 + candidate.middle.y
        };
        let lobes: Vec<Lobe> = (candidate.lobes.iter())
            .map(|lobe| Lobe {
                middle: lobe.middle + IVec3::Y * y,
                ..*lobe
            })
            .collect();
        let reach_y = lobes.iter().map(|lobe| lobe.radii.y.floor() as i32).max()?;
        let inside = |pos: IVec3| lobes.iter().any(|lobe| lobe.contains(pos));
        let (mut fluid, mut air) = (HashSet::new(), HashSet::new());
        if open {
            // The columns its lobes cover at their middle's height, all at
            // 0 for now.
            let covered: Vec<IVec2> = columns()
                .filter(|at| inside(IVec3::new(at.x, 0, at.y)))
                .collect();
            let tops: Vec<i32> = covered.iter().map(|at| top(at.x, at.y)).collect();
            let (lowest, highest) = (*tops.iter().min()?, *tops.iter().max()?);
            let level = lowest - 1;
            if highest - lowest > MAX_SLOPE || level < sea {
                return None;
            }
            for (at, &column_top) in covered.iter().zip(&tops) {
                for dy in -reach_y..=0 {
                    if inside(IVec3::new(at.x, dy, at.y)) {
                        fluid.insert(IVec3::new(at.x, level + dy, at.y));
                    }
                }
                // Cleared to the sky, and whatever grows on top.
                for y in level + 1..=column_top {
                    air.insert(IVec3::new(at.x, y, at.y));
                }
            }
            return Some(PlacedPool {
                kind: candidate.kind,
                middle: IVec3::new(x, level, z),
                fluid,
                air,
                open: true,
                surface: level,
            });
        }
        let mut voxels = Vec::new();
        for at in columns() {
            let column: Vec<i32> = (y - reach_y - 1..=y + reach_y + 1)
                .filter(|&y| inside(IVec3::new(at.x, y, at.y)))
                .collect();
            if let Some(&highest) = column.last() {
                if highest > top(at.x, at.y) - 1 - ROOF {
                    return None;
                }
                voxels.extend(column.into_iter().map(|y| IVec3::new(at.x, y, at.y)));
            }
        }
        let (bottom, crown) = voxels.iter().fold((i32::MAX, i32::MIN), |(lo, hi), pos| {
            (lo.min(pos.y), hi.max(pos.y))
        });
        // At least a layer of fluid, however much air it asks for.
        let level = (crown - candidate.gap).max(bottom);
        for pos in voxels {
            if pos.y <= level {
                fluid.insert(pos);
            } else {
                air.insert(pos);
            }
        }
        Some(PlacedPool {
            kind: candidate.kind,
            middle: IVec3::new(x, y, z),
            fluid,
            air,
            open: false,
            surface: level,
        })
    }
}

/// A random number from `low` to `high`, both included.
fn between(rng: &mut u64, low: i32, high: i32) -> i32 {
    low + below(rng, (high - low + 1).max(1) as u64) as i32
}

/// A random number below `n` (more than 0).
fn below(rng: &mut u64, n: u64) -> u64 {
    splitmix64(rng) % n.max(1)
}

#[cfg(test)]
mod tests {
    use defaria_core::content::{BlockState, Pool};

    use super::*;

    /// Large, crowded pools: lobes as wide and as many as there may be.
    fn crowded(depth: Option<(i32, i32)>) -> Ponds {
        sparse(depth, 400)
    }

    /// Large pools, `per_thousand` thousandths of one in each 16-block
    /// cell.
    fn sparse(depth: Option<(i32, i32)>, per_thousand: u64) -> Ponds {
        let pool = Pool {
            id: "test:pool".into(),
            fluid: BlockState::AIR,
            size: (MAX_POOL_SIZE, MAX_POOL_SIZE),
            depth: (1, MAX_POOL_SIZE),
            lobes: (6, 6),
            gap: (0, 2),
            fill: 1000,
            rim: BlockState::AIR,
        };
        let pools = Pools {
            pool,
            depth,
            cell: 16,
            count: (0, per_thousand),
            biome: None,
            clearing: 0,
        };
        Ponds::new(7, vec![pools])
    }

    /// Ground rising one way, so pools sunk into it are often on too
    /// steep a slope, but not everywhere.
    fn top(x: i32, z: i32) -> i32 {
        40 + x.div_euclid(12) + ((z as f32 / 9.0).sin() * 2.0) as i32
    }

    /// Rejected regional candidates cannot suppress a later placement.
    #[test]
    fn only_eligible_pools_compete_and_the_spawn_clearing_moves() {
        let mut ponds = crowded(None);
        let (min, max) = (IVec2::splat(-64), IVec2::splat(63));
        let query = |ponds: &Ponds, start| {
            ponds.reaching(min, max, |_, _| 40, 0, start, |_, _| 1, |_, _| false)
        };
        ponds.pools.push(ponds.pools[0].clone());
        ponds.pools[0].biome = Some(0);
        let regional = query(&ponds, IVec2::ZERO);
        assert!(regional.iter().all(|pool| pool.kind == 1));
        ponds.pools[0].count = (0, 0);
        assert_eq!(regional, query(&ponds, IVec2::ZERO));
        let start = regional
            .iter()
            .max_by_key(|p| p.middle.xz().length_squared())
            .unwrap()
            .middle
            .xz();
        ponds.pools[1].clearing = 4;
        assert!(
            query(&ponds, IVec2::ZERO)
                .iter()
                .any(|p| p.middle.xz() == start)
        );
        assert!(
            query(&ponds, start)
                .iter()
                .all(|p| !p.covers(start.x, start.y))
        );
    }

    /// Every chunk column works out the same pools as a wide window does,
    /// however crowded they are: whether one is left out for being near
    /// another never depends on what else is looked at.
    #[test]
    fn small_windows_agree_with_a_wide_one() {
        for depth in [None, Some((10, 30))] {
            let ponds = crowded(depth);
            let wide = ponds.reaching(
                IVec2::splat(-64),
                IVec2::splat(63),
                top,
                0,
                IVec2::ZERO,
                |_, _| 0,
                |_, _| false,
            );
            assert!(wide.len() >= 5, "{} pools", wide.len());
            for cx in -4..4 {
                for cz in -4..4 {
                    let min = IVec2::new(cx, cz) * 16;
                    let max = min + 15;
                    let small =
                        ponds.reaching(min, max, top, 0, IVec2::ZERO, |_, _| 0, |_, _| false);
                    let reaches = |pool: &&PlacedPool| {
                        (pool.fluid.iter().chain(&pool.air))
                            .any(|pos| pos.xz().cmpge(min).all() && pos.xz().cmple(max).all())
                    };
                    let expected: Vec<_> = wide.iter().filter(reaches).collect();
                    let found: Vec<_> = small.iter().filter(reaches).collect();
                    assert_eq!(found, expected, "{depth:?} at {min}");
                }
            }
        }
    }

    /// No two pools come within [`APART`] of each other.
    #[test]
    fn pools_keep_apart() {
        for depth in [None, Some((10, 30))] {
            let pools = crowded(depth).reaching(
                IVec2::splat(-64),
                IVec2::splat(63),
                top,
                0,
                IVec2::ZERO,
                |_, _| 0,
                |_, _| false,
            );
            assert_apart(&pools);
        }
    }

    /// Basins and shallow pockets together: whether two are near goes by
    /// their heights too, so a pocket may lie under a basin, but never
    /// within [`APART`] of it, and every window agrees.
    #[test]
    fn mixed_pools_keep_apart_and_agree() {
        let (pockets, basins) = (sparse(Some((14, 40)), 120), crowded(None));
        let ponds = Ponds::new(7, [pockets.pools, basins.pools].concat());
        let wide = ponds.reaching(
            IVec2::splat(-64),
            IVec2::splat(63),
            top,
            0,
            IVec2::ZERO,
            |_, _| 0,
            |_, _| false,
        );
        let open = wide.iter().filter(|pool| pool.open).count();
        assert!(open > 0 && open < wide.len(), "{open} of {}", wide.len());
        assert_apart(&wide);
        for cx in -4..4 {
            for cz in -4..4 {
                let min = IVec2::new(cx, cz) * 16;
                let max = min + 15;
                let small = ponds.reaching(min, max, top, 0, IVec2::ZERO, |_, _| 0, |_, _| false);
                let reaches = |pool: &&PlacedPool| {
                    (pool.fluid.iter().chain(&pool.air))
                        .any(|pos| pos.xz().cmpge(min).all() && pos.xz().cmple(max).all())
                };
                let expected: Vec<_> = wide.iter().filter(reaches).collect();
                let found: Vec<_> = small.iter().filter(reaches).collect();
                assert_eq!(found, expected, "at {min}");
            }
        }
    }

    /// The heights crowding goes by hold every voxel a pool is placed
    /// with, basins and pockets alike, so no two placed pools can be
    /// nearer than crowding thinks.
    #[test]
    fn heights_hold_every_voxel() {
        for depth in [None, Some((6, 24))] {
            let ponds = crowded(depth);
            let mut placed = 0;
            for candidate in ponds.candidates(IVec2::splat(-64), IVec2::splat(63)) {
                let Some(pool) = ponds.place(&candidate, &top, 0) else {
                    continue;
                };
                placed += 1;
                let (low, high) = candidate.heights(depth.is_none(), &top);
                for pos in pool.fluid.iter().chain(&pool.air) {
                    assert!(
                        (low..=high).contains(&pos.y),
                        "{pos} outside {low} to {high}"
                    );
                }
            }
            assert!(placed >= 10, "{placed} placed");
        }
    }

    /// Asserts no two of `pools` come within [`APART`] of each other.
    fn assert_apart(pools: &[PlacedPool]) {
        for (i, a) in pools.iter().enumerate() {
            for b in &pools[i + 1..] {
                for pos in a.fluid.iter().chain(&a.air) {
                    for other in b.fluid.iter().chain(&b.air) {
                        let gap = (*pos - *other).abs().max_element();
                        assert!(gap > APART, "{pos} and {other}");
                    }
                }
            }
        }
    }
}
