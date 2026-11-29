//! How fluid moves, on any grid of [`Cells`], and the [`Simulation`] that
//! decides which cells move when.
//!
//! Flow goes in steps, and a step's moves never make or destroy fluid. In a
//! step, each active cell first **falls**: as much as the cell below has
//! room for, up to the fluid's `fall`. Cells fall bottom up, so a falling
//! column moves down a cell a step without breaking up.
//!
//! Then fluid at rest flows **sideways**, by stacks and links ([`stack`]).
//! A stack is a run of one fluid up a column, resting on its floor and
//! full through every cell but its top, so it has one surface. Two
//! neighbouring columns meet through openings: runs of cells open to the
//! fluid in both, each a link. A link keeps a flow from step to step: the
//! difference between the surfaces either side speeds it up, by the
//! fluid's `speed` and how much of the opening is wet (up to
//! [`stack::MAX_DEPTH`] cells of it), and the fluid's `friction` slows it
//! down. So fluid has momentum: a front travels down a channel rather than
//! diffusing along it, and a narrow gap passes less than a wide breach.
//! Fluid below an opening's bottom neither pushes nor pulls through it,
//! and a stack never gives more than it has above its openings. What goes
//! through an opening lands on the far stack's top if its surface is
//! above the opening's bottom, and otherwise in the cell at the opening's
//! bottom, from which it falls: fluid spilling over a ledge falls as a
//! stream. Whole units move, each link carrying the part of one it hasn't
//! moved yet, so nothing is made or lost.
//!
//! - On top of momentum, a share of the difference spreads each step
//!   ([`stack::SPREAD`]), carrying none: thin water still levels off, and
//!   waves a column long die out rather than chopping back and forth.
//! - A film thinner than the fluid's `film` doesn't spread onto dry
//!   ground, but runs over an edge however thin: at least a quarter of
//!   what's above a lip goes over it a step. A film still fills a hole in
//!   its puddle (a dry cell with the fluid lying on the ground on two
//!   sides), and spreads onto a cell beside a drop, so it reaches a step's
//!   edge and runs off. Over a body's brim it takes an eighth of a block
//!   ([`stack::BRIM`]), not a film, and the water must be at rest there
//!   (no link of its column flowing faster than [`stack::MOVING`]): a wave
//!   crossing a pond, or the rush into a hole dug by it, doesn't spill
//!   onto the shore, while a pond overfilled, by a stream say, overflows.
//! - A stack standing above its own fluid beside it doesn't spill onto
//!   dry ground at its top: water rushing into a hole by a pond
//!   overshoots, and drains back into the pond rather than onto the shore.
//!   Fluid lying on its own fluid isn't on dry ground, and joins it.
//! - A full stack under a cell a block takes part of (a slab) has no room
//!   above it, so nothing flows or creeps into it.
//! - Momentum stops between two stacks within the fluid's `ripple`, and
//!   they level off by half their difference instead (a creep, one link
//!   a stack a step, so it can't overshoot), down to under two units, so
//!   a closed scene always settles flat. A link sloshing back across a
//!   difference too small to see ([`stack::QUIET`]) loses half its
//!   momentum a step.
//! - Momentum carries fluid uphill, above the side it comes from, at most
//!   [`stack::OVERSHOOT`] (a quarter of a block): a wave still sloshes, but
//!   water rushing into a dead end doesn't pile up far past the body
//!   feeding it.
//! - A fluid's `speed` is capped at what its `rate` keeps stable
//!   ([`stack::stable_speed`]), and no flow is faster than
//!   [`stack::TOP_SPEED`].
//!
//! The flows are worked out from where the fluid is once it has fallen,
//! and then moved all at once, in a fixed order, so the order cells are
//! visited in doesn't matter.
//!
//! A cell has room for a whole block of fluid if it's air, and for some
//! if its block leaves room (a slab, see `fluid_room`). Levels are
//! compared by how high the fluid stands: its amount on top of the part of
//! the cell the block takes, so a pond around a slab is level when the
//! slab's half of its cell is full. A cell a block takes part of starts a
//! stack of its own.
//!
//! Different fluids that touch don't flow into each other: they stop, like
//! fluid against a wall. Where a step finds two that react (a
//! [`Reaction`], from the mod's `reactions/`), they react once the step's
//! moves are made, in [`meet`]: one fluid's cell is used up whole, turning
//! into a block if it held enough and cooling away if not, and some of the
//! other's is used up. That's the only way flow loses fluid, and it's
//! counted ([`TickReport::reacted`]). The block is a wall, so a boundary
//! reacts once and then stops, and nothing stays active for it.

pub mod stack;

pub use stack::Plan;

use std::collections::{BTreeMap, HashMap, HashSet};

use bevy::prelude::*;

use defaria_core::content::{BlockState, FULL_FLUID, Fluid};
use stack::{Links, Target};

/// What a cell holds, as flow sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cell {
    /// No fluid, and room for this much, from 1 to [`FULL_FLUID`]: all of
    /// it for air, some for a block that leaves room.
    Open(u16),
    /// Fluid, by its block; how much, from 1; and the room the cell has
    /// for it, as for [`Cell::Open`].
    Fluid(BlockState, u16, u16),
    /// No room for fluid: a block.
    Closed,
}

#[cfg(any(test, feature = "test-support"))]
impl Cell {
    /// Air: room for a whole block of fluid.
    pub const OPEN: Self = Self::Open(FULL_FLUID);
}

/// How high `amount` of fluid stands in a cell with `room` for it, in
/// [`FULL_FLUID`] units from the cell's bottom: on top of the part of the
/// cell its block takes.
fn level(amount: u16, room: u16) -> u16 {
    amount + FULL_FLUID.saturating_sub(room)
}

/// A grid of cells, to look at.
pub trait CellView {
    /// The cell at `pos`; `None` where the grid isn't loaded, which flow
    /// treats as closed, without changing what's there.
    fn cell(&self, pos: IVec3) -> Option<Cell>;

    /// What happens where fluid `a` touches fluid `b`, another fluid;
    /// `None` if they don't react, and just stop where they meet.
    fn reaction(&self, a: BlockState, b: BlockState) -> Option<Reaction>;
}

/// A grid of cells that fluid flows through.
pub trait Cells: CellView {
    /// Sets a cell to [`Cell::Open`] or [`Cell::Fluid`].
    fn set(&mut self, pos: IVec3, cell: Cell);

    /// Puts `block` at `pos` as its voxel's block, in place of whatever
    /// block was there (a slab whose room held the fluid), where a reaction
    /// has just used up the voxel's fluid.
    fn place(&mut self, pos: IVec3, block: BlockState);
}

/// What two fluids do where they meet, as flow sees it (see "Reactions"
/// in `docs/modding.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reaction {
    /// The fluid whose cell is used up whole: it turns into `makes` if it
    /// holds at least `at_least`, and otherwise cools away.
    pub fluid: BlockState,
    pub makes: BlockState,
    pub at_least: u16,
    /// How much of the other fluid's cell it uses up for each full cell of
    /// `fluid`, in proportion to how much of `fluid` there was, and at most
    /// what the cell holds.
    pub uses: u16,
}

/// The four sides fluid spreads to.
const SIDES: [IVec3; 4] = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];

/// The six cells next to one.
pub const AROUND: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

/// The cells in a cell's layer two steps from it: when a cell gets fluid,
/// the dry cells beside it may now have fluid on two sides (see
/// `stack::surrounded`), and these hold the fluid on their other sides.
const NEAR_SIDES: [IVec3; 8] = [
    IVec3::new(2, 0, 0),
    IVec3::new(-2, 0, 0),
    IVec3::new(0, 0, 2),
    IVec3::new(0, 0, -2),
    IVec3::new(1, 0, 1),
    IVec3::new(1, 0, -1),
    IVec3::new(-1, 0, 1),
    IVec3::new(-1, 0, -1),
];

/// The cells whose fluid might move when a cell changes: the cell, the six
/// around it, the four diagonally above it, whose fluid can run off an
/// edge into it, and the cells two steps away in its layer and the layer
/// above, which with it (or the fluid on it) may now stand around a dry
/// cell between them (see [`NEAR_SIDES`]).
/// Waking any cell of a stack steps the whole stack and every link it has.
pub fn affected_by(pos: IVec3) -> impl Iterator<Item = IVec3> {
    std::iter::once(pos)
        .chain(AROUND.map(|offset| pos + offset))
        .chain(SIDES.map(|side| pos + IVec3::Y + side))
        .chain(NEAR_SIDES.map(|offset| pos + offset))
        .chain(NEAR_SIDES.map(|offset| pos + IVec3::Y + offset))
}

/// How much more of `kind` a cell has room for, if any: all its room if
/// it's open, what's left if it's `kind` and not full.
fn room(kind: BlockState, cell: Option<Cell>) -> Option<u16> {
    match cell {
        Some(Cell::Open(room)) => Some(room),
        Some(Cell::Fluid(k, amount, room)) if k == kind && amount < room => Some(room - amount),
        _ => None,
    }
}

/// `cell`, which has room for them, with `amount` more of `kind` in it.
fn added(kind: BlockState, cell: Option<Cell>, amount: u16) -> Cell {
    match cell {
        Some(Cell::Fluid(_, there, room)) => Cell::Fluid(kind, there + amount, room),
        Some(Cell::Open(room)) => Cell::Fluid(kind, amount, room),
        _ => unreachable!("only cells with room"),
    }
}

/// A cell with `room` holding `amount` of `kind`: open if that's none.
fn fill(kind: BlockState, amount: u16, room: u16) -> Cell {
    if amount == 0 {
        Cell::Open(room)
    } else {
        Cell::Fluid(kind, amount, room)
    }
}

/// Fluid to move from one cell to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Transfer {
    from: IVec3,
    to: IVec3,
    amount: u16,
}

/// What of the fluid at `pos` falls into the cell below: as much as fits,
/// up to its `fall`. Pushes onto `meetings` if a different fluid is below.
fn fall(
    cells: &impl CellView,
    fluid: &Fluid,
    pos: IVec3,
    meetings: &mut Vec<(IVec3, IVec3)>,
) -> Option<Transfer> {
    let Some(Cell::Fluid(kind, amount, _)) = cells.cell(pos) else {
        return None;
    };
    let below = pos - IVec3::Y;
    let under = cells.cell(below);
    if let Some(Cell::Fluid(other, ..)) = under
        && other != kind
    {
        meetings.push((pos, below));
    }
    let space = room(kind, under)?;
    Some(Transfer {
        from: pos,
        to: below,
        amount: amount.min(space).min(fluid.fall),
    })
}

/// Notes each side of the fluid at `pos` that holds a different fluid,
/// for [`meet`].
fn meet_sides(cells: &impl CellView, pos: IVec3, meetings: &mut Vec<(IVec3, IVec3)>) {
    let Some(Cell::Fluid(kind, ..)) = cells.cell(pos) else {
        return;
    };
    for side in SIDES {
        if let Some(Cell::Fluid(other, ..)) = cells.cell(pos + side)
            && other != kind
        {
            meetings.push((pos, pos + side));
        }
    }
}

/// The most voxels [`push_aside`] looks through sideways for room, so a
/// block placed into a body of fluid costs the same however big it is.
pub const PUSH_REACH: usize = 64;

/// Pushes `amount` of `kind` that a block took the place of at `pos` into
/// cells with room for it, for flow to spread over the steps after.
/// Sideways first: the cells on `pos`'s level, nearest first, reached
/// from it through cells of the same fluid, so a block dropped into a
/// pond raises the pond around it rather than piling water on top. Cells
/// the same distance away share what's pushed (those with the least room
/// first, so the rest share what they can't take), and the search stops
/// after [`PUSH_REACH`] cells. Only what none of those has room for goes
/// into the cell above, as a stone dropped in a full glass pushes the
/// water over the rim, then into the cell below. It's outside any step,
/// the one place flow loses fluid: returns what had nowhere to go, which
/// is lost, and the cells it went into.
pub fn push_aside(
    cells: &mut impl Cells,
    pos: IVec3,
    kind: BlockState,
    amount: u16,
) -> (u16, Vec<IVec3>) {
    let mut push = Push {
        kind,
        left: amount,
        into: Vec::new(),
    };
    for ring in sideways(cells, pos, kind) {
        for (i, &(_, at)) in ring.iter().enumerate() {
            let share = push.left.div_ceil((ring.len() - i) as u16);
            push.give(cells, at, share);
        }
        if push.left == 0 {
            break;
        }
    }
    push.give(cells, pos + IVec3::Y, push.left);
    push.give(cells, pos - IVec3::Y, push.left);
    (push.left, push.into)
}

/// The cells with room for `kind` on `pos`'s level, by how many steps
/// sideways they are from it, each step through a cell of `kind` (a cell
/// with room but none of it ends the way), at most [`PUSH_REACH`] cells
/// looked at; each ring with its room, least first.
fn sideways(cells: &impl CellView, pos: IVec3, kind: BlockState) -> Vec<Vec<(u16, IVec3)>> {
    let mut seen = HashSet::from([pos]);
    let mut frontier = vec![pos];
    let mut looked = 0;
    let mut rings = Vec::new();
    while !frontier.is_empty() && looked < PUSH_REACH {
        let mut ring = Vec::new();
        let mut next = Vec::new();
        'ring: for &at in &frontier {
            for side in SIDES {
                if looked == PUSH_REACH {
                    break 'ring;
                }
                let cell_pos = at + side;
                if !seen.insert(cell_pos) {
                    continue;
                }
                looked += 1;
                let cell = cells.cell(cell_pos);
                if let Some(room) = room(kind, cell) {
                    ring.push((room, cell_pos));
                }
                if matches!(cell, Some(Cell::Fluid(k, ..)) if k == kind) {
                    next.push(cell_pos);
                }
            }
        }
        ring.sort_unstable_by_key(|&(room, at)| (room, at.x, at.z));
        rings.push(ring);
        frontier = next;
    }
    rings
}

/// Fluid being pushed aside: see [`push_aside`].
struct Push {
    kind: BlockState,
    /// What's still to go.
    left: u16,
    /// The cells it's gone into.
    into: Vec<IVec3>,
}

impl Push {
    /// Puts up to `most` of what's left in the cell at `at`, as much as it
    /// has room for.
    fn give(&mut self, cells: &mut impl Cells, at: IVec3, most: u16) {
        let cell = cells.cell(at);
        let Some(room) = room(self.kind, cell) else {
            return;
        };
        let given = most.min(room).min(self.left);
        if given == 0 {
            return;
        }
        cells.set(at, added(self.kind, cell, given));
        self.left -= given;
        self.into.push(at);
    }
}

/// Fluid at `from` touched a different fluid at `to` in a step: if both
/// are still there and they react, the reaction happens, as [`Reaction`]
/// says. Pushes the cells it changed onto `changed`, and returns how much
/// fluid it used up. A reaction leaves a block or room where its fluid was,
/// so the same two cells never react twice.
fn meet(cells: &mut impl Cells, from: IVec3, to: IVec3, changed: &mut Vec<IVec3>) -> u64 {
    let (Some(Cell::Fluid(a, has_a, room_a)), Some(Cell::Fluid(b, has_b, room_b))) =
        (cells.cell(from), cells.cell(to))
    else {
        return 0;
    };
    if a == b {
        return 0;
    }
    let Some(reaction) = cells.reaction(a, b) else {
        return 0;
    };
    let ((spent, has, spent_room), (other, kind, there, other_room)) = if reaction.fluid == a {
        ((from, has_a, room_a), (to, b, has_b, room_b))
    } else {
        ((to, has_b, room_b), (from, a, has_a, room_a))
    };
    let used = ((reaction.uses as u32 * has as u32 + FULL_FLUID as u32 / 2) / FULL_FLUID as u32)
        .min(there as u32) as u16;
    cells.set(other, fill(kind, there - used, other_room));
    cells.set(spent, Cell::Open(spent_room));
    if has >= reaction.at_least {
        cells.place(spent, reaction.makes);
    }
    changed.extend([spent, other]);
    has as u64 + used as u64
}

