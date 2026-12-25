//! Where rain stays: the ground a film of it lies still on, and hollows
//! it can fill. Everywhere else it would run off: over an edge, however
//! thin (see [`flow`](super::flow)), down a ledge at a time in ever
//! thinner films, each a step of flow for every voxel around it. Rain
//! that did that on every slope kept thousands of voxels flowing for as
//! long as it fell (#616), so [`rain`](super::rain) lets it go instead:
//! it soaks into the ground.

use bevy::{platform::collections::HashSet, prelude::*};

use defaria_core::content::{BlockState, FULL_FLUID};

use super::flow::{Cell, CellView, SIDES};

/// The most voxels across a hollow's surface: fluid with more around it is
/// open ground, or a pond, which rain doesn't raise.
pub const MOST_HOLLOW: usize = 64;

/// How rain stays where it's landed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rest {
    /// On level ground, in a film: thinner than its fluid's `film`, so it
    /// doesn't spread.
    Film,
    /// In a hollow, up to its brim.
    Hollow,
}

/// How the fluid `kind` would stay at `pos`; `None` if it would run off,
/// or lies on a pond, or part of what's around isn't loaded.
pub fn rest(cells: &impl CellView, kind: BlockState, pos: IVec3) -> Option<Rest> {
    if in_hollow(cells, kind, pos) {
        Some(Rest::Hollow)
    } else if on_level_ground(cells, kind, pos) {
        Some(Rest::Film)
    } else {
        None
    }
}

/// What a cell is to `kind` lying in the layer it's in.
enum Side {
    /// It holds `kind` back.
    Wall,
    /// `kind` can lie in it: on the ground, or on a voxel full of itself.
    Ground,
    Pond,
    /// `kind` would fall out of it, or it isn't loaded.
    Drop,
}

fn side(cells: &impl CellView, kind: BlockState, pos: IVec3) -> Side {
    match cells.cell(pos) {
        None => return Side::Drop,
        Some(Cell::Open(FULL_FLUID)) => {}
        Some(Cell::Fluid(k, _, FULL_FLUID)) if k == kind => {}
        // A block, one that takes part of its voxel (a slab, whose room is
        // higher than the ground beside it), or another fluid.
        Some(_) => return Side::Wall,
    }
    match cells.cell(pos - IVec3::Y) {
        Some(Cell::Closed) => Side::Ground,
        Some(Cell::Fluid(k, FULL_FLUID, FULL_FLUID)) if k == kind => Side::Pond,
        _ => Side::Drop,
    }
}

/// Whether a film of `kind` on the ground at `pos` stays there: nothing
/// within two steps of it is lower. (Two, since a film spreads onto a voxel
/// beside a drop, to run off there.)
fn on_level_ground(cells: &impl CellView, kind: BlockState, pos: IVec3) -> bool {
    matches!(side(cells, kind, pos), Side::Ground)
        && (-2..=2i32)
            .flat_map(|x| (-2..=2i32).map(move |z| IVec3::new(x, 0, z)))
            .filter(|offset| (1..=2).contains(&(offset.x.abs() + offset.z.abs())))
            .all(|offset| matches!(side(cells, kind, pos + offset), Side::Wall | Side::Ground))
}

