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
//! The light is spread from the middles of voxels ([`Flood`]): not only its
//! own, but each of the eight whose middles are around it ([`starts`]). Its
//! detours are a blend of theirs, by how near it is to each
//! ([`Reach::blend`]), kept in parts of a level ([`PARTS`]). So they change
//! a little at a time as it moves, rather than all at once as it crosses
//! into the next voxel, and a flood does for as long as the light is near
//! where it's from.
//!
//! The voxels are kept in a box 32 or 48 on a side with the light's
//! voxel at the centre in it, x fastest, then y, then z, a byte
//! each, as the shader reads them.

use bevy::{math::I64Vec3, prelude::*};
use defaria_core::light::{Crossing, DIRECTIONS};
#[cfg(test)]
use defaria_core::light::{LightTable, Lit};

/// The voxels a side of a light's box.
pub const REACH_SIZE: usize = 32;
/// Where the light's own voxel is in its box, along each axis.
#[cfg(test)]
pub const REACH_CENTRE: i32 = 16;
pub const LONG_SIZE: usize = 48;

pub fn size(reach: f32) -> usize {
    if reach > f32::from(defaria_core::light::MAX_LIGHT) {
        LONG_SIZE
    } else {
        REACH_SIZE
    }
}
/// The bytes a light's box takes.
#[cfg(test)]
pub const REACH_BYTES: usize = REACH_SIZE * REACH_SIZE * REACH_SIZE;
/// The detour of a voxel the light doesn't reach.
pub const UNREACHED: u8 = u8::MAX;
/// The parts of a level detours are kept in (the shader's `REACH_PARTS`),
/// and of a block a light's position is rounded down to. The most a byte
/// holds is then nearly 16 levels, enough for ordinary lights.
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

/// How far beyond a light's own [`Reach`] what it's spread through goes,
/// along each axis.
pub const FLOOD_MARGIN: i32 = 2;

/// A light's detours, around the voxel it's in.
#[derive(Debug, Clone, PartialEq)]
pub struct Reach {
    /// The voxel at the corner of the box (index 0).
    pub origin: IVec3,
    /// Packed detours, one a voxel.
    pub detours: Vec<u8>,
}

impl Reach {
    /// The box around the voxel `from`, with nothing in it reached.
    pub fn dark(from: IVec3, side: usize) -> Self {
        Self {
            origin: from - IVec3::splat(side as i32 / 2),
            detours: vec![UNREACHED; side.pow(3)],
        }
    }

    /// Whether it reaches nothing but the voxel it's from, as in rock, or
    /// not even that, where nothing's loaded.
    pub fn is_shut_in(&self) -> bool {
        let reached = self.detours.iter().filter(|&&d| d != UNREACHED);
        reached.take(2).count() < 2
    }

    /// What a light `at` ([`in_parts`]) of `reach` levels reaches, from the
    /// floods from its [`starts`], each with its share.
    ///
    /// The cost of getting to a voxel is what it costs from each, on
    /// average. So it changes evenly as the light moves, and by the time it's
    /// at a middle, it's the cost from there, as it is from there on. Where
    /// some of the eight around the light are closed to it, the middle of the
    /// rest isn't where the light is, and it pays for the way there.
    pub fn blend<'a>(
        at: I64Vec3,
        reach: f32,
        floods: impl Iterator<Item = (&'a Flood, f32)> + Clone,
    ) -> Self {
        if size(reach) == LONG_SIZE {
            Self::blend_box::<LONG_SIZE>(at, reach, floods)
        } else {
            Self::blend_box::<REACH_SIZE>(at, reach, floods)
        }
    }

