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
//! A narrow passage isn't part of the body beside it: a column with the
//! fluid beside it along one axis only (a gap one wide, a tunnel, a
//! one-wide channel) is a **corridor**. Corridors join into bodies of
//! their own, which level as one too (a long one-wide channel fills
//! evenly), but between a corridor and the body it opens onto, fluid only
//! passes through the openings, as much as their size lets it. So a gap
//! one wide pours into a basin slowly, and a wide breach joins the two
//! into one body, which levels fast.
//!
//! A body bigger than [`MOST_COLUMNS`] (a sea) isn't levelled: its fluid
//! moves only through openings, so a breach in a sea costs no more than a
//! pond's.

use std::collections::{HashMap, HashSet, VecDeque};

use bevy::prelude::*;

use defaria_core::content::{BlockState, FULL_FLUID, Fluid};

use super::stack::{Plan, partial};
use super::{Cell, CellView, SIDES};

const UNIT: i64 = FULL_FLUID as i64;

/// The most columns a body is levelled as one: a bigger one moves only
/// through openings.
pub const MOST_COLUMNS: usize = 8192;

/// How many steps a stack or sheet of a body too big to level is
/// remembered as such after it was last looked for: finding that out looks
/// at [`MOST_COLUMNS`] of them, too much to do every step.
const SEA_STEPS: u32 = 40;

/// What's been found to be part of bodies too big to level: stacks, by
/// floor, and the cells of their surfaces' sheets, each with the step it
/// was last looked for in. In a simulation they're kept while steps keep
/// coming back to them (a breach in a sea is looked at once, not every
/// step), and forgotten [`SEA_STEPS`] after, so a body that has shrunk
/// since levels again once it's been left alone.
#[derive(Debug, Default)]
pub struct Seas {
    floors: HashMap<IVec3, u32>,
    sheets: HashMap<IVec3, u32>,
    step: u32,
}

impl Seas {
    /// A step begins: what's not been looked for in [`SEA_STEPS`] is
    /// forgotten.
    fn step(&mut self) {
        self.step += 1;
        if self.step.is_multiple_of(SEA_STEPS) {
            let now = self.step;
            self.floors.retain(|_, at| now - *at <= SEA_STEPS);
            self.sheets.retain(|_, at| now - *at <= SEA_STEPS);
        }
    }

    /// Whether the stack with its floor at `floor` is known to be part of
    /// a sea, noting that it was looked for.
    fn has_floor(&mut self, floor: IVec3) -> bool {
        let now = self.step;
        self.floors.get_mut(&floor).map(|at| *at = now).is_some()
    }

    /// Whether the cell at `top` is known to be part of a sea's sheet,
    /// noting that it was looked for.
    fn has_sheet(&mut self, top: IVec3) -> bool {
        let now = self.step;
        self.sheets.get_mut(&top).map(|at| *at = now).is_some()
    }

    fn note_floors(&mut self, floors: impl IntoIterator<Item = IVec3>) {
        let now = self.step;
        self.floors
            .extend(floors.into_iter().map(|floor| (floor, now)));
    }
}

/// The most cells above a column's surface looked at for its ceiling.
const MOST_ROOM: i32 = 16;

/// A column of a body, as levelling sees it.
#[derive(Debug, Clone, Copy)]
struct Column {
    floor: IVec3,
    /// Where its fluid's bottom stands, in units from y = 0: above the part
    /// of its floor cell a block takes.
    base: i64,
    /// Its surface, in units from y = 0.
    head: i64,
    /// How much it can hold, in units, up to its ceiling.
    room: i64,
}

/// A body found from a stack: its columns, and which are corridors.
struct Found {
    columns: Vec<Column>,
    /// Each column's neighbours in the body, by index.
    neighbours: Vec<Vec<usize>>,
    /// Each column's neighbours along x and along z.
    axes: Vec<[bool; 2]>,
}