/// Whether `kind` resting on `below` would be used up whole by a reaction
/// with the fluid there.
fn spent_on(cells: &impl CellView, kind: BlockState, below: Option<Cell>) -> bool {
    match below {
        Some(Cell::Fluid(other, ..)) if other != kind => cells
            .reaction(kind, other)
            .is_some_and(|reaction| reaction.fluid == kind),
        _ => false,
    }
}

/// Whether the fluid at `pos` would move if it stepped now, from rest: it
/// has room below it, or touches a fluid it reacts with, or a link of its
/// stack would flow. False where there's no fluid. This is flow's own
/// rule, so waking only the fluid this says might move loses nothing.
/// `plan` keeps the stacks worked out, for the next cells of `pos`'s
/// fluid asked about while the world is as it is.
pub fn might_move(cells: &impl CellView, fluid: &Fluid, pos: IVec3, plan: &mut Plan) -> bool {
    let Some(Cell::Fluid(kind, amount, room_here)) = cells.cell(pos) else {
        return false;
    };
    let mut meetings = Vec::new();
    if fall(cells, fluid, pos, &mut meetings).is_some() {
        return true;
    }
    meet_sides(cells, pos, &mut meetings);
    let reacts = meetings.iter().any(|&(_, to)| {
        matches!(cells.cell(to), Some(Cell::Fluid(other, ..)) if cells.reaction(kind, other).is_some())
    });
    if reacts {
        return true;
    }
    // Only a stack's top, or a cell with room beside it, can be where an
    // opening's surfaces differ: a full cell under more of its fluid,
    // between others like it, is in the middle of a body.
    let top = amount < room_here
        || !matches!(cells.cell(pos + IVec3::Y), Some(Cell::Fluid(k, ..)) if k == kind);
    let room_beside = SIDES
        .iter()
        .any(|&side| room(kind, cells.cell(pos + side)).is_some());
    if !top && !room_beside {
        return false;
    }
    // A full top between others like it, or walls, is in the still surface
    // of a body: its stack's openings lower down are found from the cells
    // beside them, which have room.
    let still_surface = top
        && !room_beside
        && amount == FULL_FLUID
        && SIDES.iter().all(|&side| match cells.cell(pos + side) {
            Some(Cell::Fluid(k, FULL_FLUID, FULL_FLUID)) if k == kind => {
                !matches!(cells.cell(pos + side + IVec3::Y), Some(Cell::Fluid(k, ..)) if k == kind)
            }
            Some(Cell::Closed) => true,
            _ => false,
        });
    !still_surface && plan.would_flow(cells, kind, fluid, pos)
}

/// How many cells looked up count as one cell visited, toward the budget
/// of [`Simulation::tick`]: about what falling and checking the sides of
/// one cell look at.
const LOOKS_PER_VISIT: usize = 8;

/// Which cells step when.
///
/// Only **active** cells step: ones that changed, or whose neighbours did,
/// since the last step (see [`affected_by`]). Settled fluid isn't active, so
/// it costs nothing, however much of it there is. Each fluid steps at its
/// own `rate`.
///
/// A step's changes are kept aside until the step is done and then made
/// all at once, so the world (and what's drawn) only ever shows whole
/// steps. That lets a step be spread evenly over the ticks until the next
/// one, rather than done all in one, so its cost doesn't land on a single
/// frame. And [`Simulation::tick`] does at most a budget of work: a step
/// that doesn't fit carries on in the next tick, so a big flood slows down
/// rather than taking longer each frame. If a cell a step changes is
/// changed by something else before the step is done, or unloads, the step
/// is dropped and its cells step again.
#[derive(Debug, Default)]
pub struct Simulation {
    /// By fluid block, in order, so runs come out the same every time.
    queues: BTreeMap<BlockState, Queue>,
    /// Which fluid goes first in the next tick. It turns over every tick,
    /// so a flood of one fluid can't use up the budget every time before
    /// the others get any.
    first: usize,
}

#[derive(Debug, Default)]
struct Queue {
    /// Active cells, for the next step.
    next: HashSet<IVec3>,
    /// The step under way, if one is.
    step: Option<Step>,
    /// Seconds toward the next step.
    clock: f32,
    /// How many cells to visit each tick, to finish the step in time for
    /// the next one.
    per_tick: usize,
    /// The links flowing, and what they carry into the next step.
    links: Links,
}

/// A step under way.
#[derive(Debug, Default)]
struct Step {
    /// Its cells, bottom up.
    cells: Vec<IVec3>,
    /// Visits so far: each cell is visited twice, to fall and then to plan
    /// its spreading.
    visited: usize,
    /// What it has changed so far, kept aside.
    changes: Changes,
    /// The stacks and links found, once everything has fallen.
    plan: Plan,
    /// Fluids that met, to tell the world about.
    meetings: Vec<(IVec3, IVec3)>,
    /// Cells fluid fell into this step, which it doesn't fall on from.
    fell_into: HashSet<IVec3>,
}

impl Step {
    fn visits(&self) -> usize {
        self.cells.len() * 2
    }
}

/// What a step has changed so far, kept aside: each cell as it was in the
/// world and as it is now.
type Changes = HashMap<IVec3, (Option<Cell>, Cell)>;

/// The world as a step under way sees it: its changes so far on top of
/// the world.
struct Layer<'a, C> {
    world: &'a C,
    changes: &'a Changes,
}

impl<C: CellView> CellView for Layer<'_, C> {
    fn cell(&self, pos: IVec3) -> Option<Cell> {
        match self.changes.get(&pos) {
            Some(&(_, now)) => Some(now),
            None => self.world.cell(pos),
        }
    }

    fn reaction(&self, a: BlockState, b: BlockState) -> Option<Reaction> {
        self.world.reaction(a, b)
    }
}

/// Moves fluid as `transfer` says, in `changes` over `world`: as much as
/// there is, and as the cell it goes to has room for.
fn apply(world: &impl CellView, changes: &mut Changes, transfer: Transfer) {
    let Transfer { from, to, amount } = transfer;
    let layer = Layer { world, changes };
    let (Some(Cell::Fluid(kind, has, from_room)), there) = (layer.cell(from), layer.cell(to))
    else {
        return;
    };
    let amount = amount.min(has).min(room(kind, there).unwrap_or(0));
    if amount == 0 {
        return;
    }
    let (there, to_room) = match there {
        Some(Cell::Fluid(_, there, room)) => (there, room),
        Some(Cell::Open(room)) => (0, room),
        _ => return,
    };
    change(
        world,
        changes,
        to,
        Cell::Fluid(kind, there + amount, to_room),
    );
    change(world, changes, from, fill(kind, has - amount, from_room));
}

/// How many cells a [`Simulation::tick`] visited, and how many are active.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TickReport {
    /// Cells visited, with what working out stacks' links looked at
    /// counted as more (see [`LOOKS_PER_VISIT`]).
    pub stepped: usize,
    pub active: usize,
    /// Fluid used up by reactions, in thousandths of a block.
    pub reacted: u64,
}

impl Simulation {
    /// Makes the fluid at `pos` active, if there is any.
    pub fn wake(&mut self, cells: &impl CellView, pos: IVec3) {
        if let Some(Cell::Fluid(kind, ..)) = cells.cell(pos) {
            self.queues.entry(kind).or_default().next.insert(pos);
        }
    }

    /// Makes the fluid that might move because the cell at `pos` changed
    /// active: see [`affected_by`].
    pub fn wake_around(&mut self, cells: &impl CellView, pos: IVec3) {
        for at in affected_by(pos) {
            self.wake(cells, at);
        }
    }

    /// The cells active now, for tests.
    #[cfg(test)]
    pub fn active_cells(&self) -> Vec<IVec3> {
        let mut cells: Vec<IVec3> = self
            .queues
            .values()
            .flat_map(|queue| queue.next.iter().copied())
            .collect();
        cells.sort_by_key(|p| (p.y, p.x, p.z));
        cells
    }

    /// Cells active now or in a step under way.
    pub fn active(&self) -> usize {
        self.queues
            .values()
            .map(|queue| queue.next.len() + queue.step.as_ref().map_or(0, |s| s.cells.len()))
            .sum()
    }

    /// Runs `seconds` of flow, visiting at most `budget` cells (counted
    /// as [`TickReport::stepped`] counts them; the last visit may go over
    /// by what it looked at), with `fluid` giving each fluid block's flow.
    pub fn tick<'a>(
        &mut self,
        cells: &mut impl Cells,
        fluid: impl Fn(BlockState) -> Option<&'a Fluid>,
        seconds: f32,
        budget: usize,
    ) -> TickReport {
        let mut stepped = 0;
        let mut reacted = 0;
        let mut changed = Vec::new();
        let mut kinds: Vec<BlockState> = self.queues.keys().copied().collect();
        if !kinds.is_empty() {
            let first = self.first % kinds.len();
            kinds.rotate_left(first);
        }
        self.first = self.first.wrapping_add(1);
        for kind in kinds {
            let Some(flow) = fluid(kind) else {
                // Not a fluid any more.
                self.queues.remove(&kind);
                continue;
            };
            let interval = 1.0 / flow.rate;
            let queue = self.queues.get_mut(&kind).expect("listed");
            queue.clock = (queue.clock + seconds).min(interval * 2.0);
            let mut left = queue.per_tick;
            while stepped < budget {
                if queue.step.is_none() {
                    if queue.clock < interval || queue.next.is_empty() {
                        break;
                    }
                    queue.clock -= interval;
                    let step = queue.start_step();
                    let share = step.visits() as f32 * (seconds / interval).min(1.0);
                    queue.per_tick = (share.ceil() as usize).max(1);
                    left = queue.per_tick;
                }
                if left == 0 {
                    break;
                }
                let step = queue.step.as_mut().expect("started");
                let count = step.cells.len();
                let pos = step.cells[step.visited % count];
                if step.visited < count {
                    let layer = Layer {
                        world: &*cells,
                        changes: &step.changes,
                    };
                    if let Some(falls) = fall(&layer, flow, pos, &mut step.meetings) {
                        step.fell_into.insert(falls.to);
                        apply(&*cells, &mut step.changes, falls);
                    }
                } else {
                    let Step {
                        changes,
                        plan,
                        meetings,
                        ..
                    } = step;
                    let layer = Layer {
                        world: &*cells,
                        changes,
                    };
                    meet_sides(&layer, pos, meetings);
                    let counted = stack::Counted::new(&layer);
                    if let Some(stack) = plan.stack(&counted, kind, pos) {
                        plan.plan_stack(&counted, kind, flow, &queue.links, stack);
                    }
                    // Working out a stack's links looks at many cells: the
                    // budget counts them, a visit's worth at a time.
                    stepped += counted.looked.get() / LOOKS_PER_VISIT;
                }
                step.visited += 1;
                left -= 1;
                stepped += 1;
                if step.visited == step.visits() {
                    let step = queue.step.take().expect("started");
                    let (step_reacted, links) =
                        finish_step(cells, kind, step, &mut queue.next, &mut changed);
                    reacted += step_reacted;
                    if let Some(links) = links {
                        // Water that stops moving may now spill over a brim
                        // it was kept behind while it moved (see
                        // `stack::MOVING`): everything around it plans
                        // again.
                        let stopped = queue.links.iter().filter(|&(key, state)| {
                            state.moving() && links.get(key).is_none_or(|now| !now.moving())
                        });
                        for (key, _) in stopped {
                            changed.extend([key.a(), key.b()]);
                        }
                        queue.links = links;
                    }
                }
            }
        }
        // Everything that might move because of what moved.
        for cell in changed.drain(..) {
            self.wake_around(cells, cell);
        }
        self.queues
            .retain(|_, queue| !queue.next.is_empty() || queue.step.is_some());
        TickReport {
            stepped,
            active: self.active(),
            reacted,
        }
    }
}

impl Queue {
    /// Starts a step over every active cell.
    fn start_step(&mut self) -> &Step {
        let mut cells: Vec<IVec3> = self.next.drain().collect();
        cells.sort_unstable_by_key(|pos| (pos.y, pos.x, pos.z));
        self.step.insert(Step { cells, ..default() })
    }
}

/// Moves what `step`'s links carry, then makes all its changes in the
/// world, pushing each cell it touched onto `changed`, and then lets the
/// fluids it found touching others react. Returns how much fluid they used
/// up, and the links that flow on into the next step. If the world has
/// changed under the step since it began, it's dropped instead, and its
/// cells go back in `next` to step again, with the links as they were.
fn finish_step(
    cells: &mut impl Cells,
    kind: BlockState,
    mut step: Step,
    next: &mut HashSet<IVec3>,
    changed: &mut Vec<IVec3>,
) -> (u64, Option<Links>) {
    let mut links = Links::new();
    let (flows, waiting) = step.plan.flows();
    let held_back = step.plan.held_back().to_vec();
    for mut planned in flows {
        let wanted = planned.flow + planned.carry;
        let (whole, mut carry) = if wanted * planned.flow > 0.0 {
            (wanted.abs().trunc() as i64, wanted - wanted.trunc())
        } else {
            (0, 0.0)
        };
        if whole > 0 {
            let moved = flow_through(&*cells, &mut step.changes, kind, &planned, whole);
            if moved < whole {
                // It ran out, or ran into what's full: what it carries on
                // with is no more than moved.
                let most = moved as f32;
                planned.momentum = planned.momentum.clamp(-most, most);
                carry = 0.0;
            }
        }
        let stirred = if planned.uphill && planned.momentum.abs() > stack::MOVING {
            stack::STIRRED
        } else {
            planned.stirred.saturating_sub(1)
        };
        // A link only stirred, with nothing flowing, is kept while its
        // opening still holds the fluid: otherwise it's gone, and nothing
        // would step it to count its stirring down.
        let holds = |pos: IVec3| matches!(Layer { world: &*cells, changes: &step.changes }.cell(pos), Some(Cell::Fluid(k, ..)) if k == kind);
        let stirred = if holds(planned.key.a()) || holds(planned.key.b()) {
            stirred
        } else {
            0
        };
        if planned.momentum != 0.0 || stirred > 0 {
            links.insert(
                planned.key,
                stack::LinkState {
                    flow: planned.momentum,
                    carry,
                    stirred,
                },
            );
        }
    }
    let stale = step
        .changes
        .iter()
        .any(|(&pos, &(was, _))| cells.cell(pos) != was);
    if stale {
        next.extend(step.cells);
        return (0, None);
    }
    for (pos, (was, now)) in step.changes {
        if was != Some(now) {
            cells.set(pos, now);
        }
        // Even fluid that ended as it began moved: it fell and was refilled,
        // say, and will again.
        changed.push(pos);
    }
    // A link still flowing steps again, though what it carried this step
    // was too little to move a unit.
    for &floor in &held_back {
        if matches!(cells.cell(floor), Some(Cell::Fluid(k, ..)) if k == kind) {
            next.insert(floor);
        }
    }
    for key in links.keys().chain(&waiting) {
        for pos in [key.a(), key.b()] {
            if matches!(cells.cell(pos), Some(Cell::Fluid(k, ..)) if k == kind) {
                next.insert(pos);
            }
        }
    }
    let reacted = step
        .meetings
        .into_iter()
        .map(|(from, to)| meet(cells, from, to, changed))
        .sum();
    (reacted, Some(links))
}

