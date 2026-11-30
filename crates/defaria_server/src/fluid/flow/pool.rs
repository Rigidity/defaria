//! Pools: a body of fluid levels as one (see the module docs of
//! [`super`]).
//!
//! After a step's flow through openings, each body of one fluid that the
//! step touched is found: stacks joined through openings with the fluid on
//! both sides above the opening's bottom. Its columns move part of the way
//! toward the level the body's fluid would stand at if it were flat (a
//! share a step set by the fluid's `speed`), so a pond fills a channel or
//! a basin in a few seconds however far it reaches.
//!
//! A gap in a wall isn't part of the body on either side of it: a short
//! run (at most [`SHORT`]) of narrow columns, ones that aren't a corner of
//! any two by two square of the body's columns, is a **gap**, and fluid
//! passes through it only through its openings, as much as their size lets
//! it. So a gap one wide pours into a basin slowly, while a wide breach
//! joins the two into one body, which levels fast. A longer narrow run is
//! a gap too if it joins two wide parts of the body (a tunnel between two
//! ponds), but one that reaches out from just one (a trench, winding or
//! not) levels with it.
//!
//! A body of more than [`REACH`] cells (a sea, a deep lake) levels a region
//! of about that many at a time, the nearest to where the step touched it,
//! and the stacks at its edge start the next region, so a breach in a sea
//! draws on the sea around it, a ring at a time.

use std::collections::{HashMap, HashSet, VecDeque};

use bevy::prelude::*;

use defaria_core::content::{BlockState, FULL_FLUID, Fluid};

use super::stack::{Plan, bottom_of, partial, room_of};
use super::{Cell, CellView, SIDES};

const UNIT: i64 = FULL_FLUID as i64;

/// The most cells of fluid levelled as one: a bigger body levels about
/// this many around where a step touched it. (Cells, not columns, since a
/// column costs as much to look at as it's deep: a lake 100 across and
/// three deep levels whole.)
pub const REACH: usize = 32_768;

/// The most cells levelled in a step, in all: past it, the bodies a step
/// touched move only through their openings until a later step.
pub const MOST_A_STEP: usize = 2 * REACH;

/// The longest run of narrow columns that's a gap, not part of the bodies
/// it joins, whatever they are (a longer one is a gap only if it joins two
/// wide parts of the body).
pub const SHORT: usize = 3;

/// The most cells above a column's surface it can rise into in a step.
const MOST_ROOM: i32 = 4;

/// A column of a body, as levelling sees it.
#[derive(Debug, Clone, Copy)]
struct Column {
    floor: IVec3,
    /// Its top cell's height.
    top: i32,
    /// Where its fluid's bottom stands, in units from y = 0: above the part
    /// of its floor cell a block takes.
    base: i64,
    /// Its surface, in units from y = 0.
    head: i64,
    /// How much it can hold, in units, up to its ceiling.
    room: i64,
}

/// A body (or the region of one levelled at a time) found from a stack.
struct Found {
    columns: Vec<Column>,
    /// Each column's neighbours in it, by index.
    neighbours: Vec<Vec<usize>>,
    /// Its cells of fluid, about.
    cells: usize,
    /// The floors of the stacks just past it, if it's a region of a body
    /// bigger than [`REACH`].
    edge: Vec<IVec3>,
}

impl Column {
    /// How many cells it has, to look at.
    fn cells(&self) -> usize {
        (self.top - self.floor.y + 1) as usize
    }
}

/// The column of the stack holding `pos`, if there's one.
fn column(cells: &impl CellView, kind: BlockState, plan: &mut Plan, pos: IVec3) -> Option<Column> {
    let stack = plan.stack(cells, kind, pos)?;
    let stack = plan.stack_at(stack);
    let base = bottom_of(stack.floor.y, room_of(cells.cell(stack.floor)));
    // Its ceiling: up through open cells that take the fluid whole (not
    // through more fluid, which is falling, and would be written over).
    let mut ceiling = stack.top + 1;
    while ceiling < stack.top + 1 + MOST_ROOM {
        let cell = cells.cell(stack.floor.with_y(ceiling));
        if !matches!(cell, Some(Cell::Open(_))) || partial(cell) {
            break;
        }
        ceiling += 1;
    }
    Some(Column {
        floor: stack.floor,
        top: stack.top,
        base,
        head: stack.surface,
        room: ceiling as i64 * UNIT - base,
    })
}