/// Whether the fluid at `pos` lies on more of itself, so its column isn't
/// one a body's level can be written into simply (fluid falling onto it).
fn falling_onto(cells: &impl CellView, kind: BlockState, top: IVec3) -> bool {
    matches!(cells.cell(top + IVec3::Y), Some(Cell::Fluid(k, amount, _)) if k == kind && amount > 0)
}

/// Finds the body of `kind` the stack with its floor at `start` is part
/// of, up to [`MOST_COLUMNS`] columns; `None` if it's a single column, or
/// bigger, which `seas` notes (or knew).
fn find(
    cells: &impl CellView,
    kind: BlockState,
    start: IVec3,
    seas: &mut Seas,
    plan: &mut Plan,
) -> Option<Found> {
    let mut index: HashMap<IVec3, usize> = HashMap::new();
    let mut found = Found {
        columns: Vec::new(),
        neighbours: Vec::new(),
        axes: Vec::new(),
    };
    // Each stack's column, by its floor, once.
    let mut columns: HashMap<IVec3, Option<Column>> = HashMap::new();
    let mut column = |plan: &mut Plan, pos: IVec3| -> (Option<Column>, Option<i32>) {
        let Some(stack) = plan.stack(cells, kind, pos) else {
            return (None, None);
        };
        let stack = plan.stack_at(stack);
        let column = *columns.entry(stack.floor).or_insert_with(|| {
            if falling_onto(cells, kind, stack.floor.with_y(stack.top)) {
                return None;
            }
            let Some(Cell::Fluid(_, _, floor_room)) = cells.cell(stack.floor) else {
                return None;
            };
            let base = stack.floor.y as i64 * UNIT + (UNIT - floor_room as i64);
            // Its ceiling: up through cells that take the fluid whole.
            let mut ceiling = stack.top + 1;
            while ceiling < stack.top + 1 + MOST_ROOM {
                let cell = cells.cell(stack.floor.with_y(ceiling));
                let open = matches!(cell, Some(Cell::Open(_)))
                    || matches!(cell, Some(Cell::Fluid(k, ..)) if k == kind);
                if !open || partial(cell) {
                    break;
                }
                ceiling += 1;
            }
            Some(Column {
                floor: stack.floor,
                base,
                head: stack.surface,
                room: ceiling as i64 * UNIT - base,
            })
        });
        (column, Some(stack.top))
    };
    let (Some(first), Some(top)) = column(plan, start) else {
        return None;
    };
    let sheet = first.floor.with_y(top);
    if seas.has_floor(first.floor) {
        return None;
    }
    if seas.has_sheet(sheet) {
        seas.note_floors([first.floor]);
        return None;
    }
    if let Some(cells) = sheet_too_big(cells, kind, sheet) {
        seas.note_floors([first.floor]);
        let now = seas.step;
        seas.sheets
            .extend(cells.into_iter().map(|cell| (cell, now)));
        return None;
    }
    let mut queue = VecDeque::from([first]);
    index.insert(first.floor, 0);
    found.columns.push(first);
    found.neighbours.push(Vec::new());
    found.axes.push([false; 2]);
    while let Some(Column { floor, head, .. }) = queue.pop_front() {
        let here = index[&floor];
        let (_, Some(top)) = column(plan, floor) else {
            unreachable!("a column found is a stack");
        };
        for (side, axis) in SIDES.into_iter().zip([0, 0, 1, 1]) {
            // The fluid beside this column under its surface, each stack of
            // it standing above where they meet, a stack at a time.
            let mut y = floor.y;
            while y <= top {
                let there = floor.with_y(y) + side;
                let Some(Cell::Fluid(k, _, room)) = cells.cell(there) else {
                    y += 1;
                    continue;
                };
                let Some(Cell::Fluid(_, _, here_room)) = cells.cell(floor.with_y(y)) else {
                    y += 1;
                    continue;
                };
                if k != kind {
                    y += 1;
                    continue;
                }
                let (other, other_top) = column(plan, there);
                let low = y as i64 * UNIT + UNIT - room.min(here_room) as i64;
                // On from the top of the stack there.
                y = other_top.map_or(y, |t| t.max(y)) + 1;
                let Some(other) = other else {
                    continue;
                };
                // They meet above the higher of the two cells' blocks.
                if other.head <= low || head <= low {
                    continue;
                }
                let next = match index.get(&other.floor) {
                    Some(&next) => next,
                    None => {
                        if found.columns.len() == MOST_COLUMNS {
                            seas.note_floors(found.columns.iter().map(|c| c.floor));
                            return None;
                        }
                        let next = found.columns.len();
                        index.insert(other.floor, next);
                        found.columns.push(other);
                        found.neighbours.push(Vec::new());
                        found.axes.push([false; 2]);
                        queue.push_back(other);
                        next
                    }
                };
                if !found.neighbours[here].contains(&next) {
                    found.neighbours[here].push(next);
                    found.neighbours[next].push(here);
                }
                found.axes[here][axis] = true;
                found.axes[next][axis] = true;
            }
        }
    }
    (found.columns.len() > 1).then_some(found)
}

