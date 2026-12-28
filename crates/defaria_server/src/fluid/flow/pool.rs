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
//! joins the two into one body, which levels fast. A longer narrow run (a
//! trench or a tunnel, winding or widened here and there) levels with what
//! it joins.
//!
//! A body of more than [`REACH`] cells levels a region of about that many
//! at a time, the nearest to where a step touched it. If it's the world's
//! sea (its fluid, standing where the sea does just past the region), it's
//! the **sea**, which is far bigger than what's loaded of it: the region
//! moves toward the sea's level, the water to raise a column coming from
//! the sea's balance and what's poured in over it going into it, both
//! counted (`fluid::SeaBalance`, which moves the sea's level by what it
//! holds spread over its planet's `sea.area`). So a breach in a sea fills
//! the cut as fast as a pond fills a channel, the sea stays flat, and no
//! fluid is made or lost.
//!
//! Looking through a body also finds where it touches a fluid that it
//! settles in layers with ([`Levelled::touching`], see [`layers`]).

use std::collections::VecDeque;

use bevy::platform::collections::{HashMap, HashSet};

use bevy::prelude::*;

use defaria_core::content::{BlockState, FULL_FLUID, Fluid};

use super::stack::{Plan, bottom_of, partial, room_of};
use super::{Cell, CellView, NEAR_SIDES, SIDES, layers};

const UNIT: i64 = FULL_FLUID as i64;

/// The most cells of fluid levelled as one: a bigger body is a sea, and
/// about this many of its cells around where a step touched it move toward
/// its level. (Cells, not columns, since a column costs as much to look at
/// as it's deep: a lake 100 across and three deep levels whole.)
pub const REACH: usize = 32_768;

/// The most cells of big bodies' regions levelled in a step: past it,
/// the big bodies a step touched move only through their openings until a
/// later step, and bodies are looked for only to [`SMALL`]: those that
/// fit level still; bigger ones wait their turn.
pub const MOST_A_STEP: usize = REACH;

/// How far a body is looked for once a step has levelled [`MOST_A_STEP`]:
/// one that fits levels; a bigger one waits for a later step (which takes
/// the bodies it touched in another order, see `flow::finish_step`).
pub const SMALL: usize = REACH / 16;

/// How far bodies are levelled at once: [`REACH`], [`MOST_A_STEP`] and
/// [`SMALL`], or smaller ones, for tests to find bodies bigger than a
/// region in small scenes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub reach: usize,
    pub most_a_step: usize,
    pub small: usize,
    /// How many cells of two fluids settling in layers are looked through
    /// at once: [`layers::REGION`].
    pub region: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            reach: REACH,
            most_a_step: MOST_A_STEP,
            small: SMALL,
            region: layers::REGION,
        }
    }
}

/// The longest run of narrow columns that's a gap, not part of the bodies
/// it joins.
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
    /// Whether there's a drop beside its top cell: open space a fluid there
    /// would fall into.
    drop: bool,
    /// Whether there's open space beside its bottom, below its top.
    open_bottom: bool,
    /// Whether it's a heap of fallen fluid: with open space beside its
    /// bottom, joined to a column whose floor is two or more higher (the
    /// lake it fell from), not to one on the same bed (a lake's edge by a
    /// channel).
    heap: bool,
}

/// A body (or the region of one levelled at a time) found from a stack.
#[derive(Debug)]
struct Found {
    columns: Vec<Column>,
    /// Each column's neighbours in it, by index.
    neighbours: Vec<Vec<usize>>,
    /// Its cells of fluid, about.
    cells: usize,
    /// If it's a region of a body bigger than [`REACH`] (a sea), the
    /// columns just past it, where the sea is as it was.
    frontier: Vec<Column>,
    /// Whether it joins stacks a region levelled already this step took:
    /// it's part of a bigger body.
    bordered: bool,
    /// The columns of the body just past it (in its frontier, or taken
    /// already this step), each with the index of the column it joins.
    past: Vec<(usize, Column)>,
    /// Where it touches a fluid it settles in layers with (see [`layers`]),
    /// a cell of each: side by side, a denser one afloat on it, and a place
    /// every [`layers::APART`] columns where it floats on one, or a lighter
    /// one on it (which is as it should be, but the denser may have
    /// somewhere lower to go).
    touching: Vec<(IVec3, IVec3)>,
}

impl Column {
    /// How many cells it counts as, toward [`REACH`]: as many as it has,
    /// and at least two (a column costs something however shallow, so a
    /// sheet a cell deep levels no more columns at once than a lake two
    /// deep).
    fn cells(&self) -> usize {
        (self.top - self.floor.y + 1).max(2) as usize
    }
}

/// The column of the stack holding `pos`, if there's one. It may be a
/// heap of fluid fallen onto the ground, a block or more higher than open
/// space beside its bottom, which a body (but the sea) leaves out: it
/// spreads through its links as it falls apart (a lake levelled with the
/// heap under its waterfall poured itself into it, piling it higher).
fn column(cells: &impl CellView, kind: BlockState, plan: &mut Plan, pos: IVec3) -> Option<Column> {
    let stack = plan.stack(cells, kind, pos)?;
    let stack = plan.stack_at(stack);
    let open = |pos: IVec3| matches!(cells.cell(pos), Some(Cell::Open(_)));
    // Open space beside its bottom, below its top: it may be a heap (see
    // `find`).
    let bottom = stack.floor.y..(stack.floor.y + 2).min(stack.top);
    let open_bottom = bottom
        .flat_map(|y| SIDES.map(|side| stack.floor.with_y(y) + side))
        .any(open);
    let top = stack.floor.with_y(stack.top);
    let drop = SIDES
        .iter()
        .any(|&side| open(top + side) && open(top + side - IVec3::Y));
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
        drop,
        open_bottom,
        heap: false,
    })
}

/// Whether the fluid at `pos` is one that sinks through that at `through`.
fn sinks_into(cells: &impl CellView, pos: IVec3, through: IVec3) -> bool {
    layers::kind_at(cells, pos)
        .is_some_and(|kind| layers::afloat(cells, kind, cells.cell(pos), cells.cell(through)))
}

/// A body being found, a column at a time, nearest first, so a big one's
/// search can be spread over ticks (see [`LevelJob`]).
#[derive(Debug)]
struct Search {
    found: Found,
    index: HashMap<IVec3, usize>,
    queue: VecDeque<Column>,
    reach: usize,
    /// The columns from which to note the next place the body floats on a
    /// denser fluid, and the next that a lighter one floats on it (see
    /// [`Found::touching`]).
    next_floats: usize,
    next_carries: usize,
}

impl Search {
    /// The search for the body of `kind` the stack with its floor at
    /// `start` is part of, out to about `reach` cells; `None` if there's no
    /// stack there.
    fn new(
        cells: &impl CellView,
        kind: BlockState,
        start: IVec3,
        plan: &mut Plan,
        reach: usize,
    ) -> Option<Self> {
        let first = column(cells, kind, plan, start)?;
        Some(Self {
            found: Found {
                columns: vec![first],
                neighbours: vec![Vec::new()],
                cells: first.cells(),
                frontier: Vec::new(),
                bordered: false,
                past: Vec::new(),
                touching: Vec::new(),
            },
            index: HashMap::from([(first.floor, 0)]),
            queue: VecDeque::from([first]),
            reach,
            next_floats: 0,
            next_carries: 0,
        })
    }

    /// Looks around as many more columns as `budget` has left, taking them
    /// from it, leaving out the stacks in `taken` (levelled already this
    /// step). Returns whether it's done.
    fn advance(
        &mut self,
        cells: &impl CellView,
        kind: BlockState,
        taken: &HashSet<IVec3>,
        plan: &mut Plan,
        budget: &mut usize,
    ) -> bool {
        let Self {
            found,
            index,
            queue,
            reach,
            next_floats,
            next_carries,
        } = self;
        let reach = *reach;
        while *budget > 0 {
            let Some(here_column) = queue.pop_front() else {
                return true;
            };
            *budget -= 1;
            let Column {
                floor, top, head, ..
            } = here_column;
            let here = index[&floor];
            // Where a denser fluid is afloat on it, and now and then where a
            // lighter one floats on it, or it on a denser.
            let (last, over, under) = (floor.with_y(top), floor.with_y(top + 1), floor - IVec3::Y);
            if sinks_into(cells, over, last) {
                found.touching.push((over, last));
            }
            if here >= *next_carries && sinks_into(cells, last, over) {
                *next_carries = here + layers::APART;
                found.touching.push((over, last));
            }
            if here >= *next_floats && sinks_into(cells, under, floor) {
                *next_floats = here + layers::APART;
                found.touching.push((floor, under));
            }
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
                        if room == FULL_FLUID
                            && here_room == FULL_FLUID
                            && layers::ordered(cells, kind, k).is_some()
                        {
                            found.touching.push((floor.with_y(y), there));
                        }
                        y += 1;
                        continue;
                    }
                    // (A column found already isn't worked out again.)
                    let known = plan
                        .stack(cells, kind, there)
                        .and_then(|stack| index.get(&plan.stack_at(stack).floor))
                        .map(|&i| found.columns[i]);
                    let Some(other) = known.or_else(|| column(cells, kind, plan, there)) else {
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
                    if other.head <= low || head <= low {
                        continue;
                    }
                    if taken.contains(&other.floor) {
                        found.bordered = true;
                        found.past.push((here, other));
                        continue;
                    }
                    let next = match index.get(&other.floor) {
                        Some(&next) => next,
                        None if found.cells >= reach => {
                            found.frontier.push(other);
                            found.past.push((here, other));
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
                    // The lower of two columns whose floors are two or more apart,
                    // with open space beside its bottom, is a heap under a fall.
                    for (low, high) in [(here, next), (next, here)] {
                        let (a, b) = (found.columns[low], found.columns[high]);
                        if a.open_bottom && a.floor.y + 2 <= b.floor.y {
                            found.columns[low].heap = true;
                        }
                    }
                }
            }
        }
        queue.is_empty()
    }

    /// The body found; `None` if it's a single column.
    fn found(self) -> Option<Found> {
        (self.found.columns.len() > 1).then_some(self.found)
    }
}

