//! Where rain stays: the ground a film of it lies still on, and hollows
//! it can fill. Everywhere else it would run off: over an edge, however
//! thin (see [`flow`](super::flow)), down a ledge at a time in ever
//! thinner films, each a step of flow for every voxel around it. Rain
//! that did that on every slope kept thousands of voxels flowing for as
//! long as it fell (#616), so [`soak`](super::soak) leaves it only here,
//! where it gives flow nothing to do.

use bevy::{platform::collections::HashMap, prelude::*};

use defaria_core::content::{BlockState, FULL_FLUID};

use super::flow::{Cell, CellView, NEAR_SIDES, SIDES};

/// How rain stays where it's landed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rest {
    /// On level ground, in a film: thinner than its fluid's `film`, so it
    /// doesn't spread.
    Film,
    /// On the floor of a hollow, up to a block deep.
    Hollow,
}

/// A hollow, as it was when it was found.
#[derive(Debug)]
pub struct Hollow {
    /// The voxels of its floor.
    pub floor: Vec<IVec3>,
    /// How much of the fluid they held together.
    pub held: u32,
}

/// Looks for hollows of one fluid, remembering what it's found: every
/// voxel of a layer that `kind` could spread through is in the same
/// hollow, or none, so a chunk's ground is looked over about once.
/// (Rain filling a hollow changes none of it.)
#[derive(Debug)]
pub struct HollowSearch {
    /// The most voxels a hollow's floor may have: a dip with more is open
    /// ground.
    floor: usize,
    /// Which of `found` each voxel looked at is in, if any.
    known: HashMap<IVec3, Option<usize>>,
    found: Vec<Hollow>,
    /// Whether a search found what would be a hollow, but for land beside
    /// it that isn't loaded, so nobody can say yet.
    pub cut_short: bool,
}

impl HollowSearch {
    /// Finds hollows with at most `floor` voxels in theirs; none, if that's
    /// 0.
    pub fn new(floor: usize) -> Self {
        Self {
            floor,
            known: HashMap::new(),
            found: Vec::new(),
            cut_short: false,
        }
    }

    /// The hollow found to have `pos` in its floor, if one was.
    pub fn at(&self, pos: IVec3) -> Option<&Hollow> {
        self.found.get((*self.known.get(&pos)?)?)
    }

    /// Whether `pos`, which `kind` can lie in, is in a hollow: walled in on
    /// its level, all round, within [`Self::floor`] voxels, none of which
    /// `kind` could get away through.
    fn holds(&mut self, cells: &impl CellView, kind: BlockState, pos: IVec3) -> bool {
        if self.floor == 0 {
            return false;
        }
        if let Some(&known) = self.known.get(&pos) {
            return known.is_some();
        }
        let mut seen = vec![pos];
        let mut next = 0;
        let mut unloaded = false;
        let held = 'search: loop {
            let Some(&at) = seen.get(next) else {
                self.cut_short |= unloaded;
                break !unloaded;
            };
            next += 1;
            for beside in SIDES.map(|side| at + side) {
                if seen.contains(&beside) {
                    continue;
                }
                // (A hollow's whole floor is known at once, so one known
                // that this reaches isn't in any.)
                if self.known.contains_key(&beside) {
                    break 'search false;
                }
                match side(cells, kind, beside) {
                    Side::Wall => {}
                    Side::Drop => break 'search false,
                    Side::Unloaded => unloaded = true,
                    Side::Ground if seen.len() >= self.floor => break 'search false,
                    Side::Ground => seen.push(beside),
                }
            }
        };
        let hollow = held.then_some(self.found.len());
        self.known.extend(seen.iter().map(|&at| (at, hollow)));
        if held {
            let amount = |&at: &IVec3| match cells.cell(at) {
                Some(Cell::Fluid(_, amount, _)) => u32::from(amount),
                _ => 0,
            };
            self.found.push(Hollow {
                held: seen.iter().map(amount).sum(),
                floor: seen,
            });
        }
        held
    }
}

/// How the fluid `kind` would stay at `pos`; `None` if it would run off,
/// or would lie on more fluid (a pond, or the sea), or part of what's
/// around isn't loaded.
pub fn rest(
    cells: &impl CellView,
    kind: BlockState,
    pos: IVec3,
    hollows: &mut HollowSearch,
) -> Option<Rest> {
    if !matches!(side(cells, kind, pos), Side::Ground) {
        None
    } else if hollows.holds(cells, kind, pos) {
        Some(Rest::Hollow)
    } else if on_level_ground(cells, kind, pos) {
        Some(Rest::Film)
    } else {
        None
    }
}

/// What a cell is to `kind` lying in the layer it's in.
enum Side {
    /// It holds `kind` back: a block, or another fluid.
    Wall,
    /// `kind` can lie in it, on the ground.
    Ground,
    /// `kind` could get away through it: it would fall out of it, or into
    /// what fluid is under it, or run through what a block leaves of it
    /// (over a slab).
    Drop,
    /// It isn't loaded, or what's under it isn't.
    Unloaded,
}

fn side(cells: &impl CellView, kind: BlockState, pos: IVec3) -> Side {
    match cells.cell(pos) {
        Some(Cell::Open(FULL_FLUID)) => {}
        Some(Cell::Fluid(k, _, FULL_FLUID)) if k == kind => {}
        Some(Cell::Closed) => return Side::Wall,
        Some(Cell::Fluid(k, ..)) if k != kind => return Side::Wall,
        None => return Side::Unloaded,
        _ => return Side::Drop,
    }
    match cells.cell(pos - IVec3::Y) {
        Some(Cell::Closed) => Side::Ground,
        None => Side::Unloaded,
        _ => Side::Drop,
    }
}

