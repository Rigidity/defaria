//! Where a dynamic light gets to: spread through the voxels from where it
//! is, by the same steps as block light (`Crossing::step`), so it stops at
//! a wall, a closed door, the covered side of a slab, and is dimmed by
//! water, as a torch on the ground would be.
//!
//! What's kept for each voxel is its *detour*: how many more levels the
//! light lost getting to its middle than the straight line would cost (the
//! steps' cost less the blocks between them, counted along the axes). In
//! the open it's 0, behind a pillar a few, past a filter its filter, and
//! [`UNREACHED`] where it doesn't get at all. The shader takes it off the
//! light's level less its distance, so the light keeps its round, smooth
//! falloff in the open and goes around corners as block light does.
//!
//! The light starts from where it is in its voxel, not from the voxel's
//! middle, and detours are kept in parts of a level ([`PARTS`]), so they
//! change a little at a time as it moves, rather than all at once as it
//! crosses into the next voxel.
//!
//! The voxels are kept in a box [`REACH_SIZE`] on a side with the light's
//! voxel at [`REACH_CENTRE`] in it, x fastest, then y, then z, a byte
//! each, as the shader reads them.

use bevy::prelude::*;
use defaria_core::light::{Crossing, DIRECTIONS, LightTable, Lit};

/// The voxels a side of a light's box.
pub const REACH_SIZE: usize = 32;
/// Where the light's own voxel is in its box, along each axis.
pub const REACH_CENTRE: i32 = 16;
/// The bytes a light's box takes.
pub const REACH_BYTES: usize = REACH_SIZE * REACH_SIZE * REACH_SIZE;
/// The detour of a voxel the light doesn't reach.
pub const UNREACHED: u8 = u8::MAX;
/// The parts of a level detours are kept in (the shader's `REACH_PARTS`),
/// and of a block a light's position is rounded down to. The most a byte
/// holds is then nearly 16 levels, more than any light has.
pub const PARTS: i32 = 16;

/// How far a light may move, in blocks, before what it was last spread to
/// no longer does for where it is.
pub const MOVED: f32 = 0.8;

/// How much nearer the shader may measure a light than the spread does,
/// to a voxel's middle: the point it measures to anywhere across the
/// face's voxel (√2/2), half a voxel more for a face lit from the voxel
/// behind its point (the back of a double-sided face), and the light moved
/// on since. A voxel that near the edge of the light's reach is still
/// spread to.
const SLACK: f32 = 1.3 + MOVED;

/// A light's detours, around the voxel it's in.
#[derive(Debug, Clone, PartialEq)]
pub struct Reach {
    /// The voxel at the corner of the box (index 0).
    pub origin: IVec3,
    /// [`REACH_BYTES`] detours, one a voxel.
    pub detours: Vec<u8>,
}

impl Reach {
    /// The box around the voxel `from`, with nothing in it reached.
    pub fn dark(from: IVec3) -> Self {
        Self {
            origin: from - IVec3::splat(REACH_CENTRE),
            detours: vec![UNREACHED; REACH_BYTES],
        }
    }

    /// Whether it reaches nothing but the voxel it's from, as in rock, or
    /// not even that, where nothing's loaded.
    pub fn is_shut_in(&self) -> bool {
        let reached = self.detours.iter().filter(|&&d| d != UNREACHED);
        reached.take(2).count() < 2
    }

    /// The detour at world voxel `pos`, in [`PARTS`]: [`UNREACHED`]
    /// outside the box.
    #[cfg(test)]
    pub fn at(&self, pos: IVec3) -> u8 {
        index(pos - self.origin).map_or(UNREACHED, |i| self.detours[i])
    }
}

/// The index in the box of the voxel `at` from its corner, if it's in it.
fn index(at: IVec3) -> Option<usize> {
    let size = REACH_SIZE as i32;
    if at.cmplt(IVec3::ZERO).any() || at.cmpge(IVec3::splat(size)).any() {
        return None;
    }
    Some((at.x + size * (at.y + size * at.z)) as usize)
}

/// A position in [`PARTS`] of a block, as a light is spread from. Rounded
/// down, so it's in the voxel it was: a light just short of a wall isn't put
/// in it.
pub fn in_parts(position: Vec3) -> IVec3 {
    (position * PARTS as f32).floor().as_ivec3()
}