/// Finds the body of `kind` the stack with its floor at `start` is part
/// of, out to about `reach` cells, nearest first, leaving out the stacks
/// in `taken` (levelled already this step); `None` if it's a single
/// column.
fn find(
    cells: &impl CellView,
    kind: BlockState,
    start: IVec3,
    taken: &HashSet<IVec3>,
    plan: &mut Plan,
    reach: usize,
) -> Option<Found> {
    let mut search = Search::new(cells, kind, start, plan, reach)?;
    search.advance(cells, kind, taken, plan, &mut usize::MAX.clone());
    search.found()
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

/// The world's sea, as flow sees it: its fluid, and its surface, in units
/// from y = 0 (the planet's sea level).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeaLevel {
    pub fluid: BlockState,
    /// Where its planet puts its surface: where it stands in chunks that
    /// haven't been levelled since it moved.
    pub base: i64,
    /// Where its surface stands now (see `fluid::SeaBalance`).
    pub surface: i64,
}

impl SeaLevel {
    /// Where the sea stands: anywhere from its level now to where its
    /// planet puts it, lowest first. Its fluid in voxels isn't moved to its
    /// level as that moves (that would be every voxel of it loaded,
    /// churning as what they gave moved it again): only fluid below where
    /// it stands rises to it (a cut breached from it fills to its level
    /// now), and fluid above falls to it. The sea's area makes the two a
    /// hair apart.
    fn band(&self) -> (i64, i64) {
        (self.base.min(self.surface), self.base.max(self.surface))
    }

    /// Whether a column of the sea with its surface at `head` stands where
    /// the sea does (see [`SeaLevel::band`]), within `ripple`.
    fn holds(&self, head: i64, ripple: i64) -> bool {
        let (low, high) = self.band();
        (low - ripple..=high + ripple).contains(&head)
    }
}

/// Whether `column` is full to a ceiling (under a deck, say): it can't
/// stand at a sea's level, only below it.
fn pinned(column: &Column) -> bool {
    column.head >= column.base + column.room
}

/// Moves each of `group`, part of a sea, `share` of the way (at least a
/// unit) to where the sea stands, `low` to `high` (see [`SeaLevel::band`]),
/// as far as its room lets it: one below it up to `low`, one above it
/// down to `high`, one in it nowhere. Returns each column's new surface,
/// or nothing if each is where it stands already.
fn toward_sea(columns: &[&Column], (low, high): (i64, i64), share: f32) -> Option<Vec<i64>> {
    let heads: Vec<i64> = columns
        .iter()
        .map(|c| {
            let target = c.head.clamp(low, high).clamp(c.base, c.base + c.room);
            let gap = target - c.head;
            let step = ((gap.abs() as f32 * share) as i64).clamp(1, gap.abs().max(1));
            c.head + gap.signum() * step.min(gap.abs())
        })
        .collect();
    (heads.iter().zip(columns).any(|(&head, c)| head != c.head)).then_some(heads)
}

/// A column of a body that moves in a step.
#[derive(Debug, Clone, Copy)]
struct Moved {
    column: Column,
    /// Its new surface.
    head: i64,
    /// Whether it moved toward a sea's level (making or losing fluid)
    /// rather than its own body's.
    sea: bool,
    /// Whether it's inside its group: its group's columns on all four
    /// sides, and no drop or open space beside it. Only levelling moves
    /// fluid in it, so what it's set to wakes nothing (see
    /// [`Levelled::quiet`]).
    inside: bool,
}

/// Whether column `i` of `found`, its surface moving to `head`, is inside
/// the group `ours` (see [`Moved::inside`]): no drop, open space beside it
/// or heap, and on each side, all the way up, the group's columns or the
/// body past the region (its fluid, which the regions it's in level), or
/// walls (as `covered` says, given the floors of both). A column of the
/// group beside it as tall as it covers that side at once.
fn inside(
    found: &Found,
    i: usize,
    head: i64,
    ours: &HashSet<IVec3>,
    covered: &impl Fn(&Column, IVec3, i64, &HashSet<IVec3>) -> bool,
    clear: &impl Fn(IVec3, &HashSet<IVec3>) -> bool,
) -> bool {
    let c = &found.columns[i];
    let top = (c.head.max(head) - 1).div_euclid(UNIT) as i32;
    let tall = |side: IVec3| {
        let xz = (c.floor + side).xz();
        found.neighbours[i].iter().any(|&n| {
            let n = &found.columns[n];
            ours.contains(&n.floor)
                && n.floor.xz() == xz
                && n.floor.y <= c.floor.y
                && n.top >= top.max(c.top)
        })
    };
    // (Its own cells and the one over it too: fluid resting over it, on a
    // slab say, falls onto it once it's lower.)
    let over = c.floor.with_y(top.max(c.top) + 1);
    !(c.drop || c.open_bottom || c.heap)
        && SIDES
            .iter()
            .all(|&side| (tall(side) && clear(over + side, ours)) || covered(c, side, head, ours))
        && clear(over, ours)
}

/// Where a group of a body moves toward.
#[derive(Debug, Clone, Copy)]
enum Target {
    /// Its own flat level, keeping what it has.
    Own,
    /// Where the sea stands (see [`SeaLevel::band`]).
    Sea((i64, i64)),
}

/// The new surface of each column of `found` that moves this step, a share
/// `share` of the way: toward the sea if it's a region of the sea, and
/// otherwise each group toward its own flat level.
fn level_found(
    found: &Found,
    kind: BlockState,
    share: f32,
    ripple: i64,
    sea: Option<SeaLevel>,
    covered: impl Fn(&Column, IVec3, i64, &HashSet<IVec3>) -> bool,
    clear: impl Fn(IVec3, &HashSet<IVec3>) -> bool,
) -> Vec<Moved> {
    // A region of a body too big to level at once is the sea if it's the
    // sea's fluid and some of the body just past it stands where the sea
    // does (where it's undisturbed); its level is the sea's. (A big lake
    // anywhere else levels a region at a time, keeping what it has.)
    let the_sea = sea.filter(|sea| {
        sea.fluid == kind && found.frontier.iter().any(|c| sea.holds(c.head, ripple))
    });
    let groups = groups(found, the_sea.is_some());
    // The sea itself is the group (but gaps) with the most columns where
    // it stands (see `SeaLevel::holds`), or full to a ceiling below it; the
    // rest (a basin filling through a gap from it, a lower body the region
    // reaches into, the gap) level as bodies of their own.
    let sea_group = the_sea.and_then(|sea| {
        let (low, _) = sea.band();
        groups
            .iter()
            .enumerate()
            .filter(|(_, (_, gap))| !gap)
            .map(|(i, (members, _))| {
                let at_level = members
                    .iter()
                    .map(|&m| found.columns[m])
                    .filter(|c| sea.holds(c.head, ripple) || (pinned(c) && c.head < low))
                    .count();
                (i, at_level, members.len())
            })
            .filter(|&(_, at_level, _)| at_level > 0)
            .max_by_key(|&(_, at_level, size)| (at_level, size))
            .map(|(i, ..)| i)
    });
    // Only the sea takes in heaps: the rest are grouped again without them
    // (a lake behind a gap from the sea doesn't pour itself into the heap
    // under its waterfall).
    let mut levelling: Vec<(Vec<usize>, Target)> = Vec::new();
    match (the_sea.map(|sea| sea.band()), sea_group) {
        (Some(band), Some(sea)) => {
            let ours: HashSet<usize> = groups[sea].0.iter().copied().collect();
            levelling.push((groups[sea].0.clone(), Target::Sea(band)));
            levelling.extend(
                self::groups(found, false)
                    .into_iter()
                    .filter(|(members, _)| members.iter().all(|m| !ours.contains(m)))
                    .map(|(members, _)| (members, Target::Own)),
            );
        }
        // (Without a sea, the groups were made without heaps already.)
        (None, _) => levelling.extend(
            groups
                .into_iter()
                .map(|(members, _)| (members, Target::Own)),
        ),
        (Some(_), None) => levelling.extend(
            self::groups(found, false)
                .into_iter()
                .map(|(members, _)| (members, Target::Own)),
        ),
    }
    let mut moved = Vec::new();
    for (members, target) in &levelling {
        let columns: Vec<&Column> = members.iter().map(|&i| &found.columns[i]).collect();
        let (heads, sea) = match *target {
            Target::Sea(band) => (toward_sea(&columns, band, share), true),
            Target::Own => (level_group(&columns, share), false),
        };
        if let Some(heads) = heads {
            // (The body past a region is its fluid too.)
            let ours: HashSet<IVec3> = members
                .iter()
                .map(|&i| found.columns[i].floor)
                .chain(found.past.iter().map(|(_, c)| c.floor))
                .collect();
            moved.extend(members.iter().zip(heads).map(|(&i, head)| Moved {
                column: found.columns[i],
                head,
                sea,
                inside: inside(found, i, head, &ours, &covered, &clear),
            }));
        }
    }
    moved
}

/// How much of the way to its flat level a body of `fluid` moves a step:
/// a quarter of how many blocks it flows a step.
fn share(fluid: &Fluid) -> f32 {
    (fluid.speed / fluid.rate / 4.0).clamp(0.0, 1.0)
}