/// Sets the cell at `pos` to `cell` in `changes` over `world`.
fn change(world: &impl CellView, changes: &mut Changes, pos: IVec3, cell: Cell) {
    let was = world.cell(pos);
    changes
        .entry(pos)
        .and_modify(|(_, now)| *now = cell)
        .or_insert((was, cell));
}

/// Moves up to `amount` of `kind` through a link, as `planned` says, in
/// `changes` over `world`: off the top of the stack it comes from, as much
/// as that has above the opening, into what's beyond, as much as that has
/// room for. Returns how much moved.
fn flow_through(
    world: &impl CellView,
    changes: &mut Changes,
    kind: BlockState,
    planned: &stack::Planned,
    amount: i64,
) -> i64 {
    let layer = Layer { world, changes };
    let Some((top, top_amount, top_room)) = stack::top_of(&layer, kind, planned.from) else {
        return 0;
    };
    let surface = stack::surface(top, top_amount, top_room);
    let has = (surface - planned.low).max(0);
    // The cells it goes into, bottom up, with their room.
    let start = match planned.to {
        Target::Stack(floor) => match stack::top_of(&layer, kind, floor) {
            Some((top, there, room)) if there < room => floor.with_y(top),
            Some((top, ..)) => floor.with_y(top + 1),
            None => floor,
        },
        Target::Cell(pos) => pos,
    };
    let mut into = Vec::new();
    let mut room_there = 0;
    let mut pos = start;
    while room_there < amount.min(has) && into.len() < 2 * stack::MAX_DEPTH as usize {
        let Some(room) = room(kind, layer.cell(pos)) else {
            break;
        };
        room_there += room as i64;
        into.push((pos, room));
        if matches!(planned.to, Target::Cell(_)) {
            break;
        }
        pos += IVec3::Y;
        // A cell a block takes part of starts a stack of its own.
        if stack::partial(layer.cell(pos)) {
            break;
        }
    }
    let moved = amount.min(has).min(room_there);
    // Off the top, down.
    let mut left = moved;
    let mut y = top;
    while left > 0 {
        let at = planned.from.with_y(y);
        let Some(Cell::Fluid(_, there, room)) = Layer { world, changes }.cell(at) else {
            unreachable!("a stack's cells hold its fluid");
        };
        let take = left.min(there as i64) as u16;
        change(world, changes, at, fill(kind, there - take, room));
        left -= take as i64;
        y -= 1;
    }
    // Into what's beyond, up.
    let mut left = moved;
    for (at, room) in into {
        if left == 0 {
            break;
        }
        let give = left.min(room as i64) as u16;
        let cell = added(kind, (Layer { world, changes }).cell(at), give);
        change(world, changes, at, cell);
        left -= give as i64;
    }
    moved
}

#[cfg(test)]
pub mod tests {
    use bevy::platform::collections::HashMap;

    use super::*;
    use defaria_core::world::fluid_step;

    pub const WATER: BlockState = BlockState(1);
    const LAVA: BlockState = BlockState(2);

    pub fn water() -> Fluid {
        Fluid {
            rate: 20.0,
            speed: 20.0,
            friction: 0.3,
            fall: FULL_FLUID,
            film: 62,
            ripple: 2,
            move_speed: 0.5,
            view_color: Color::BLACK,
            view_distance: 10.0,
            evaporation: 0.0,
        }
    }

    fn lava() -> Fluid {
        Fluid {
            rate: 4.0,
            speed: 1.2,
            friction: 1.0,
            fall: 500,
            film: 250,
            ripple: 50,
            ..water()
        }
    }

    /// Cells in a map: anything not in it is closed, and anything in
    /// `unloaded` isn't loaded.
    #[derive(Default, Clone)]
    pub struct Grid {
        pub cells: HashMap<IVec3, Cell>,
        pub unloaded: HashSet<IVec3>,
        /// The fluids that react, and how.
        pub reactions: Vec<(BlockState, BlockState, Reaction)>,
        /// Blocks reactions made, by where.
        pub placed: HashMap<IVec3, BlockState>,
    }

    impl CellView for Grid {
        fn cell(&self, pos: IVec3) -> Option<Cell> {
            if self.unloaded.contains(&pos) {
                return None;
            }
            Some(self.cells.get(&pos).copied().unwrap_or(Cell::Closed))
        }

        fn reaction(&self, a: BlockState, b: BlockState) -> Option<Reaction> {
            self.reactions
                .iter()
                .find(|&&(x, y, _)| (x, y) == (a, b) || (y, x) == (a, b))
                .map(|&(_, _, reaction)| reaction)
        }
    }

    impl Cells for Grid {
        fn set(&mut self, pos: IVec3, cell: Cell) {
            assert!(
                !self.unloaded.contains(&pos),
                "set {pos}, which isn't loaded"
            );
            assert_ne!(
                self.cell(pos),
                Some(Cell::Closed),
                "set {pos}, which is closed"
            );
            if let Cell::Fluid(_, amount, room) = cell {
                assert!((1..=room).contains(&amount), "{amount} at {pos}");
            }
            self.cells.insert(pos, cell);
        }

        fn place(&mut self, pos: IVec3, block: BlockState) {
            assert!(
                matches!(self.cell(pos), Some(Cell::Open(_))),
                "placed {pos}, which isn't open"
            );
            self.cells.insert(pos, Cell::Closed);
            self.placed.insert(pos, block);
        }
    }

    impl Grid {
        /// Opens every cell in the box from `min` to `max`, both included.
        pub fn open(&mut self, min: IVec3, max: IVec3) {
            for x in min.x..=max.x {
                for y in min.y..=max.y {
                    for z in min.z..=max.z {
                        self.cells.insert(IVec3::new(x, y, z), Cell::OPEN);
                    }
                }
            }
        }

        pub fn total(&self, kind: BlockState) -> u64 {
            self.cells
                .values()
                .map(|cell| match cell {
                    Cell::Fluid(k, amount, _) if *k == kind => *amount as u64,
                    _ => 0,
                })
                .sum()
        }

        pub fn amount(&self, pos: IVec3) -> u16 {
            match self.cells.get(&pos) {
                Some(Cell::Fluid(_, amount, _)) => *amount,
                _ => 0,
            }
        }
    }