    fn blend_box<'a, const SIDE: usize>(
        at: I64Vec3,
        reach: f32,
        floods: impl Iterator<Item = (&'a Flood, f32)> + Clone,
    ) -> Self {
        let mut blend = Self::dark(voxel(at), SIDE);
        if floods.clone().next().is_none() {
            return blend;
        }
        let at = (at - blend.origin.as_i64vec3() * SCALE).as_vec3() / PARTS as f32;
        let middle: Vec3 = floods
            .clone()
            .map(|(flood, share)| ((flood.from - blend.origin).as_vec3() - at + 0.5) * share)
            .sum();
        let back = middle.abs().element_sum();
        let (rows, _) = blend.detours.as_chunks_mut::<SIDE>();
        for (row, detours) in rows.iter_mut().enumerate() {
            let corner = IVec3::new(0, (row % SIDE) as i32, (row / SIDE) as i32);
            // What it costs on average from the floods that get to each
            // voxel, and the share of those that don't.
            let mut costs = [back; SIDE];
            let mut missing = [0.0; SIDE];
            for (flood, share) in floods.clone() {
                let start = index(
                    blend.origin + corner - flood.from + (SIDE as i32 / 2 + 1),
                    SIDE + 2,
                )
                .expect("a flood's box covers the light's");
                let from = &flood.costs[start..start + SIDE];
                for ((cost, missing), &from) in costs.iter_mut().zip(&mut missing).zip(from) {
                    let reached = from != UNREACHED;
                    *cost += if reached {
                        share * f32::from(from)
                    } else {
                        0.0
                    };
                    *missing += if reached { 0.0 } else { share };
                }
            }
            for (x, detour) in detours.iter_mut().enumerate() {
                if missing[x] > 0.999 {
                    continue;
                }
                let pos = corner + IVec3::X * x as i32;
                let away = (pos.as_vec3() + 0.5 - at).abs();
                // Where it's dark whatever the detour.
                let dark = reach + SLACK - away.length();
                let mut taken = costs[x] - away.element_sum();
                if missing[x] > 0.0 {
                    // Some of the floods ended before they got there: as
                    // little as that takes.
                    taken += missing[x] * (away.element_sum() + dark.max(0.0));
                }
                if taken >= dark {
                    continue;
                }
                // In long boxes only, store detours beyond eight blocks
                // in eighths, preserving sixteenths near corners.
                let parts = taken * PARTS as f32;
                let parts = if SIDE == LONG_SIZE {
                    parts.min(64. + parts * 0.5)
                } else {
                    parts
                }
                .round();
                *detour = parts.clamp(0.0, f32::from(UNREACHED - 1)) as u8;
            }
        }
        blend
    }

    /// The detour at world voxel `pos`, in [`PARTS`]: [`UNREACHED`]
    /// outside the box.
    #[cfg(test)]
    pub fn at(&self, pos: IVec3) -> u8 {
        index(
            pos - self.origin,
            if self.detours.len() == REACH_BYTES {
                REACH_SIZE
            } else {
                LONG_SIZE
            },
        )
        .map_or(UNREACHED, |i| self.detours[i])
    }
}

/// The index in a box `size` a side of the voxel `at` from its corner, if
/// it's in it.
fn index(at: IVec3, size: usize) -> Option<usize> {
    let size = size as i32;
    if at.cmplt(IVec3::ZERO).any() || at.cmpge(IVec3::splat(size)).any() {
        return None;
    }
    Some((at.x + size * (at.y + size * at.z)) as usize)
}

/// A position in [`PARTS`] of a block, as a light is spread from. Rounded
/// down, so it's in the voxel it was: a light just short of a wall isn't put
/// in it.
pub fn in_parts(position: Vec3, offset: IVec3) -> I64Vec3 {
    // Parts need more bits than voxels, including for positions restored
    // from worlds where scripts could teleport players up to 2^30 blocks.
    offset.as_i64vec3() * SCALE + (position * PARTS as f32).floor().as_i64vec3()
}

const SCALE: I64Vec3 = I64Vec3::splat(PARTS as i64);

