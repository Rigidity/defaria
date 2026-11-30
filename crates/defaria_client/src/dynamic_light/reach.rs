//! Where a dynamic light gets to: spread through the voxels from the one
//! it's in, by the same steps as block light (`LightTable::step_cost`), so
//! it stops at a wall, a closed door, the covered side of a slab, and is
//! dimmed by water, as a torch on the ground would be.
//!
//! What's kept for each voxel is its *detour*: how many more levels the
//! light lost getting there than the straight line would cost (the steps'
//! cost less the blocks between them, counted along the axes). In the open
//! it's 0, behind a pillar a few, past a filter its filter, and
//! [`UNREACHED`] where it doesn't get at all. The shader takes it off the
//! light's level less its distance, so the light keeps its round, smooth
//! falloff in the open and goes around corners as block light does.
//!
//! The voxels are kept in a box [`REACH_SIZE`] on a side with the light's
//! voxel at [`REACH_CENTRE`] in it, x fastest, then y, then z, a byte
//! each, as the shader reads them.

use std::collections::VecDeque;

use bevy::prelude::*;
use defaria_core::light::{DIRECTIONS, LightTable, Lit};

/// The voxels a side of a light's box.
pub const REACH_SIZE: usize = 32;
/// Where the light's own voxel is in its box, along each axis.
pub const REACH_CENTRE: i32 = 16;
/// The bytes a light's box takes.
pub const REACH_BYTES: usize = REACH_SIZE * REACH_SIZE * REACH_SIZE;
/// The detour of a voxel the light doesn't reach.
pub const UNREACHED: u8 = u8::MAX;

/// How much nearer the shader may measure a light than the spread does,
/// voxel middle to voxel middle: the light anywhere in its own voxel
/// (√3/2), the point it measures to anywhere across the face's voxel
/// (√2/2), and half a voxel more for a face lit from the voxel behind its
/// point (the back of a double-sided face). A voxel that near the edge of
/// the light's reach is still spread to.
const SLACK: f32 = 2.1;

/// A light's detours, around the voxel it's in.
#[derive(Debug, Clone, PartialEq)]
pub struct Reach {
    /// The voxel at the corner of the box (index 0).
    pub origin: IVec3,
    /// [`REACH_BYTES`] detours, one a voxel.
    pub detours: Vec<u8>,
}