/// Whether a film of `kind` at `pos`, on the ground, stays there: nothing
/// within two steps of it is lower. (Two, since a film spreads onto a voxel
/// beside a drop, to run off there.)
fn on_level_ground(cells: &impl CellView, kind: BlockState, pos: IVec3) -> bool {
    (SIDES.iter().chain(&NEAR_SIDES))
        .all(|&offset| matches!(side(cells, kind, pos + offset), Side::Wall | Side::Ground))
}

#[cfg(test)]
mod tests {
    use super::{rest as rest_in, *};
    use crate::fluid::flow::{
        Cells, Plan, Simulation, might_move,
        tests::{Grid, LAVA, OIL, WATER, fluids},
    };
    use defaria_core::perlin::splitmix64;

    /// Open air over a floor at y 0, `size` across each way from the
    /// origin.
    fn field(size: i32) -> Grid {
        let mut grid = Grid::default();
        grid.open(IVec3::new(-size, 1, -size), IVec3::new(size, 4, size));
        grid
    }

    /// [`rest_in`] alone, hollows having at most 64 in their floors.
    fn rest(cells: &Grid, kind: BlockState, pos: IVec3) -> Option<Rest> {
        rest_in(cells, kind, pos, &mut HollowSearch::new(64))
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

    /// A ring of blocks round some of a sea, or of a pond, is no hollow:
    /// rain in it would run off through the water under it, or sink through
    /// oil. So rain leaves nothing lying on either.
    #[test]
    fn a_ring_on_the_water_holds_nothing() {
        for under in [WATER, OIL] {
            let mut grid = field(10);
            grid.sinks = vec![(WATER, OIL)];
            for x in -10..=10 {
                for z in -10..=10 {
                    let pond = Cell::Fluid(under, FULL_FLUID, FULL_FLUID);
                    grid.cells.insert(at(x, 1, z), pond);
                    if x.abs().max(z.abs()) == 2 {
                        grid.cells.insert(at(x, 2, z), Cell::Closed);
                    }
                }
            }
            assert_eq!(rest(&grid, WATER, at(0, 2, 0)), None);
            assert_eq!(rest(&grid, WATER, at(6, 2, 0)), None);
        }
    }

    #[test]
    fn a_slab_holds_nothing_in() {
        for room in [200, 500, 900] {
            let mut grid = field(10);
            dig(&mut grid, IVec2::ZERO, IVec2::new(2, 2));
            // In the hollow's wall, where fluid would run over it.
            grid.cells.insert(at(3, 0, 1), Cell::Open(room));
            assert_ne!(rest(&grid, WATER, at(1, 0, 1)), Some(Rest::Hollow));
            // And the same waterlogged.
            grid.cells
                .insert(at(3, 0, 1), Cell::Fluid(WATER, 100, room));
            assert_ne!(rest(&grid, WATER, at(1, 0, 1)), Some(Rest::Hollow));
        }
    }

    /// A hill of random steps, some with slabs on them and some not loaded,
    /// under open air.
    fn hill(dice: &mut u64) -> Grid {
        let mut roll = |below: u64| splitmix64(dice) % below;
        let mut grid = Grid::default();
        let steep = 2 + roll(9);
        for x in 0..14 {
            for z in 0..14 {
                let ground = if roll(steep) == 0 { roll(3) as i32 } else { 1 };
                grid.open(at(x, ground + 1, z), at(x, 6, z));
                if roll(40) == 0 {
                    let room = [200, 500, 900][roll(3) as usize];
                    grid.cells.insert(at(x, ground + 1, z), Cell::Open(room));
                }
                if roll(80) == 0 {
                    grid.unloaded.insert(at(x, ground + 1, z));
                }
            }
        }
        grid
    }

    /// Where rain would stay on a hill `how`, the same whether or not the
    /// search remembers what it has found.
    fn resting(grid: &Grid, how: Rest) -> Vec<IVec3> {
        let mut hollows = HollowSearch::new(64);
        let open = grid.cells.keys().copied();
        open.filter(|&pos| {
            let found = rest_in(grid, WATER, pos, &mut hollows);
            assert_eq!(found, rest(grid, WATER, pos), "{pos}");
            found == Some(how)
        })
        .collect()
    }

    /// By flow's own rule, no film as thick as rain makes moves where
    /// `rest` says one stays, and flow keeps all that fills a hollow in it.
    #[test]
    fn what_rests_stays_put_when_it_flows() {
        let water = fluids(WATER).unwrap();
        let (mut films, mut hollows) = (0, 0);
        for seed in 0..300 {
            let mut dice = seed;
            let dry = hill(&mut dice);

            let mut wet = dry.clone();
            let still = resting(&dry, Rest::Film);
            for &pos in &still {
                wet.set(pos, Cell::Fluid(WATER, water.film - 1, FULL_FLUID));
            }
            for &pos in &still {
                let moves = might_move(&wet, water, pos, &mut Plan::default());
                assert!(!moves, "seed {seed}: the film at {pos} moves");
            }
            films += still.len();

            let mut full = dry;
            let filled = resting(&full, Rest::Hollow);
            for &pos in &filled {
                full.set(pos, Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID));
            }
            let mut sim = Simulation::default();
            for &pos in &filled {
                sim.wake_around(&full, pos);
            }
            for _ in 0..100 {
                sim.tick(&mut full, fluids, 0.05, usize::MAX);
            }
            assert_eq!(sim.active(), 0, "seed {seed}");
            for &pos in &filled {
                assert_eq!(full.amount(pos), FULL_FLUID, "seed {seed}: {pos} leaks");
            }
            hollows += filled.len();
        }
        assert!(films > 1000 && hollows > 1000, "{films} {hollows}");
    }
}