/// The world voxel containing a position in parts.
pub fn voxel(at: I64Vec3) -> IVec3 {
    at.div_euclid(SCALE).as_ivec3()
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

/// Where a light `at` ([`in_parts`]) is spread from: those of the eight
/// voxels whose middles are around it that it gets to straight from its
/// own. Each with its share of the light, by how near the light is to it;
/// together they're 1. None if the light's voxel isn't loaded (see
/// [`Flood::new`] for `crossing`).
pub fn starts(at: I64Vec3, crossing: impl Fn(IVec3) -> Option<Crossing>) -> Vec<(IVec3, f32)> {
    // The one of the eight nearest the box's corner, and how far past its
    // middle the light is. The eight are numbered by a bit an axis, set for
    // the farther of the two along it.
    let low = voxel(at - SCALE / 2);
    let past = (at - (low.as_i64vec3() * SCALE + SCALE / 2)).as_vec3() / PARTS as f32;
    let place = |corner: usize| IVec3::from_array([0, 1, 2].map(|a| (corner >> a & 1) as i32));
    let around: [_; 8] = std::array::from_fn(|corner| crossing(low + place(corner)));

    let own = (voxel(at) - low).dot(IVec3::new(1, 2, 4)) as usize;
    let mut reached = Vec::with_capacity(8);
    let mut next = vec![own];
    while let Some(corner) = next.pop() {
        let Some(here) = around[corner].filter(|_| !reached.contains(&corner)) else {
            continue;
        };
        reached.push(corner);
        // On along each axis it hasn't gone along yet.
        for axis in (0..3).filter(|axis| (corner ^ own) >> axis & 1 == 0) {
            let to = corner ^ 1 << axis;
            // Up an axis comes before down it.
            let direction = 2 * axis + (corner >> axis & 1);
            if around[to].is_some_and(|there| here.step(there, direction).is_some()) {
                next.push(to);
            }
        }
    }

    let near = |corner: usize| -> f32 {
        let past = Vec3::select(place(corner).cmpeq(IVec3::ONE), past, 1.0 - past);
        past.element_product()
    };
    let all: f32 = reached.iter().map(|&corner| near(corner)).sum();
    reached
        .into_iter()
        .map(|corner| (low + place(corner), near(corner) / all))
        .filter(|&(_, share)| share > 0.0)
        .collect()
}

/// Light spread from the middle of a voxel, as far as a light near it needs.
#[derive(Debug)]
pub struct Flood {
    pub from: IVec3,
    /// The levels lost getting to each voxel of its box, two more voxels a
    /// side, and to the faces lit from it: [`UNREACHED`] if it doesn't.
    costs: Vec<u8>,
}

impl Flood {
    /// Spreads a light of `reach` levels (its brightest channel's) from the
    /// middle of `from`. `crossing` is what a voxel does to it, `None` for
    /// one that isn't loaded (light doesn't go there). It reads none further
    /// than [`FLOOD_MARGIN`] outside the box of a light it's one of the
    /// [`starts`] of.
    pub fn new(from: IVec3, reach: f32, crossing: impl Fn(IVec3) -> Option<Crossing>) -> Self {
        if size(reach) == LONG_SIZE {
            Self::spread::<LONG_SIZE>(from, reach, crossing)
        } else {
            Self::spread::<REACH_SIZE>(from, reach, crossing)
        }
    }

    fn spread<const SIDE: usize>(
        from: IVec3,
        reach: f32,
        crossing: impl Fn(IVec3) -> Option<Crossing>,
    ) -> Self {
        // A flood can start one voxel off centre on each axis.
        let flood_index = |at| index(at, SIDE + 2);
        // The light it's for may be a voxel nearer along each axis.
        let reach = reach + SLACK + 3f32.sqrt();
        let origin = from - (SIDE as i32 / 2 + 1);
        let mut reached = vec![UNREACHED; (SIDE + 2).pow(3)];
        // What each voxel cost to reach. Costs only go up from there, so a
        // stack per cost takes the cheapest first, as Dijkstra's does.
        let mut costs = vec![UNREACHED; (SIDE + 2).pow(3)];
        let mut queue = Queue::default();
        if let (Some(i), Some(_)) = (flood_index(from - origin), crossing(from)) {
            costs[i] = 0;
            queue.push(0, from);
        }
        let mut cost = 0;
        while usize::from(cost) < queue.tops.len() {
            let Some(pos) = queue.pop(usize::from(cost)) else {
                cost += 1;
                continue;
            };
            let i = flood_index(pos - origin).expect("only voxels in the box are queued");
            if costs[i] != cost {
                // Reached more cheaply since it was queued.
                continue;
            }
            let away = (pos - from).abs();
            let detour = i32::from(cost) - away.element_sum();
            // No light left here: what the shader would see is the level less
            // the distance, less the detour. Going on only costs more (the
            // detour never shrinks along a path, and the distance only grows
            // as it does), so it stops.
            if away.as_vec3().length() + detour as f32 >= reach {
                continue;
            }
            let here = crossing(pos).expect("only loaded voxels are queued");
            // The faces lit from a voxel of part-full fluid are under it, so
            // dimmed as it dims what it passes on, as the mesher dims block
            // light on them; the light spreading on from it pays that anyway.
            reached[i] = cost.saturating_add(here.out).min(UNREACHED - 1);
            for (direction, step) in DIRECTIONS.into_iter().enumerate() {
                let next = pos + step;
                // No step costs less than a level.
                let Some(n) = flood_index(next - origin).filter(|&n| costs[n] > cost + 1) else {
                    continue;
                };
                let Some(there) = crossing(next) else {
                    continue;
                };
                let Some(more) = here.step(there, direction) else {
                    continue;
                };
                let next_cost = cost.saturating_add(more);
                if next_cost < costs[n] {
                    costs[n] = next_cost;
                    queue.push(usize::from(next_cost), next);
                }
            }
        }
        Self {
            from,
            costs: reached,
        }
    }
}

/// Spreads a light of `reach` levels from `at` ([`in_parts`]).
#[cfg(test)]
pub fn spread(
    table: &LightTable,
    at: impl Into<I64Vec3>,
    reach: f32,
    voxel: impl Fn(IVec3) -> Option<Lit>,
) -> Reach {
    let crossing = |pos| Some(table.crossing(voxel(pos)?));
    let at = at.into();
    let floods: Vec<_> = starts(at, crossing)
        .into_iter()
        .map(|(from, share)| (Flood::new(from, reach, crossing), share))
        .collect();
    Reach::blend(
        at,
        reach,
        floods.iter().map(|(flood, share)| (flood, *share)),
    )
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
    ) -> impl Fn(IVec3) -> Option<Lit> {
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
    fn from_the_middle(voxel: impl Fn(IVec3) -> Option<Lit>) -> Reach {
        spread(&table(), IVec3::splat(PARTS / 2), 14.0, voxel)
    }

    /// `levels` as a detour's kept.
    fn levels(levels: u8) -> u8 {
        levels * PARTS as u8
    }

    #[test]
    fn a_fractional_light_casts_the_same_shadow_far_from_spawn() {
        let table = table();
        let at = IVec3::new(3, 5, 13);
        let shadow = |offset: IVec3| {
            let wall = HashMap::from([(offset + IVec3::X, block("stone"))]);
            spread(
                &table,
                in_parts(at.as_vec3() / PARTS as f32, offset),
                14.0,
                world(&wall, &[]),
            )
        };
        let near = shadow(IVec3::ZERO);
        for offset in [9_999_900, -9_999_900, 1 << 30, -(1 << 30)].map(IVec3::splat) {
            let far = shadow(offset);
            assert_eq!(far.origin, near.origin + offset);
            assert!(near.detours == far.detours);
        }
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

        // Out from under the edge of a roof of slabs, whose voxels it gets to
        // only once it's out: the most it changes at once anywhere (see
        // `docs/decisions.md`).
        let slab = Lit::from(block_with("slab(stone)", &[("half", "bottom")]));
        for (around, most) in [(Lit::from(BlockState::AIR), 0.8), (full, 1.3)] {
            let (step, at) = worst_step(along(13, 11), |pos| {
                let roof = pos.y == 1 && pos.x < 1;
                Some(if roof { slab } else { around })
            });
            assert!(step <= most, "out from under slabs: {at}");
        }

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

    /// Nor does what's lit pulse as a light moves along the surface of water,
    /// dimmer between the middles of voxels than at them.
    #[test]
    fn a_light_along_the_surface_doesnt_pulse() {
        let table = table();
        let (air, water) = (Lit::from(BlockState::AIR), block("water"));
        let full = Lit {
            block: BlockState::AIR,
            fluid: water,
            amount: FULL_FLUID,
        };
        for y in [-8, 8, 14, 16] {
            let detours: Vec<f32> = (0..=PARTS)
                .map(|x| {
                    let at = IVec3::new(PARTS / 2 + x, y, PARTS / 2);
                    let voxel = |pos: IVec3| Some(if pos.y <= 0 { full } else { air });
                    f32::from(spread(&table, at, 14.0, voxel).at(IVec3::new(0, 0, -6)))
                })
                .collect();
            let (first, last) = (detours[0], detours[PARTS as usize]);
            for (x, detour) in detours.iter().enumerate() {
                let even = first + (last - first) * x as f32 / PARTS as f32;
                assert!((detour - even).abs() <= 4.0, "{detours:?} at y {y}");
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
        let at = in_parts(Vec3::new(0.99, 0.5, 0.5), IVec3::ZERO);
        assert_eq!(voxel(at), IVec3::ZERO);
        let at = in_parts(Vec3::new(-0.01, 0.5, 0.5), IVec3::ZERO);
        assert_eq!(voxel(at), -IVec3::X);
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
        let around = |pos| {
            let block = if pos == IVec3::ZERO {
                slab
            } else {
                BlockState::AIR
            };
            ring(pos).then(|| Lit::from(block))
        };
        let at = IVec3::splat(PARTS / 2);
        let reach = spread(&table(), at, 15.0, around);
        assert_eq!(reach.at(-IVec3::Y), UNREACHED - 1);
        // A long box keeps the entire 16-block detour in eighths
        // after the first eight blocks in sixteenths.
        let long = spread(&table(), at, 22.0, around);
        assert_eq!(long.at(-IVec3::Y), 128 + 8 * 8);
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