/// Whether `pos` is in a hollow: walled in on its level, all round, within
/// [`MOST_HOLLOW`] voxels, none of which `kind` would fall out of.
fn in_hollow(cells: &impl CellView, kind: BlockState, pos: IVec3) -> bool {
    if !matches!(side(cells, kind, pos), Side::Ground | Side::Pond) {
        return false;
    }
    let mut seen = HashSet::from([pos]);
    let mut waiting = vec![pos];
    while let Some(at) = waiting.pop() {
        for next in SIDES.map(|side| at + side) {
            if seen.contains(&next) {
                continue;
            }
            match side(cells, kind, next) {
                Side::Wall => {}
                Side::Drop => return false,
                Side::Ground | Side::Pond if seen.len() == MOST_HOLLOW => return false,
                Side::Ground | Side::Pond => {
                    seen.insert(next);
                    waiting.push(next);
                }
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fluid::flow::tests::{Grid, LAVA, WATER};

    /// Open air over a floor at y 0, `size` across each way from the
    /// origin.
    fn field(size: i32) -> Grid {
        let mut grid = Grid::default();
        grid.open(IVec3::new(-size, 1, -size), IVec3::new(size, 4, size));
        grid
    }

    fn at(x: i32, y: i32, z: i32) -> IVec3 {
        IVec3::new(x, y, z)
    }

    /// Digs a hole a block deep in the floor over the box of columns.
    fn dig(grid: &mut Grid, min: IVec2, max: IVec2) {
        grid.open(at(min.x, 0, min.y), at(max.x, 0, max.y));
    }

    #[test]
    fn a_film_stays_on_level_ground() {
        let grid = field(10);
        assert_eq!(rest(&grid, WATER, at(0, 1, 0)), Some(Rest::Film));
        // Not in the air over it.
        assert_eq!(rest(&grid, WATER, at(0, 2, 0)), None);
    }

    #[test]
    fn a_film_runs_off_within_two_steps_of_an_edge() {
        let mut grid = field(10);
        // A trench right across, from x 3 on.
        dig(&mut grid, IVec2::new(3, -10), IVec2::new(10, 10));
        assert_eq!(rest(&grid, WATER, at(2, 1, 0)), None);
        assert_eq!(rest(&grid, WATER, at(1, 1, 0)), None);
        assert_eq!(rest(&grid, WATER, at(0, 1, 0)), Some(Rest::Film));
    }

    #[test]
    fn ground_not_loaded_holds_nothing() {
        let mut grid = field(10);
        grid.unloaded.insert(at(2, 1, 0));
        assert_eq!(rest(&grid, WATER, at(0, 1, 0)), None);
        assert_eq!(rest(&grid, WATER, at(-1, 1, 0)), Some(Rest::Film));
    }

    #[test]
    fn a_hollow_holds_fluid_to_its_brim() {
        let mut grid = field(10);
        dig(&mut grid, IVec2::ZERO, IVec2::new(2, 2));
        assert_eq!(rest(&grid, WATER, at(1, 0, 1)), Some(Rest::Hollow));
        for x in 0..=2 {
            for z in 0..=2 {
                grid.cells
                    .insert(at(x, 0, z), Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID));
            }
        }
        // Over its brim it's on the open field, on a pond.
        assert_eq!(rest(&grid, WATER, at(1, 1, 1)), None);
    }

    #[test]
    fn a_hollow_with_a_way_out_holds_a_film_at_most() {
        let mut grid = field(10);
        dig(&mut grid, IVec2::ZERO, IVec2::new(2, 2));
        // A shaft down from its corner.
        grid.open(at(2, -3, 2), at(2, -1, 2));
        assert_eq!(rest(&grid, WATER, at(2, 0, 0)), None);
        // Further from it than a film spreads.
        assert_eq!(rest(&grid, WATER, at(0, 0, 0)), Some(Rest::Film));
    }

    #[test]
    fn a_hollow_is_no_bigger_than_the_most() {
        let mut grid = field(20);
        // Exactly the most, and then a voxel more.
        dig(&mut grid, IVec2::ZERO, IVec2::new(7, 7));
        assert_eq!(rest(&grid, WATER, at(0, 0, 0)), Some(Rest::Hollow));
        dig(&mut grid, IVec2::new(8, 0), IVec2::new(8, 0));
        assert_ne!(rest(&grid, WATER, at(0, 0, 0)), Some(Rest::Hollow));
    }

    #[test]
    fn another_fluid_walls_a_hollow_in() {
        let mut grid = field(10);
        dig(&mut grid, IVec2::ZERO, IVec2::new(1, 0));
        grid.cells
            .insert(at(1, 0, 0), Cell::Fluid(LAVA, 300, FULL_FLUID));
        assert_eq!(rest(&grid, WATER, at(0, 0, 0)), Some(Rest::Hollow));
    }
}