/// A column's place in a fixed order, for breaking ties.
fn key(floor: IVec3) -> (i32, i32, i32) {
    (floor.x, floor.y, floor.z)
}

/// Whether the sheet of `kind` at `top`'s height that `top` is part of
/// (the cells of it joined side by side) has more than [`MOST_COLUMNS`]
/// cells, so the body under it is too big to level: a quick way to tell a
/// sea, a cell looked at each, where following each of its columns down
/// would look at its whole depth.
/// Returns its cells if it is.
fn sheet_too_big(cells: &impl CellView, kind: BlockState, top: IVec3) -> Option<HashSet<IVec3>> {
    let mut seen = HashSet::from([top]);
    let mut queue = vec![top];
    while let Some(pos) = queue.pop() {
        for side in SIDES {
            let next = pos + side;
            if matches!(cells.cell(next), Some(Cell::Fluid(k, ..)) if k == kind)
                && seen.insert(next)
            {
                if seen.len() > MOST_COLUMNS {
                    return Some(seen);
                }
                queue.push(next);
            }
        }
    }
    None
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

/// Moves each of `group` part of the way toward the body's flat level, as
/// much as `share` of the way, keeping exactly what there is. Returns each
/// column's new surface, or nothing if it's already level.
///
/// (Level to the unit, not within the fluid's `ripple`: links between
/// stacks creep smaller differences level anyway, a pair of stacks at a
/// time, which across a body takes much longer.)
fn level_group(columns: &[&Column], share: f32) -> Option<Vec<i64>> {
    let volume: i64 = columns.iter().map(|c| c.head - c.base).sum();
    let flat = flat_level(columns, volume);
    let mut targets: Vec<i64> = columns
        .iter()
        .map(|c| c.base + (flat - c.base).clamp(0, c.room))
        .collect();
    // What the flat level leaves over, a unit each to columns with room
    // just above it, the highest first (so a body level to the unit stays
    // as it is).
    let mut left = volume
        - columns
            .iter()
            .zip(&targets)
            .map(|(c, t)| t - c.base)
            .sum::<i64>();
    let mut rising: Vec<usize> = (0..columns.len())
        .filter(|&i| targets[i] == flat && flat < columns[i].base + columns[i].room)
        .collect();
    rising.sort_by_key(|&i| (std::cmp::Reverse(columns[i].head), key(columns[i].floor)));
    for i in rising {
        if left == 0 {
            break;
        }
        targets[i] += 1;
        left -= 1;
    }
    if columns.iter().zip(&targets).all(|(c, &t)| c.head == t) {
        return None;
    }
    // Whole units: each column above the level gives a share of what it
    // has over it (at least a unit), and
    // what they give is shared between those below it by how far below
    // they are, largest remainders first, so nothing is made or lost.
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
    let given = given.min(wanted);
    if given == 0 {
        return None;
    }
    let mut moves: Vec<i64> = over.iter().map(|&o| -o).collect();
    // Donors give no more than the receivers take in all.
    // (Taken back from the last by position, so the order the body was
    // found in doesn't matter.)
    let mut excess: i64 = over.iter().sum::<i64>() - given;
    let mut by_position: Vec<usize> = (0..columns.len()).collect();
    by_position.sort_by_key(|&i| std::cmp::Reverse(key(columns[i].floor)));
    for i in by_position {
        if excess == 0 {
            break;
        }
        let back = excess.min(-moves[i]);
        moves[i] += back;
        excess -= back;
    }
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

/// The groups of a body that level as one, by index: corridors (fluid
/// beside them along one axis only) and the rest apart, each group joined
/// through its own kind. Groups of a single column are left out.
fn groups(found: &Found) -> Vec<Vec<usize>> {
    let corridor: Vec<bool> = found.axes.iter().map(|a| !(a[0] && a[1])).collect();
    let mut grouped = vec![false; found.columns.len()];
    let mut groups = Vec::new();
    for seed in 0..found.columns.len() {
        if grouped[seed] {
            continue;
        }
        grouped[seed] = true;
        let mut members = vec![seed];
        let mut queue = vec![seed];
        while let Some(here) = queue.pop() {
            for &next in &found.neighbours[here] {
                if !grouped[next] && corridor[next] == corridor[seed] {
                    grouped[next] = true;
                    members.push(next);
                    queue.push(next);
                }
            }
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
    let share = share(fluid);
    let mut seas = std::mem::take(&mut plan.seas);
    let found = find(cells, kind, floor, &mut seas, plan);
    plan.seas = seas;
    let Some(found) = found else {
        plan.levels.insert(floor, false);
        return false;
    };
    let levels = groups(&found).iter().any(|members| {
        let columns: Vec<&Column> = members.iter().map(|&i| &found.columns[i]).collect();
        level_group(&columns, share).is_some()
    });
    plan.levels
        .extend(found.columns.iter().map(|c| (c.floor, levels)));
    levels
}

/// Levels each body of `kind` one of `starts` (stacks' floors) is part of,
/// a share of the way a step, set by the fluid's `speed` and `rate`.
/// Returns the cells that change.
pub fn level_bodies(
    cells: &impl CellView,
    kind: BlockState,
    fluid: &Fluid,
    starts: impl IntoIterator<Item = IVec3>,
    seas: &mut Seas,
) -> Vec<(IVec3, Cell)> {
    seas.step();
    let mut writes = Vec::new();
    let share = share(fluid);
    let mut done: HashSet<IVec3> = HashSet::new();
    let mut levelled = Vec::new();
    let mut plan = Plan::default();
    for start in starts {
        // (A stack's floor known to be part of a sea needs no looking at.)
        if seas.has_floor(start) {
            continue;
        }
        // Each stack by its floor, once.
        let Some(stack) = plan.stack(cells, kind, start) else {
            continue;
        };
        let start = plan.stack_at(stack).floor;
        if done.contains(&start) {
            continue;
        }
        let Some(found) = find(cells, kind, start, seas, &mut plan) else {
            done.insert(start);
            continue;
        };
        done.extend(found.columns.iter().map(|c| c.floor));
        for members in groups(&found) {
            let columns: Vec<&Column> = members.iter().map(|&i| &found.columns[i]).collect();
            if let Some(heads) = level_group(&columns, share) {
                levelled.extend(columns.into_iter().copied().zip(heads));
            }
        }
    }
    for (column, head) in levelled {
        if head == column.head {
            continue;
        }
        // The column's cells, filled from its base up to the new surface.
        let top = ((column.head.max(head) - 1) / UNIT) as i32;
        for y in column.floor.y..=top {
            let pos = column.floor.with_y(y);
            let cell = cells.cell(pos);
            let room = match cell {
                Some(Cell::Open(room) | Cell::Fluid(_, _, room)) => room as i64,
                _ => continue,
            };
            let bottom = y as i64 * UNIT + (UNIT - room);
            let amount = (head - bottom).clamp(0, room) as u16;
            let now = if amount == 0 {
                Cell::Open(room as u16)
            } else {
                Cell::Fluid(kind, amount, room as u16)
            };
            if cell != Some(now) {
                writes.push((pos, now));
            }
        }
    }
    writes
}