/// The groups of a body that level as one, by index: gaps (short runs of
/// narrow columns, see [`SHORT`]) and the rest apart, each group joined
/// through its own kind, each with whether it's a gap. Groups of a single
/// column are left out.
fn groups(found: &Found, heaps: bool) -> Vec<(Vec<usize>, bool)> {
    // Heaps are left out (but for the sea), so they join nothing either.
    let left_out = |i: usize| !heaps && found.columns[i].heap;
    let neighbours: Vec<Vec<usize>> = (0..found.columns.len())
        .map(|i| {
            found.neighbours[i]
                .iter()
                .copied()
                .filter(|&next| !left_out(next))
                .collect()
        })
        .collect();
    // Narrow: not a corner of any two by two square of the body's columns
    // (neighbours along each axis that share another neighbour). A
    // trench's turns and side pockets aren't wide, a pond's edge is.
    let at = |i: usize| found.columns[i].floor;
    let narrow: Vec<bool> = (0..found.columns.len())
        .map(|i| {
            let around = &neighbours[i];
            !around.iter().any(|&a| {
                around.iter().any(|&b| {
                    at(a).x != at(b).x
                        && at(a).z != at(b).z
                        && neighbours[a]
                            .iter()
                            .any(|&c| c != i && neighbours[b].contains(&c))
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
            for &next in &neighbours[here] {
                if gap[next] == gap[seed] && seen.insert(next) {
                    members.push(next);
                    queue.push(next);
                }
            }
        }
        members
    };
    // A run of narrow columns is a gap if it's short (a hole in a wall);
    // a longer one (a trench, a tunnel) levels with what it joins.
    let mut gap = narrow.clone();
    let mut looked = vec![false; found.columns.len()];
    for seed in 0..found.columns.len() {
        if !narrow[seed] || looked[seed] || left_out(seed) {
            continue;
        }
        let run = joined(&narrow, seed);
        // (One with a drop beside it, a wall's top, say, is a gap too: what
        // runs along it falls off it.)
        let drops = run.iter().any(|&i| found.columns[i].drop);
        for &i in &run {
            looked[i] = true;
            gap[i] = run.len() <= SHORT || drops;
        }
    }
    let mut grouped = vec![false; found.columns.len()];
    let mut groups = Vec::new();
    for seed in 0..found.columns.len() {
        if grouped[seed] || left_out(seed) {
            continue;
        }
        let members = joined(&gap, seed);
        for &i in &members {
            grouped[i] = true;
        }
        if members.len() > 1 {
            groups.push((members, gap[seed]));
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
    let reach = plan.limits.reach;
    let Some(found) = find(cells, kind, floor, &HashSet::new(), plan, reach) else {
        plan.levels.insert(floor, false);
        return false;
    };
    let levels = !level_found(
        &found,
        kind,
        share(fluid),
        fluid.ripple as i64,
        plan.sea,
        |_, _, _, _| false,
        |_, _| false,
    )
    .is_empty();
    plan.levels
        .extend(found.columns.iter().map(|c| (c.floor, levels)));
    levels
}

/// The most columns of a body more than an eighth of a block (or half its
/// fluid's `film`) from its level in a step for it to count as nearly
/// level (see [`CALM_STEPS`]).
pub const CALM_BUSY: usize = 4;

/// How far across the patch a big body's columns off its level may be in
/// for it to be left alone longer (see [`CALM_DOUBLINGS`]).
pub const STIRRED_PATCH: i32 = 16;

/// How many steps after a body bigger than [`SMALL`] is found level or
/// nearly (no more than [`CALM_BUSY`] of its columns more than an eighth of
/// a block from it) it's levelled again, left alone between, for a fluid
/// that moves a quarter of the way to its level a step, as water does (see
/// [`calm_steps`]): a leak from a lake or the sea touches it every step,
/// and levelling all of it each time for a unit or two cost as much as the
/// body is big.
pub const CALM_STEPS: u32 = 8;

/// How many steps after a nearly level body of a fluid that moves `share`
/// of the way to its level a step is found so it's levelled again:
/// [`CALM_STEPS`] for a quarter, fewer in proportion for a slower fluid (at
/// least one, the next step: not left alone at all), so a slow
/// fluid's body, which moves little of the way each time, isn't left
/// tilted many times as long.
pub fn calm_steps(share: f32) -> u32 {
    ((CALM_STEPS as f32 * share * 4.0).round() as u32).clamp(1, CALM_STEPS)
}

/// The bodies found nearly level lately, by their stacks' floors, each with
/// the step until which it's left alone and how many times its time left
/// alone has doubled (see [`CALM_DOUBLINGS`]).
#[derive(Debug, Default)]
pub struct Calm(HashMap<IVec3, (u32, u32)>);

/// How many times a big body's time left alone doubles, each time running
/// it's found nearly level with what's off by even half as much (a
/// sixteenth of a block, for water) all in one patch
/// [`STIRRED_PATCH`] across, as when it only feeds a slow leak, or the sea
/// takes in a stream: [`CALM_STEPS`] up to four times that. It starts over
/// once it isn't, so a tilted body settling, whose columns off are along
/// its sides, flattens as soon as before (#273).
pub const CALM_DOUBLINGS: u32 = 2;

/// What levelling a step's bodies does.
#[derive(Debug, Default)]
pub struct Levelled {
    /// The cells that change.
    pub writes: Vec<(IVec3, Cell)>,
    /// What seas gave to keep their level, in units.
    pub from_seas: u64,
    /// What seas took in over their level, in units.
    pub into_seas: u64,
    /// Stacks of bodies left alone this step (see [`Calm`]), to step again.
    pub waiting: Vec<IVec3>,
    /// The cells of `writes` inside their bodies (see [`Moved::inside`]),
    /// but those left empty near another fluid's film ([`by_film`]):
    /// nothing but levelling moves fluid there, so setting them wakes
    /// nothing. (Waking them filled the next step with a whole lake's
    /// surface, which spread it over many ticks: a big lake filled a
    /// channel several times slower than a pond.)
    pub quiet: HashSet<IVec3>,
    /// A stack of each body that moved, to step again: it finds the body,
    /// so it levels on though its inside wasn't woken.
    pub wake: Vec<IVec3>,
    /// Where the bodies looked at touch a fluid they settle in layers with
    /// (see [`layers`]), whether or not they moved.
    pub touching: Vec<(IVec3, IVec3)>,
}

/// Levels each body of `kind` one of `starts` (cells of its stacks) is part
/// of, a share of the way a step, set by the fluid's `speed` and `rate`.
pub fn level_bodies(
    cells: &impl CellView,
    kind: BlockState,
    fluid: &Fluid,
    starts: impl IntoIterator<Item = IVec3>,
    sea: Option<SeaLevel>,
) -> Levelled {
    level_bodies_calmly(
        cells,
        kind,
        fluid,
        starts,
        sea,
        &mut Calm::default(),
        0,
        Limits::default(),
    )
}

/// [`level_bodies`], leaving alone for a few steps the bodies found nearly
/// level lately (see [`Calm`]), `round` being the step's.
pub fn level_bodies_calmly(
    cells: &impl CellView,
    kind: BlockState,
    fluid: &Fluid,
    starts: impl IntoIterator<Item = IVec3>,
    sea: Option<SeaLevel>,
    calm: &mut Calm,
    round: u32,
    limits: Limits,
) -> Levelled {
    LevelJob::new(kind, starts, sea, round, limits)
        .run(cells, fluid, 1.0, calm, &mut usize::MAX.clone())
        .expect("levelled with no limit")
}

/// Levelling a step's bodies (see [`level_bodies_calmly`]), which may be
/// spread over ticks: [`LevelJob::run`] looks at as many columns as its
/// budget says and carries on from there next time, so a big body's search
/// doesn't land on one frame. If the world changes under it meanwhile (an
/// edit), what it found of a body may be out of date by the end: a body any
/// of whose columns changed isn't levelled, and levels the next step.
#[derive(Debug)]
pub struct LevelJob {
    kind: BlockState,
    sea: Option<SeaLevel>,
    round: u32,
    limits: Limits,
    starts: VecDeque<IVec3>,
    /// The stacks looked at so far, each levelled at most once a step.
    taken: HashSet<IVec3>,
    plan: Plan,
    /// Stacks beside levelled columns, looked up (see `covered`).
    side_plan: Plan,
    /// Each body's moves, by the body (and the stack it was found from).
    levelled: Vec<(IVec3, Vec<Moved>)>,
    wake: Vec<IVec3>,
    waiting: Vec<IVec3>,
    touching: Vec<(IVec3, IVec3)>,
    levelled_cells: usize,
    /// The body being looked for: its start, whether the step's limit was
    /// spent, and the search.
    search: Option<(IVec3, bool, Search)>,
    /// Whether it has stopped for a later tick: the world may have changed.
    paused: bool,
    started: bool,
    /// Areas (see `flow::area`) another job is levelling a body in: bodies
    /// starting there wait for a later step.
    elsewhere: HashSet<[i32; 2]>,
}

impl LevelJob {
    pub fn new(
        kind: BlockState,
        starts: impl IntoIterator<Item = IVec3>,
        sea: Option<SeaLevel>,
        round: u32,
        limits: Limits,
    ) -> Self {
        Self {
            kind,
            sea,
            round,
            limits,
            starts: starts.into_iter().collect(),
            taken: HashSet::new(),
            plan: Plan::with_limits(limits),
            side_plan: Plan::default(),
            levelled: Vec::new(),
            wake: Vec::new(),
            waiting: Vec::new(),
            touching: Vec::new(),
            levelled_cells: 0,
            search: None,
            paused: false,
            started: false,
            elsewhere: HashSet::new(),
        }
    }

    /// Carries on levelling, looking at as many columns as `budget` has
    /// left (taking them from it), the bodies found now moving as far as
    /// `steps` steps would move them (the step has taken that long).
    /// Returns what it does once it's done.
    pub fn run(
        &mut self,
        cells: &impl CellView,
        fluid: &Fluid,
        steps: f32,
        calm: &mut Calm,
        budget: &mut usize,
    ) -> Option<Levelled> {
        let (kind, round, limits) = (self.kind, self.round, self.limits);
        if !self.started {
            self.started = true;
            if round.is_multiple_of(64) {
                // (Kept a while past: a body levelled again reads how
                // long it's been calm.)
                let keep = CALM_STEPS << (CALM_DOUBLINGS + 1);
                calm.0
                    .retain(|_, (until, _)| until.saturating_add(keep) > round);
            }
        }
        loop {
            if let Some((start, spent, mut search)) = self.search.take() {
                if !search.advance(cells, kind, &self.taken, &mut self.plan, budget) {
                    self.search = Some((start, spent, search));
                    self.paused = true;
                    return None;
                }
                self.touching.append(&mut search.found.touching);
                match search.found() {
                    Some(found) => self.level(cells, fluid, steps, calm, start, spent, found),
                    None => {
                        self.taken.insert(start);
                    }
                }
                continue;
            }
            let Some(start) = self.starts.pop_front() else {
                break;
            };
            // Past the step's limit, bodies are looked for only a little
            // way: those that fit level still, the rest (the big ones) wait.
            let spent = self.levelled_cells >= limits.most_a_step;
            let Some(stack) = self.plan.stack(cells, kind, start) else {
                continue;
            };
            let start = self.plan.stack_at(stack).floor;
            if self.taken.contains(&start) {
                continue;
            }
            if self.elsewhere.contains(&super::area(start)) {
                self.waiting.push(start);
                continue;
            }
            if calm.0.get(&start).is_some_and(|&(until, _)| until > round) {
                self.waiting.push(start);
                continue;
            }
            let reach = if spent { limits.small } else { limits.reach };
            match Search::new(cells, kind, start, &mut self.plan, reach) {
                Some(search) => self.search = Some((start, spent, search)),
                None => {
                    self.taken.insert(start);
                }
            }
        }
        Some(self.finish(cells))
    }

    /// The stacks the body it's looking for has so far (their floors).
    pub fn searched(&self) -> impl Iterator<Item = IVec3> + '_ {
        (self.search.iter()).flat_map(|(_, _, search)| search.index.keys().copied())
    }

    /// Leaves another job's body out: its stacks (`columns`, their
    /// floors) as if levelled already, and bodies starting in its `areas`
    /// to a later step.
    pub fn leave_out(
        &mut self,
        columns: impl IntoIterator<Item = IVec3>,
        areas: impl IntoIterator<Item = [i32; 2]>,
    ) {
        self.taken.extend(columns);
        self.elsewhere.extend(areas);
    }

    /// Splits off what it's done, part way, so its step can finish without
    /// waiting for the body it's looking for (#383): returns the moves of
    /// the bodies it has levelled, what to step again, and the stacks it
    /// was yet to start from, for a later step. Left, it looks on for that
    /// one body, on its own (a later [`Self::run`] returns its moves),
    /// checking before it moves it that the world hasn't changed under it
    /// meanwhile, as when a job stops for a later tick.
    pub fn split(&mut self, cells: &impl CellView) -> (Levelled, Vec<IVec3>) {
        // (What it levelled was found on the world as it is now: this
        // tick's, which is when a step's levelling starts.)
        self.paused = false;
        let done = self.finish(cells);
        let rest = self.starts.drain(..).collect();
        self.paused = true;
        (done, rest)
    }

    /// Levels `found`, the body found from `start`.
    fn level(
        &mut self,
        cells: &impl CellView,
        fluid: &Fluid,
        steps: f32,
        calm: &mut Calm,
        start: IVec3,
        spent: bool,
        found: Found,
    ) {
        let (kind, round, limits) = (self.kind, self.round, self.limits);
        let share = match share(fluid) {
            share if steps <= 1.0 => share,
            share => 1.0 - (1.0 - share).powf(steps),
        };
        // Regions of big bodies (the sea, a big lake, or a part of one a
        // region took already) count toward the step's limit, and past it
        // wait for a later step; a small body levels anyway, so a breach in
        // the sea doesn't stop a pond elsewhere levelling.
        let big = !found.frontier.is_empty() || found.bordered;
        self.taken.extend(found.columns.iter().map(|c| c.floor));
        if big && spent {
            // Its turn comes in a later step.
            self.wake.push(start);
            return;
        }
        if big {
            self.levelled_cells += found.cells;
        }
        let side_plan = std::cell::RefCell::new(std::mem::take(&mut self.side_plan));
        let side_plan = &side_plan;
        // Whether a side of a column, its surface moving to `head`, holds
        // nothing levelling doesn't move, up to its top: walls (unloaded
        // counts: flow waits for it) and stacks of `ours`, not open space,
        // which fluid there would flow into; and a cell higher, beside it
        // and above it, no fluid but ours, which might flow onto it.
        let covered = |c: &Column, side: IVec3, head: i64, ours: &HashSet<IVec3>| {
            let top = (c.head.max(head) - 1).div_euclid(UNIT).max(c.top as i64) as i32;
            let mut plan = side_plan.borrow_mut();
            let mut ours_at = |pos: IVec3| {
                plan.stack(cells, kind, pos)
                    .is_some_and(|stack| ours.contains(&plan.stack_at(stack).floor))
            };
            let beside = (c.floor.y..=top).all(|y| {
                let at = c.floor.with_y(y) + side;
                match cells.cell(at) {
                    Some(Cell::Closed) | None => true,
                    Some(Cell::Fluid(k, ..)) => k == kind && ours_at(at),
                    Some(Cell::Open(_)) => false,
                }
            });
            let mut above = |at: IVec3| match cells.cell(at) {
                Some(Cell::Fluid(k, ..)) => k == kind && ours_at(at),
                _ => true,
            };
            let over = c.floor.with_y(top + 1);
            beside && above(over + side) && above(over)
        };
        // No fluid at `pos` but `ours`.
        let clear = |pos: IVec3, ours: &HashSet<IVec3>| match cells.cell(pos) {
            Some(Cell::Fluid(k, ..)) => {
                let mut plan = side_plan.borrow_mut();
                k == kind
                    && plan
                        .stack(cells, kind, pos)
                        .is_some_and(|stack| ours.contains(&plan.stack_at(stack).floor))
            }
            _ => true,
        };
        let moved = level_found(
            &found,
            kind,
            share,
            fluid.ripple as i64,
            self.sea,
            covered,
            clear,
        );
        self.side_plan = side_plan.take();
        // A body bigger than a small one, found level or nearly (no more
        // than a few of its columns more than an eighth of a block off, as
        // when it only feeds a leak, or a leak was just stopped): left
        // alone a few steps, its moves now made, and the stacks just past it
        // too. (A channel filling from it keeps hundreds of columns moving.
        // Small bodies cost little, and settle sooner levelled every step.)
        // (Busy: more than an eighth of a block, or half a film, from its
        // level, so the mound a waterfall keeps stirring where it lands, a
        // ring of columns tens of units over, isn't. A column moves `share`
        // of the way to its level a step, so how far it is is how far it
        // moves over the share: judged so, a slow fluid's tilted body is as
        // busy as a quick one's.)
        let stirred = (UNIT as f32 / 8.0)
            .max(fluid.ripple as f32)
            .max(fluid.film as f32 / 2.0)
            * share;
        let busy = moved
            .iter()
            .filter(|m| (m.head - m.column.head).abs() as f32 > stirred)
            .count();
        // (And whether those more than half that off all lie in one small
        // patch: a body that's still but where something stirs it, as a
        // fall or an outflow does, which is left alone longer. A tilted
        // body's are spread along its sides.)
        let astir = moved
            .iter()
            .filter(|m| (m.head - m.column.head).abs() as f32 > stirred / 2.0)
            .map(|m| m.column.floor.xz());
        // (None at all: as it was, neither stirred nor tilted. A body
        // settling flat gets here having been tilted, and stays levelled
        // as often; one under a stream had its mound levelled away.)
        let stirred_in_one_place = match astir.clone().reduce(IVec2::min) {
            None => None,
            Some(min) => {
                let max = astir.reduce(IVec2::max).expect("one at least");
                Some((max - min).max_element() < STIRRED_PATCH)
            }
        };
        if found.cells > limits.small && busy <= CALM_BUSY {
            let before = (found.columns.iter())
                .filter_map(|c| calm.0.get(&c.floor))
                .map(|&(_, streak)| streak)
                .max();
            let streak = match (stirred_in_one_place, before) {
                (Some(true), Some(streak)) => (streak + 1).min(CALM_DOUBLINGS),
                (None, Some(streak)) => streak,
                _ => 0,
            };
            let until = round.wrapping_add(calm_steps(share) << streak);
            let around = found.columns.iter().chain(&found.frontier);
            calm.0.extend(around.map(|c| (c.floor, (until, streak))));
        }
        // A stack of it, to level it on next step (its inside isn't woken):
        // the one it was found from, and its deepest (the first may be a
        // film that's gone, or no longer at rest, by then).
        if !moved.is_empty() {
            self.wake.push(found.columns[0].floor);
            if let Some(deepest) = found
                .columns
                .iter()
                .min_by_key(|c| (c.floor.y, key(c.floor)))
            {
                self.wake.push(deepest.floor);
            }
        }
        // And of the body past it, if a column of its edge moved this step
        // and now stands apart from the body past it by more than a ripple:
        // that region's turn levels them together (the columns between
        // aren't woken, so links don't). (Not where neither moved: two
        // columns that stay apart, as under a bridge across a lake and
        // beside it, would have the regions either side wake each other
        // for ever.)
        let heads: HashMap<IVec3, i64> = moved
            .iter()
            .filter(|m| m.head != m.column.head)
            .map(|m| (m.column.floor, m.head))
            .collect();
        let apart = found
            .past
            .iter()
            .filter_map(|&(from, past)| {
                let head = *heads.get(&found.columns[from].floor)?;
                Some(((past.head - head).abs(), past.floor))
            })
            .filter(|&(gap, _)| gap > fluid.ripple as i64)
            .max_by_key(|&(gap, floor)| (gap, std::cmp::Reverse(key(floor))));
        if let Some((_, floor)) = apart {
            self.wake.push(floor);
        }
        if !moved.is_empty() {
            self.levelled.push((found.columns[0].floor, moved));
        }
    }

    /// What the bodies levelled do to the cells: each column's cells,
    /// filled from its base up to its new surface. (A body found before the
    /// job stopped for a later tick, any of whose columns has changed since,
    /// is left to level next step.)
    fn finish(&mut self, cells: &impl CellView) -> Levelled {
        let kind = self.kind;
        let mut done = Levelled {
            waiting: std::mem::take(&mut self.waiting),
            wake: std::mem::take(&mut self.wake),
            touching: std::mem::take(&mut self.touching),
            ..default()
        };
        // (Stacks as they are now, if it stopped for a later tick.)
        let mut now = Plan::default();
        for (start, moved) in std::mem::take(&mut self.levelled) {
            if self.paused
                && moved
                    .iter()
                    .any(|m| !as_found(cells, kind, &mut now, &m.column))
            {
                done.wake.push(start);
                continue;
            }
            for moved in moved {
                let Moved {
                    column,
                    head,
                    sea,
                    inside,
                } = moved;
                if head == column.head {
                    continue;
                }
                // Its own fluid and the open room above it, nothing else.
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
                        done.writes.push((pos, now));
                        // (A film may run off an edge into a cell left empty.)
                        let quiet = inside && (amount > 0 || !by_film(cells, kind, pos));
                        if quiet {
                            done.quiet.insert(pos);
                        }
                        if sea {
                            let was = match cell {
                                Some(Cell::Fluid(_, amount, _)) => amount,
                                _ => 0,
                            };
                            done.from_seas += amount.saturating_sub(was) as u64;
                            done.into_seas += was.saturating_sub(amount) as u64;
                        }
                    }
                }
            }
        }
        done
    }
}

/// Whether other fluid than a body of `kind`'s own is within reach of a drop
/// at `pos`, in its surface (see [`NEAR_SIDES`]): some other's, or any on what
/// stands out of it.
fn by_film(cells: &impl CellView, kind: BlockState, pos: IVec3) -> bool {
    NEAR_SIDES.into_iter().any(|offset| {
        let at = pos + offset;
        let own = matches!(cells.cell(at), Some(Cell::Fluid(k, ..)) if k == kind);
        (!own && matches!(cells.cell(at), Some(Cell::Fluid(..))))
            || matches!(cells.cell(at + IVec3::Y), Some(Cell::Fluid(..)))
    })
}

/// Whether `found`, a column of `kind`, is still as it was: the same
/// stack, as high, with as much in it, standing on as much of its floor's
/// cell, with as much room above it (a slab put in it, or over it, changes
/// that).
fn as_found(cells: &impl CellView, kind: BlockState, plan: &mut Plan, found: &Column) -> bool {
    column(cells, kind, plan, found.floor).is_some_and(|now| {
        (now.floor, now.top, now.base, now.head, now.room)
            == (found.floor, found.top, found.base, found.head, found.room)
    })
}

#[cfg(test)]
mod tests {
    use super::super::Cells;
    use super::super::tests::{Grid, OIL, WATER, water};
    use super::*;
    use bevy::prelude::default;

    /// [`level_bodies_calmly`] with the usual limits.
    fn calmly(
        cells: &impl CellView,
        kind: BlockState,
        fluid: &Fluid,
        starts: impl IntoIterator<Item = IVec3>,
        sea: Option<SeaLevel>,
        calm: &mut Calm,
        round: u32,
    ) -> Levelled {
        level_bodies_calmly(
            cells,
            kind,
            fluid,
            starts,
            sea,
            calm,
            round,
            Limits::default(),
        )
    }

    /// A wide body that floats on a denser fluid, or that a lighter one
    /// floats on, notes that in several places, so what's far from the first
    /// is looked at too.
    #[test]
    fn a_wide_body_notes_where_it_floats_in_places() {
        let mut grid = Grid {
            sinks: vec![(WATER, OIL)],
            ..default()
        };
        for x in 0..30 {
            for z in 0..30 {
                for (y, kind) in [(0, WATER), (1, OIL)] {
                    let cell = Cell::Fluid(kind, FULL_FLUID, FULL_FLUID);
                    grid.cells.insert(IVec3::new(x, y, z), cell);
                }
            }
        }
        for (kind, start) in [(OIL, IVec3::Y), (WATER, IVec3::ZERO)] {
            let mut plan = Plan::default();
            let found = find(&grid, kind, start, &HashSet::new(), &mut plan, usize::MAX);
            let touching = found.expect("a body").touching;
            assert_eq!(touching.len(), 900 / layers::APART + 1, "{kind:?}");
        }
    }

    fn column(x: i32, head: i64) -> Column {
        Column {
            floor: IVec3::new(x, 0, 0),
            top: 0,
            base: 0,
            head,
            room: UNIT,
            drop: false,
            open_bottom: false,
            heap: false,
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

    /// A body bigger than [`REACH`] is a sea: about that many of its
    /// cells around where it was touched move toward its level, and what
    /// that makes or loses is counted.
    #[test]
    fn a_sea_moves_a_region_toward_its_level() {
        let grid = big_body(300);
        let done = level_bodies(
            &grid,
            WATER,
            &water(),
            [IVec3::ZERO],
            Some(SeaLevel {
                fluid: WATER,
                base: 525,
                surface: 525,
            }),
        );
        let columns: HashSet<IVec3> = done.writes.iter().map(|(pos, _)| pos.with_y(0)).collect();
        assert!(
            (REACH / 4..=REACH / 2 + 300).contains(&columns.len()),
            "{} columns",
            columns.len()
        );
        let made = done.from_seas as i64 - done.into_seas as i64;
        assert_eq!(added(&grid, &done.writes), made, "counted");
        assert!(done.from_seas > 0 && done.into_seas > 0);
    }

    /// A sea whose level has moved (it gave more than it took in, so its
    /// level is lower than where its planet put it) is still the sea where
    /// it stands where its planet put it, untouched since: what's above
    /// that falls to it, into the sea, and what's between stays. A body as
    /// far off the planet's level, but with the sea where it was, isn't
    /// the sea.
    #[test]
    fn a_sea_lowered_by_what_it_gave_is_still_the_sea() {
        let grid = big_body(300);
        let sea = |base, surface| {
            Some(SeaLevel {
                fluid: WATER,
                base,
                surface,
            })
        };
        let done = level_bodies(&grid, WATER, &water(), [IVec3::ZERO], sea(525, 400));
        assert!(done.into_seas > 0 && done.from_seas == 0, "{done:?}");
        // What's above where it stands falls to it; what's between stays.
        for &(pos, cell) in &done.writes {
            let Some(Cell::Fluid(_, before, _)) = grid.cell(pos) else {
                panic!("{pos}: {cell:?}");
            };
            let Cell::Fluid(_, after, _) = cell else {
                panic!("{pos}: {cell:?}");
            };
            assert!(before > 525 && after < before && after >= 525, "{pos}");
        }
        let made = done.from_seas as i64 - done.into_seas as i64;
        assert_eq!(added(&grid, &done.writes), made, "counted");
        let done = level_bodies(&grid, WATER, &water(), [IVec3::ZERO], sea(400, 400));
        assert_eq!((done.from_seas, done.into_seas), (0, 0), "not the sea");
        assert_eq!(added(&grid, &done.writes), 0);
    }

    /// A cut breached into a sea fills toward the sea's level, the water
    /// coming from the sea, which stays as it was.
    #[test]
    fn a_cut_fills_from_a_sea_that_keeps_its_level() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(201, 1, 199));
        for x in 0..200 {
            for z in 0..200 {
                grid.set(IVec3::new(x, 0, z), Cell::Fluid(WATER, 800, FULL_FLUID));
            }
        }
        // A cut two by two off its side.
        let cut =
            [(200, 100), (200, 101), (201, 100), (201, 101)].map(|(x, z)| IVec3::new(x, 0, z));
        for pos in cut {
            grid.set(pos, Cell::Fluid(WATER, 100, FULL_FLUID));
        }
        let mut done = level_bodies(
            &grid,
            WATER,
            &water(),
            [cut[0]],
            Some(SeaLevel {
                fluid: WATER,
                base: 800,
                surface: 800,
            }),
        );
        done.writes.sort_by_key(|(pos, _)| (pos.x, pos.z));
        assert_eq!(
            done.writes,
            cut.map(|pos| (pos, Cell::Fluid(WATER, 275, FULL_FLUID)))
        );
        assert_eq!((done.from_seas, done.into_seas), (4 * 175, 0));
    }

    /// A sea two deep with a deck over most of it, its columns there full
    /// to the deck: those can't stand at the sea's level, so a column
    /// opened at the deck's edge doesn't draw the sea down to the deck.
    #[test]
    fn a_deck_over_a_sea_doesnt_set_its_level() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(199, 2, 199));
        for x in 0..200 {
            for z in 0..200 {
                grid.set(
                    IVec3::new(x, 0, z),
                    Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID),
                );
                let top = IVec3::new(x, 1, z);
                if x < 120 {
                    grid.cells.insert(top, Cell::Closed);
                } else {
                    grid.set(top, Cell::Fluid(WATER, 800, FULL_FLUID));
                }
            }
        }
        let done = level_bodies(
            &grid,
            WATER,
            &water(),
            [IVec3::new(120, 0, 100)],
            Some(SeaLevel {
                fluid: WATER,
                base: 1800,
                surface: 1800,
            }),
        );
        assert_eq!(done.into_seas, 0, "nothing drawn down");
    }

    /// A pond a block deep and as wide as most of a sea's region, dug a
    /// block under the sea's surface beside it, fills from the sea: the
    /// sea doesn't take the pond's level.
    #[test]
    fn a_shallow_pond_by_a_sea_fills_from_it() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(199, 3, 199));
        for x in 0..200 {
            for z in 0..200 {
                for y in 0..2 {
                    grid.set(
                        IVec3::new(x, y, z),
                        Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID),
                    );
                }
                grid.set(IVec3::new(x, 2, z), Cell::Fluid(WATER, 800, FULL_FLUID));
            }
        }
        grid.open(IVec3::new(200, 2, 0), IVec3::new(299, 3, 199));
        for x in 200..300 {
            for z in 0..200 {
                grid.set(IVec3::new(x, 2, z), Cell::Fluid(WATER, 100, FULL_FLUID));
            }
        }
        let done = level_bodies(
            &grid,
            WATER,
            &water(),
            [IVec3::new(250, 2, 100)],
            Some(SeaLevel {
                fluid: WATER,
                base: 2800,
                surface: 2800,
            }),
        );
        assert_eq!(done.into_seas, 0, "the sea isn't drawn down");
        assert!(done.from_seas > 0, "the pond fills");
    }

    /// A sea column far below the sea's level rises at most [`MOST_ROOM`]
    /// (four) cells a step, as a body's does: a patch on a ledge five up
    /// beside a sea twenty deep, levelling all the way in one step.
    #[test]
    fn a_column_rises_into_a_sea_at_most_its_room_a_step() {
        let mut grid = deep_body(60, 20);
        let patch = [(60, 30), (60, 31), (61, 30), (61, 31)].map(|(x, z)| IVec3::new(x, 5, z));
        for pos in patch {
            grid.open(pos, pos.with_y(30));
            grid.set(pos, Cell::Fluid(WATER, 500, FULL_FLUID));
        }
        let fluid = Fluid {
            speed: 4.0 * water().rate,
            ..water()
        };
        let sea = Some(SeaLevel {
            fluid: WATER,
            base: 19_525,
            surface: 19_525,
        });
        let writes = level_bodies(&grid, WATER, &fluid, [patch[0]], sea).writes;
        let highest = writes
            .iter()
            .filter(|(pos, cell)| pos.x == 60 && matches!(cell, Cell::Fluid(..)))
            .map(|(pos, _)| pos.y)
            .max();
        assert_eq!(highest, Some(5 + 4), "{writes:?}");
    }

    /// A basin reached from a sea only through a gap one wide is a body of
    /// its own: it fills through the gap, not toward the sea's level.
    #[test]
    fn a_basin_through_a_gap_from_a_sea_isnt_the_sea() {
        let mut grid = big_body(200);
        let gap = IVec3::new(200, 0, 100);
        grid.open(gap, gap + IVec3::Y);
        grid.set(gap, Cell::Fluid(WATER, 300, FULL_FLUID));
        let basin: Vec<IVec3> = (201..204)
            .flat_map(|x| (99..102).map(move |z| IVec3::new(x, 0, z)))
            .collect();
        for &pos in &basin {
            grid.open(pos, pos + IVec3::Y);
            grid.set(pos, Cell::Fluid(WATER, 100, FULL_FLUID));
        }
        let writes = level_bodies(
            &grid,
            WATER,
            &water(),
            [basin[4]],
            Some(SeaLevel {
                fluid: WATER,
                base: 525,
                surface: 525,
            }),
        )
        .writes;
        assert!(
            writes.iter().all(|(pos, _)| !basin.contains(pos)),
            "{:?}",
            writes
                .iter()
                .filter(|(pos, _)| basin.contains(pos))
                .collect::<Vec<_>>()
        );
    }

    /// A sea decked over wholly, beside a cut: just past the region none
    /// of it stands at the sea's surface, so the region isn't taken for the
    /// sea, and nothing is drawn down to the cut.
    #[test]
    fn a_sea_decked_over_isnt_drawn_down() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(203, 1, 199));
        for x in 0..200 {
            for z in 0..200 {
                grid.set(
                    IVec3::new(x, 0, z),
                    Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID),
                );
                grid.cells.insert(IVec3::new(x, 1, z), Cell::Closed);
            }
        }
        let cut: Vec<IVec3> = (200..204)
            .flat_map(|x| (98..103).map(move |z| IVec3::new(x, 0, z)))
            .collect();
        for &pos in &cut {
            grid.set(pos, Cell::Fluid(WATER, 100, FULL_FLUID));
        }
        let sea = Some(SeaLevel {
            fluid: WATER,
            base: 1000,
            surface: 1000,
        });
        let done = level_bodies(&grid, WATER, &water(), [cut[0]], sea);
        assert_eq!(done.into_seas, 0, "nothing drawn down");
    }

    /// A lake bigger than a region, not at the sea's level (on a plateau,
    /// say), isn't a sea: it levels a region at a time, keeping what it
    /// has.
    #[test]
    fn a_big_lake_off_the_sea_keeps_its_water() {
        let grid = big_body(200);
        let sea = Some(SeaLevel {
            fluid: WATER,
            base: 5000,
            surface: 5000,
        });
        let done = level_bodies(&grid, WATER, &water(), [IVec3::ZERO], sea);
        assert!(!done.writes.is_empty());
        assert_eq!((done.from_seas, done.into_seas), (0, 0));
        assert_eq!(added(&grid, &done.writes), 0, "nothing made or lost");
    }

    /// A basin behind a gap from a sea, bigger in the region than the sea's
    /// part of it, still isn't the sea: the sea is the group at its level.
    #[test]
    fn a_big_basin_through_a_gap_from_a_sea_isnt_the_sea() {
        let mut grid = big_body(200);
        for x in 0..200 {
            for z in 0..200 {
                grid.set(IVec3::new(x, 0, z), Cell::Fluid(WATER, 800, FULL_FLUID));
            }
        }
        let gap = IVec3::new(200, 0, 100);
        grid.open(gap, gap + IVec3::Y);
        grid.set(gap, Cell::Fluid(WATER, 400, FULL_FLUID));
        grid.open(IVec3::new(201, 0, 0), IVec3::new(400, 1, 199));
        for x in 201..401 {
            for z in 0..200 {
                grid.set(IVec3::new(x, 0, z), Cell::Fluid(WATER, 100, FULL_FLUID));
            }
        }
        let done = level_bodies(
            &grid,
            WATER,
            &water(),
            [IVec3::new(215, 0, 100)],
            Some(SeaLevel {
                fluid: WATER,
                base: 800,
                surface: 800,
            }),
        );
        assert_eq!(done.from_seas, 0, "nothing made in the basin");
    }

    /// A sea at 800 beside a lower body at 100, `across` wide, joined by a
    /// gap or along a whole side.
    fn sea_beside_a_lower_body(wide: bool, across: i32) -> Grid {
        let mut grid = big_body(200);
        for x in 0..200 {
            for z in 0..200 {
                grid.set(IVec3::new(x, 0, z), Cell::Fluid(WATER, 800, FULL_FLUID));
            }
        }
        let joins = if wide { 0..200 } else { 100..101 };
        for z in joins {
            let pos = IVec3::new(200, 0, z);
            grid.open(pos, pos + IVec3::Y);
            grid.set(pos, Cell::Fluid(WATER, 400, FULL_FLUID));
        }
        grid.open(IVec3::new(201, 0, 0), IVec3::new(200 + across, 1, 199));
        for x in 201..201 + across {
            for z in 0..200 {
                grid.set(IVec3::new(x, 0, z), Cell::Fluid(WATER, 100, FULL_FLUID));
            }
        }
        grid
    }

    /// A sea joined along a whole side to a lower body, touched only at the
    /// lower body's far end, fills it toward the sea's level, the sea
    /// staying where it was; what the ticks report the seas made is what
    /// the world gained.
    #[test]
    fn a_sea_joined_wide_to_a_lower_body_fills_it() {
        let mut grid = sea_beside_a_lower_body(true, 60);
        let before: i64 = grid.total(WATER) as i64;
        let mut sim = super::super::Simulation {
            sea: Some(SeaLevel {
                fluid: WATER,
                base: 800,
                surface: 800,
            }),
            ..default()
        };
        for x in 250..260 {
            for z in 90..110 {
                sim.wake(&grid, IVec3::new(x, 0, z));
            }
        }
        let (mut made, mut lost) = (0, 0);
        for _ in 0..100 {
            let report = sim.tick(&mut grid, super::super::tests::fluids, 0.05, usize::MAX);
            (made, lost) = (made + report.from_seas, lost + report.into_seas);
        }
        assert_eq!(grid.amount(IVec3::new(100, 0, 100)), 800, "the sea stayed");
        assert_eq!(
            grid.amount(IVec3::new(199, 0, 100)),
            800,
            "even beside the join"
        );
        assert!(
            grid.amount(IVec3::new(255, 0, 100)) > 400,
            "the lower body fills"
        );
        assert_eq!(
            grid.total(WATER) as i64 - before,
            made as i64 - lost as i64,
            "counted"
        );
    }

    /// A lake smaller than a region, higher than the sea and joined to it
    /// along a whole side, drains into it; the sea stays at its level.
    #[test]
    fn a_lake_joined_to_a_sea_drains_into_it() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(259, 1, 199));
        for x in 0..260 {
            for z in 0..200 {
                let amount = if x < 200 { 400 } else { 900 };
                grid.set(IVec3::new(x, 0, z), Cell::Fluid(WATER, amount, FULL_FLUID));
            }
        }
        let mut sim = super::super::Simulation {
            sea: Some(SeaLevel {
                fluid: WATER,
                base: 400,
                surface: 400,
            }),
            ..default()
        };
        for z in 0..200 {
            sim.wake(&grid, IVec3::new(200, 0, z));
        }
        for _ in 0..100 {
            sim.tick(&mut grid, super::super::tests::fluids, 0.05, usize::MAX);
        }
        assert_eq!(grid.amount(IVec3::new(100, 0, 100)), 400, "the sea stayed");
        assert!(
            grid.amount(IVec3::new(255, 0, 100)) < 700,
            "the lake drains"
        );
    }

    /// A big body's region uses up a step's limit, but a pond elsewhere the
    /// step touched still levels.
    #[test]
    fn a_pond_levels_beside_a_big_body_in_the_same_step() {
        let mut grid = big_body(300);
        let pond = [IVec3::new(400, 0, 0), IVec3::new(401, 0, 0)];
        grid.open(pond[0], pond[1] + IVec3::Y);
        grid.set(pond[0], Cell::Fluid(WATER, 700, FULL_FLUID));
        grid.set(pond[1], Cell::Fluid(WATER, 300, FULL_FLUID));
        let starts = [IVec3::ZERO, IVec3::new(299, 0, 299), pond[0]];
        let done = level_bodies(&grid, WATER, &water(), starts, None);
        assert!(
            done.writes.iter().any(|(pos, _)| *pos == pond[0]),
            "the pond levelled"
        );
        // The second big region, at the far corner, waits.
        let far = IVec3::new(299, 0, 299);
        assert!(
            done.writes
                .iter()
                .all(|(pos, _)| pos.distance_squared(far) > 50 * 50),
            "the far corner levelled too"
        );
    }

    /// Another fluid's big body at the sea's level isn't the sea.
    #[test]
    fn only_the_seas_fluid_is_the_sea() {
        let mut grid = big_body(300);
        let lava = BlockState(2);
        for x in 0..300 {
            for z in 0..300 {
                let pos = IVec3::new(x, 0, z);
                let amount = grid.amount(pos);
                grid.set(pos, Cell::Fluid(lava, amount, FULL_FLUID));
            }
        }
        let sea = Some(SeaLevel {
            fluid: WATER,
            base: 525,
            surface: 525,
        });
        let done = level_bodies(&grid, lava, &water(), [IVec3::ZERO], sea);
        assert_eq!((done.from_seas, done.into_seas), (0, 0));
    }

    /// Water fallen down a cliff into a heap seven high, dry ground beside
    /// its bottom, isn't a body the lake above joins: levelling doesn't
    /// pour the lake into it (it spreads through its links).
    #[test]
    fn a_heap_under_a_fall_isnt_part_of_the_lake() {
        let mut grid = Grid::default();
        // The lake on the cliff top, its edge over the heap.
        grid.open(IVec3::new(-3, 6, 0), IVec3::new(0, 10, 0));
        for x in -3..=0 {
            for y in 6..9 {
                grid.set(
                    IVec3::new(x, y, 0),
                    Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID),
                );
            }
        }
        // The heap at the cliff's foot, dry ground beyond it.
        grid.open(IVec3::new(1, 0, 0), IVec3::new(4, 10, 0));
        for y in 0..7 {
            grid.set(
                IVec3::new(1, y, 0),
                Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID),
            );
        }
        let writes = level_bodies(&grid, WATER, &water(), [IVec3::new(-3, 6, 0)], None).writes;
        assert!(writes.iter().all(|(pos, _)| pos.x != 1), "{writes:?}");
    }

    /// A run one wide along a wall's top, a drop on both sides of it, is a
    /// gap however long: it doesn't level with the pond it runs from
    /// (what runs along it falls off it).
    #[test]
    fn a_run_along_a_wall_top_is_a_gap() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(3, 1, 3));
        for x in 0..4 {
            for z in 0..4 {
                grid.set(IVec3::new(x, 0, z), Cell::Fluid(WATER, 900, FULL_FLUID));
            }
        }
        let run: Vec<IVec3> = (4..10).map(|x| IVec3::new(x, 0, 1)).collect();
        for &pos in &run {
            grid.open(pos, pos + IVec3::Y);
            grid.set(pos, Cell::Fluid(WATER, 100, FULL_FLUID));
            for side in [IVec3::Z, IVec3::NEG_Z] {
                grid.open(pos + side - IVec3::new(0, 3, 0), pos + side + IVec3::Y);
            }
        }
        let writes = level_bodies(&grid, WATER, &water(), [IVec3::ZERO], None).writes;
        assert!(
            writes.iter().all(|(pos, _)| !run.contains(pos)),
            "{writes:?}"
        );
    }

    /// A big body touched at two far corners, more than a step's levelling
    /// between them, one kept busy by a drain: they take turns, and the
    /// other levels too.
    #[test]
    fn big_regions_take_turns() {
        let mut grid = big_body(200);
        // A shaft under the near corner, which it drains into all along.
        grid.open(IVec3::new(0, -200, 0), IVec3::new(0, -1, 0));
        let mut sim = super::super::Simulation::default();
        for (x, z) in [(0, 0), (190, 190)] {
            for dx in 0..10 {
                for dz in 0..10 {
                    sim.wake(&grid, IVec3::new(x + dx, 0, z + dz));
                }
            }
        }
        for _ in 0..40 {
            sim.tick(&mut grid, super::super::tests::fluids, 0.05, usize::MAX);
        }
        // (Through its links alone it ends a few units uneven.)
        let far: Vec<u16> = (190..200)
            .flat_map(|x| (190..200).map(move |z| IVec3::new(x, 0, z)))
            .map(|pos| grid.amount(pos))
            .collect();
        let (low, high) = (far.iter().min().unwrap(), far.iter().max().unwrap());
        assert!(high - low <= 2, "the far corner levelled: {low} to {high}");
    }

    /// A lake joined to the sea only through a gap one wide doesn't pour
    /// itself into the heap under its waterfall: only the sea takes in
    /// heaps.
    #[test]
    fn a_lake_behind_a_gap_from_the_sea_takes_in_no_heap() {
        let mut grid = Grid::default();
        let full = Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID);
        // The sea, three deep on a bed at y 6.
        grid.open(IVec3::new(-206, 6, -100), IVec3::new(-6, 10, 100));
        for x in -206..=-6 {
            for z in -100..=100 {
                for y in 6..9 {
                    grid.set(IVec3::new(x, y, z), full);
                }
            }
        }
        // The gap, the lake on the cliff top, and the heap at its foot.
        grid.open(IVec3::new(-5, 6, 2), IVec3::new(-5, 10, 2));
        grid.open(IVec3::new(-4, 6, 0), IVec3::new(0, 10, 4));
        grid.open(IVec3::new(1, 0, 0), IVec3::new(4, 10, 4));
        for y in 6..9 {
            grid.set(IVec3::new(-5, y, 2), full);
            for x in -4..=0 {
                for z in 0..5 {
                    grid.set(IVec3::new(x, y, z), full);
                }
            }
        }
        for z in 0..5 {
            for y in 0..7 {
                grid.set(IVec3::new(1, y, z), full);
            }
        }
        let sea = Some(SeaLevel {
            fluid: WATER,
            base: 9000,
            surface: 9000,
        });
        let writes = level_bodies(&grid, WATER, &water(), [IVec3::new(1, 0, 2)], sea).writes;
        assert!(writes.iter().all(|(pos, _)| pos.x != 1), "{writes:?}");
    }

    /// A heap at the end of a trench, where a step's levelling starts,
    /// doesn't make the trench beside it a gap: the trench still levels
    /// with its pond.
    #[test]
    fn a_heap_beside_a_trench_leaves_it_a_trench() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(3, 1, 3));
        for x in 0..4 {
            for z in 0..4 {
                grid.set(IVec3::new(x, 0, z), Cell::Fluid(WATER, 900, FULL_FLUID));
            }
        }
        let trench: Vec<IVec3> = (4..12).map(|x| IVec3::new(x, 0, 1)).collect();
        for &pos in &trench {
            grid.open(pos, pos + IVec3::Y);
            grid.set(pos, Cell::Fluid(WATER, 100, FULL_FLUID));
        }
        // A pit at its end, three deep, with a heap in it and dry space beyond.
        grid.open(IVec3::new(12, -3, 1), IVec3::new(14, 1, 1));
        for y in -3..1 {
            grid.set(
                IVec3::new(12, y, 1),
                Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID),
            );
        }
        let heap = IVec3::new(12, -3, 1);
        let writes = level_bodies(&grid, WATER, &water(), [heap], None).writes;
        assert!(
            writes.iter().any(|(pos, _)| trench.contains(pos)),
            "{writes:?}"
        );
    }

    /// A big body levelled nearly level (a column or two moving by more
    /// than a ripple, as when it feeds a leak) is left alone for a few
    /// steps: its stacks wait, and step again. One found level is too.
    #[test]
    fn a_big_body_nearly_level_is_left_alone_a_while() {
        let mut grid = big_body(100);
        for x in 0..100 {
            for z in 0..100 {
                grid.set(IVec3::new(x, 0, z), Cell::Fluid(WATER, 500, FULL_FLUID));
            }
        }
        // One column drained by a leak.
        grid.set(IVec3::ZERO, Cell::Fluid(WATER, 100, FULL_FLUID));
        let mut calm = Calm::default();
        let first = calmly(&grid, WATER, &water(), [IVec3::ZERO], None, &mut calm, 1);
        assert!(!first.writes.is_empty());
        let again = calmly(&grid, WATER, &water(), [IVec3::ZERO], None, &mut calm, 2);
        assert!(
            again.writes.is_empty() && again.waiting == [IVec3::ZERO],
            "{again:?}"
        );
        let later = 1 + CALM_STEPS;
        let after = calmly(
            &grid,
            WATER,
            &water(),
            [IVec3::ZERO],
            None,
            &mut calm,
            later,
        );
        assert!(!after.writes.is_empty(), "levelled again after a while");
        // Level now, found again: left alone too.
        let mut level = big_body(100);
        for x in 0..100 {
            for z in 0..100 {
                level.set(IVec3::new(x, 0, z), Cell::Fluid(WATER, 500, FULL_FLUID));
            }
        }
        let mut calm = Calm::default();
        let found = calmly(&level, WATER, &water(), [IVec3::ZERO], None, &mut calm, 1);
        assert!(found.writes.is_empty());
        let again = calmly(&level, WATER, &water(), [IVec3::ZERO], None, &mut calm, 2);
        assert_eq!(again.waiting, [IVec3::ZERO], "a level body waits too");
    }

    /// A big body of a slow fluid tilted by more than half a film isn't
    /// left alone: each column moves only a little of the way a step, but
    /// it's still far from level. (Judged by the step's moves, lava half a
    /// block tilted stayed so for half a minute.)
    #[test]
    fn a_tilted_body_of_a_slow_fluid_isnt_left_alone() {
        let lava = super::super::tests::lava();
        let kind = super::super::tests::LAVA;
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(49, 2, 49));
        for x in 0..50 {
            for z in 0..50 {
                grid.set(
                    IVec3::new(x, 0, z),
                    Cell::Fluid(kind, FULL_FLUID, FULL_FLUID),
                );
                let top = if x < 25 { 800 } else { 200 };
                grid.set(IVec3::new(x, 1, z), Cell::Fluid(kind, top, FULL_FLUID));
            }
        }
        let mut calm = Calm::default();
        let first = calmly(&grid, kind, &lava, [IVec3::ZERO], None, &mut calm, 1);
        assert!(!first.writes.is_empty());
        let again = calmly(&grid, kind, &lava, [IVec3::ZERO], None, &mut calm, 2);
        assert!(again.waiting.is_empty(), "{:?}", again.waiting);
    }

    /// A big lake with a mound where a waterfall lands, as one does (the
    /// landing column 150 units over its level, a ring around it
    /// a few tens of units over), is left alone: the mound isn't busy.
    #[test]
    fn a_mound_on_a_big_lake_leaves_it_alone() {
        let mut grid = big_body(100);
        for x in 0..100 {
            for z in 0..100 {
                grid.set(IVec3::new(x, 0, z), Cell::Fluid(WATER, 500, FULL_FLUID));
            }
        }
        let landing = IVec3::new(5, 0, 5);
        grid.set(landing, Cell::Fluid(WATER, 650, FULL_FLUID));
        for (i, (dx, dz)) in [
            (-1, -1),
            (-1, 0),
            (-1, 1),
            (0, -1),
            (0, 1),
            (1, -1),
            (1, 0),
            (1, 1),
        ]
        .into_iter()
        .enumerate()
        {
            let amount = 560 + 10 * (i as u16 % 5);
            grid.set(
                landing + IVec3::new(dx, 0, dz),
                Cell::Fluid(WATER, amount, FULL_FLUID),
            );
        }
        let mut calm = Calm::default();
        let first = calmly(&grid, WATER, &water(), [IVec3::ZERO], None, &mut calm, 1);
        assert!(!first.writes.is_empty());
        let again = calmly(&grid, WATER, &water(), [IVec3::ZERO], None, &mut calm, 2);
        assert_eq!(again.waiting, [IVec3::ZERO], "{again:?}");
    }

    /// When a big body nearly level is levelled again, after it's been
    /// left alone, at which round (of those up to `to`) it's levelled the
    /// next time; the grid stays as it is, so it's found the same.
    fn next_levelled(grid: &Grid, calm: &mut Calm, from: u32, to: u32) -> u32 {
        (from + 1..=to)
            .find(|&round| {
                let done = calmly(grid, WATER, &water(), [IVec3::ZERO], None, calm, round);
                done.waiting.is_empty()
            })
            .expect("levelled again")
    }

    /// A big lake stirred in one place, as a fall's mound or an outflow
    /// stirs it, found so time after time, is left alone longer each time,
    /// up to four times as long (#273).
    #[test]
    fn a_body_stirred_in_one_place_is_left_alone_longer() {
        let mut grid = big_body(100);
        for x in 0..100 {
            for z in 0..100 {
                grid.set(IVec3::new(x, 0, z), Cell::Fluid(WATER, 500, FULL_FLUID));
            }
        }
        // A mound a tenth of a block over the rest, three across.
        for x in 4..7 {
            for z in 4..7 {
                grid.set(IVec3::new(x, 0, z), Cell::Fluid(WATER, 600, FULL_FLUID));
            }
        }
        let mut calm = Calm::default();
        let first = calmly(&grid, WATER, &water(), [IVec3::ZERO], None, &mut calm, 1);
        assert!(!first.writes.is_empty());
        let mut round = 1;
        let mut gaps = Vec::new();
        for _ in 0..4 {
            let next = next_levelled(&grid, &mut calm, round, round + 100);
            gaps.push(next - round);
            round = next;
        }
        assert_eq!(
            gaps,
            [CALM_STEPS, CALM_STEPS * 2, CALM_STEPS * 4, CALM_STEPS * 4]
        );
        // Found with nothing off (the mound levelled away), it stays left
        // alone as long: a stream's mound comes and goes.
        let mut flat = big_body(100);
        for x in 0..100 {
            for z in 0..100 {
                flat.set(IVec3::new(x, 0, z), Cell::Fluid(WATER, 500, FULL_FLUID));
            }
        }
        let next = next_levelled(&flat, &mut calm, round, round + 100);
        assert_eq!(next - round, CALM_STEPS * 4);
        round = next;
        // Found off along a side, it starts over.
        for z in 0..30 {
            flat.set(IVec3::new(0, 0, z), Cell::Fluid(WATER, 600, FULL_FLUID));
        }
        let next = next_levelled(&flat, &mut calm, round, round + 100);
        assert_eq!(next - round, CALM_STEPS * 4, "the last time left alone");
        round = next;
        let next = next_levelled(&flat, &mut calm, round, round + 100);
        assert_eq!(next - round, CALM_STEPS, "started over");
    }

    /// One whose columns off its level are spread along a side, as a
    /// tilted body's are, is left alone only as long as before.
    #[test]
    fn a_body_off_along_a_side_isnt_left_alone_longer() {
        let mut grid = big_body(100);
        for x in 0..100 {
            for z in 0..100 {
                grid.set(IVec3::new(x, 0, z), Cell::Fluid(WATER, 500, FULL_FLUID));
            }
        }
        for z in 0..30 {
            grid.set(IVec3::new(0, 0, z), Cell::Fluid(WATER, 600, FULL_FLUID));
        }
        let mut calm = Calm::default();
        let first = calmly(&grid, WATER, &water(), [IVec3::ZERO], None, &mut calm, 1);
        assert!(!first.writes.is_empty());
        let mut round = 1;
        for _ in 0..3 {
            let next = next_levelled(&grid, &mut calm, round, round + 100);
            assert_eq!(next - round, CALM_STEPS);
            round = next;
        }
    }

    /// A big body of a slow fluid a little tilted (under an eighth of a
    /// block from its level, so nearly level) flattens at its own pace:
    /// left alone fewer steps at a time than water, it reaches a sixteenth
    /// of a block in under three times as many steps as levelled every
    /// step. (Left alone as long as water, it took eight times as many.)
    #[test]
    fn a_slow_fluids_body_left_alone_still_flattens() {
        let lava = super::super::tests::lava();
        let kind = super::super::tests::LAVA;
        let flatten = |left_alone: bool| {
            let n = 60;
            let mut grid = Grid::default();
            grid.open(IVec3::ZERO, IVec3::new(n - 1, 2, n - 1));
            for x in 0..n {
                for z in 0..n {
                    grid.set(
                        IVec3::new(x, 0, z),
                        Cell::Fluid(kind, FULL_FLUID, FULL_FLUID),
                    );
                    let top = 500 + 120 * (2 * x - (n - 1)) / (n - 1);
                    grid.set(
                        IVec3::new(x, 1, z),
                        Cell::Fluid(kind, top as u16, FULL_FLUID),
                    );
                }
            }
            let total = grid.total(kind);
            let mut calm = Calm::default();
            for round in 1..1000 {
                if !left_alone {
                    calm = Calm::default();
                }
                let done = calmly(&grid, kind, &lava, [IVec3::ZERO], None, &mut calm, round);
                for (pos, cell) in done.writes {
                    grid.set(pos, cell);
                }
                let tops: Vec<u16> = (0..n).map(|x| grid.amount(IVec3::new(x, 1, 0))).collect();
                let spread = tops.iter().max().unwrap() - tops.iter().min().unwrap();
                if spread <= 62 {
                    assert_eq!(grid.total(kind), total);
                    return round;
                }
            }
            panic!("never flattened");
        };
        let (calmly, every_step) = (flatten(true), flatten(false));
        assert!(
            calmly < every_step * 3,
            "{calmly} steps, {every_step} levelled every step"
        );
    }

    /// A lake bigger than a small one, opened into a channel, isn't left
    /// alone while the channel fills: its hundreds of columns moving keep
    /// it levelled every step.
    #[test]
    fn a_big_lake_filling_a_channel_isnt_left_alone() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(79, 4, 79));
        super::super::tests::flood(&mut grid, IVec3::ZERO, IVec3::new(79, 3, 79));
        let channel: Vec<IVec3> = (80..120)
            .flat_map(|x| (39..42).map(move |z| IVec3::new(x, 0, z)))
            .collect();
        for &pos in &channel {
            grid.open(pos, pos + IVec3::new(0, 4, 0));
            grid.set(pos, Cell::Fluid(WATER, 500, FULL_FLUID));
        }
        let mut calm = Calm::default();
        calmly(&grid, WATER, &water(), [IVec3::ZERO], None, &mut calm, 1);
        let again = calmly(&grid, WATER, &water(), [IVec3::ZERO], None, &mut calm, 2);
        assert!(
            again.waiting.is_empty() && !again.writes.is_empty(),
            "{:?}",
            again.waiting
        );
    }

    /// The heap rule's boundary: water two blocks below the lake's bed,
    /// with open space beside its bottom, is a heap; on a step a block down
    /// it's part of the lake, and levels with it.
    #[test]
    fn a_heap_is_two_blocks_below() {
        let poured = |drop: i32| {
            let mut grid = Grid::default();
            let full = Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID);
            // The lake, three deep on a bed `drop` up, and the lower column
            // at its foot, filled to the lake's bed, open ground beyond.
            grid.open(IVec3::new(-3, drop, 0), IVec3::new(0, drop + 4, 0));
            for x in -3..=0 {
                for y in drop..drop + 3 {
                    grid.set(IVec3::new(x, y, 0), full);
                }
            }
            grid.open(IVec3::new(1, 0, 0), IVec3::new(4, drop + 4, 0));
            for y in 0..=drop {
                grid.set(IVec3::new(1, y, 0), full);
            }
            let start = IVec3::new(-3, drop, 0);
            let writes = level_bodies(&grid, WATER, &water(), [start], None).writes;
            writes.iter().any(|(pos, _)| pos.x == 1)
        };
        assert!(!poured(2), "two below: a heap, left alone");
        assert!(poured(1), "a step one below: levelled with the lake");
    }

    /// A big body left alone leaves the stacks just past its region alone
    /// too: a step starting there waits rather than finding a region anew.
    #[test]
    fn a_body_left_alone_leaves_its_frontier_alone() {
        let mut grid = big_body(300);
        for x in 0..300 {
            for z in 0..300 {
                grid.set(IVec3::new(x, 0, z), Cell::Fluid(WATER, 500, FULL_FLUID));
            }
        }
        let found = find(
            &grid,
            WATER,
            IVec3::ZERO,
            &HashSet::new(),
            &mut Plan::default(),
            REACH,
        )
        .unwrap();
        let past = found.frontier[0].floor;
        let mut calm = Calm::default();
        calmly(&grid, WATER, &water(), [IVec3::ZERO], None, &mut calm, 1);
        let again = calmly(&grid, WATER, &water(), [past], None, &mut calm, 2);
        assert_eq!(again.waiting, [past]);
    }

    /// Regions of a sea are counted in cells, not columns: one three deep
    /// moves a third as many columns at a time.
    #[test]
    fn regions_are_counted_in_cells() {
        let grid = deep_body(200, 3);
        let done = level_bodies(&grid, WATER, &water(), [IVec3::ZERO], None);
        let made = done.from_seas as i64 - done.into_seas as i64;
        assert_eq!(
            added(&grid, &done.writes),
            made,
            "counted, every cell of a column"
        );
        let writes = done.writes;
        let columns: HashSet<IVec3> = writes.iter().map(|(pos, _)| pos.with_y(0)).collect();
        assert!(
            (REACH / 6..=REACH / 3 + 300).contains(&columns.len()),
            "{} columns",
            columns.len()
        );
    }

    /// A column rises at most [`MOST_ROOM`] (four) cells over its top in a
    /// step, however far below the body's level it is: a column a block
    /// deep on a ledge five up, beside a column twenty deep walled below
    /// the ledge, levelling all the way in one step.
    #[test]
    fn a_column_rises_at_most_its_room_a_step() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(0, 20, 0));
        grid.open(IVec3::new(1, 5, 0), IVec3::new(1, 30, 0));
        for y in 0..20 {
            grid.set(
                IVec3::new(0, y, 0),
                Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID),
            );
        }
        grid.set(
            IVec3::new(1, 5, 0),
            Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID),
        );
        let fluid = Fluid {
            speed: 4.0 * water().rate,
            ..water()
        };
        let writes = level_bodies(&grid, WATER, &fluid, [IVec3::ZERO], None).writes;
        let highest = writes
            .iter()
            .filter(|(pos, cell)| pos.x == 1 && matches!(cell, Cell::Fluid(..)))
            .map(|(pos, _)| pos.y)
            .max();
        assert_eq!(highest, Some(5 + 4), "{writes:?}");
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
        let writes = level_bodies(&grid, WATER, &water(), [IVec3::ZERO], None).writes;
        assert!(
            writes.iter().any(|(pos, _)| *pos == IVec3::ZERO),
            "{writes:?}"
        );
        assert!(writes.iter().all(|(pos, _)| *pos != IVec3::Y), "{writes:?}");
    }

    /// Touched in several places, a sea moves a region around each, never
    /// the same stack twice in a step.
    #[test]
    fn regions_touched_in_several_places_meet() {
        let grid = big_body(200);
        let starts = [
            IVec3::ZERO,
            IVec3::new(199, 0, 199),
            IVec3::new(100, 0, 100),
        ];
        let done = level_bodies(
            &grid,
            WATER,
            &water(),
            starts,
            Some(SeaLevel {
                fluid: WATER,
                base: 525,
                surface: 525,
            }),
        );
        let positions: HashSet<IVec3> = done.writes.iter().map(|(pos, _)| *pos).collect();
        assert_eq!(positions.len(), done.writes.len(), "each cell written once");
        let made = done.from_seas as i64 - done.into_seas as i64;
        assert_eq!(added(&grid, &done.writes), made, "counted");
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
        let mut writes = level_bodies(&grid, WATER, &fluid, [IVec3::ZERO], None).writes;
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