/// Voxels to go on from, the cheapest to reach first: a stack per cost,
/// each linked through the entries.
#[derive(Default)]
struct Queue {
    /// Per cost, one more than the index of the entry on top (0 for none).
    tops: Vec<u32>,
    /// A voxel, and the entry under it as in `tops`.
    entries: Vec<(IVec3, u32)>,
}

impl Queue {
    fn push(&mut self, cost: usize, pos: IVec3) {
        if self.tops.len() <= cost {
            self.tops.resize(cost + 1, 0);
        }
        self.entries.push((pos, self.tops[cost]));
        self.tops[cost] = self.entries.len() as u32;
    }

    fn pop(&mut self, cost: usize) -> Option<IVec3> {
        let top = self.tops[cost].checked_sub(1)?;
        let (pos, under) = self.entries[top as usize];
        self.tops[cost] = under;
        Some(pos)
    }
}

/// What the voxels of a light's box do to light, each read once.
struct Crossings<'a, F> {
    table: &'a LightTable,
    origin: IVec3,
    voxel: F,
    read: Vec<Option<Option<Crossing>>>,
}

impl<F: FnMut(IVec3) -> Option<Lit>> Crossings<'_, F> {
    /// The index in the box of `pos`, and what its voxel does to light, if
    /// it's in the box and loaded.
    fn get(&mut self, pos: IVec3) -> Option<(usize, Crossing)> {
        let i = index(pos - self.origin)?;
        let crossing = *self.read[i]
            .get_or_insert_with(|| (self.voxel)(pos).map(|lit| self.table.crossing(lit)));
        Some((i, crossing?))
    }
}

/// The orders to go along the three axes in.
const ORDERS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];

/// Where the spread of a light `at` starts: of the eight voxels whose
/// middles are around it, those it gets to straight from its own. Each with
/// its index in the box, and what getting to its middle costs, in parts of
/// a level.
///
/// The light is somewhere between those middles, so it's spread as a blend
/// of lights at each, by how near it is to each: a start costs what getting
/// there from each of them does, on average. So the costs change evenly as
/// it moves, through the surface of water, where the steps in it cost more
/// than those over it, and past the end of a wall; and by the time it's at
/// a middle, they're the costs from that middle, as they are from there on.
/// Where some of the eight are closed to it, the middle of the rest isn't
/// where the light is, and it pays for the way there.
fn starts<F: FnMut(IVec3) -> Option<Lit>>(
    crossings: &mut Crossings<F>,
    at: IVec3,
) -> Vec<(IVec3, usize, u32)> {
    let parts = IVec3::splat(PARTS);
    // The one of the eight nearest the box's corner, and how far past its
    // middle the light is. The eight are numbered by a bit an axis, set for
    // the farther of the two along it.
    let low = (at - parts / 2).div_euclid(parts);
    let past = (at - (low * PARTS + parts / 2)).as_vec3() / PARTS as f32;
    let place = |corner: usize| IVec3::from_array([0, 1, 2].map(|a| (corner >> a & 1) as i32));
    let around: [_; 8] = std::array::from_fn(|corner| crossings.get(low + place(corner)));
    // The next one along an axis from one of them, and what the step there
    // costs, if it's open.
    let step = |from: usize, axis: usize| {
        let to = from ^ 1 << axis;
        // Up an axis comes before down it.
        let direction = 2 * axis + (from >> axis & 1);
        let ((_, here), (_, there)) = (around[from]?, around[to]?);
        Some((to, here.step(there, direction)?))
    };
    // What going from one to another costs, along each axis once. Where the
    // orders differ (at a surface), it's the dearest that's open: by a
    // cheaper one, the light would jump as it passes a middle.
    let straight = |from: usize, to: usize| -> Option<u32> {
        let along = |order: &[usize; 3]| {
            let mut axes = order.iter().filter(|&axis| (from ^ to) >> axis & 1 == 1);
            axes.try_fold((from, 0), |(at, cost), &axis| {
                let (next, more) = step(at, axis)?;
                Some((next, cost + u32::from(more)))
            })
        };
        ORDERS.iter().filter_map(along).map(|(_, cost)| cost).max()
    };

    let own = (at.div_euclid(parts) - low).dot(IVec3::new(1, 2, 4)) as usize;
    let mut reached = Vec::with_capacity(8);
    let mut next = vec![own];
    while let Some(corner) = next.pop() {
        if around[corner].is_none() || reached.contains(&corner) {
            continue;
        }
        reached.push(corner);
        // On along each axis it hasn't gone along yet.
        let axes = (0..3).filter(|axis| (corner ^ own) >> axis & 1 == 0);
        next.extend(axes.filter_map(|axis| Some(step(corner, axis)?.0)));
    }

    // How near the light is to each, of all it gets to.
    let near = |corner: usize| -> f32 {
        let past = Vec3::select(place(corner).cmpeq(IVec3::ONE), past, 1.0 - past);
        past.element_product()
    };
    let all: f32 = reached.iter().map(|&corner| near(corner)).sum();
    let middle: Vec3 = reached
        .iter()
        .map(|&corner| place(corner).as_vec3() * near(corner) / all)
        .sum();
    let back = (middle - past).abs().element_sum();
    let cost = |to: usize| -> f32 {
        let from = |&from: &usize| {
            // By way of its own voxel, if there's no straight way.
            let way = straight(from, to)
                .or_else(|| Some(straight(from, own)? + straight(own, to)?))
                .expect("both are reached from its own voxel");
            near(from) / all * way as f32
        };
        back + reached.iter().map(from).sum::<f32>()
    };
    reached
        .iter()
        .filter_map(|&corner| {
            let (i, _) = around[corner]?;
            let parts = (cost(corner) * PARTS as f32).round() as u32;
            Some((low + place(corner), i, parts))
        })
        .collect()
}