/// Finds the body of `kind` the stack with its floor at `start` is part
/// of, out to about [`REACH`] cells, nearest first, leaving out the stacks
/// in `taken` (levelled already this step); `None` if it's a single
/// column.
fn find(
    cells: &impl CellView,
    kind: BlockState,
    start: IVec3,
    taken: &HashSet<IVec3>,
    plan: &mut Plan,
) -> Option<Found> {
    let first = column(cells, kind, plan, start)?;
    let mut index: HashMap<IVec3, usize> = HashMap::from([(first.floor, 0)]);
    let mut found = Found {
        columns: vec![first],
        neighbours: vec![Vec::new()],
        cells: first.cells(),
        edge: Vec::new(),
    };
    let mut queue = VecDeque::from([first]);
    while let Some(here_column) = queue.pop_front() {
        let Column {
            floor, top, head, ..
        } = here_column;
        let here = index[&floor];
        for side in SIDES {
            // The fluid beside this column under its surface, each stack of
            // it standing above where they meet, a stack at a time.
            let mut y = floor.y;
            while y <= top {
                let there = floor.with_y(y) + side;
                let (Some(Cell::Fluid(k, _, room)), Some(Cell::Fluid(_, _, here_room))) =
                    (cells.cell(there), cells.cell(floor.with_y(y)))
                else {
                    y += 1;
                    continue;
                };
                if k != kind {
                    y += 1;
                    continue;
                }
                let Some(other) = column(cells, kind, plan, there) else {
                    // (Its stack, if it's one, goes on up from here.)
                    y = plan
                        .stack(cells, kind, there)
                        .map_or(y, |stack| plan.stack_at(stack).top.max(y))
                        + 1;
                    continue;
                };
                y = other.top.max(y) + 1;
                // They meet above the higher of the two cells' blocks.
                let low = bottom_of(there.y, room.min(here_room));
                if other.head <= low || head <= low || taken.contains(&other.floor) {
                    continue;
                }
                let next = match index.get(&other.floor) {
                    Some(&next) => next,
                    None if found.cells >= REACH => {
                        found.edge.push(other.floor);
                        continue;
                    }
                    None => {
                        let next = found.columns.len();
                        index.insert(other.floor, next);
                        found.columns.push(other);
                        found.neighbours.push(Vec::new());
                        found.cells += other.cells();
                        queue.push_back(other);
                        next
                    }
                };
                if !found.neighbours[here].contains(&next) {
                    found.neighbours[here].push(next);
                    found.neighbours[next].push(here);
                }
            }
        }
    }
    (found.columns.len() > 1).then_some(found)
}

/// A column's place in a fixed order, for breaking ties.
fn key(floor: IVec3) -> (i32, i32, i32) {
    (floor.x, floor.y, floor.z)
}