impl Reach {
    /// The detour at world voxel `pos`: [`UNREACHED`] outside the box.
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

/// Spreads a light of `reach` levels (its brightest channel's) from the
/// voxel `from`, reading the voxels with `voxel`, which is `None` for one
/// that isn't loaded (light doesn't go there).
pub fn spread(
    table: &LightTable,
    from: IVec3,
    reach: f32,
    mut voxel: impl FnMut(IVec3) -> Option<Lit>,
) -> Reach {
    let origin = from - IVec3::splat(REACH_CENTRE);
    let mut detours = vec![UNREACHED; REACH_BYTES];
    // What each voxel cost to reach, and what's been read of the voxels
    // (each once).
    let mut costs = vec![u16::MAX; REACH_BYTES];
    let mut read: Vec<Option<Option<Lit>>> = vec![None; REACH_BYTES];
    let mut lit = |pos: IVec3, read: &mut Vec<Option<Option<Lit>>>| {
        let i = index(pos - origin).expect("in the box");
        *read[i].get_or_insert_with(|| voxel(pos))
    };
    // Costs only go up a step at a time, by a level or a few, so a queue
    // per cost takes the cheapest first, as Dijkstra's does.
    let mut queues: Vec<VecDeque<IVec3>> = Vec::new();
    let push = |queues: &mut Vec<VecDeque<IVec3>>, cost: u16, pos: IVec3| {
        let cost = cost as usize;
        if queues.len() <= cost {
            queues.resize_with(cost + 1, VecDeque::new);
        }
        queues[cost].push_back(pos);
    };
    if lit(from, &mut read).is_none() {
        return Reach { origin, detours };
    }
    costs[index(from - origin).unwrap()] = 0;
    push(&mut queues, 0, from);
    let mut cost = 0;
    while cost < queues.len() {
        let Some(pos) = queues[cost].pop_front() else {
            cost += 1;
            continue;
        };
        let i = index(pos - origin).unwrap();
        if costs[i] as usize != cost {
            // Reached more cheaply since it was queued.
            continue;
        }
        let offset = pos - from;
        let detour = cost as i32 - offset.abs().element_sum();
        // No light left here: what the shader would see is the level less
        // the distance, less the detour. Going on only costs more (the
        // detour never shrinks along a path, and the distance only grows
        // as it does), so it stops.
        if offset.as_vec3().length() - SLACK + detour as f32 >= reach {
            continue;
        }
        let here = lit(pos, &mut read).expect("only loaded voxels are queued");
        // The faces lit from a voxel of part-full fluid are under it, so
        // dimmed as it dims what it passes on, as the mesher dims block
        // light on them; the light spreading on from it pays that anyway.
        let under = i32::from(table.part_full_dim(here));
        detours[i] = (detour + under).clamp(0, i32::from(UNREACHED) - 1) as u8;
        for (direction, step) in DIRECTIONS.into_iter().enumerate() {
            let next = pos + step;
            let Some(n) = index(next - origin) else {
                continue;
            };
            let Some(there) = lit(next, &mut read) else {
                continue;
            };
            let Some(step_cost) = table.step_cost(here, there, direction) else {
                continue;
            };
            let next_cost = cost as u16 + u16::from(step_cost);
            if next_cost < costs[n] {
                costs[n] = next_cost;
                push(&mut queues, next_cost, next);
            }
        }
    }
    Reach { origin, detours }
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

    /// In the open there's no detour anywhere the light reaches, and it
    /// reaches as far as its levels (with the slack), round, not a diamond.
    #[test]
    fn in_the_open_the_light_goes_straight() {
        let reach = spread(&table(), IVec3::ZERO, 14.0, world(&HashMap::new(), &[]));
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
        let reach = spread(&table(), IVec3::ZERO, 14.0, world(&blocks, &[]));
        assert_eq!(reach.at(IVec3::new(2, 0, 0)), UNREACHED, "inside it");
        // Straight through would be 3 steps; over the top it's 7.
        assert_eq!(reach.at(IVec3::new(3, 0, 0)), 4);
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
        let reach = spread(&table(), IVec3::ZERO, 14.0, world(&blocks, &[]));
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
        let reach = spread(&table(), IVec3::ZERO, 14.0, world(&blocks, &[]));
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
        let reach = spread(&table(), IVec3::ZERO, 14.0, world(&blocks, &[]));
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
        let reach = spread(&table(), IVec3::ZERO, 14.0, move |pos| {
            let mut lit = Lit::from(BlockState::AIR);
            if pos == puddle {
                lit.fluid = water;
                lit.amount = FULL_FLUID * 15 / 16;
            }
            Some(lit)
        });
        assert_eq!(reach.at(puddle), full, "nearly full: as dim as full");
        assert_eq!(reach.at(IVec3::new(2, 0, 0)), 0, "beside it, open");
    }

    /// Water dims it as it dims block light: each block of it costs its
    /// filter on top of the level a block.
    #[test]
    fn water_dims_it() {
        let water: Vec<IVec3> = (2..=6).map(|x| IVec3::new(x, 0, 0)).collect();
        let reach = spread(&table(), IVec3::ZERO, 14.0, world(&HashMap::new(), &water));
        let filter = fixture().state(block("water")).light_filter;
        assert!(filter > 0);
        // Into the water, its filter more than the steps.
        assert_eq!(reach.at(IVec3::new(2, 0, 0)), filter);
        // Past it, around it over the top is cheaper than through.
        assert_eq!(reach.at(IVec3::new(7, 0, 0)), 2.min(5 * filter));
    }

    /// Nothing is spread into what isn't loaded, nor from a light in a
    /// voxel that isn't.
    #[test]
    fn unloaded_voxels_are_dark() {
        let reach = spread(&table(), IVec3::ZERO, 14.0, |pos| {
            (pos.x < 3).then_some(Lit::from(BlockState::AIR))
        });
        assert_eq!(reach.at(IVec3::new(2, 0, 0)), 0);
        assert_eq!(reach.at(IVec3::new(3, 0, 0)), UNREACHED);
        let reach = spread(&table(), IVec3::ZERO, 14.0, |_| None);
        assert!(reach.detours.iter().all(|&d| d == UNREACHED));
    }
}