/// Spreads a light of `reach` levels (its brightest channel's) from `at`
/// ([`in_parts`]), reading the voxels with `voxel`, which is `None` for one
/// that isn't loaded (light doesn't go there).
pub fn spread(
    table: &LightTable,
    at: IVec3,
    reach: f32,
    voxel: impl FnMut(IVec3) -> Option<Lit>,
) -> Reach {
    let parts = IVec3::splat(PARTS);
    let from = at.div_euclid(parts);
    let mut spread = Reach::dark(from);
    let mut crossings = Crossings {
        table,
        origin: spread.origin,
        voxel,
        read: vec![None; REACH_BYTES],
    };
    // Where the light is from a voxel's middle.
    let away = |pos: IVec3| at - (pos * PARTS + parts / 2);
    // What each voxel cost to reach. Costs only go up from there, so a
    // stack per cost takes the cheapest first, as Dijkstra's does.
    let mut costs = vec![u32::MAX; REACH_BYTES];
    let mut queue = Queue::default();
    for (pos, i, cost) in starts(&mut crossings, at) {
        costs[i] = cost;
        queue.push(cost as usize, pos);
    }
    let mut cost = 0;
    while cost < queue.tops.len() {
        let Some(pos) = queue.pop(cost) else {
            cost += 1;
            continue;
        };
        let (i, here) = crossings.get(pos).expect("only loaded voxels are queued");
        if costs[i] as usize != cost {
            // Reached more cheaply since it was queued.
            continue;
        }
        let away = away(pos).abs();
        let detour = cost as i32 - away.element_sum();
        // No light left here: what the shader would see is the level less
        // the distance, less the detour. Going on only costs more (the
        // detour never shrinks along a path, and the distance only grows
        // as it does), so it stops.
        if (away.as_vec3().length() + detour as f32) / PARTS as f32 - SLACK >= reach {
            continue;
        }
        // The faces lit from a voxel of part-full fluid are under it, so
        // dimmed as it dims what it passes on, as the mesher dims block
        // light on them; the light spreading on from it pays that anyway.
        let under = i32::from(here.out) * PARTS;
        spread.detours[i] = (detour + under).clamp(0, i32::from(UNREACHED) - 1) as u8;
        for (direction, step) in DIRECTIONS.into_iter().enumerate() {
            let next = pos + step;
            let Some((n, there)) = crossings.get(next) else {
                continue;
            };
            let Some(step_cost) = here.step(there, direction) else {
                continue;
            };
            let next_cost = cost as u32 + u32::from(step_cost) * PARTS as u32;
            if next_cost < costs[n] {
                costs[n] = next_cost;
                queue.push(next_cost as usize, next);
            }
        }
    }
    spread
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::platform::collections::HashMap;
    use defaria_core::content::{BlockState, FULL_FLUID, block, block_with, fixture};

    /// Open air everywhere but `blocks`, and `water` full of water.
    fn world(
        blocks: &HashMap<IVec3, BlockState>,
        water: &[IVec3],
    ) -> impl FnMut(IVec3) -> Option<Lit> {
        move |pos| {
            let mut lit = Lit::from(blocks.get(&pos).copied().unwrap_or(BlockState::AIR));
            if water.contains(&pos) {
                lit.fluid = block("water");
                lit.amount = FULL_FLUID;
            }
            Some(lit)
        }
    }

    fn table() -> LightTable {
        LightTable::new(fixture())
    }

    /// The reach of a light of 14 levels in the middle of the voxel at the
    /// origin.
    fn from_the_middle(voxel: impl FnMut(IVec3) -> Option<Lit>) -> Reach {
        spread(&table(), IVec3::splat(PARTS / 2), 14.0, voxel)
    }

    /// `levels` as a detour's kept.
    fn levels(levels: u8) -> u8 {
        levels * PARTS as u8
    }

    /// In the open there's no detour anywhere the light reaches, and it
    /// reaches as far as its levels (with the slack), round, not a diamond.
    #[test]
    fn in_the_open_the_light_goes_straight() {
        let reach = from_the_middle(world(&HashMap::new(), &[]));
        assert_eq!(reach.at(IVec3::ZERO), 0);
        assert_eq!(reach.at(IVec3::new(10, 0, 0)), 0);
        // Diagonally, 9 blocks away in a straight line but 21 along the
        // axes: in reach, with no detour.
        assert_eq!(reach.at(IVec3::new(7, 7, 7)), 0);
        // At the edge of its reach, kept for the shader's nearer measure
        // (`SLACK`), and cut at the box's.
        assert_eq!(reach.at(IVec3::new(15, 0, 0)), 0);
        assert_eq!(reach.at(IVec3::new(0, 0, 16)), UNREACHED);
        assert_eq!(reach.at(IVec3::new(12, 12, 0)), UNREACHED);
    }

    /// A wall stops the light: what's right behind it is reached only
    /// around its end, with a detour, and it's dark inside the wall.
    #[test]
    fn a_wall_stops_it() {
        // A wall at x = 2, from z = -3 to 3, three high: light from the
        // origin gets behind it around an end, or over the top.
        let stone = block("stone");
        let mut blocks = HashMap::new();
        for y in -1..=1 {
            for z in -3..=3 {
                blocks.insert(IVec3::new(2, y, z), stone);
            }
        }
        let reach = from_the_middle(world(&blocks, &[]));
        assert_eq!(reach.at(IVec3::new(2, 0, 0)), UNREACHED, "inside it");
        // Straight through would be 3 steps; over the top it's 7.
        assert_eq!(reach.at(IVec3::new(3, 0, 0)), levels(4));
        assert_eq!(reach.at(IVec3::new(1, 0, 0)), 0, "on the light's side");
    }

    /// A closed room keeps the light out altogether.
    #[test]
    fn a_closed_room_keeps_it_out() {
        let stone = block("stone");
        let mut blocks = HashMap::new();
        for x in 3..=7 {
            for y in -2..=2 {
                for z in -2..=2 {
                    let inside =
                        (4..=6).contains(&x) && (-1..=1).contains(&y) && (-1..=1).contains(&z);
                    if !inside {
                        blocks.insert(IVec3::new(x, y, z), stone);
                    }
                }
            }
        }
        let reach = from_the_middle(world(&blocks, &[]));
        assert_eq!(reach.at(IVec3::new(5, 0, 0)), UNREACHED);
        assert_eq!(reach.at(IVec3::new(2, 0, 0)), 0);
    }

    /// Blocks that aren't whole cubes stop it only where they cover: a
    /// floor of bottom slabs shades what's under it, though light comes
    /// into their voxels to light their tops, and a ceiling of top slabs
    /// lets it in under them but not up through them.
    #[test]
    fn partial_blocks_stop_it_where_they_cover() {
        let slab = block_with("slab(stone)", &[("half", "bottom")]);
        let mut blocks = HashMap::new();
        for x in -15..=15 {
            for z in -15..=15 {
                blocks.insert(IVec3::new(x, -1, z), slab);
            }
        }
        let reach = from_the_middle(world(&blocks, &[]));
        assert_eq!(reach.at(IVec3::new(0, -1, 0)), 0, "the slab's own voxel");
        assert_eq!(reach.at(IVec3::new(0, -2, 0)), UNREACHED, "under it");

        // A top slab overhead is closed on its top, so the light gets into
        // its voxel, the space under its upper half.
        let top = block_with("slab(stone)", &[("half", "top")]);
        let mut blocks = HashMap::new();
        for x in -15..=15 {
            for z in -15..=15 {
                blocks.insert(IVec3::new(x, 1, z), top);
            }
        }
        let reach = from_the_middle(world(&blocks, &[]));
        assert_eq!(reach.at(IVec3::new(3, 1, 0)), 0);
        assert_eq!(reach.at(IVec3::new(3, 2, 0)), UNREACHED);
    }

    /// A voxel of part-full water lets the light in as air does, but the
    /// faces under it are dimmed by it as block light's are, and so is what
    /// it passes on.
    #[test]
    fn part_full_water_dims_what_is_under_it() {
        let water = block("water");
        let full = fixture().state(water).light_filter;
        let puddle = IVec3::new(3, 0, 0);
        let reach = from_the_middle(move |pos| {
            let mut lit = Lit::from(BlockState::AIR);
            if pos == puddle {
                lit.fluid = water;
                lit.amount = FULL_FLUID * 15 / 16;
            }
            Some(lit)
        });
        assert_eq!(
            reach.at(puddle),
            levels(full),
            "nearly full: as dim as full"
        );
        assert_eq!(reach.at(IVec3::new(2, 0, 0)), 0, "beside it, open");
    }

    /// Water dims it as it dims block light: each block of it costs its
    /// filter on top of the level a block.
    #[test]
    fn water_dims_it() {
        let water: Vec<IVec3> = (2..=6).map(|x| IVec3::new(x, 0, 0)).collect();
        let reach = from_the_middle(world(&HashMap::new(), &water));
        let filter = fixture().state(block("water")).light_filter;
        assert!(filter > 0);
        // Into the water, its filter more than the steps.
        assert_eq!(reach.at(IVec3::new(2, 0, 0)), levels(filter));
        // Past it, around it over the top is cheaper than through.
        assert_eq!(reach.at(IVec3::new(7, 0, 0)), levels(2.min(5 * filter)));
    }

    /// Nothing is spread into what isn't loaded, nor from a light in a
    /// voxel that isn't.
    #[test]
    fn unloaded_voxels_are_dark() {
        let reach = from_the_middle(|pos| (pos.x < 3).then_some(Lit::from(BlockState::AIR)));
        assert_eq!(reach.at(IVec3::new(2, 0, 0)), 0);
        assert_eq!(reach.at(IVec3::new(3, 0, 0)), UNREACHED);
        let reach = from_the_middle(|_| None);
        assert!(reach.detours.iter().all(|&d| d == UNREACHED));
    }

    /// The most that what the shader takes off a light of 14 levels (its
    /// distance and its detour) changes, at the middle of any voxel of the
    /// layer it's in that it reaches before and after, for each part of a
    /// block it moves along `path`, and where.
    fn worst_step(
        path: impl Iterator<Item = IVec3>,
        voxel: impl Fn(IVec3) -> Option<Lit>,
    ) -> (f32, String) {
        let table = table();
        let taken = |at: IVec3, reach: &Reach, pos: IVec3| {
            let away = (at - (pos * PARTS + PARTS / 2)).as_vec3().length();
            // Dark is dark, however far past it.
            let detour = f32::from(reach.at(pos));
            ((away + detour) / PARTS as f32).min(14.0)
        };
        let mut worst = (0.0, String::new());
        let mut last: Option<(IVec3, Reach)> = None;
        for at in path {
            let reach = spread(&table, at, 14.0, &voxel);
            if let Some((before, was)) = &last {
                assert_eq!((at - *before).abs().element_sum(), 1, "a part at a time");
                for x in -9..=9 {
                    for y in -2..=2 {
                        for z in -9..=9 {
                            let pos = IVec3::new(x, y, z);
                            let step = (taken(at, &reach, pos) - taken(*before, was, pos)).abs();
                            if step > worst.0 {
                                worst = (step, format!("{step} at {pos}, from {before} to {at}"));
                            }
                        }
                    }
                }
            }
            last = Some((at, reach));
        }
        worst
    }

    /// Along x through the middles of three voxels, a part at a time, a
    /// little off the middle of the other axes.
    fn along_x() -> impl Iterator<Item = IVec3> {
        (-PARTS..=2 * PARTS).map(|x| IVec3::new(x, 5, 11))
    }

    /// As a light moves, what each voxel gets of it changes a little at a
    /// time, never all at once as it crosses into another voxel: a part of a
    /// block costs a part of a level in the open, and as many times that as
    /// water dims it, or as a step around a corner takes (it's no nearer in
    /// a straight line).
    #[test]
    fn light_changes_evenly_as_it_moves() {
        let part = 1.0 / PARTS as f32;
        let (step, at) = worst_step(along_x(), |_| Some(Lit::from(BlockState::AIR)));
        assert!(step <= part * 1.01, "in the open: {at}");

        let water = block("water");
        let filter = f32::from(fixture().state(water).light_filter);
        assert!(filter > 0.0);
        let full = Lit {
            block: BlockState::AIR,
            fluid: water,
            amount: FULL_FLUID,
        };
        let (step, at) = worst_step(along_x(), |_| Some(full));
        assert!(step <= part * (1.0 + filter) * 1.01, "in water: {at}");
        // Beside a wall, on the bottom and along the surface (full voxels
        // of it, or some way up one), where what's beside the light isn't
        // what it's in.
        let stone = Lit::from(block("stone"));
        let along = |y, z| (-PARTS..=2 * PARTS).map(move |x| IVec3::new(x, y, z));
        for z in [2, 11, 13] {
            let (step, at) = worst_step(along(5, z), |pos| {
                Some(if pos.z == 1 { stone } else { full })
            });
            assert!(step <= part * (1.0 + filter) * 1.01, "by a wall: {at}");
        }
        for y in [2, 8, 11] {
            let (step, at) = worst_step(along(y, 11), |pos| {
                Some(if pos.y < 0 { stone } else { full })
            });
            assert!(step <= part * (1.0 + filter) * 1.01, "on the bottom: {at}");
        }
        for y in [2, 8, 14, 16, 22] {
            for amount in [FULL_FLUID, FULL_FLUID / 2] {
                let (step, at) = worst_step(along(y, 11), |pos| {
                    let amount = if pos.y == 0 { amount } else { FULL_FLUID };
                    Some(if pos.y > 0 {
                        Lit::from(BlockState::AIR)
                    } else {
                        Lit { amount, ..full }
                    })
                });
                assert!(step <= 0.3, "along the surface, {amount} of it: {at}");
            }
        }

        // A wall two blocks off with an end, so voxels behind it are lit
        // around the corner.
        let (step, at) = worst_step(along_x(), |pos| {
            let wall = pos.z == 3 && pos.x < 1;
            Some(if wall {
                stone
            } else {
                Lit::from(BlockState::AIR)
            })
        });
        assert!(step <= part * 2.01, "round a corner: {at}");

        // Past the end of a wall right beside it, in air and in water, and
        // through a doorway.
        for (around, most) in [(Lit::from(BlockState::AIR), 0.2), (full, 0.4)] {
            for door in [false, true] {
                for y in [5, 8, 15] {
                    let (step, at) = worst_step(along(y, 11), |pos| {
                        let open = pos.x == 0 || !door && pos.x > 0;
                        Some(if pos.z == 1 && !open { stone } else { around })
                    });
                    assert!(step <= most, "past a wall's end: {at}");
                }
            }
        }
    }

    /// Nor all at once as it goes from air into water, whether that's full
    /// voxels of it or a surface part-way up one.
    #[test]
    fn light_changes_evenly_into_water() {
        let water = block("water");
        for surface in [FULL_FLUID, FULL_FLUID * 7 / 8, FULL_FLUID / 2] {
            // Down through the surface, which is in the voxel at y = 0.
            let down = (-PARTS * 2..=PARTS * 2).rev().map(|y| IVec3::new(5, y, 11));
            let (step, at) = worst_step(down, |pos| {
                let mut lit = Lit::from(BlockState::AIR);
                if pos.y <= 0 {
                    lit.fluid = water;
                    lit.amount = if pos.y == 0 { surface } else { FULL_FLUID };
                }
                Some(lit)
            });
            // Quicker than in the water, as each part of a block down also
            // makes what it goes sideways cost more. From one voxel's
            // middle to the next's it's a few levels; never one at once.
            assert!(step <= 0.5, "{surface} of water: {at}");
        }
    }

    /// A light a hair short of a wall is still on its side of it.
    #[test]
    fn a_light_against_a_wall_stays_out_of_it() {
        let at = in_parts(Vec3::new(0.99, 0.5, 0.5));
        assert_eq!(at.div_euclid(IVec3::splat(PARTS)), IVec3::ZERO);
        let at = in_parts(Vec3::new(-0.01, 0.5, 0.5));
        assert_eq!(at.div_euclid(IVec3::splat(PARTS)), -IVec3::X);
    }

    /// It starts only at voxels it gets to straight from its own: right
    /// beside a wall, none of it starts on the other side, nor past one that
    /// covers only the side between.
    #[test]
    fn it_doesnt_start_through_a_wall() {
        // As near the voxel at x = 1 as it can be.
        let at = IVec3::new(PARTS - 1, PARTS / 2, PARTS / 2);
        let wall = block("stone");
        let reach = spread(&table(), at, 14.0, |pos| {
            Some(Lit::from(if pos.x == 1 { wall } else { BlockState::AIR }))
        });
        assert_eq!(reach.at(IVec3::ZERO), 0);
        assert_eq!(reach.at(IVec3::new(1, 0, 0)), UNREACHED);
        assert_eq!(reach.at(IVec3::new(2, 0, 0)), UNREACHED);

        // A floor of bottom slabs at y = 1, seen from just under it.
        let slab = block_with("slab(stone)", &[("half", "bottom")]);
        let at = IVec3::new(PARTS / 2, PARTS - 1, PARTS / 2);
        let reach = spread(&table(), at, 14.0, |pos| {
            Some(Lit::from(if pos.y == 1 { slab } else { BlockState::AIR }))
        });
        assert_eq!(reach.at(IVec3::ZERO), 0);
        assert_eq!(reach.at(IVec3::new(0, 1, 0)), UNREACHED);
    }

    /// Nor does it start round a corner: under one slab, the slab's voxel is
    /// reached from beside it, for as much more as that is out of the way.
    /// The way there goes by the middle of the light's own voxel, so it's
    /// longer the nearer the light is to the slab.
    #[test]
    fn it_starts_only_straight() {
        let slab = block_with("slab(stone)", &[("half", "bottom")]);
        let over = IVec3::Y;
        let at = IVec3::new(PARTS / 2, PARTS - 1, PARTS / 2);
        let reach = spread(&table(), at, 14.0, |pos| {
            Some(Lit::from(if pos == over { slab } else { BlockState::AIR }))
        });
        assert_eq!(reach.at(over), levels(2) + 2 * 7);
    }

    /// The longest way round is still a way round: a detour of more than a
    /// byte holds isn't kept as none.
    #[test]
    fn a_long_detour_is_a_long_one() {
        // The light's voxel is closed underneath, and only a ring of voxels
        // is loaded, 17 steps round to the one under it.
        let slab = block_with("slab(stone)", &[("half", "bottom")]);
        let ring = |pos: IVec3| {
            let (x, y) = (pos.x, pos.y);
            let inside = (1..4).contains(&x) && (-2..2).contains(&y);
            pos.z == 0 && (0..=4).contains(&x) && (-3..=2).contains(&y) && !inside
        };
        let reach = spread(&table(), IVec3::splat(PARTS / 2), 15.0, |pos| {
            let block = if pos == IVec3::ZERO {
                slab
            } else {
                BlockState::AIR
            };
            ring(pos).then(|| Lit::from(block))
        });
        assert_eq!(reach.at(-IVec3::Y), UNREACHED - 1);
    }

    /// The light is spread a little past where it ends, for the shader to
    /// have what's there when it's moved on ([`MOVED`]).
    #[test]
    fn it_reaches_as_far_as_the_light_may_move() {
        let reach = spread(&table(), IVec3::splat(PARTS / 2), 6.0, |_| {
            Some(Lit::from(BlockState::AIR))
        });
        assert_eq!(reach.at(IVec3::new(8, 0, 0)), 0);
        assert_eq!(reach.at(IVec3::new(9, 0, 0)), UNREACHED);
    }
}