    pub fn fluids(state: BlockState) -> Option<&'static Fluid> {
        static WATER_FLOW: std::sync::LazyLock<Fluid> = std::sync::LazyLock::new(water);
        static LAVA_FLOW: std::sync::LazyLock<Fluid> = std::sync::LazyLock::new(lava);
        match state {
            WATER => Some(&WATER_FLOW),
            LAVA => Some(&LAVA_FLOW),
            _ => None,
        }
    }

    /// Pours `amount` at `pos` and wakes it.
    fn pour(grid: &mut Grid, sim: &mut Simulation, pos: IVec3, kind: BlockState, amount: u16) {
        grid.set(pos, Cell::Fluid(kind, amount, FULL_FLUID));
        sim.wake_around(grid, pos);
    }

    /// Ticks until nothing's active, checking that each fluid's total never
    /// changes. Returns how many ticks it took. Fails if it doesn't settle
    /// within `limit`.
    fn settle(grid: &mut Grid, sim: &mut Simulation, limit: usize) -> usize {
        let totals = [WATER, LAVA].map(|kind| grid.total(kind));
        for ticks in 0..limit {
            if sim.active() == 0 {
                return ticks;
            }
            sim.tick(grid, fluids, 0.1, usize::MAX);
            assert_eq!([WATER, LAVA].map(|kind| grid.total(kind)), totals);
        }
        let cells: Vec<_> = sim
            .active_cells()
            .into_iter()
            .map(|p| (p, grid.cell(p)))
            .collect();
        panic!(
            "still {} active after {limit} ticks: {cells:?}",
            sim.active()
        );
    }

    /// Fluid falls to the floor, a cell a step, and keeps all of itself.
    #[test]
    fn fluid_falls_to_the_floor() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(0, 5, 0));
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::new(0, 5, 0), WATER, 700);
        sim.tick(&mut grid, fluids, 0.1, usize::MAX);
        assert_eq!(grid.amount(IVec3::new(0, 4, 0)), 700, "one cell in a step");
        assert_eq!(grid.cell(IVec3::new(0, 5, 0)), Some(Cell::OPEN));
        settle(&mut grid, &mut sim, 100);
        assert_eq!(grid.amount(IVec3::ZERO), 700);
        assert_eq!(grid.total(WATER), 700);
    }

    /// A cell falls at most `fall` a step.
    #[test]
    fn falling_is_limited_per_step() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(0, 1, 0));
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::Y, LAVA, FULL_FLUID);
        sim.tick(&mut grid, fluids, 0.5, usize::MAX);
        assert_eq!(grid.amount(IVec3::ZERO), 500);
        assert_eq!(grid.amount(IVec3::Y), 500);
    }

    /// A full block on a wide floor spreads out until it's thinner than a
    /// film, and then stops, with every drop still there.
    #[test]
    fn a_puddle_spreads_thin_and_stops() {
        let mut grid = Grid::default();
        grid.open(IVec3::new(-20, 0, -20), IVec3::new(20, 0, 20));
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::ZERO, WATER, FULL_FLUID);
        settle(&mut grid, &mut sim, 500);
        let wet: Vec<u16> = grid
            .cells
            .values()
            .filter_map(|cell| match cell {
                Cell::Fluid(_, amount, _) => Some(*amount),
                _ => None,
            })
            .collect();
        assert!(wet.len() >= 8, "spread over {} cells", wet.len());
        assert!(wet.iter().all(|&a| a < 2 * water().film), "{wet:?}");
        assert_eq!(grid.total(WATER), FULL_FLUID as u64);
    }

    /// A film thinner than `film` stays put on dry ground, but still runs
    /// off an edge.
    #[test]
    fn thin_films_stay_unless_theres_an_edge() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(2, 0, 0));
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::new(1, 0, 0), WATER, 40);
        settle(&mut grid, &mut sim, 10);
        assert_eq!(grid.amount(IVec3::new(1, 0, 0)), 40, "too thin to spread");

        // Open a drop beside it.
        grid.open(IVec3::new(3, -1, 0), IVec3::new(3, 0, 0));
        grid.cells.insert(IVec3::new(2, -1, 0), Cell::OPEN);
        sim.wake_around(&grid, IVec3::new(1, 0, 0));
        settle(&mut grid, &mut sim, 50);
        assert_eq!(grid.amount(IVec3::new(1, 0, 0)), 0, "it ran off the edge");
        assert_eq!(grid.total(WATER), 40);
    }

    /// A film too thin to spread at a ledge runs off it once room opens
    /// diagonally below it: digging out under the edge wakes it.
    #[test]
    fn films_run_off_a_ledge_dug_out_later() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::X);
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::ZERO, LAVA, 200);
        settle(&mut grid, &mut sim, 50);
        assert_eq!(grid.amount(IVec3::ZERO), 200, "too thin to spread");

        let hole = IVec3::new(1, -1, 0);
        grid.cells.insert(hole, Cell::OPEN);
        sim.wake_around(&grid, hole);
        settle(&mut grid, &mut sim, 500);
        assert_eq!(grid.amount(hole), 200, "it all ran into the hole");
    }

    /// A step shows only once it's done: until then the world is as it
    /// was. If something changes a cell the step changes before it's done,
    /// or it unloads, the step is dropped and done again, so the change
    /// isn't overwritten and no fluid is made or lost.
    #[test]
    fn steps_show_whole_and_start_over_when_the_world_changes() {
        for unload in [false, true] {
            let mut grid = Grid::default();
            grid.open(IVec3::ZERO, IVec3::new(9, 1, 0));
            let mut sim = Simulation::default();
            for x in 0..10 {
                pour(&mut grid, &mut sim, IVec3::new(x, 1, 0), WATER, FULL_FLUID);
            }
            let before = grid.cells.clone();
            // Ticks of a hundredth of a second: the first step starts and
            // is under way, two fifths done.
            for _ in 0..6 {
                sim.tick(&mut grid, fluids, 0.01, usize::MAX);
            }
            assert!(grid.cells == before, "nothing shows mid-step");
            // Under a falling cell, the step's target changes.
            let under = IVec3::new(3, 0, 0);
            if unload {
                grid.unloaded.insert(under);
            } else {
                grid.cells.insert(under, Cell::Closed);
            }
            sim.wake_around(&grid, under);
            for _ in 0..200 {
                sim.tick(&mut grid, fluids, 0.01, usize::MAX);
            }
            // (The test grid fails if flow writes over the closed cell.)
            assert_eq!(grid.total(WATER), 10 * FULL_FLUID as u64);
        }
    }

    /// Fluid running off an edge doesn't pass through a block put on the
    /// edge while the step was under way.
    #[test]
    fn fluid_doesnt_run_through_a_new_block_on_the_edge() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::X);
        let below = IVec3::new(1, -1, 0);
        grid.cells.insert(below, Cell::OPEN);
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::ZERO, WATER, 400);
        // A second cell, on its own, that steps after it.
        grid.cells.insert(IVec3::new(5, 0, 0), Cell::OPEN);
        pour(&mut grid, &mut sim, IVec3::new(5, 0, 0), WATER, 400);
        // A visit a tick: both fall, then the first plans running off its
        // edge. The step isn't done until the second has planned too.
        let mut visits = 0;
        while visits < 3 {
            visits += sim.tick(&mut grid, fluids, 0.01, 1).stepped;
        }
        assert_eq!(grid.amount(below), 0, "not done yet");
        grid.cells.insert(IVec3::X, Cell::Closed);
        for _ in 0..100 {
            sim.tick(&mut grid, fluids, 0.01, usize::MAX);
        }
        assert_eq!(grid.amount(below), 0, "it went through the block");
        assert_eq!(grid.amount(IVec3::ZERO), 400);
    }

    /// Fluid falls at most one cell a step: what fell into a cell this
    /// step doesn't fall on again at its end. A stack gives sideways off
    /// its top, so the full cell under what fell stays full.
    #[test]
    fn fluid_falls_one_cell_a_step() {
        let mut grid = Grid::default();
        // Lava 1000 at A falls into B (400) below it, over C (1000, on the
        // floor); B and C are one stack, which flows into the open cells
        // beside it, and D beside B flows into that.
        let (a, b, c, d) = (
            IVec3::new(0, 2, 0),
            IVec3::Y,
            IVec3::ZERO,
            IVec3::new(-1, 1, 0),
        );
        for pos in [a, b, c, d, IVec3::X, IVec3::new(1, 1, 0)] {
            grid.cells.insert(pos, Cell::OPEN);
        }
        let mut sim = Simulation::default();
        for (pos, amount) in [(a, 1000), (b, 400), (c, 1000), (d, 1000)] {
            pour(&mut grid, &mut sim, pos, LAVA, amount);
        }
        sim.tick(&mut grid, fluids, 0.5, usize::MAX);
        assert_eq!(grid.amount(a), 500, "half fell");
        assert_eq!(grid.amount(c), 1000, "the stack gave off its top");
        assert!(grid.amount(b) < 1000, "B gave some sideways");
        assert_eq!(grid.total(LAVA), 3400);
    }

    /// At least a quarter of what's above a lip goes over it in a step,
    /// into the cell past the lip, from which it falls; however thin, it
    /// all runs off in the end.
    #[test]
    fn fluid_runs_over_an_edge() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::X);
        grid.cells.insert(IVec3::new(1, -1, 0), Cell::OPEN);
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::ZERO, LAVA, 400);
        sim.tick(&mut grid, fluids, 0.25, usize::MAX);
        assert!(grid.amount(IVec3::ZERO) <= 300, "a quarter went over");
        assert_eq!(grid.amount(IVec3::ZERO) + grid.amount(IVec3::X), 400);
        settle(&mut grid, &mut sim, 500);
        assert_eq!(grid.amount(IVec3::new(1, -1, 0)), 400, "it all fell");
    }

    /// Cells less than a ripple apart are level, so they don't flow; further
    /// apart, they even out.
    #[test]
    fn ripples_dont_flow() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(1, 0, 0));
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::ZERO, WATER, 501);
        pour(&mut grid, &mut sim, IVec3::X, WATER, 500);
        settle(&mut grid, &mut sim, 10);
        assert_eq!(grid.amount(IVec3::ZERO), 501);

        grid.set(IVec3::ZERO, Cell::Fluid(WATER, 530, FULL_FLUID));
        sim.wake_around(&grid, IVec3::ZERO);
        settle(&mut grid, &mut sim, 100);
        let (a, b) = (grid.amount(IVec3::ZERO), grid.amount(IVec3::X));
        assert_eq!(a + b, 1030);
        assert!(a.abs_diff(b) < water().ripple, "{a} {b}");
    }

    /// A long channel, half deep and half shallow, levels off flat: less
    /// than a drawn height from end to end, not a slope of a ripple a cell.
    #[test]
    fn a_long_channel_levels_off_flat() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(39, 0, 0));
        let mut sim = Simulation::default();
        for x in 0..40 {
            let amount = if x < 20 { 900 } else { 100 };
            pour(&mut grid, &mut sim, IVec3::new(x, 0, 0), WATER, amount);
        }
        settle(&mut grid, &mut sim, 20_000);
        let row: Vec<u16> = (0..40).map(|x| grid.amount(IVec3::new(x, 0, 0))).collect();
        let (low, high) = (row.iter().min().unwrap(), row.iter().max().unwrap());
        assert!(high - low < FULL_FLUID / 16, "{row:?}");
    }

    /// Random scenes of open and closed cells with water and lava poured
    /// in, at random tick lengths and budgets: no fluid is ever made or
    /// lost, every scene settles, and once settled, waking everything moves
    /// nothing.
    #[test]
    fn random_scenes_keep_their_fluid_and_settle() {
        let mut seed = 0x0DEF_A41A_u64;
        let mut random =
            move |below: u32| (defaria_core::perlin::splitmix64(&mut seed) % below as u64) as u32;
        for _ in 0..300 {
            let mut grid = Grid::default();
            for x in 0..8 {
                for y in 0..6 {
                    for z in 0..8 {
                        // Some cells with room for only part of a
                        // block, as a slab or a tuft leaves.
                        let cell = match random(12) {
                            0..3 => continue,
                            3 => Cell::Open(500),
                            4 => Cell::Open(900),
                            _ => Cell::OPEN,
                        };
                        grid.cells.insert(IVec3::new(x, y, z), cell);
                    }
                }
            }
            let mut open: Vec<IVec3> = grid.cells.keys().copied().collect();
            open.sort_by_key(|p| (p.x, p.y, p.z));
            let mut sim = Simulation::default();
            for _ in 0..random(12) + 1 {
                let pos = open[random(open.len() as u32) as usize];
                let kind = if random(3) == 0 { LAVA } else { WATER };
                if grid.cell(pos) == Some(Cell::OPEN) {
                    let amount = random(FULL_FLUID as u32) as u16 + 1;
                    pour(&mut grid, &mut sim, pos, kind, amount);
                }
            }
            let totals = [WATER, LAVA].map(|kind| grid.total(kind));
            let seconds = [0.004, 1.0 / 60.0, 0.05, 0.25][random(4) as usize];
            let budget = [1, 7, 50, usize::MAX][random(4) as usize];
            let mut ticks = 0;
            while sim.active() > 0 {
                sim.tick(&mut grid, fluids, seconds, budget);
                assert_eq!([WATER, LAVA].map(|kind| grid.total(kind)), totals);
                ticks += 1;
                assert!(ticks < 1_000_000, "never settled");
            }
            let before = grid.cells.clone();
            for &pos in &open {
                sim.wake(&grid, pos);
            }
            for _ in 0..40 {
                sim.tick(&mut grid, fluids, 0.25, usize::MAX);
            }
            if grid.cells != before {
                let mut moved: Vec<_> = grid
                    .cells
                    .iter()
                    .filter(|(p, c)| before.get(*p) != Some(*c))
                    .map(|(p, c)| (*p, before.get(p).copied(), *c))
                    .collect();
                moved.sort_by_key(|m| (m.0.y, m.0.x, m.0.z));
                let mut fluid: Vec<_> = before
                    .iter()
                    .filter(|(_, c)| matches!(c, Cell::Fluid(..)))
                    .map(|(p, c)| (*p, *c))
                    .collect();
                fluid.sort_by_key(|m| (m.0.y, m.0.x, m.0.z));
                panic!("settled, but moved when woken: {moved:?}\nfluid before: {fluid:?}");
            }
        }
    }

    /// A full stack with a slab (room for half a block) above it, beside
    /// higher water: the slab is a stack of its own, so the water fills it
    /// through its own opening, not up through the full stack under it,
    /// and settles.
    #[test]
    fn a_slab_over_a_full_stack_fills_from_beside_it() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(1, 1, 0));
        grid.cells.insert(IVec3::new(1, 1, 0), Cell::Open(500));
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::new(0, 0, 0), WATER, 1000);
        pour(&mut grid, &mut sim, IVec3::new(1, 0, 0), WATER, 1000);
        pour(&mut grid, &mut sim, IVec3::new(0, 1, 0), WATER, 400);
        settle(&mut grid, &mut sim, 10_000);
        // 400 stands below the slab's top half, which stays dry, and the
        // full cell under the slab takes none of it.
        assert_eq!(grid.amount(IVec3::new(0, 1, 0)), 400);
        assert_eq!(grid.amount(IVec3::new(1, 0, 0)), FULL_FLUID);
        assert_eq!(grid.amount(IVec3::new(1, 1, 0)), 0);
    }

    /// Working out a stack's links counts toward the budget by the cells
    /// it looks at, so a tick on a budget of one visit reports more.
    #[test]
    fn planning_counts_toward_the_budget() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(2, 3, 0));
        flood(&mut grid, IVec3::ZERO, IVec3::new(0, 3, 0));
        let mut sim = Simulation::default();
        sim.wake(&grid, IVec3::new(0, 3, 0));
        // Its one cell falls (or not) in the first visit, and plans the
        // stack's links in the second.
        let mut most = 0;
        for _ in 0..4 {
            most = most.max(sim.tick(&mut grid, fluids, 0.05, 1).stepped);
        }
        assert!(most > 1, "{most}");
    }

    /// A fluid's `speed` far above what its `rate` keeps stable is capped:
    /// a pond opened into a channel still settles, keeping all of itself.
    #[test]
    fn too_great_a_speed_is_capped() {
        static FAST: std::sync::LazyLock<Fluid> = std::sync::LazyLock::new(|| Fluid {
            speed: 1000.0,
            ..water()
        });
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(7, 3, 7));
        flood(&mut grid, IVec3::ZERO, IVec3::new(7, 2, 7));
        grid.open(IVec3::new(8, 0, 3), IVec3::new(23, 3, 4));
        let mut sim = Simulation::default();
        let cells: Vec<IVec3> = grid.cells.keys().copied().collect();
        for pos in cells {
            sim.wake(&grid, pos);
        }
        let total = grid.total(WATER);
        for ticks in 0.. {
            if sim.active() == 0 {
                break;
            }
            sim.tick(&mut grid, |_| Some(&*FAST), 0.05, usize::MAX);
            assert_eq!(grid.total(WATER), total);
            assert!(ticks < 4000, "never settled");
        }
        let (pond, end) = (
            grid.amount(IVec3::new(2, 0, 2)),
            grid.amount(IVec3::new(23, 0, 3)),
        );
        assert!(pond == FULL_FLUID && end == FULL_FLUID, "{pond} {end}");
    }

    /// Friction slows flow down and calms it: with more, a pond fills a
    /// channel slower, and sloshes less as it drains.
    #[test]
    fn friction_slows_and_calms_flow() {
        let run = |friction: f32| {
            let fluid = Fluid {
                friction,
                ..water()
            };
            let mut grid = Grid::default();
            grid.open(IVec3::ZERO, IVec3::new(11, 3, 11));
            flood(&mut grid, IVec3::ZERO, IVec3::new(11, 2, 11));
            grid.open(IVec3::new(12, 0, 5), IVec3::new(41, 3, 6));
            let mut sim = Simulation::default();
            let cells: Vec<IVec3> = grid.cells.keys().copied().collect();
            for pos in cells {
                sim.wake(&grid, pos);
            }
            // How often a pond voxel's drawn height rises, and how much has
            // reached the channel after two seconds.
            let pond: Vec<IVec3> = (0..12)
                .flat_map(|x| (0..12).flat_map(move |z| (0..3).map(move |y| IVec3::new(x, y, z))))
                .collect();
            let mut last: Vec<u16> = pond.iter().map(|&p| fluid_step(grid.amount(p))).collect();
            let mut rises = 0;
            let mut channel = 0.0;
            for tick in 0..640 {
                sim.tick(&mut grid, |_| Some(&fluid), 1.0 / 64.0, usize::MAX);
                let now: Vec<u16> = pond.iter().map(|&p| fluid_step(grid.amount(p))).collect();
                rises += now.iter().zip(&last).filter(|(a, b)| a > b).count();
                last = now;
                if tick == 127 {
                    channel = blocks_in(&grid, IVec3::new(12, 0, 5), IVec3::new(41, 3, 6));
                }
            }
            (channel, rises)
        };
        let (fast, sloshy) = run(0.3);
        let (slow, calm) = run(2.0);
        assert!(slow < fast, "{slow} against {fast} blocks in the channel");
        assert!(calm < sloshy, "{calm} against {sloshy} rises");
    }

    /// A stack giving through several links at once gives each its share
    /// of what it has: a column in a cross of shallow water, too short to
    /// give all four what they'd take, fills them evenly.
    #[test]
    fn a_stack_shares_what_it_has_between_its_links() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(0, 3, 0));
        flood(&mut grid, IVec3::ZERO, IVec3::new(0, 3, 0));
        let arms = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
        let mut sim = Simulation::default();
        for arm in arms {
            grid.open(arm, arm + IVec3::new(0, 3, 0));
            pour(&mut grid, &mut sim, arm, WATER, 100);
        }
        sim.wake(&grid, IVec3::new(0, 3, 0));
        sim.tick(&mut grid, fluids, 0.05, usize::MAX);
        let got: Vec<f32> = arms
            .iter()
            .map(|&arm| blocks_in(&grid, arm, arm + IVec3::new(0, 3, 0)))
            .collect();
        assert!(got[0] > 0.2, "{got:?}");
        assert!(got.iter().all(|&g| (g - got[0]).abs() < 0.003), "{got:?}");
    }

    /// A slab full of water on a full stack is a stack of its own: it
    /// levels with the water beside it through its own opening, and the
    /// full cell under it stays full.
    #[test]
    fn a_full_slab_on_a_stack_levels_through_its_own_opening() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(1, 1, 0));
        grid.set(IVec3::ZERO, Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID));
        grid.cells.insert(IVec3::Y, Cell::Fluid(WATER, 500, 500));
        grid.set(IVec3::X, Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID));
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::new(1, 1, 0), WATER, 300);
        sim.wake_around(&grid, IVec3::Y);
        settle(&mut grid, &mut sim, 2000);
        assert_eq!(
            grid.amount(IVec3::ZERO),
            FULL_FLUID,
            "the full cell stays full"
        );
        // Level: the slab's 500 under its water, beside water standing as
        // high, and between them 800 to share: 150 and 650.
        let (slab, beside) = (
            grid.amount(IVec3::Y) as i32,
            grid.amount(IVec3::new(1, 1, 0)) as i32,
        );
        assert!(
            (slab + 500 - beside).abs() <= 4,
            "{slab} in the slab, {beside} beside it"
        );
        assert_eq!(slab + beside, 800);
    }

    /// Water in a full column doesn't rise through a slab capping a pit
    /// it fills: the slab is a stack of its own, over the full one, and
    /// its solid half is between them.
    #[test]
    fn water_doesnt_rise_through_a_slab_capping_a_pit() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(0, 3, 0));
        flood(&mut grid, IVec3::ZERO, IVec3::new(0, 3, 0));
        grid.open(IVec3::new(1, 0, 0), IVec3::new(2, 0, 0));
        let slab = IVec3::new(2, 1, 0);
        grid.cells.insert(slab, Cell::Open(500));
        grid.cells.insert(IVec3::new(2, 2, 0), Cell::OPEN);
        let mut sim = Simulation::default();
        sim.wake(&grid, IVec3::new(0, 3, 0));
        sim.wake(&grid, IVec3::ZERO);
        for _ in 0..400 {
            sim.tick(&mut grid, fluids, 1.0 / 64.0, usize::MAX);
            assert_eq!(grid.amount(slab), 0, "rose through the slab");
        }
        assert_eq!(grid.amount(IVec3::new(2, 0, 0)), FULL_FLUID);
    }

    /// Half a bucket poured on the shore beside a pond full to the brim,
    /// level with the ground, runs into the pond: the rule that keeps an
    /// overshooting hole off the shore doesn't stop water joining its own.
    #[test]
    fn water_poured_beside_a_brimful_pond_runs_into_it() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(7, 2, 7));
        flood(&mut grid, IVec3::ZERO, IVec3::new(7, 0, 7));
        grid.open(IVec3::new(8, 1, 0), IVec3::new(12, 2, 7));
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::new(8, 1, 4), WATER, 500);
        settle(&mut grid, &mut sim, 4000);
        let shore = blocks_in(&grid, IVec3::new(8, 1, 0), IVec3::new(12, 2, 7));
        assert!(shore < 0.1, "{shore} blocks stand on the shore");
    }

    /// A puddle on a ledge beside a full column, its top level with the
    /// ledge, runs onto the column.
    #[test]
    fn a_puddle_on_a_ledge_runs_onto_the_water_beside_it() {
        let mut grid = Grid::default();
        grid.open(IVec3::new(-1, 0, 0), IVec3::new(-1, 1, 0));
        grid.cells.insert(IVec3::Y, Cell::OPEN);
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::new(-1, 0, 0), WATER, FULL_FLUID);
        pour(&mut grid, &mut sim, IVec3::Y, WATER, 500);
        settle(&mut grid, &mut sim, 4000);
        assert!(grid.amount(IVec3::Y) < 400, "{}", grid.amount(IVec3::Y));
    }

    /// A bucket poured on a flat floor spreads into a puddle with no dry
    /// hole where it was poured: what rushes out of the middle at first
    /// comes back into it, though it's thinner than a film.
    #[test]
    fn a_bucket_on_a_flat_floor_leaves_no_dry_hole() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(16, 1, 16));
        let mut sim = Simulation::default();
        let middle = IVec3::new(8, 0, 8);
        pour(&mut grid, &mut sim, middle, WATER, FULL_FLUID);
        settle(&mut grid, &mut sim, 4000);
        let beside: Vec<u16> = SIDES
            .iter()
            .map(|&side| grid.amount(middle + side))
            .collect();
        assert!(beside.iter().all(|&amount| amount > 0), "{beside:?}");
        assert!(
            grid.amount(middle) > 0,
            "dry in the middle, {beside:?} beside"
        );
    }

    /// A dry cell becomes surrounded when the fluid under one of its sides
    /// turns to stone, so that side's fluid now lies on the ground: the
    /// film on its other side, one layer up and two steps from the change,
    /// is woken and fills it.
    #[test]
    fn a_dry_cell_surrounded_from_below_fills() {
        let mut grid = reacting();
        let (s, d, n, under_n) = (
            IVec3::new(0, 1, 0),
            IVec3::new(1, 1, 0),
            IVec3::new(1, 1, 1),
            IVec3::new(1, 0, 1),
        );
        grid.cells.insert(s, Cell::Fluid(LAVA, 200, FULL_FLUID));
        grid.cells.insert(d, Cell::OPEN);
        grid.cells.insert(n, Cell::Fluid(LAVA, 50, FULL_FLUID));
        grid.cells
            .insert(under_n, Cell::Fluid(LAVA, FULL_FLUID, FULL_FLUID));
        let mut sim = Simulation::default();
        for pos in [s, n, under_n] {
            sim.wake_around(&grid, pos);
        }
        react(&mut grid, &mut sim, 4000);
        // Water beside the lava under N turns it to stone.
        let water = IVec3::new(1, 0, 2);
        grid.cells
            .insert(water, Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID));
        sim.wake_around(&grid, water);
        react(&mut grid, &mut sim, 4000);
        assert_eq!(grid.placed.get(&under_n), Some(&STONE));
        assert!(
            grid.amount(d) > 0,
            "{:?} {:?} {:?}",
            grid.cell(s),
            grid.cell(d),
            grid.cell(n)
        );
    }

    /// A bucket poured near the edge of the top step of a staircase runs
    /// down it, step by step: a film on a step reaches the step's edge and
    /// runs off, rather than stopping a cell short as a puddle.
    #[test]
    fn a_bucket_runs_down_a_staircase() {
        let mut grid = Grid::default();
        // Steps four wide, a block high each, down in +x: floors at y 3,
        // 2, 1 and 0.
        for step in 0..4 {
            let x = step * 4;
            grid.open(IVec3::new(x, 3 - step, 0), IVec3::new(x + 3, 5, 2));
        }
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::new(2, 3, 1), WATER, FULL_FLUID);
        settle(&mut grid, &mut sim, 8000);
        let lowest = blocks_in(&grid, IVec3::new(12, 0, 0), IVec3::new(15, 0, 2));
        assert!(lowest > 0.5, "{lowest} blocks reached the bottom step");
    }

    /// A film beside a dry slab, too thin to spread onto it, fills
    /// it once a puddle too low to reach over the slab lies on the slab's
    /// other side (two cells from the film, in line or diagonally): the
    /// puddle arriving wakes the film.
    #[test]
    fn a_puddle_two_cells_away_wakes_a_film() {
        for far in [IVec3::new(2, 0, 0), IVec3::new(1, 0, 1)] {
            let mut grid = Grid::default();
            let (film, slab) = (IVec3::ZERO, IVec3::X);
            grid.cells.insert(film, Cell::OPEN);
            grid.cells.insert(slab, Cell::Open(500));
            grid.cells.insert(far, Cell::OPEN);
            let mut sim = Simulation::default();
            pour(&mut grid, &mut sim, film, WATER, 550);
            settle(&mut grid, &mut sim, 1000);
            assert_eq!(grid.amount(slab), 0, "a film alone stays off the slab");
            pour(&mut grid, &mut sim, far, WATER, 100);
            settle(&mut grid, &mut sim, 1000);
            assert!(grid.amount(slab) > 0, "{far}: the slab stayed dry");
        }
    }

    /// An opening is only as deep as the cells open in full in both
    /// columns: a slab or another fluid above its bottom cell ends it, as a
    /// block there does, so the flow from rest is the same.
    #[test]
    fn an_opening_ends_under_a_slab_or_another_fluid() {
        let first_flow = |cap: Cell| {
            let mut grid = Grid::default();
            grid.open(IVec3::ZERO, IVec3::new(1, 3, 0));
            flood(&mut grid, IVec3::ZERO, IVec3::new(0, 3, 0));
            grid.cells.insert(IVec3::new(1, 1, 0), cap);
            let mut plan = stack::Plan::default();
            let s = plan.stack(&grid, WATER, IVec3::ZERO).unwrap();
            plan.plan_stack(
                &grid,
                WATER,
                fluids(WATER).unwrap(),
                &stack::Links::new(),
                s,
            );
            let (flows, _) = plan.flows();
            flows.iter().find(|p| p.key.y == 0).map(|p| p.flow).unwrap()
        };
        let closed = first_flow(Cell::Closed);
        assert_eq!(first_flow(Cell::Open(500)), closed, "under a slab");
        assert_eq!(
            first_flow(Cell::Fluid(LAVA, FULL_FLUID, FULL_FLUID)),
            closed,
            "under lava"
        );
    }

    /// A full stack under a full slab of its own fluid is a stack of
    /// its own, whichever cell is asked about first.
    #[test]
    fn a_slab_on_a_full_stack_is_its_own_stack() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(0, 2, 0));
        grid.cells
            .insert(IVec3::ZERO, Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID));
        grid.cells.insert(IVec3::Y, Cell::Fluid(WATER, 500, 500));
        let mut plan = stack::Plan::default();
        let lower = plan.stack(&grid, WATER, IVec3::ZERO);
        let slab = plan.stack(&grid, WATER, IVec3::Y);
        assert!(lower.is_some() && slab.is_some());
        assert_ne!(lower, slab);
    }

    /// In random scenes, mid-flow and settled, waking only the cells
    /// `might_move` says (one plan a fluid, as loading a chunk does) steps
    /// exactly as waking every cell does.
    #[test]
    fn might_move_wakes_all_that_moves() {
        let mut seed = 0x5EED_u64;
        let mut random =
            move |below: u32| (defaria_core::perlin::splitmix64(&mut seed) % below as u64) as u32;
        for scene in 0..400 {
            let mut grid = Grid::default();
            for x in 0..8 {
                for y in 0..5 {
                    for z in 0..8 {
                        let cell = match random(12) {
                            0..3 => continue,
                            3 => Cell::Open(500),
                            4 => Cell::Open(900),
                            _ => Cell::OPEN,
                        };
                        grid.cells.insert(IVec3::new(x, y, z), cell);
                    }
                }
            }
            let mut open: Vec<IVec3> = grid.cells.keys().copied().collect();
            open.sort_by_key(|p| (p.x, p.y, p.z));
            let mut sim = Simulation::default();
            for _ in 0..random(20) + 1 {
                let pos = open[random(open.len() as u32) as usize];
                let kind = if random(4) == 0 { LAVA } else { WATER };
                if grid.cell(pos) == Some(Cell::OPEN) {
                    let amount = random(FULL_FLUID as u32) as u16 + 1;
                    pour(&mut grid, &mut sim, pos, kind, amount);
                }
            }
            let ticks = [0, 3, 20, 100, 100_000][random(5) as usize];
            for _ in 0..ticks {
                if sim.active() == 0 {
                    break;
                }
                sim.tick(&mut grid, fluids, 0.05, usize::MAX);
            }
            // Wake only what might_move says, as loading the chunk would,
            // let it settle, then wake everything: nothing may move.
            let mut some = Simulation::default();
            let mut plans: HashMap<BlockState, stack::Plan> = HashMap::default();
            for &pos in &open {
                if let Some(Cell::Fluid(kind, ..)) = grid.cell(pos)
                    && might_move(
                        &grid,
                        fluids(kind).unwrap(),
                        pos,
                        plans.entry(kind).or_default(),
                    )
                {
                    some.wake(&grid, pos);
                }
            }
            let mut n = 0;
            while some.active() > 0 {
                some.tick(&mut grid, fluids, 0.05, usize::MAX);
                n += 1;
                assert!(n < 1_000_000);
            }
            let before = grid.cells.clone();
            for &pos in &open {
                some.wake(&grid, pos);
            }
            for _ in 0..40 {
                some.tick(&mut grid, fluids, 0.25, usize::MAX);
            }
            if grid.cells != before {
                let moved: Vec<_> = grid
                    .cells
                    .iter()
                    .filter(|(p, c)| before.get(*p) != Some(*c))
                    .map(|(p, c)| (*p, before.get(p).copied(), *c))
                    .collect();
                panic!(
                    "scene {scene} after {ticks} ticks: woken by might_move, settled, but moved when all woken: {moved:?}"
                );
            }
        }
    }

    /// A bucket poured on a pool of another fluid that doesn't
    /// react with it leaves no dry hole either: water lying on lava lies
    /// on the ground.
    #[test]
    fn a_bucket_on_another_fluid_leaves_no_dry_hole() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(16, 2, 16));
        for x in 0..=16 {
            for z in 0..=16 {
                grid.cells.insert(
                    IVec3::new(x, 0, z),
                    Cell::Fluid(LAVA, FULL_FLUID, FULL_FLUID),
                );
            }
        }
        let mut sim = Simulation::default();
        let middle = IVec3::new(8, 1, 8);
        pour(&mut grid, &mut sim, middle, WATER, FULL_FLUID);
        settle(&mut grid, &mut sim, 4000);
        let beside: Vec<u16> = SIDES
            .iter()
            .map(|&side| grid.amount(middle + side))
            .collect();
        assert!(beside.iter().all(|&amount| amount > 0), "{beside:?}");
        assert!(
            grid.amount(middle) > 0,
            "dry in the middle, {beside:?} beside"
        );
    }

    /// Breaking a block on a pond's shore, at the water, in the middle of a
    /// side or at a corner: the pond rushes into the hole and overshoots,
    /// but the hole drains back into the pond rather than spilling onto
    /// the shore around it, the cells right beside the hole included.
    #[test]
    fn water_rushing_into_a_hole_on_the_shore_stays_off_the_shore() {
        for depth in [1, 2, 4] {
            for (x, z, below) in [(8, 4, 0), (8, 7, 0), (8, 4, 1), (8, 0, 1)] {
                // A pond 8×8, `depth` deep and full, in ground whose top is
                // level with it, open above all around; a shore block at
                // the water, or one below it, is broken.
                let top = depth - 1;
                let mut grid = Grid::default();
                grid.open(IVec3::ZERO, IVec3::new(7, depth + 1, 7));
                flood(&mut grid, IVec3::ZERO, IVec3::new(7, top, 7));
                grid.open(IVec3::new(-4, depth, -4), IVec3::new(12, depth + 1, 12));
                let hole = IVec3::new(x, top - below, z);
                if hole.y < 0 {
                    continue;
                }
                let mut sim = Simulation::default();
                grid.cells.insert(hole, Cell::OPEN);
                sim.wake_around(&grid, hole);
                let pond = |p: IVec3| (0..8).contains(&p.x) && (0..8).contains(&p.z);
                for tick in 0..640 {
                    sim.tick(&mut grid, fluids, 1.0 / 64.0, usize::MAX);
                    let shore: Vec<(IVec3, u16)> = grid
                        .cells
                        .keys()
                        .filter(|&&p| p.y >= depth && !pond(p) && p.xz() != hole.xz())
                        .map(|&p| (p, grid.amount(p)))
                        .filter(|&(_, amount)| amount > 0)
                        .collect();
                    assert!(
                        shore.is_empty(),
                        "{depth} deep, {hole}, tick {tick}: {shore:?}"
                    );
                }
                assert!(grid.amount(hole) > 900, "the hole at {hole} filled");
            }
        }
    }

    /// A slot three tall broken in a pond's side, a dry shaft dug in its
    /// shore and then opened to it, a notch around its corner, or a pit
    /// beside it: the water rushing in overshoots far higher than through a
    /// single block, and the pond's edge bulges with it, but none spills
    /// onto the shore, since it's moving water.
    #[test]
    fn water_rushing_into_a_deep_hole_by_a_pond_stays_off_the_shore() {
        let shaft = [
            IVec3::new(9, 3, 7),
            IVec3::new(9, 2, 7),
            IVec3::new(9, 1, 7),
        ];
        let slot = [
            IVec3::new(8, 3, 4),
            IVec3::new(8, 2, 4),
            IVec3::new(8, 1, 4),
        ];
        // An L-shaped notch two deep around the pond's corner, and a pit
        // dug beside it, two wide and as deep as the pond.
        let notch: Vec<IVec3> = [(7, 8), (8, 8), (8, 7)]
            .into_iter()
            .flat_map(|(x, z)| [IVec3::new(x, 3, z), IVec3::new(x, 2, z)])
            .collect();
        let pit: Vec<IVec3> = (8..10)
            .flat_map(|x| (1..6).flat_map(move |z| (0..4).map(move |y| IVec3::new(x, y, z))))
            .collect();
        for (dug, opened) in [
            (&[][..], &slot[..]),
            (&shaft[..], &[IVec3::new(8, 3, 7)][..]),
            (&[][..], &notch[..]),
            (&[][..], &pit[..]),
        ] {
            // A pond 8×8, four deep and full, in ground level with it.
            let mut grid = Grid::default();
            grid.open(IVec3::ZERO, IVec3::new(7, 5, 7));
            flood(&mut grid, IVec3::ZERO, IVec3::new(7, 3, 7));
            grid.open(IVec3::new(-4, 4, -4), IVec3::new(12, 5, 12));
            for &cell in dug {
                grid.cells.insert(cell, Cell::OPEN);
            }
            let mut sim = Simulation::default();
            for &cell in opened {
                grid.cells.insert(cell, Cell::OPEN);
                sim.wake_around(&grid, cell);
            }
            let holes: Vec<IVec2> = dug.iter().chain(opened).map(|p| p.xz()).collect();
            let pond = |p: IVec3| (0..8).contains(&p.x) && (0..8).contains(&p.z);
            for tick in 0..1280 {
                sim.tick(&mut grid, fluids, 1.0 / 64.0, usize::MAX);
                let shore: Vec<(IVec3, u16)> = grid
                    .cells
                    .keys()
                    .filter(|&&p| p.y >= 4 && !pond(p) && !holes.contains(&p.xz()))
                    .map(|&p| (p, grid.amount(p)))
                    .filter(|&(_, amount)| amount > 0)
                    .collect();
                assert!(shore.is_empty(), "{opened:?}, tick {tick}: {shore:?}");
            }
        }
    }

    /// A dead-end slot two deep cut from a full pond in one go: the water
    /// rushing in doesn't pile up past the pond's level and onto the shore
    /// beyond the slot's end, however wide the slot.
    #[test]
    fn a_dead_end_slot_cut_from_a_pond_stays_in_it() {
        for width in [1, 3, 5] {
            // A pond 21×21, five deep and full, flush with the ground.
            let mut grid = Grid::default();
            grid.open(IVec3::ZERO, IVec3::new(20, 8, 20));
            flood(&mut grid, IVec3::ZERO, IVec3::new(20, 4, 20));
            grid.open(IVec3::new(-4, 5, -4), IVec3::new(32, 8, 26));
            let z = 10 - width / 2;
            let slot: Vec<IVec3> = (21..26)
                .flat_map(|x| {
                    (z..z + width).flat_map(move |z| [IVec3::new(x, 3, z), IVec3::new(x, 4, z)])
                })
                .collect();
            let mut sim = Simulation::default();
            for &cell in &slot {
                grid.cells.insert(cell, Cell::OPEN);
            }
            for &cell in &slot {
                sim.wake_around(&grid, cell);
            }
            let cut: Vec<IVec2> = slot.iter().map(|p| p.xz()).collect();
            let pond = |p: IVec3| (0..21).contains(&p.x) && (0..21).contains(&p.z);
            for tick in 0..1280 {
                sim.tick(&mut grid, fluids, 1.0 / 64.0, usize::MAX);
                let shore: Vec<(IVec3, u16)> = grid
                    .cells
                    .keys()
                    .filter(|&&p| p.y >= 5 && !pond(p) && !cut.contains(&p.xz()))
                    .map(|&p| (p, grid.amount(p)))
                    .filter(|&(_, amount)| amount > 0)
                    .collect();
                assert!(shore.is_empty(), "{width} wide, tick {tick}: {shore:?}");
            }
        }
    }

    /// A small pit a hard stream pours into spills over its brim before
    /// it stands a couple of blocks over it, rather than building a tower
    /// of water while the stream runs.
    #[test]
    fn a_pit_a_hard_stream_pours_into_spills_rather_than_towering() {
        let mut grid = Grid::default();
        // A pit 2×2 and a block deep, in open ground.
        grid.open(IVec3::ZERO, IVec3::new(1, 0, 1));
        grid.open(IVec3::new(-6, 1, -6), IVec3::new(7, 30, 7));
        let mut sim = Simulation::default();
        let inlet = IVec3::new(0, 29, 0);
        let pit = |p: IVec3| (0..2).contains(&p.x) && (0..2).contains(&p.z);
        let mut deepest = 0;
        for _ in 0..400 {
            let has = grid.amount(inlet);
            pour(
                &mut grid,
                &mut sim,
                inlet,
                WATER,
                (has + 300).min(FULL_FLUID),
            );
            sim.tick(&mut grid, fluids, 0.05, usize::MAX);
            let spilled = grid
                .cells
                .keys()
                .any(|&p| p.y == 1 && !pit(p) && grid.amount(p) > 0);
            if spilled {
                break;
            }
            // The column farthest from the stream, above the ground.
            let far: u32 = (1..30)
                .map(|y| grid.amount(IVec3::new(1, y, 1)) as u32)
                .sum();
            deepest = deepest.max(far);
        }
        assert!(
            deepest < 2 * FULL_FLUID as u32,
            "stood {deepest} over the brim"
        );
    }

    /// A pond a stream keeps pouring into rises over its brim and
    /// overflows: the water spreading from the stream doesn't count as
    /// moving water that mustn't spill.
    #[test]
    fn a_pond_a_stream_pours_into_overflows() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(5, 2, 5));
        flood(&mut grid, IVec3::ZERO, IVec3::new(5, 0, 5));
        grid.open(IVec3::new(-4, 1, -4), IVec3::new(9, 2, 9));
        let mut sim = Simulation::default();
        let inlet = IVec3::new(0, 2, 0);
        let pond = |p: IVec3| (0..6).contains(&p.x) && (0..6).contains(&p.z);
        for _ in 0..640 {
            let has = grid.amount(inlet);
            if has < FULL_FLUID {
                pour(
                    &mut grid,
                    &mut sim,
                    inlet,
                    WATER,
                    (has + 20).min(FULL_FLUID),
                );
            }
            sim.tick(&mut grid, fluids, 1.0 / 64.0, usize::MAX);
        }
        let around: u32 = grid
            .cells
            .keys()
            .filter(|&&p| p.y == 1 && !pond(p))
            .map(|&p| grid.amount(p) as u32)
            .sum();
        assert!(around > 1000, "{around} overflowed");
    }

    /// A film beside a row of slabs over open air doesn't creep along the
    /// row: a slab's floor is above the film's, so the air under it isn't
    /// a drop the film runs off.
    #[test]
    fn a_film_beside_slabs_over_air_stays_a_puddle() {
        let mut grid = Grid::default();
        grid.open(IVec3::new(0, 1, 0), IVec3::new(29, 2, 0));
        for x in 0..30 {
            grid.cells.insert(IVec3::new(x, 1, 1), Cell::Open(500));
            grid.cells.insert(IVec3::new(x, 0, 1), Cell::OPEN);
        }
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::new(0, 1, 0), WATER, 300);
        settle(&mut grid, &mut sim, 4000);
        let wet = (0..30)
            .filter(|&x| grid.amount(IVec3::new(x, 1, 0)) > 0)
            .count();
        assert!(wet <= 8, "spread over {wet} cells");
    }

    /// A pond filled well over its brim overflows onto the ground around
    /// it: what keeps waves in doesn't keep it from rising out.
    #[test]
    fn a_pond_filled_over_its_brim_overflows() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(3, 2, 3));
        flood(&mut grid, IVec3::ZERO, IVec3::new(3, 0, 3));
        grid.open(IVec3::new(-4, 1, -4), IVec3::new(7, 2, 7));
        let mut sim = Simulation::default();
        // Four blocks more over the 16 columns: a quarter of a block over
        // the brim.
        for x in 0..4 {
            pour(&mut grid, &mut sim, IVec3::new(x, 1, 1), WATER, FULL_FLUID);
        }
        settle(&mut grid, &mut sim, 4000);
        let pond = |p: IVec3| (0..4).contains(&p.x) && (0..4).contains(&p.z);
        let around: u32 = grid
            .cells
            .keys()
            .filter(|&&p| p.y == 1 && !pond(p))
            .map(|&p| grid.amount(p) as u32)
            .sum();
        assert!(around > 500, "{around} overflowed");
    }

    /// Lava in three columns, the middle one capped by water: the lava
    /// beside it, a little higher, can't creep in, and the scene settles.
    #[test]
    fn creeps_into_a_capped_stack_settle() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(2, 1, 0));
        let mut sim = Simulation::default();
        for x in 0..3 {
            pour(&mut grid, &mut sim, IVec3::new(x, 0, 0), LAVA, 1000);
        }
        pour(&mut grid, &mut sim, IVec3::new(1, 1, 0), WATER, 1000);
        pour(&mut grid, &mut sim, IVec3::new(0, 1, 0), LAVA, 20);
        pour(&mut grid, &mut sim, IVec3::new(2, 1, 0), LAVA, 20);
        settle(&mut grid, &mut sim, 10_000);
    }

    /// A cell with room for half a block (a slab) between full ones fills
    /// from them, and the row levels off with the water in it standing as
    /// high as beside it: its amount on top of the slab's half.
    #[test]
    fn part_cells_fill_and_level_with_the_water_beside_them() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(4, 0, 0));
        let slab = IVec3::new(2, 0, 0);
        grid.cells.insert(slab, Cell::Open(500));
        let mut sim = Simulation::default();
        for x in [0, 1, 3, 4] {
            pour(&mut grid, &mut sim, IVec3::new(x, 0, 0), WATER, FULL_FLUID);
        }
        settle(&mut grid, &mut sim, 10_000);
        // 4000 over room for 4500: each stands 900 high, the slab's 400
        // on top of its 500.
        let levels: Vec<u16> = (0..5)
            .map(|x| {
                let pos = IVec3::new(x, 0, 0);
                grid.amount(pos) + if pos == slab { 500 } else { 0 }
            })
            .collect();
        let (low, high) = (levels.iter().min().unwrap(), levels.iter().max().unwrap());
        assert!(high - low < FULL_FLUID / 16, "{levels:?}");
        assert!(grid.amount(slab) > 300, "{levels:?}");
    }

    /// Fluid pushed aside goes sideways before up, further than the cells
    /// beside it: through the same fluid on its level, to the nearest cells
    /// with room, and only up with what none within reach can take. Not
    /// through another fluid, nor past a cell with room and none of it.
    #[test]
    fn pushing_aside_looks_sideways_through_the_fluid_first() {
        let full = Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID);
        let push = |cells: &[(IVec3, Cell)], amount: u16| {
            let mut grid = Grid::default();
            grid.cells.extend(cells.iter().copied());
            let (left, _) = push_aside(&mut grid, IVec3::ZERO, WATER, amount);
            (grid, left)
        };
        // Through two full cells to one with room for 800, the rest up.
        let row = [
            (IVec3::X, full),
            (IVec3::new(2, 0, 0), full),
            (IVec3::new(3, 0, 0), Cell::Fluid(WATER, 200, FULL_FLUID)),
            (IVec3::Y, Cell::OPEN),
        ];
        let (grid, left) = push(&row, 1000);
        assert_eq!(left, 0);
        assert_eq!(grid.amount(IVec3::new(3, 0, 0)), 1000);
        assert_eq!(grid.amount(IVec3::Y), 200, "only what didn't fit goes up");
        // The nearest room first: beside it, before further along.
        let mut near = row.to_vec();
        near.push((IVec3::NEG_X, Cell::OPEN));
        let (grid, _) = push(&near, 500);
        assert_eq!(grid.amount(IVec3::NEG_X), 500);
        assert_eq!(grid.amount(IVec3::new(3, 0, 0)), 200);
        // Not through lava, nor through the dry cell beyond which there's
        // room: up instead.
        for between in [Cell::Fluid(LAVA, FULL_FLUID, FULL_FLUID), Cell::Open(1)] {
            let mut blocked = row.to_vec();
            blocked[0] = (IVec3::X, between);
            let (grid, _) = push(&blocked, 1000);
            assert_eq!(grid.amount(IVec3::new(3, 0, 0)), 200, "{between:?}");
        }
    }

    /// The search sideways looks at no more than [`PUSH_REACH`] cells, so
    /// room at the far end of a long channel of full water isn't found,
    /// and the fluid goes up; nearer, it is.
    #[test]
    fn pushing_aside_sideways_is_bounded() {
        let channel = |room_at: i32| {
            let mut grid = Grid::default();
            for x in 1..room_at {
                grid.cells.insert(
                    IVec3::new(x, 0, 0),
                    Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID),
                );
            }
            grid.cells.insert(IVec3::new(room_at, 0, 0), Cell::OPEN);
            grid.cells.insert(IVec3::Y, Cell::OPEN);
            push_aside(&mut grid, IVec3::ZERO, WATER, 1000);
            (
                grid.amount(IVec3::new(room_at, 0, 0)),
                grid.amount(IVec3::Y),
            )
        };
        assert_eq!(channel(10), (1000, 0));
        // Each step along looks at three cells: past the reach.
        const { assert!(3 * 40 > PUSH_REACH) };
        assert_eq!(channel(40), (0, 1000));
    }

    /// Fluid pushed aside is shared between the sides first (those with
    /// less room first, so the rest share what they can't take), then what
    /// they can't take goes into the cell above, then into the one below,
    /// as much as each has room for; what none has room for is what's
    /// left.
    #[test]
    fn pushing_aside_goes_to_the_sides_then_up_then_down() {
        let pos = IVec3::ZERO;
        let full = Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID);
        let push = |cells: &[(IVec3, Cell)], amount: u16| {
            let mut grid = Grid::default();
            grid.cells.extend(cells.iter().copied());
            let (left, mut into) = push_aside(&mut grid, pos, WATER, amount);
            into.sort_by_key(|p| (p.x, p.y, p.z));
            (grid, left, into)
        };
        // Beside it, in a trench that isn't full, rather than on top.
        let half = Cell::Fluid(WATER, 500, FULL_FLUID);
        let (grid, left, into) = push(&[(IVec3::Y, Cell::OPEN), (IVec3::X, half)], 400);
        assert_eq!((left, into), (0, vec![IVec3::X]));
        assert_eq!(grid.amount(IVec3::X), 900);
        // Shared between the sides: the one with room for only 100 takes
        // that, the others the rest evenly; none for another fluid's.
        let cells = [
            (IVec3::Y, Cell::OPEN),
            (IVec3::X, Cell::OPEN),
            (IVec3::NEG_X, Cell::Fluid(WATER, 900, FULL_FLUID)),
            (IVec3::Z, Cell::Open(500)),
            (IVec3::NEG_Z, Cell::Fluid(LAVA, 10, FULL_FLUID)),
            (IVec3::NEG_Y, Cell::OPEN),
        ];
        let (grid, left, _) = push(&cells, 1000);
        assert_eq!(left, 0);
        assert_eq!(grid.amount(IVec3::NEG_X), 1000, "its 100");
        assert_eq!((grid.amount(IVec3::X), grid.amount(IVec3::Z)), (450, 450));
        assert_eq!(grid.amount(IVec3::NEG_Z), 10, "no other fluid's");
        assert_eq!(
            grid.amount(IVec3::Y) + grid.amount(IVec3::NEG_Y),
            0,
            "not needed"
        );
        // The sides full, as in a brim-full pond: up over the rim.
        let (grid, left, into) = push(&[(IVec3::X, full), (IVec3::Y, Cell::OPEN)], 1000);
        assert_eq!((left, into), (0, vec![IVec3::Y]));
        assert_eq!(grid.amount(IVec3::Y), 1000);
        // Up before down, with both open: back up a one-wide shaft.
        let open = [(IVec3::Y, Cell::OPEN), (IVec3::NEG_Y, Cell::OPEN)];
        let (_, left, into) = push(&open, 1000);
        assert_eq!((left, into), (0, vec![IVec3::Y]));
        // Below last, then nothing: what's left is lost.
        let (grid, left, into) = push(&[(IVec3::Y, full), (IVec3::NEG_Y, Cell::Open(300))], 1000);
        assert_eq!((left, into), (700, vec![IVec3::NEG_Y]));
        assert_eq!(grid.amount(IVec3::NEG_Y), 300);
        let (_, left, into) = push(&[(IVec3::Y, full)], 1000);
        assert_eq!((left, into.len()), (1000, 0));
    }

    /// A pond full to the brim around a slab whose half is full is
    /// settled: nothing moves when it's all woken.
    #[test]
    fn a_full_pond_around_a_full_slab_is_settled() {
        let mut grid = Grid::default();
        let mut sim = Simulation::default();
        for x in 0..5 {
            let pos = IVec3::new(x, 0, 0);
            let cell = if x == 2 {
                Cell::Fluid(WATER, 500, 500)
            } else {
                Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID)
            };
            grid.cells.insert(pos, cell);
            sim.wake(&grid, pos);
        }
        let before = grid.cells.clone();
        assert_eq!(
            settle(&mut grid, &mut sim, 10),
            1,
            "one step, moving nothing"
        );
        assert!(grid.cells == before);
    }

    /// Water poured on a slope runs down into the pit at its foot and
    /// fills it to a level surface, losing nothing on the way.
    #[test]
    fn water_runs_down_a_slope_and_fills_a_pit_level() {
        let mut grid = Grid::default();
        // A staircase down in +X, a step every two cells, into a 4×3×4 pit.
        for x in 0..8 {
            let floor = 8 - x / 2;
            grid.open(IVec3::new(x, floor, 0), IVec3::new(x, 12, 3));
        }
        grid.open(IVec3::new(8, 0, 0), IVec3::new(11, 12, 3));
        let mut sim = Simulation::default();
        for z in 0..4 {
            pour(&mut grid, &mut sim, IVec3::new(0, 9, z), WATER, FULL_FLUID);
            pour(&mut grid, &mut sim, IVec3::new(1, 9, z), WATER, FULL_FLUID);
            pour(&mut grid, &mut sim, IVec3::new(0, 8, z), WATER, FULL_FLUID);
        }
        settle(&mut grid, &mut sim, 2000);
        assert_eq!(grid.total(WATER), 12 * FULL_FLUID as u64);
        // 12 blocks over the pit's 16 cells: three quarters deep, and level:
        // less than a ripple between neighbours, so less than three across
        // the pit's four.
        let pit: Vec<u16> = (8..12)
            .flat_map(|x| (0..4).map(move |z| IVec3::new(x, 0, z)))
            .map(|pos| grid.amount(pos))
            .collect();
        let (low, high) = (pit.iter().min().unwrap(), pit.iter().max().unwrap());
        assert!(high - low < 3 * water().ripple, "{pit:?}");
        assert!(*low > 600, "{pit:?}");
        // What's left on the stairs is thin.
        for x in 0..8 {
            for y in 0..13 {
                for z in 0..4 {
                    assert!(grid.amount(IVec3::new(x, y, z)) < 2 * water().film);
                }
            }
        }
    }

    /// Fluid moves at most a cell a step, either way, so it spreads evenly.
    #[test]
    fn fluid_moves_a_cell_a_step() {
        let mut grid = Grid::default();
        grid.open(IVec3::new(-5, 0, 0), IVec3::new(5, 0, 0));
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::ZERO, WATER, FULL_FLUID);
        // Water steps twenty times a second.
        sim.tick(&mut grid, fluids, 0.05, usize::MAX);
        let wet = |grid: &Grid| {
            (-5..=5)
                .filter(|&x| grid.amount(IVec3::new(x, 0, 0)) > 0)
                .collect::<Vec<_>>()
        };
        assert_eq!(wet(&grid), [-1, 0, 1]);
        sim.tick(&mut grid, fluids, 0.05, usize::MAX);
        assert_eq!(wet(&grid), [-2, -1, 0, 1, 2]);
    }

    /// Water and lava that touch stay apart, each keeping all of itself.
    #[test]
    fn different_fluids_stop_where_they_meet() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(9, 1, 0));
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::new(0, 1, 0), WATER, FULL_FLUID);
        pour(&mut grid, &mut sim, IVec3::new(9, 1, 0), LAVA, FULL_FLUID);
        pour(&mut grid, &mut sim, IVec3::new(4, 0, 0), LAVA, FULL_FLUID);
        settle(&mut grid, &mut sim, 500);
        for x in 0..10 {
            for y in 0..2 {
                let pos = IVec3::new(x, y, 0);
                assert!(matches!(grid.cell(pos), Some(Cell::OPEN | Cell::Fluid(..))));
            }
        }
        assert_eq!(grid.total(WATER), FULL_FLUID as u64);
        assert_eq!(grid.total(LAVA), 2 * FULL_FLUID as u64);
        // Settled, both stay settled.
        assert_eq!(sim.active(), 0);
    }

    const STONE: BlockState = BlockState(3);

    /// Lava turning to stone where it meets water, as the fixture's
    /// `reactions/lava_water.json5` has it.
    const LAVA_WATER: Reaction = Reaction {
        fluid: LAVA,
        makes: STONE,
        at_least: FULL_FLUID / 2,
        uses: FULL_FLUID / 4,
    };

    /// A grid where lava and water react.
    fn reacting() -> Grid {
        Grid {
            reactions: vec![(LAVA, WATER, LAVA_WATER)],
            ..default()
        }
    }

    /// Ticks until nothing's active, checking that what's left of the
    /// fluids and what reactions used up always adds up to what there was.
    /// Returns how much reactions used up. Fails if it doesn't settle
    /// within `limit`.
    fn react(grid: &mut Grid, sim: &mut Simulation, limit: usize) -> u64 {
        let total = |grid: &Grid| grid.total(WATER) + grid.total(LAVA);
        let start = total(grid);
        let mut reacted = 0;
        for _ in 0..limit {
            if sim.active() == 0 {
                return reacted;
            }
            reacted += sim.tick(grid, fluids, 0.1, usize::MAX).reacted;
            assert_eq!(total(grid) + reacted, start);
        }
        let cells: Vec<_> = sim
            .active_cells()
            .into_iter()
            .map(|p| (p, grid.cell(p)))
            .collect();
        panic!(
            "still {} active after {limit} ticks: {cells:?}",
            sim.active()
        );
    }

    /// Water poured beside half a block or more of lava turns the lava to
    /// stone, using up some of the water, and all of it is counted.
    #[test]
    fn lava_meeting_water_turns_to_stone() {
        let mut grid = reacting();
        grid.open(IVec3::ZERO, IVec3::X);
        let mut sim = Simulation::default();
        grid.set(IVec3::X, Cell::Fluid(LAVA, FULL_FLUID / 2, FULL_FLUID));
        pour(&mut grid, &mut sim, IVec3::ZERO, WATER, FULL_FLUID);
        let reacted = react(&mut grid, &mut sim, 100);
        assert_eq!(grid.placed.get(&IVec3::X), Some(&STONE));
        assert_eq!(grid.cell(IVec3::X), Some(Cell::Closed));
        // A quarter of a block of water for each block of lava.
        assert_eq!(grid.amount(IVec3::ZERO), FULL_FLUID - FULL_FLUID / 8);
        assert_eq!(reacted, (FULL_FLUID / 2 + FULL_FLUID / 8) as u64);
    }

    /// Less than half a block of lava cools away rather than turning to
    /// stone, and the water flows on into where it was.
    #[test]
    fn thin_lava_cools_away() {
        let mut grid = reacting();
        grid.open(IVec3::ZERO, IVec3::X);
        let mut sim = Simulation::default();
        grid.set(IVec3::X, Cell::Fluid(LAVA, FULL_FLUID / 2 - 1, FULL_FLUID));
        pour(&mut grid, &mut sim, IVec3::ZERO, WATER, FULL_FLUID);
        let reacted = react(&mut grid, &mut sim, 500);
        assert!(grid.placed.is_empty());
        assert_eq!(grid.total(LAVA), 0);
        let water = FULL_FLUID - FULL_FLUID / 8;
        assert_eq!(grid.total(WATER), water as u64);
        assert!(grid.amount(IVec3::X) > 0, "the water flowed on");
        assert_eq!(reacted, (FULL_FLUID / 2 - 1 + FULL_FLUID / 8) as u64);
    }

    /// Whichever flows onto which, it's the lava that turns to stone: lava
    /// falling onto water, and water falling onto lava.
    #[test]
    fn the_same_reaction_whichever_falls_on_which() {
        for (top, bottom) in [(LAVA, WATER), (WATER, LAVA)] {
            let mut grid = reacting();
            grid.open(IVec3::ZERO, IVec3::Y);
            let mut sim = Simulation::default();
            grid.set(IVec3::ZERO, Cell::Fluid(bottom, FULL_FLUID, FULL_FLUID));
            pour(&mut grid, &mut sim, IVec3::Y, top, FULL_FLUID);
            react(&mut grid, &mut sim, 100);
            let lava = if top == LAVA { IVec3::Y } else { IVec3::ZERO };
            assert_eq!(
                grid.placed.get(&lava),
                Some(&STONE),
                "{top:?} on {bottom:?}"
            );
            assert_eq!(grid.total(LAVA), 0);
            assert_eq!(grid.total(WATER), (FULL_FLUID - FULL_FLUID / 4) as u64);
        }
    }

    /// Fluid in a block's room reacts like any other. Lava in a slab's half
    /// of a cell, beside water, turns the cell to stone. And water in a
    /// slab's half beside lava turns the lava to stone, using up its share
    /// of the water there, and stays in its slab.
    #[test]
    fn fluid_in_a_blocks_room_reacts() {
        let half = FULL_FLUID / 2;
        let mut grid = reacting();
        grid.cells
            .insert(IVec3::ZERO, Cell::Fluid(LAVA, half, half));
        grid.cells.insert(IVec3::X, Cell::OPEN);
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::X, WATER, FULL_FLUID);
        let reacted = react(&mut grid, &mut sim, 100);
        assert_eq!(grid.placed.get(&IVec3::ZERO), Some(&STONE));
        assert_eq!(grid.amount(IVec3::X), FULL_FLUID - half / 4);
        assert_eq!(reacted, (half + half / 4) as u64);

        let mut grid = reacting();
        grid.cells
            .insert(IVec3::ZERO, Cell::Fluid(LAVA, FULL_FLUID, FULL_FLUID));
        grid.cells.insert(IVec3::X, Cell::Fluid(WATER, 300, half));
        let mut sim = Simulation::default();
        sim.wake_around(&grid, IVec3::X);
        react(&mut grid, &mut sim, 100);
        assert_eq!(grid.placed.get(&IVec3::ZERO), Some(&STONE));
        assert_eq!(grid.cell(IVec3::X), Some(Cell::Fluid(WATER, 50, half)));
    }

    /// A long boundary between lava and water reacts once along its
    /// length, turning into a wall of stone, and then everything settles:
    /// nothing stays active for it.
    #[test]
    fn a_long_boundary_turns_to_stone_and_settles() {
        let mut grid = reacting();
        grid.open(IVec3::ZERO, IVec3::new(31, 0, 1));
        let mut sim = Simulation::default();
        for x in 0..32 {
            grid.set(
                IVec3::new(x, 0, 1),
                Cell::Fluid(LAVA, FULL_FLUID, FULL_FLUID),
            );
            pour(&mut grid, &mut sim, IVec3::new(x, 0, 0), WATER, FULL_FLUID);
        }
        react(&mut grid, &mut sim, 200);
        for x in 0..32 {
            assert_eq!(grid.placed.get(&IVec3::new(x, 0, 1)), Some(&STONE), "{x}");
        }
        assert_eq!(grid.total(WATER), 32 * (FULL_FLUID - FULL_FLUID / 4) as u64);
        // Woken again, it's still settled: the stone doesn't react.
        for x in 0..32 {
            sim.wake_around(&grid, IVec3::new(x, 0, 1));
        }
        let reacted = react(&mut grid, &mut sim, 20);
        assert_eq!(reacted, 0);
    }

    /// A lava pool two deep beside a channel of shallower water: the lava
    /// below the water's surface turns to stone, and the lava above it
    /// stays at its edge rather than creeping out over the water in
    /// slivers, each cooling away. It settles after a
    /// handful of reactions, not draining the pool.
    #[test]
    fn lava_doesnt_bleed_out_over_water() {
        let mut grid = reacting();
        grid.open(IVec3::new(0, 0, 0), IVec3::new(7, 3, 1));
        grid.open(IVec3::new(8, 0, -2), IVec3::new(16, 3, 3));
        for x in 8..=16 {
            for y in 0..=1 {
                for z in -2..=3 {
                    grid.set(
                        IVec3::new(x, y, z),
                        Cell::Fluid(LAVA, FULL_FLUID, FULL_FLUID),
                    );
                }
            }
        }
        let mut sim = Simulation::default();
        for x in 0..=4 {
            for y in 0..=1 {
                for z in 0..=1 {
                    pour(&mut grid, &mut sim, IVec3::new(x, y, z), WATER, FULL_FLUID);
                }
            }
        }
        let reacted = react(&mut grid, &mut sim, 3000);
        // The two lava cells against the water's floor layer, at most the
        // two above them too, and the water they used up.
        assert!(
            reacted <= 4 * (FULL_FLUID + FULL_FLUID / 4) as u64,
            "{reacted}"
        );
        assert!(grid.placed.len() >= 2, "{:?}", grid.placed);
        assert!(grid.total(LAVA) >= 104 * FULL_FLUID as u64);
    }

    /// A sliver of lava cooling away uses up water in proportion: a
    /// twentieth of a block of lava, a quarter of that of water.
    #[test]
    fn slivers_use_up_little_water() {
        let mut grid = reacting();
        grid.open(IVec3::ZERO, IVec3::Y);
        let mut sim = Simulation::default();
        grid.set(IVec3::ZERO, Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID));
        pour(&mut grid, &mut sim, IVec3::Y, LAVA, 50);
        let reacted = react(&mut grid, &mut sim, 100);
        assert!(grid.placed.is_empty());
        assert_eq!(grid.amount(IVec3::ZERO), FULL_FLUID - 13);
        assert_eq!(reacted, 50 + 13);
    }

    /// Water poured onto a spreading pool of lava: however it goes,
    /// everything that's gone was used up by a reaction, and it settles.
    #[test]
    fn reactions_lose_only_what_they_count() {
        let mut grid = reacting();
        grid.open(IVec3::new(-6, 0, -6), IVec3::new(6, 4, 6));
        let mut sim = Simulation::default();
        for x in -1..=1 {
            pour(&mut grid, &mut sim, IVec3::new(x, 0, 0), LAVA, FULL_FLUID);
        }
        for z in [-4, 4] {
            pour(&mut grid, &mut sim, IVec3::new(0, 4, z), WATER, FULL_FLUID);
        }
        let reacted = react(&mut grid, &mut sim, 2000);
        assert!(reacted > 0);
    }

    /// Fluid waits at the edge of what's loaded, and flows on once the
    /// rest is woken.
    #[test]
    fn fluid_waits_at_unloaded_cells() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(3, 0, 0));
        grid.unloaded
            .extend([IVec3::new(2, 0, 0), IVec3::new(3, 0, 0)]);
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::ZERO, WATER, FULL_FLUID);
        settle(&mut grid, &mut sim, 500);
        assert_eq!(grid.amount(IVec3::ZERO) + grid.amount(IVec3::X), FULL_FLUID);

        grid.unloaded.clear();
        sim.wake(&grid, IVec3::X);
        settle(&mut grid, &mut sim, 500);
        assert!(grid.amount(IVec3::new(3, 0, 0)) > 0);
        assert_eq!(grid.total(WATER), FULL_FLUID as u64);
    }

    /// Fluids take turns going first, so a flood of one that uses up the
    /// whole budget doesn't stop the others.
    #[test]
    fn fluids_take_turns_with_the_budget() {
        let mut grid = Grid::default();
        // A wide water flood spreading over a floor and, apart from it, a
        // column of lava.
        grid.open(IVec3::new(0, 0, 0), IVec3::new(59, 0, 59));
        grid.open(IVec3::new(80, 0, 0), IVec3::new(80, 9, 0));
        let mut sim = Simulation::default();
        for x in 20..40 {
            for z in 20..40 {
                pour(&mut grid, &mut sim, IVec3::new(x, 0, z), WATER, FULL_FLUID);
            }
        }
        pour(&mut grid, &mut sim, IVec3::new(80, 9, 0), LAVA, FULL_FLUID);
        for _ in 0..180 {
            sim.tick(&mut grid, fluids, 1.0 / 60.0, 100);
        }
        assert!(sim.active() > 400, "the flood is still spreading");
        // Three seconds of lava at two steps a second falls five cells,
        // though the water's flood could use up much of every tick's budget.
        let lava_low: u16 = (0..6).map(|y| grid.amount(IVec3::new(80, y, 0))).sum();
        assert!(lava_low > 0, "the lava fell too slowly");
    }

    /// A step is shared out over the ticks before the next one, not done
    /// in the first.
    #[test]
    fn steps_are_spread_over_the_ticks_between_them() {
        let mut grid = Grid::default();
        grid.open(IVec3::new(0, 0, 0), IVec3::new(9, 1, 0));
        let mut sim = Simulation::default();
        for x in 0..10 {
            pour(&mut grid, &mut sim, IVec3::new(x, 1, 0), WATER, FULL_FLUID);
        }
        // Water steps twenty times a second; ticks of a hundredth of a
        // second do a fifth of a step each.
        let stepped: Vec<usize> = (0..21)
            .map(|_| sim.tick(&mut grid, fluids, 0.01, usize::MAX).stepped)
            .collect();
        // Each cell is visited twice in a step: to fall, then to flow
        // sideways.
        let first = stepped.iter().position(|&n| n > 0).unwrap();
        assert!((4..=5).contains(&first), "waits for the first step");
        assert_eq!(stepped[first..first + 5], [4; 5], "{stepped:?}");
    }

    /// A pond draining through a hole in its floor goes down without
    /// flickering: once the first rush toward the hole is over, no voxel's
    /// drawn height goes back the way it came within two steps of moving.
    #[test]
    fn a_draining_pond_goes_down_steadily() {
        let mut grid = Grid::default();
        grid.open(IVec3::new(0, 0, 0), IVec3::new(5, 0, 5));
        // A drain in one corner, into a deep shaft.
        grid.open(IVec3::new(0, -40, 0), IVec3::new(0, -1, 0));
        let mut sim = Simulation::default();
        let pond: Vec<IVec3> = (1..6)
            .flat_map(|x| (0..6).map(move |z| IVec3::new(x, 0, z)))
            .collect();
        for &pos in &pond {
            pour(&mut grid, &mut sim, pos, WATER, 600);
        }
        // As drawn: each height held while the amount is within half a step
        // of it, as chunks keep them.
        let drawn = |grid: &Grid, before: &[u16]| -> Vec<u16> {
            pond.iter()
                .zip(before)
                .map(|(&p, &before)| match grid.amount(p) {
                    0 => 0,
                    amount => defaria_core::world::sticky_step(amount, before),
                })
                .collect()
        };
        let mut last: Vec<u16> = pond.iter().map(|&p| fluid_step(grid.amount(p))).collect();
        // When each last moved, and which way.
        let mut moved = vec![(0, 0); pond.len()];
        for tick in 0..400 {
            sim.tick(&mut grid, fluids, 0.02, usize::MAX);
            let now = drawn(&grid, &last);
            for (i, (&before, &after)) in last.iter().zip(&now).enumerate() {
                if after == before {
                    continue;
                }
                let way = after as i32 - before as i32;
                let (when, last_way) = moved[i];
                // A second a hundred ticks; steps of a twentieth, five ticks.
                assert!(
                    tick < 100 || way * last_way > 0 || tick - when > 10,
                    "tick {tick}: {} flickered from {before} to {after}",
                    pond[i]
                );
                moved[i] = (tick, way);
            }
            last = now;
        }
        assert!(last.iter().all(|&step| step < fluid_step(600)), "{last:?}");
    }

    #[test]
    fn a_budget_spreads_steps_over_ticks() {
        let mut grid = Grid::default();
        grid.open(IVec3::new(-6, 0, -6), IVec3::new(6, 3, 6));
        let mut sim = Simulation::default();
        for x in -2..=2 {
            pour(&mut grid, &mut sim, IVec3::new(x, 3, 0), WATER, FULL_FLUID);
        }
        let total = grid.total(WATER);
        let mut ticks = 0;
        while sim.active() > 0 {
            let report = sim.tick(&mut grid, fluids, 0.1, 3);
            // Its last visit can go over by what it looked at.
            assert!(report.stepped <= 3 + 32, "{report:?}");
            assert_eq!(grid.total(WATER), total);
            ticks += 1;
            assert!(ticks < 20_000, "never settled");
        }
    }

    /// Fills the box from `min` to `max`, both included, with full cells of
    /// water.
    pub fn flood(grid: &mut Grid, min: IVec3, max: IVec3) {
        for x in min.x..=max.x {
            for y in min.y..=max.y {
                for z in min.z..=max.z {
                    let full = Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID);
                    grid.cells.insert(IVec3::new(x, y, z), full);
                }
            }
        }
    }

    /// The water in the box from `min` to `max`, both included, in blocks.
    pub fn blocks_in(grid: &Grid, min: IVec3, max: IVec3) -> f32 {
        let mut total = 0;
        for x in min.x..=max.x {
            for y in min.y..=max.y {
                for z in min.z..=max.z {
                    total += grid.amount(IVec3::new(x, y, z)) as u32;
                }
            }
        }
        total as f32 / FULL_FLUID as f32
    }

    /// Runs `seconds` of flow in ticks of a sixty-fourth, every cell woken
    /// first, checking that no water is made or lost.
    fn flow_for(grid: &mut Grid, seconds: f32) -> Simulation {
        let mut sim = Simulation::default();
        let cells: Vec<IVec3> = grid.cells.keys().copied().collect();
        for pos in cells {
            sim.wake(grid, pos);
        }
        let total = grid.total(WATER);
        for _ in 0..(seconds * 64.0) as usize {
            sim.tick(grid, fluids, 1.0 / 64.0, usize::MAX);
        }
        assert_eq!(grid.total(WATER), total);
        sim
    }

    /// A pond opened into a long channel fills it in seconds, a front
    /// running down it, rather than creeping in a voxel at a time.
    #[test]
    fn a_pond_fills_a_long_channel_in_seconds() {
        let mut grid = Grid::default();
        // A 20×20 pond four deep, and a channel three wide and 40 long:
        // level, the channel holds 369 blocks.
        grid.open(IVec3::ZERO, IVec3::new(19, 5, 19));
        flood(&mut grid, IVec3::ZERO, IVec3::new(19, 3, 19));
        grid.open(IVec3::new(20, 0, 9), IVec3::new(59, 5, 11));
        flow_for(&mut grid, 10.0);
        let channel = blocks_in(&grid, IVec3::new(20, 0, 9), IVec3::new(59, 5, 11));
        // About 196 blocks (and 12% on the old flow).
        assert!(channel > 0.5 * 369.0, "{channel} blocks in the channel");
        let far_end = blocks_in(&grid, IVec3::new(55, 0, 9), IVec3::new(59, 5, 11));
        // The front has reached it (and it fills on from there).
        assert!(far_end > 0.5, "{far_end} blocks at its far end");
    }

    /// What passes through an opening grows with its width: a lake pours
    /// into a basin through a gap five wide several times as fast as
    /// through one a block wide.
    #[test]
    fn a_wider_gap_passes_more() {
        let passed = |width: i32| {
            let mut grid = Grid::default();
            grid.open(IVec3::ZERO, IVec3::new(31, 5, 31));
            flood(&mut grid, IVec3::ZERO, IVec3::new(31, 3, 31));
            grid.open(IVec3::new(32, 0, 16), IVec3::new(32, 5, 15 + width));
            grid.open(IVec3::new(33, 0, 0), IVec3::new(48, 5, 31));
            flow_for(&mut grid, 5.0);
            blocks_in(&grid, IVec3::new(33, 0, 0), IVec3::new(48, 5, 31))
        };
        let (narrow, wide) = (passed(1), passed(5));
        assert!(narrow > 20.0, "{narrow} blocks through one");
        // About 2.9 times.
        assert!(
            wide > 2.5 * narrow,
            "{wide} through five, {narrow} through one"
        );
    }

    /// Water poured onto a full pond joins it: it spreads over the whole
    /// pond's surface, within a few units of level, rather than standing on
    /// it in a patch a film thick. (Drawing those few units as nothing is
    /// #261.)
    #[test]
    fn water_poured_on_a_pond_joins_it() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(15, 3, 15));
        flood(&mut grid, IVec3::ZERO, IVec3::new(15, 1, 15));
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::new(8, 2, 8), WATER, FULL_FLUID);
        settle(&mut grid, &mut sim, 2000);
        let above: Vec<u16> = (0..16)
            .flat_map(|x| (0..16).map(move |z| IVec3::new(x, 2, z)))
            .map(|pos| grid.amount(pos))
            .collect();
        let (low, high) = (above.iter().min().unwrap(), above.iter().max().unwrap());
        // A thousand units over 256 columns: about four each.
        assert!(*high <= 8, "{low} to {high}");
        let wet = above.iter().filter(|&&amount| amount > 0).count();
        assert!(wet > 200, "{wet} of 256 columns");
        assert_eq!(grid.total(WATER), 513 * FULL_FLUID as u64);
    }

    /// A pond above a flooded cave, with a hole in the floor between
    /// them: each is a body of its own, and the pond drains through the
    /// hole into the cave below.
    #[test]
    fn a_pond_drains_into_the_cave_below() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(15, 5, 15));
        flood(&mut grid, IVec3::ZERO, IVec3::new(15, 1, 15));
        grid.open(IVec3::new(0, 10, 0), IVec3::new(15, 13, 15));
        flood(&mut grid, IVec3::new(0, 10, 0), IVec3::new(15, 12, 15));
        let mut sim = Simulation::default();
        let cells: Vec<IVec3> = grid.cells.keys().copied().collect();
        for pos in cells {
            sim.wake(&grid, pos);
        }
        settle(&mut grid, &mut sim, 100);
        let pond = |grid: &Grid| blocks_in(grid, IVec3::new(0, 10, 0), IVec3::new(15, 13, 15));
        assert_eq!(pond(&grid), 768.0, "both at rest");
        // The hole.
        grid.open(IVec3::new(8, 6, 8), IVec3::new(8, 9, 8));
        sim.wake_around(&grid, IVec3::new(8, 9, 8));
        flow_for(&mut grid, 60.0);
        assert!(
            pond(&grid) < 0.1 * 768.0,
            "{} blocks left above",
            pond(&grid)
        );
        assert_eq!(grid.total(WATER), (512 + 768) * FULL_FLUID as u64);
    }
}