/// The level `columns` hold `volume` at, flat: the height in units where
/// each, filled from its base up to its room, holds as much as there is.
fn flat_level(columns: &[&Column], volume: i64) -> i64 {
    let held = |level: i64| -> i64 {
        columns
            .iter()
            .map(|c| (level - c.base).clamp(0, c.room))
            .sum()
    };
    let (mut low, mut high) = (
        columns.iter().map(|c| c.base).min().unwrap_or(0),
        columns.iter().map(|c| c.base + c.room).max().unwrap_or(0),
    );
    while low < high {
        let mid = low + (high - low + 1) / 2;
        if held(mid) <= volume {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    low
}

/// Moves each of `group` part of the way toward its flat level, as much as
/// `share` of the way, keeping exactly what there is. Returns each
/// column's new surface, or nothing if it's already level, to the unit.
fn level_group(columns: &[&Column], share: f32) -> Option<Vec<i64>> {
    let volume: i64 = columns.iter().map(|c| c.head - c.base).sum();
    let flat = flat_level(columns, volume);
    let mut targets: Vec<i64> = columns
        .iter()
        .map(|c| c.base + (flat - c.base).clamp(0, c.room))
        .collect();
    // What the flat level leaves over, a unit each to columns with room
    // just above it, the highest first (so a body level to the unit stays
    // as it is). There's always room for it: one more unit of level holds
    // more than there is.
    let mut left: i64 = volume
        - columns
            .iter()
            .zip(&targets)
            .map(|(c, t)| t - c.base)
            .sum::<i64>();
    let mut rising: Vec<usize> = (0..columns.len())
        .filter(|&i| targets[i] == flat && flat < columns[i].base + columns[i].room)
        .collect();
    rising.sort_by_key(|&i| (std::cmp::Reverse(columns[i].head), key(columns[i].floor)));
    for i in rising.into_iter().take(left as usize) {
        targets[i] += 1;
        left -= 1;
    }
    debug_assert_eq!(left, 0, "the targets hold all there is");
    if columns.iter().zip(&targets).all(|(c, &t)| c.head == t) {
        return None;
    }
    // Whole units: each column above its target gives a share of what it
    // has over it (at least a unit), and what they give is shared between
    // those below theirs by how far below they are, largest remainders
    // first, so nothing is made or lost. (The targets hold all there is,
    // so what's over them is what's under them, and what's given, no more
    // than what's over, is no more than what's wanted.)
    let over: Vec<i64> = columns
        .iter()
        .zip(&targets)
        .map(|(c, &target)| {
            let over = c.head - target;
            if over > 0 {
                ((over as f32 * share) as i64).clamp(1, over)
            } else {
                0
            }
        })
        .collect();
    let under: Vec<i64> = columns
        .iter()
        .zip(&targets)
        .map(|(c, &target)| (target - c.head).max(0))
        .collect();
    let given: i64 = over.iter().sum();
    let wanted: i64 = under.iter().sum();
    debug_assert!(0 < given && given <= wanted);
    let mut moves: Vec<i64> = over.iter().map(|&o| -o).collect();
    let mut shares: Vec<(i64, i64, usize)> = under
        .iter()
        .enumerate()
        .filter(|&(_, &u)| u > 0)
        .map(|(i, &u)| {
            let exact = given as i128 * u as i128;
            (
                (exact / wanted as i128) as i64,
                (exact % wanted as i128) as i64,
                i,
            )
        })
        .collect();
    let mut left = given - shares.iter().map(|s| s.0).sum::<i64>();
    shares.sort_by_key(|&(_, remainder, i)| (std::cmp::Reverse(remainder), key(columns[i].floor)));
    for (whole, _, i) in &mut shares {
        if left > 0 && *whole < under[*i] {
            *whole += 1;
            left -= 1;
        }
        moves[*i] += *whole;
    }
    Some(
        columns
            .iter()
            .zip(moves)
            .map(|(c, m)| (c.head + m).clamp(c.base, c.base + c.room))
            .collect(),
    )
}

/// How much of the way to its flat level a body of `fluid` moves a step:
/// a quarter of how many blocks it flows a step.
fn share(fluid: &Fluid) -> f32 {
    (fluid.speed / fluid.rate / 4.0).clamp(0.0, 1.0)
}

/// The groups of a body that level as one, by index: gaps (short runs of
/// narrow columns, see [`SHORT`]) and the rest apart, each group joined
/// through its own kind. Groups of a single column are left out.
fn groups(found: &Found) -> Vec<Vec<usize>> {
    // Narrow: not a corner of any two by two square of the body's columns
    // (neighbours along each axis that share another neighbour). A
    // trench's turns and side pockets aren't wide, a pond's edge is.
    let at = |i: usize| found.columns[i].floor;
    let narrow: Vec<bool> = (0..found.columns.len())
        .map(|i| {
            let around = &found.neighbours[i];
            !around.iter().any(|&a| {
                around.iter().any(|&b| {
                    at(a).x != at(b).x
                        && at(a).z != at(b).z
                        && found.neighbours[a]
                            .iter()
                            .any(|&c| c != i && found.neighbours[b].contains(&c))
                })
            })
        })
        .collect();
    // Each run of narrow columns, and whether it's short enough to be a gap.
    let joined = |gap: &[bool], seed: usize| -> Vec<usize> {
        let mut members = vec![seed];
        let mut seen = HashSet::from([seed]);
        let mut queue = vec![seed];
        while let Some(here) = queue.pop() {
            for &next in &found.neighbours[here] {
                if gap[next] == gap[seed] && seen.insert(next) {
                    members.push(next);
                    queue.push(next);
                }
            }
        }
        members
    };
    // Which wide part of the body each wide column is in.
    let mut part = vec![usize::MAX; found.columns.len()];
    for seed in 0..found.columns.len() {
        if !narrow[seed] && part[seed] == usize::MAX {
            for i in joined(&narrow, seed) {
                part[i] = seed;
            }
        }
    }
    // A run of narrow columns is a gap if it's short, or if it joins two
    // wide parts (a tunnel between two ponds, however long); one that
    // only reaches out from one (a trench) levels with it.
    let mut gap = narrow.clone();
    let mut looked = vec![false; found.columns.len()];
    for seed in 0..found.columns.len() {
        if !narrow[seed] || looked[seed] {
            continue;
        }
        let run = joined(&narrow, seed);
        let parts: HashSet<usize> = run
            .iter()
            .flat_map(|&i| &found.neighbours[i])
            .map(|&next| part[next])
            .filter(|&part| part != usize::MAX)
            .collect();
        for &i in &run {
            looked[i] = true;
            gap[i] = run.len() <= SHORT || parts.len() > 1;
        }
    }
    let mut grouped = vec![false; found.columns.len()];
    let mut groups = Vec::new();
    for seed in 0..found.columns.len() {
        if grouped[seed] {
            continue;
        }
        let members = joined(&gap, seed);
        for &i in &members {
            grouped[i] = true;
        }
        if members.len() > 1 {
            groups.push(members);
        }
    }
    groups
}

/// Whether the body of `kind` the stack holding `pos` is part of would
/// level, a step: kept in `plan` for each of the body's stacks, so a body
/// is looked at once.
pub fn would_level(
    cells: &impl CellView,
    kind: BlockState,
    fluid: &Fluid,
    pos: IVec3,
    plan: &mut Plan,
) -> bool {
    let Some(stack) = plan.stack(cells, kind, pos) else {
        return false;
    };
    let floor = plan.stack_at(stack).floor;
    if let Some(&levels) = plan.levels.get(&floor) {
        return levels;
    }
    let Some(found) = find(cells, kind, floor, &HashSet::new(), plan) else {
        plan.levels.insert(floor, false);
        return false;
    };
    let share = share(fluid);
    let levels = groups(&found).iter().any(|members| {
        let columns: Vec<&Column> = members.iter().map(|&i| &found.columns[i]).collect();
        level_group(&columns, share).is_some()
    });
    plan.levels
        .extend(found.columns.iter().map(|c| (c.floor, levels)));
    levels
}

/// Levels each body of `kind` one of `starts` (cells of its stacks) is part
/// of, a share of the way a step, set by the fluid's `speed` and `rate`.
/// Returns the cells that change.
pub fn level_bodies(
    cells: &impl CellView,
    kind: BlockState,
    fluid: &Fluid,
    starts: impl IntoIterator<Item = IVec3>,
) -> Vec<(IVec3, Cell)> {
    let share = share(fluid);
    // The stacks looked at so far, each levelled at most once a step.
    let mut taken: HashSet<IVec3> = HashSet::new();
    let mut levelled = Vec::new();
    let mut plan = Plan::default();
    // The stacks the step touched, then the edges of the regions levelled.
    let mut starts: VecDeque<IVec3> = starts.into_iter().collect();
    let mut levelled_cells = 0;
    while let Some(start) = starts.pop_front() {
        if levelled_cells >= MOST_A_STEP {
            break;
        }
        let Some(stack) = plan.stack(cells, kind, start) else {
            continue;
        };
        let start = plan.stack_at(stack).floor;
        if taken.contains(&start) {
            continue;
        }
        let Some(found) = find(cells, kind, start, &taken, &mut plan) else {
            taken.insert(start);
            continue;
        };
        taken.extend(found.columns.iter().map(|c| c.floor));
        levelled_cells += found.cells;
        starts.extend(found.edge.iter().copied());
        for members in groups(&found) {
            let columns: Vec<&Column> = members.iter().map(|&i| &found.columns[i]).collect();
            if let Some(heads) = level_group(&columns, share) {
                levelled.extend(columns.into_iter().copied().zip(heads));
            }
        }
    }
    let mut writes = Vec::new();
    for (column, head) in levelled {
        if head == column.head {
            continue;
        }
        // The column's cells, filled from its base up to the new surface:
        // its own fluid and the open room above it, nothing else.
        let top = (column.head.max(head) - 1).div_euclid(UNIT) as i32;
        for y in column.floor.y..=top {
            let pos = column.floor.with_y(y);
            let cell = cells.cell(pos);
            let room = match cell {
                Some(Cell::Open(room)) => room,
                Some(Cell::Fluid(k, _, room)) if k == kind => room,
                _ => continue,
            };
            let amount = (head - bottom_of(y, room)).clamp(0, room as i64) as u16;
            let now = if amount == 0 {
                Cell::Open(room)
            } else {
                Cell::Fluid(kind, amount, room)
            };
            if cell != Some(now) {
                writes.push((pos, now));
            }
        }
    }
    writes
}

#[cfg(test)]
mod tests {
    use super::super::Cells;
    use super::super::tests::{Grid, WATER, water};
    use super::*;

    fn column(x: i32, head: i64) -> Column {
        Column {
            floor: IVec3::new(x, 0, 0),
            top: 0,
            base: 0,
            head,
            room: UNIT,
        }
    }

    /// What a step gives is shared by largest remainder: ten units over
    /// four columns are level at 3, 3, 2, 2 (the extra units to the highest
    /// first); the donor gives a quarter of its seven over (one unit),
    /// which goes to the receiver furthest below its target.
    #[test]
    fn a_step_shares_what_it_gives_by_largest_remainder() {
        let columns = [column(0, 10), column(1, 0), column(2, 0), column(3, 0)];
        let columns: Vec<&Column> = columns.iter().collect();
        assert_eq!(level_group(&columns, 0.25), Some(vec![9, 1, 0, 0]));
    }

    /// A body `depth` deep and `size` by `size`, each column's top a
    /// little off the level.
    fn deep_body(size: i32, depth: i32) -> Grid {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(size - 1, depth, size - 1));
        for x in 0..size {
            for z in 0..size {
                for y in 0..depth - 1 {
                    grid.set(
                        IVec3::new(x, y, z),
                        Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID),
                    );
                }
                let amount = 500 + (7 * x + 13 * z) % 50;
                let top = IVec3::new(x, depth - 1, z);
                grid.set(top, Cell::Fluid(WATER, amount as u16, FULL_FLUID));
            }
        }
        grid
    }

    /// [`deep_body`] a block deep.
    fn big_body(size: i32) -> Grid {
        deep_body(size, 1)
    }

    /// What `writes` add to `grid`'s fluid in all.
    fn added(grid: &Grid, writes: &[(IVec3, Cell)]) -> i64 {
        let amount = |cell: Option<Cell>| match cell {
            Some(Cell::Fluid(_, amount, _)) => amount as i64,
            _ => 0,
        };
        writes
            .iter()
            .map(|&(pos, cell)| amount(Some(cell)) - amount(grid.cell(pos)))
            .sum()
    }

    /// A body bigger than [`REACH`] levels a region of about that many
    /// cells around where it was touched (and the region past its edge, up
    /// to [`MOST_A_STEP`]), keeping what it holds.
    #[test]
    fn a_big_body_levels_a_region_at_a_time() {
        // More than `MOST_A_STEP` cells.
        let grid = big_body(300);
        let writes = level_bodies(&grid, WATER, &water(), [IVec3::ZERO]);
        let columns: HashSet<IVec3> = writes.iter().map(|(pos, _)| pos.with_y(0)).collect();
        assert!(
            (MOST_A_STEP / 2..=MOST_A_STEP + 300).contains(&columns.len()),
            "{} columns",
            columns.len()
        );
        assert_eq!(added(&grid, &writes), 0, "nothing made or lost");
    }

    /// Regions are counted in cells, not columns: a body three deep levels
    /// a third as many columns at a time.
    #[test]
    fn regions_are_counted_in_cells() {
        let grid = deep_body(200, 3);
        let writes = level_bodies(&grid, WATER, &water(), [IVec3::ZERO]);
        let columns: HashSet<IVec3> = writes.iter().map(|(pos, _)| pos.with_y(0)).collect();
        assert!(
            (REACH / 6..=MOST_A_STEP / 3 + 300).contains(&columns.len()),
            "{} columns",
            columns.len()
        );
        assert_eq!(added(&grid, &writes), 0, "nothing made or lost");
    }

    /// A column rises at most [`MOST_ROOM`] (four) cells over its top in a step,
    /// however far below the body's level it is: a pit a block deep beside
    /// a column ten deep, levelling all the way in one step.
    #[test]
    fn a_column_rises_at_most_its_room_a_step() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(1, 20, 0));
        for y in 0..10 {
            grid.set(
                IVec3::new(0, y, 0),
                Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID),
            );
        }
        grid.set(IVec3::X, Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID));
        let fluid = Fluid {
            speed: 4.0 * water().rate,
            ..water()
        };
        let writes = level_bodies(&grid, WATER, &fluid, [IVec3::ZERO]);
        let highest = writes
            .iter()
            .filter(|(pos, cell)| pos.x == 1 && matches!(cell, Cell::Fluid(..)))
            .map(|(pos, _)| pos.y)
            .max();
        assert_eq!(highest, Some(4), "{writes:?}");
        assert_eq!(added(&grid, &writes), 0);
    }

    /// A column with another fluid lying on it levels too, under it, and
    /// leaves the other fluid alone.
    #[test]
    fn a_column_under_another_fluid_levels() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(1, 1, 0));
        grid.set(IVec3::ZERO, Cell::Fluid(WATER, 300, FULL_FLUID));
        grid.set(IVec3::X, Cell::Fluid(WATER, 900, FULL_FLUID));
        let lava = BlockState(2);
        grid.set(IVec3::Y, Cell::Fluid(lava, FULL_FLUID, FULL_FLUID));
        let writes = level_bodies(&grid, WATER, &water(), [IVec3::ZERO]);
        assert!(
            writes.iter().any(|(pos, _)| *pos == IVec3::ZERO),
            "{writes:?}"
        );
        assert!(writes.iter().all(|(pos, _)| *pos != IVec3::Y), "{writes:?}");
    }

    /// Touched at both ends, a big body levels a region at each, never the
    /// same stack twice in a step, so nothing is made or lost where they'd
    /// overlap.
    #[test]
    fn regions_touched_at_both_ends_keep_what_there_is() {
        // More than `REACH` cells, but less than two regions' worth.
        let grid = big_body(200);
        let writes = level_bodies(
            &grid,
            WATER,
            &water(),
            [
                IVec3::ZERO,
                IVec3::new(199, 0, 199),
                IVec3::new(100, 0, 100),
            ],
        );
        let positions: HashSet<IVec3> = writes.iter().map(|(pos, _)| *pos).collect();
        assert_eq!(positions.len(), writes.len(), "each cell written once");
        assert_eq!(added(&grid, &writes), 0, "nothing made or lost");
    }

    /// A body moves a quarter of `speed` / `rate` of the way to its flat
    /// level a step: two columns 400 apart, a fifth of the way for water
    /// at speed 16 (a step's share of the 200 over).
    #[test]
    fn a_body_moves_its_share_of_the_way_a_step() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(1, 1, 0));
        grid.set(IVec3::ZERO, Cell::Fluid(WATER, 700, FULL_FLUID));
        grid.set(IVec3::X, Cell::Fluid(WATER, 300, FULL_FLUID));
        let fluid = Fluid {
            speed: 16.0,
            ..water()
        };
        let mut writes = level_bodies(&grid, WATER, &fluid, [IVec3::ZERO]);
        writes.sort_by_key(|(pos, _)| pos.x);
        assert_eq!(
            writes,
            [
                (IVec3::ZERO, Cell::Fluid(WATER, 660, FULL_FLUID)),
                (IVec3::X, Cell::Fluid(WATER, 340, FULL_FLUID)),
            ]
        );
    }
}