/// Measuring how a fluid's `speed` and `friction` change flow, for tuning:
/// `cargo nextest run -p defaria_server tuning --run-ignored only --no-capture`.
#[cfg(test)]
mod tuning {
    use super::tests::*;
    use super::*;
    use defaria_core::world::fluid_step;

    /// Runs `seconds`, sampling the box at 2, 5, 10 and 20 s, counting
    /// drawn rises in `watch`; returns the samples, when it settled, the
    /// rises and the milliseconds flow took.
    fn run(
        grid: &mut Grid,
        fluid: &Fluid,
        measure: (IVec3, IVec3),
        watch: &[IVec3],
        seconds: f32,
    ) -> (Vec<f32>, Option<f32>, usize, f64) {
        let mut sim = Simulation::default();
        let cells: Vec<IVec3> = grid.cells.keys().copied().collect();
        for pos in cells {
            sim.wake(grid, pos);
        }
        let dt = 1.0 / 64.0;
        let mut time = 0.0;
        let mut samples = Vec::new();
        let mut settled = None;
        let mut rises = 0;
        let mut last: Vec<u16> = watch.iter().map(|&p| fluid_step(grid.amount(p))).collect();
        let start = std::time::Instant::now();
        let total = grid.total(WATER);
        while time < seconds {
            sim.tick(grid, |_| Some(fluid), dt, 4096);
            time += dt;
            for t in [2.0, 5.0, 10.0, 20.0] {
                if time >= t && time - dt < t {
                    samples.push(blocks_in(grid, measure.0, measure.1));
                }
            }
            let now: Vec<u16> = watch.iter().map(|&p| fluid_step(grid.amount(p))).collect();
            rises += now.iter().zip(&last).filter(|(a, b)| a > b).count();
            last = now;
            if settled.is_none() && sim.active() == 0 {
                settled = Some(time);
                break;
            }
        }
        assert_eq!(grid.total(WATER), total);
        (samples, settled, rises, start.elapsed().as_secs_f64() * 1e3)
    }

    #[test]
    #[ignore = "prints how speed and friction change flow"]
    fn sweep() {
        for (speed, friction) in [
            (20.0, 0.3),
            (20.0, 1.0),
            (20.0, 2.0),
            (30.0, 1.0),
            (30.0, 2.0),
        ] {
            let fluid = Fluid {
                speed,
                friction,
                ..water()
            };
            // A 20×20 pond 4 deep into a channel 3 wide and 40 long: 369 blocks when level.
            let mut grid = Grid::default();
            grid.open(IVec3::ZERO, IVec3::new(19, 5, 19));
            flood(&mut grid, IVec3::ZERO, IVec3::new(19, 3, 19));
            grid.open(IVec3::new(20, 0, 9), IVec3::new(59, 5, 11));
            let channel = run(
                &mut grid,
                &fluid,
                (IVec3::new(20, 0, 9), IVec3::new(59, 5, 11)),
                &[],
                40.0,
            );
            // A 32×32 lake 4 deep into a 16×32 basin through a gap: about 1,360 blocks when level.
            let gap = |width: i32| {
                let mut grid = Grid::default();
                grid.open(IVec3::ZERO, IVec3::new(31, 5, 31));
                flood(&mut grid, IVec3::ZERO, IVec3::new(31, 3, 31));
                grid.open(IVec3::new(32, 0, 16), IVec3::new(32, 5, 15 + width));
                grid.open(IVec3::new(33, 0, 0), IVec3::new(48, 5, 31));
                run(
                    &mut grid,
                    &fluid,
                    (IVec3::new(33, 0, 0), IVec3::new(48, 5, 31)),
                    &[],
                    20.0,
                )
            };
            // A 6×6 pond 2 deep draining through its side over a lip: drawn rises.
            let mut grid = Grid::default();
            grid.open(IVec3::new(0, 1, 0), IVec3::new(5, 2, 5));
            flood(&mut grid, IVec3::new(0, 1, 0), IVec3::new(5, 2, 5));
            grid.open(IVec3::new(0, 1, 6), IVec3::new(5, 2, 6));
            grid.open(IVec3::new(0, 0, 7), IVec3::new(5, 2, 9));
            let watch: Vec<IVec3> = (0..6)
                .flat_map(|x| (0..6).flat_map(move |z| [IVec3::new(x, 1, z), IVec3::new(x, 2, z)]))
                .collect();
            let drain = run(
                &mut grid,
                &fluid,
                (IVec3::new(0, 1, 0), IVec3::new(5, 2, 5)),
                &watch,
                20.0,
            );
            println!("speed {speed} friction {friction}");
            println!(
                "  channel {:?} settled {:?} {:.0} ms",
                channel.0, channel.1, channel.3
            );
            let (g1, g5) = (gap(1), gap(5));
            println!(
                "  gap1 {:?} {:.0} ms | gap5 {:?} settled {:?} {:.0} ms",
                g1.0, g1.3, g5.0, g5.1, g5.3
            );
            println!("  drain: rises {} settled {:?}", drain.2, drain.1);
        }
    }
}
