//! How fluid moves, on any grid of [`Cells`], and the [`Simulation`] that
//! decides which cells move when.
//!
//! Flow goes in steps, and a step's moves never make or destroy fluid
//! (the sea's give and take what it holds, see [`pool`]). In a
//! step, each active cell first **falls**: as much as the cell below has
//! room for, up to the fluid's `fall`. Cells fall bottom up, so a falling
//! column moves down a cell a step without breaking up.
//!
//! Then fluid at rest flows **sideways**, by stacks and links ([`stack`]).
//! A stack is a run of one fluid up a column, resting on its floor and
//! full through every cell but its top, so it has one surface. Two
//! neighbouring columns meet through openings: runs of cells open to the
//! fluid in both, each a link. Fluid only ever flows downhill through a
//! link, from the higher surface to the lower: a quarter of the difference
//! a step ([`stack::SHARE`], so a column giving to all four sides never
//! drops below the lowest of them), and at most what the fluid's `speed`
//! passes through the wet part of the opening (`speed` blocks a second for
//! each block of it, up to [`stack::MAX_DEPTH`] cells deep). So a narrow
//! gap passes less than a wide breach, and nothing overshoots: fluid never
//! climbs above where it came from. Fluid below an opening's bottom
//! neither pushes nor pulls through it, and a stack never gives more than
//! it has above its openings. What goes through an opening lands on the
//! far stack's top if its surface is above the opening's bottom, and
//! otherwise in the cell at the opening's bottom, from which it falls:
//! fluid spilling over a ledge falls as a stream. Whole units move, a
//! source short of what its links would take sharing what it has, so
//! nothing is made or lost.
//!
//! Then each **body** the step touched levels as one ([`pool`]): the
//! stacks joined through openings with the fluid above the opening on both
//! sides move part of the way toward the level they'd stand at if flat.
//! That carries fluid across a body however far it reaches, in a few
//! seconds, where links alone would take longer the farther it goes. A
//! gap in a wall (a short run of narrow columns, ones that aren't a corner
//! of any two by two square of the body) isn't part of the bodies it
//! joins, so through it fluid goes only as fast as its openings let it. A
//! body too big to level at once levels a region at a time; if it's the
//! world's sea ([`Simulation::sea`]), the region around where the step
//! touched it moves toward the sea's level, the fluid that takes coming
//! from the sea or going into it (counted, in [`TickReport::from_seas`]
//! and [`TickReport::into_seas`], and kept by the sea's balance).
//!
//! What levelling sets inside a body (a column with its body's fluid, or
//! walls, on all four sides) wakes nothing: only levelling moves fluid
//! there, and a stack of each body that moved is carried to the next step
//! to level it on ([`pool::Levelled::wake`]). So a big body's steps are as
//! small as its edges, and it fills a channel as fast as a pond does.
//!
//! - A film thinner than the fluid's `film` doesn't spread onto dry
//!   ground, but runs over an edge however thin: at least a quarter of
//!   what's above a lip goes over it a step. A film on the ground spreads
//!   onto a cell beside a drop, so it reaches a step's edge and runs off;
//!   one lying on more of its fluid (a pond a little over its brim) never
//!   spreads onto dry ground. Fluid lying on its own fluid isn't on dry
//!   ground, and joins it.
//! - A full stack under a cell a block takes part of (a slab) has no room
//!   above it, so nothing flows into it.
//! - Two stacks within the fluid's `ripple` of each other don't flow
//!   through their links (but over an edge); bodies level to the unit.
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
//! fluid against a wall. But if one is denser, by the `density` both must
//! say, it sinks through the other and spreads out under it, once the
//! step's moves are made ([`layers`]). Where a step finds two that react (a
//! [`Reaction`], from the mod's `reactions/`), they react once the step's
//! moves are made, in [`meet`]: one fluid's cell is used up whole, turning
//! into a block if it held enough and cooling away if not, and some of the
//! other's is used up. That's the only way flow loses fluid, and it's
//! counted ([`TickReport::reacted`]). The block is a wall, so a boundary
//! reacts once and then stops, and nothing stays active for it.

#[cfg(test)]
mod fuzz;
pub mod layers;
pub mod pool;
pub mod stack;

pub use stack::Plan;

use std::collections::BTreeMap;

use bevy::platform::collections::{HashMap, HashSet};

use bevy::prelude::*;

use defaria_core::content::{BlockState, FULL_FLUID, Fluid, Sinks};
use stack::Target;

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
    /// `None` if they don't react, and just stop where they meet (or sink
    /// one through the other, see [`CellView::sinks`]).
    fn reaction(&self, a: BlockState, b: BlockState) -> Option<Reaction>;

    /// How fluid `a` sinks through fluid `b`, if it does (it's denser, and
    /// they don't react, see [`layers`]).
    fn sinks(&self, a: BlockState, b: BlockState) -> Option<Sinks>;
}

/// A grid of cells that fluid flows through.
pub trait Cells: CellView {
    /// Sets a cell to [`Cell::Open`] or [`Cell::Fluid`].
    fn set(&mut self, pos: IVec3, cell: Cell);

    /// Puts `block` at `pos` as its voxel's block, in place of whatever
    /// block was there (a slab whose room held the fluid), where a reaction
    /// has just used up the voxel's fluid.
    fn place(&mut self, pos: IVec3, block: BlockState);

    /// A reaction happened, using up the fluid at `pos`: for showing it
    /// (its particles). Nothing by default.
    fn reacted(&mut self, _pos: IVec3, _reaction: &Reaction) {}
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
    /// The particle effect shown where they meet, by its index in
    /// `Content::particles`.
    pub particles: Option<u32>,
}

/// The four sides fluid spreads to.
pub const SIDES: [IVec3; 4] = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];

/// The six cells next to one.
pub const AROUND: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

/// The cells in a cell's layer two steps from it, which wake too when it
/// changes: a link's flow depends on the stacks on both sides of the
/// cells beside a cell, and the levels around a body's edge (without them
/// the random-scene fuzz finds settled scenes `might_move` says would
/// move).
pub(super) const NEAR_SIDES: [IVec3; 8] = [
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
/// up to its `fall`; or off the side of its own sinking through a lighter
/// fluid, if it's on that (see [`layers::run_off`]). Pushes onto
/// `meetings` if a different fluid is below.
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
    let (to, space) = match room(kind, under) {
        Some(space) => (below, space),
        None => layers::run_off(cells, kind, pos)?,
    };
    Some(Transfer {
        from: pos,
        to,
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
/// up the stack it was in, to the first cell with room above `pos`
/// through full cells of `kind` (at most [`STACK_REACH`] up), as a stone
/// dropped in a full glass pushes the water over the rim: a block placed
/// deep in a pond raises its surface, which levelling then spreads over
/// the pond. (And through a lighter fluid lying on it, to sink back
/// through that.) Then into the cell below. It's outside any step, the one
/// place flow loses fluid: returns what had nowhere to go (a full, sealed
/// shaft), which is lost, and the cells it went into. `placed` are the
/// blocks placed into `kind` with this one, which it goes up through. A
/// few searches of a bounded size and a climb, so a block costs the same
/// however big the body.
pub fn push_aside(
    cells: &mut impl Cells,
    pos: IVec3,
    kind: BlockState,
    amount: u16,
    placed: &HashSet<IVec3>,
) -> (u16, Vec<IVec3>) {
    let mut push = Push {
        kind,
        left: amount,
        into: Vec::new(),
        placed,
    };
    push.sideways(cells, pos);
    // Up the stack the block was placed in, to its top: the stack keeps
    // its fluid and its surface rises, and levelling spreads that over
    // the body it's part of. (Through the blocks placed with it into the
    // same fluid, as a pillar set at once is.) At the top, what it has no
    // room for goes sideways on its level, as above, then up into the open
    // cell over it and sideways from there; or, if the top is capped (by a
    // pillar's own blocks out of the water), up beside it, through the
    // fluid on its level. Never through a wall.
    // (Into a voxel only with a whole voxel's room: a slab over a full
    // stack caps it.)
    let through = |cells: &dyn CellView, at: IVec3| push_through(cells, kind, placed, at);
    let mut top = pos;
    for up in 1..=STACK_REACH as i32 {
        if push.left == 0 {
            break;
        }
        let at = pos + IVec3::Y * up;
        if whole_room(kind, cells.cell(at)) {
            push.give(cells, at, push.left);
            push.sideways(cells, at);
            break;
        }
        if !through(cells, at) {
            break;
        }
        if push_through_own(cells, kind, placed, at) {
            top = at;
        }
        if !through(cells, at + IVec3::Y) {
            // The stack's top, full, as a pond full to its brim is.
            push.sideways(cells, at);
        }
    }
    push.climb_beside(cells, top);
    push.give(cells, pos - IVec3::Y, push.left);
    (push.left, push.into)
}

/// The most cells [`push_aside`] goes up a stack to find its top, so a
/// block placed at the bottom of a deep body costs the same as one near
/// its surface.
pub const STACK_REACH: usize = 64;

/// Whether what's pushed up a stack of `kind` goes through the voxel at
/// `at`: it's part of the stack (see [`push_through_own`]), or a whole
/// voxel's room of a fluid that `kind` sinks through, however much there is.
fn push_through(
    cells: &(impl CellView + ?Sized),
    kind: BlockState,
    placed: &HashSet<IVec3>,
    at: IVec3,
) -> bool {
    push_through_own(cells, kind, placed, at) || layers::lighter(cells, kind, cells.cell(at))
}

/// Whether the voxel at `at` is a whole one full of `kind`, or one of the
/// blocks `placed` into `kind` with this one. Not a slab, even full of
/// water: flow never moves fluid up through one (a cell a block takes part
/// of starts a stack), so a waterlogged slab roof holds what's under it.
fn push_through_own(
    cells: &(impl CellView + ?Sized),
    kind: BlockState,
    placed: &HashSet<IVec3>,
    at: IVec3,
) -> bool {
    matches!(cells.cell(at), Some(Cell::Fluid(k, FULL_FLUID, FULL_FLUID)) if k == kind)
        || placed.contains(&at)
}

/// The cells on `pos`'s level reached from it through `kind` and
/// `placed`, nearest first, at most [`PUSH_REACH`] looked at.
fn level_through(
    cells: &impl CellView,
    pos: IVec3,
    kind: BlockState,
    placed: &HashSet<IVec3>,
) -> Vec<IVec3> {
    let mut seen = HashSet::from([pos]);
    let mut queue = std::collections::VecDeque::from([pos]);
    let mut found = Vec::new();
    while let Some(at) = queue.pop_front() {
        for side in SIDES {
            if seen.len() > PUSH_REACH {
                return found;
            }
            let next = at + side;
            if !seen.insert(next) {
                continue;
            }
            let ours = matches!(cells.cell(next), Some(Cell::Fluid(k, ..)) if k == kind)
                || placed.contains(&next);
            if ours {
                found.push(next);
                queue.push_back(next);
            }
        }
    }
    found
}

/// Whether `cell` has a whole voxel's room for `kind`, some of it free:
/// open, or holding less than a block of it. (Not a slab's half.)
fn whole_room(kind: BlockState, cell: Option<Cell>) -> bool {
    match cell {
        Some(Cell::Open(FULL_FLUID)) => true,
        Some(Cell::Fluid(k, amount, FULL_FLUID)) => k == kind && amount < FULL_FLUID,
        _ => false,
    }
}

/// The cells with room for `kind` on `pos`'s level, by how many steps
/// sideways they are from it, each step through a cell of `kind` or a
/// block `placed` into it with this one (a cell with room but none of it
/// ends the way), at most [`PUSH_REACH`] cells looked at; each ring with
/// its room, least first.
fn sideways(
    cells: &impl CellView,
    pos: IVec3,
    kind: BlockState,
    placed: &HashSet<IVec3>,
) -> Vec<Vec<(u16, IVec3)>> {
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
                if matches!(cell, Some(Cell::Fluid(k, ..)) if k == kind)
                    || placed.contains(&cell_pos)
                {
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
struct Push<'a> {
    kind: BlockState,
    /// What's still to go.
    left: u16,
    /// The cells it's gone into.
    into: Vec<IVec3>,
    /// The blocks placed into `kind` with this one, which it goes through.
    placed: &'a HashSet<IVec3>,
}

impl Push<'_> {
    /// Puts what's left at the top of the stacks beside `pos`, reached
    /// from it through `kind` (and the blocks placed with it) on its
    /// level, nearest first, each climbed as [`push_aside`] climbs: over a
    /// stack capped by a block (a pillar's own, out of the water, or a
    /// ledge under water), the body's surface beside it. At most
    /// [`STACK_REACH`] twice over climbed in all.
    fn climb_beside(&mut self, cells: &mut impl Cells, pos: IVec3) {
        if self.left == 0 {
            return;
        }
        let mut steps = 0;
        for at in level_through(cells, pos, self.kind, self.placed) {
            if !matches!(cells.cell(at), Some(Cell::Fluid(k, ..)) if k == self.kind) {
                continue;
            }
            for up in 1.. {
                steps += 1;
                if steps > 2 * STACK_REACH {
                    return;
                }
                let above = at + IVec3::Y * up;
                if whole_room(self.kind, cells.cell(above)) {
                    self.give(cells, above, self.left);
                    break;
                }
                if !push_through(cells, self.kind, self.placed, above) {
                    break;
                }
            }
            if self.left == 0 {
                return;
            }
        }
    }

    /// Puts what's left in the cells with room on `pos`'s level, nearest
    /// first, those the same distance sharing it (see [`sideways`]).
    fn sideways(&mut self, cells: &mut impl Cells, pos: IVec3) {
        if self.left == 0 {
            return;
        }
        for ring in sideways(cells, pos, self.kind, self.placed) {
            for (i, &(_, at)) in ring.iter().enumerate() {
                let share = self.left.div_ceil((ring.len() - i) as u16);
                self.give(cells, at, share);
            }
            if self.left == 0 {
                break;
            }
        }
    }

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
    cells.reacted(spent, &reaction);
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
/// has room below it, or touches a fluid it reacts with or would settle in
/// layers with (see [`layers::would_settle`]), or runs off its own sinking
/// ([`layers::run_off`]), or a link of its stack would flow. False where
/// there's no fluid. This is flow's own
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
    if !meetings.is_empty()
        && layers::would_settle(cells, pos, plan.limits.region, &mut plan.layers)
    {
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
    // beside them, which have room. A side that isn't loaded is a wall to
    // flow: when it loads, the cells beside it are asked again. (Taking it
    // as open made each of a sea's surface cells along the edge of what's
    // loaded look through a region of the sea, #185.)
    let still_surface = top
        && !room_beside
        && amount == FULL_FLUID
        && SIDES.iter().all(|&side| match cells.cell(pos + side) {
            Some(Cell::Fluid(k, FULL_FLUID, FULL_FLUID)) if k == kind => {
                !matches!(cells.cell(pos + side + IVec3::Y), Some(Cell::Fluid(k, ..)) if k == kind)
            }
            Some(Cell::Closed) | None => true,
            _ => false,
        });
    !still_surface
        && (plan.would_flow(cells, kind, fluid, pos)
            || pool::would_level(cells, kind, fluid, pos, plan))
}

/// How many cells looked up count as one cell visited, toward the budget
/// of [`Simulation::tick`]: about what falling and checking the sides of
/// one cell look at.
const LOOKS_PER_VISIT: usize = 8;

/// Which cells step when.
///
/// Only **active** cells step: ones that changed, or whose neighbours did,
/// since the last step (see [`affected_by`]), but for what levelling set
/// inside a body; and bodies carried over to level on. Settled fluid isn't
/// active, so it costs nothing, however much of it there is. Each fluid
/// steps at its own `rate`.
///
/// A step's changes are kept aside until the step is done and then made
/// all at once, so the world (and what's drawn) only ever shows whole
/// steps. That lets a step be spread evenly over the ticks until the next
/// one, rather than done all in one, so its cost doesn't land on a single
/// frame. And [`Simulation::tick`] does at most a budget of work: a step
/// that doesn't fit carries on in the next tick, so a big flood slows down
/// rather than taking longer each frame. Its levelling too: a big body's
/// search goes on over a few ticks ([`LEVEL_PER_VISIT`]), apart from the
/// step that started it ([`Carried`]), so the rest of the step doesn't
/// wait for it, and a levelling that came later than a step's interval
/// moves its bodies that much further. What settles in layers does it at
/// once at the end of a step, looking through so many cells at most
/// ([`layers::settle`]), which count toward the budget. If a cell a step
/// changes is changed by something else before the step is done, the step's
/// change is made on top of that one; if it can't be (a block put there,
/// another fluid, the cell unloaded), the step is dropped and its cells step
/// again.
#[derive(Debug, Default)]
pub struct Simulation {
    /// By fluid block, in order, so runs come out the same every time.
    queues: BTreeMap<BlockState, Queue>,
    /// Which fluid goes first in the next tick. It turns over every tick,
    /// so a flood of one fluid can't use up the budget every time before
    /// the others get any.
    first: usize,
    /// The world's sea, at the level what it holds puts it (see [`pool`]);
    /// none, no sea.
    pub sea: Option<pool::SeaLevel>,
    /// How far bodies are levelled at once (the defaults but in tests).
    pub limits: pool::Limits,
}

#[derive(Debug, Default)]
struct Queue {
    /// Active cells, for the next step.
    next: HashSet<IVec3>,
    /// Stacks of bodies to level in the next step, though none of their
    /// cells is active (see `pool::Levelled::wake`).
    bodies: HashSet<IVec3>,
    /// Where this fluid touches a quicker one it settles in layers with
    /// (cells of either), to look for what sinks at the end of its next
    /// step (see [`layers`]), and since which of its `rounds`.
    touching: HashMap<IVec3, u32>,
    /// The step under way, if one is.
    step: Option<Step>,
    /// Seconds toward the next step.
    clock: f32,
    /// How many cells to visit each tick, to finish the step in time for
    /// the next one.
    per_tick: usize,
    /// How many steps it has finished, to take turns by (see
    /// `finish_step`).
    rounds: u32,
    /// The bodies found nearly level lately (see [`pool::Calm`]).
    calm: pool::Calm,
    /// What a cell of its steps has cost lately, in visits counted toward
    /// the budget (two, and what working out its stack's links looked
    /// at), for [`fair_share`]; none yet, two.
    cost: Option<f32>,
    /// Seconds since its last step's bodies levelled: how far the next
    /// step's move (see `pool::LevelJob::run`).
    since: f32,
    /// Bodies' levelling split off steps so the steps could finish
    /// without them (see [`Carried`]).
    carried: Vec<Carried>,
}

/// The levelling of one body (a big lake's region, a cave filling) split
/// off the step that was looking for it when the tick's budget ran out, so
/// the step's other areas didn't wait for it (#383). It looks on in later
/// ticks, with what levelling budget the steps leave, and moves the body
/// once it's found it, if the body is still as it found it.
/// Meanwhile the cells of the areas it has looked through (see [`area`])
/// wait, as the whole step used to, and other steps leave its body alone.
#[derive(Debug)]
struct Carried {
    job: pool::LevelJob,
    /// Seconds since its step's bodies last levelled before it.
    since: f32,
}

/// The areas carried levellings have looked through.
fn carried_areas(carried: &[Carried]) -> HashSet<[i32; 2]> {
    (carried.iter())
        .flat_map(|carried| carried.job.searched().map(area))
        .collect()
}

/// A step under way.
#[derive(Debug, Default)]
struct Step {
    /// Its cells, bottom up.
    cells: Vec<IVec3>,
    /// Stacks of bodies it levels though none of their cells is in it.
    bodies: Vec<IVec3>,
    /// Its levelling, once its cells are visited: done in the tick it
    /// begins, a body it's still looking for when the tick's budget runs
    /// out carried on apart (see [`Carried`]).
    levelling: Option<pool::LevelJob>,
    /// Visits so far: each cell is visited twice, to fall and then to plan
    /// its spreading.
    visited: usize,
    /// What its visits have counted toward the budget so far.
    spent: usize,
    /// What it has changed so far, kept aside.
    changes: Changes,
    /// The stacks and links found, once everything has fallen.
    plan: Plan,
    /// Fluids that met, to tell the world about.
    meetings: Vec<(IVec3, IVec3)>,
}

impl Step {
    /// Its visits: two a cell, or one to level its bodies if it has no
    /// cells.
    fn visits(&self) -> usize {
        (self.cells.len() * 2).max(1)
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

    fn sinks(&self, a: BlockState, b: BlockState) -> Option<Sinks> {
        self.world.sinks(a, b)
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
    /// Cells visited, with what working out stacks' links and settling in
    /// layers ([`layers::settle`]) looked at counted as more (see
    /// [`LOOKS_PER_VISIT`]).
    pub stepped: usize,
    pub active: usize,
    /// Fluid used up by reactions, in thousandths of a block.
    pub reacted: u64,
    /// Fluid seas gave (to keep their level as a cut or a drain draws on
    /// them) and took in (poured into them), in thousandths of a block
    /// (see [`pool`]).
    pub from_seas: u64,
    pub into_seas: u64,
    /// Columns levelling looked at (see [`LEVEL_PER_VISIT`]).
    pub looked: usize,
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
            .map(|queue| {
                queue.next.len()
                    + queue.bodies.len()
                    + queue.touching.len()
                    + queue
                        .step
                        .as_ref()
                        .map_or(0, |s| s.cells.len() + s.bodies.len())
                    + queue.carried.len()
            })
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
        // What seas gave and took in (and each step's reactions, briefly).
        let mut steps = TickReport::default();
        let (sea, limits) = (self.sea, self.limits);
        // Where fluids that settle in layers touch, by which of the two's
        // steps they do it in: the slower's (see [`layers`]).
        let mut touching: Vec<(BlockState, IVec3)> = Vec::new();
        let slower = |a: BlockState, b: BlockState| {
            let rate = |kind| fluid(kind).map_or(f32::INFINITY, |fluid| fluid.rate);
            match rate(a).total_cmp(&rate(b)) {
                std::cmp::Ordering::Less => a,
                std::cmp::Ordering::Greater => b,
                std::cmp::Ordering::Equal => a.min(b),
            }
        };
        // Columns levelling may look at this tick: a big body's search is
        // spread over ticks rather than landing on one.
        let level_budget = budget.saturating_mul(LEVEL_PER_VISIT);
        let mut level_left = level_budget;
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
            queue.since += seconds;
            while stepped < budget {
                if queue.step.is_none() {
                    let idle = queue.next.is_empty()
                        && queue.bodies.is_empty()
                        && queue.touching.is_empty();
                    if queue.clock < interval || idle {
                        break;
                    }
                    // (The areas a carried levelling is looking through
                    // wait for it.)
                    let waiting = carried_areas(&queue.carried);
                    // As many cells as the budget lets a step visit in its
                    // interval, at what its cells have cost lately.
                    let visits = budget as f32 * (interval / seconds).max(1.0);
                    let most = (visits / queue.cost_per_cell()) as usize;
                    if !queue.start_step(most, &waiting) {
                        break;
                    }
                    queue.clock -= interval;
                    let step = queue.step.as_ref().expect("started");
                    let share = step.visits() as f32 * (seconds / interval).min(1.0);
                    queue.per_tick = (share.ceil() as usize).max(1);
                    left = queue.per_tick;
                }
                let step = queue.step.as_mut().expect("started");
                if step.visited == step.visits() {
                    // Its cells visited: its bodies level, as far as this
                    // tick's budget for it goes.
                    let round = queue.rounds;
                    if step.levelling.is_none() {
                        begin_levelling(&*cells, kind, step, sea, limits, round);
                        if !queue.carried.is_empty() {
                            let areas = carried_areas(&queue.carried);
                            let job = step.levelling.as_mut().expect("begun");
                            for carried in &queue.carried {
                                job.leave_out(carried.job.searched(), []);
                            }
                            job.leave_out([], areas);
                        }
                    }
                    let Step {
                        changes, levelling, ..
                    } = step;
                    let layer = Layer {
                        world: &*cells,
                        changes,
                    };
                    // (Levelling that's come later than a step's interval
                    // after the last, as a big body's spread over ticks
                    // does, moves its bodies as far as that many steps
                    // would have; at most a few, after a stall.)
                    let took = (queue.since / interval).clamp(1.0, 4.0);
                    let job = levelling.as_mut().expect("begun");
                    let levelled =
                        match job.run(&layer, flow, took, &mut queue.calm, &mut level_left) {
                            Some(levelled) => levelled,
                            // Out of budget part way through a body: the
                            // step finishes with the rest, and that body
                            // levels on its own (#383).
                            None => {
                                let (levelled, rest) = job.split(&layer);
                                queue.bodies.extend(rest);
                                queue.carried.push(Carried {
                                    job: levelling.take().expect("begun"),
                                    // (This tick counts below.)
                                    since: (queue.since - seconds).max(0.0),
                                });
                                levelled
                            }
                        };
                    queue.since = 0.0;
                    let step = queue.step.take().expect("started");
                    queue.note_cost(&step);
                    note_touching(&*cells, &step.meetings, &levelled, slower, &mut touching);
                    finish_step(
                        cells,
                        step,
                        levelled,
                        &mut queue.next,
                        &mut queue.bodies,
                        &mut changed,
                        &mut steps,
                    );
                    let looked = layers::settle(
                        cells,
                        &mut queue.touching,
                        queue.rounds,
                        |a, b| slower(a, b) == kind,
                        limits.region,
                        &mut changed,
                    );
                    stepped += looked / LOOKS_PER_VISIT;
                    queue.rounds = queue.rounds.wrapping_add(1);
                    reacted += steps.reacted;
                    steps.reacted = 0;
                    continue;
                }
                if left == 0 {
                    break;
                }
                let count = step.cells.len();
                if count == 0 {
                    // Only bodies to level: no cells to visit.
                } else if step.visited < count {
                    let pos = step.cells[step.visited];
                    let layer = Layer {
                        world: &*cells,
                        changes: &step.changes,
                    };
                    if let Some(falls) = fall(&layer, flow, pos, &mut step.meetings) {
                        apply(&*cells, &mut step.changes, falls);
                    }
                } else {
                    let pos = step.cells[step.visited % count];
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
                        plan.plan_stack(&counted, kind, flow, stack);
                    }
                    // Working out a stack's links looks at many cells: the
                    // budget counts them, a visit's worth at a time.
                    let looked = counted.looked.get() / LOOKS_PER_VISIT;
                    stepped += looked;
                    step.spent += looked;
                }
                step.visited += 1;
                step.spent += 1;
                left -= 1;
                stepped += 1;
            }
            // Bodies' levelling carried on their own, with what the steps
            // left of the levelling budget, oldest first.
            let mut i = 0;
            while i < queue.carried.len() {
                let carried = &mut queue.carried[i];
                carried.since += seconds;
                let took = (carried.since / interval).clamp(1.0, 4.0);
                let Some(levelled) =
                    carried
                        .job
                        .run(&*cells, flow, took, &mut queue.calm, &mut level_left)
                else {
                    i += 1;
                    continue;
                };
                queue.carried.remove(i);
                note_touching(&*cells, &[], &levelled, slower, &mut touching);
                finish_step(
                    cells,
                    Step::default(),
                    levelled,
                    &mut queue.next,
                    &mut queue.bodies,
                    &mut changed,
                    &mut steps,
                );
                reacted += steps.reacted;
                steps.reacted = 0;
            }
        }
        // Everything that might move because of what moved.
        for cell in changed.drain(..) {
            self.wake_around(cells, cell);
        }
        for (kind, pos) in touching {
            let queue = self.queues.entry(kind).or_default();
            queue.touching.entry(pos).or_insert(queue.rounds);
        }
        self.queues.retain(|_, queue| {
            !queue.next.is_empty()
                || !queue.bodies.is_empty()
                || !queue.touching.is_empty()
                || queue.step.is_some()
                || !queue.carried.is_empty()
        });
        TickReport {
            stepped,
            active: self.active(),
            reacted,
            looked: level_budget - level_left,
            ..steps
        }
    }
}

impl Queue {
    /// What a cell of its steps has cost lately (see [`Queue::cost`]).
    fn cost_per_cell(&self) -> f32 {
        self.cost.unwrap_or(2.0).max(1.0)
    }

    /// Notes what `step`'s cells cost, done.
    fn note_cost(&mut self, step: &Step) {
        if step.cells.is_empty() {
            return;
        }
        let cost = step.spent as f32 / step.cells.len() as f32;
        self.cost = Some(self.cost.map_or(cost, |was| (was + cost) / 2.0));
    }

    /// Starts a step over every active cell but those in the areas
    /// `waiting` (for a carried levelling, see [`Carried`]), or if there
    /// are more than `most`, a fair share of each area's (see
    /// [`fair_share`]). Returns whether it did: not if there's nothing to
    /// step outside those areas.
    fn start_step(&mut self, most: usize, waiting: &HashSet<[i32; 2]>) -> bool {
        let (mut cells, held): (Vec<IVec3>, Vec<IVec3>) =
            (self.next.drain()).partition(|&pos| !waiting.contains(&area(pos)));
        self.next.extend(held);
        let (mut bodies, held): (Vec<IVec3>, Vec<IVec3>) =
            (self.bodies.drain()).partition(|&pos| !waiting.contains(&area(pos)));
        self.bodies.extend(held);
        if cells.is_empty() && bodies.is_empty() && self.touching.is_empty() {
            return false;
        }
        if cells.len() > most {
            let (taken, rest) = fair_share(cells, most, self.rounds);
            cells = taken;
            self.next.extend(rest);
        }
        cells.sort_unstable_by_key(|pos| (pos.y, pos.x, pos.z));
        bodies.sort_unstable_by_key(|pos| (pos.y, pos.x, pos.z));
        self.step = Some(Step {
            cells,
            bodies,
            ..default()
        });
        true
    }
}

/// How many columns across, each way, an area is (see [`fair_share`]): two
/// chunks.
pub const AREA: i32 = 32;

/// The area (see [`AREA`]) the column at `pos` is in.
fn area(pos: IVec3) -> [i32; 2] {
    [pos.x.div_euclid(AREA), pos.z.div_euclid(AREA)]
}

/// `most` of `cells`, active, to step now, and the rest, to wait for the
/// next step: each area of [`AREA`] by [`AREA`] columns gets an even share
/// of `most`, an area with fewer cells than its share all of them, and
/// the share it leaves going to the others. So a busy area (a lake
/// draining into a cave, a waterfall) steps less often, a part at a time,
/// rather than slowing every other area's flow by making the step longer
/// (#274). Which part of a busy area's cells comes next turns over with
/// `round`, so each gets its turn.
fn fair_share(cells: Vec<IVec3>, most: usize, round: u32) -> (Vec<IVec3>, Vec<IVec3>) {
    let mut areas: BTreeMap<[i32; 2], Vec<IVec3>> = BTreeMap::new();
    for pos in cells {
        areas.entry(area(pos)).or_default().push(pos);
    }
    let mut areas: Vec<([i32; 2], Vec<IVec3>)> = areas.into_iter().collect();
    areas.sort_by_key(|(area, cells)| (cells.len(), *area));
    let (mut taken, mut rest) = (Vec::new(), Vec::new());
    let mut left = most;
    let count = areas.len();
    for (i, (_, mut cells)) in areas.into_iter().enumerate() {
        let share = (left / (count - i)).max(1);
        if cells.len() <= share {
            left = left.saturating_sub(cells.len());
            taken.extend(cells);
            continue;
        }
        left = left.saturating_sub(share);
        cells.sort_unstable_by_key(|pos| (pos.y, pos.x, pos.z));
        let start = (round as usize).wrapping_mul(share) % cells.len();
        cells.rotate_left(start);
        rest.extend(cells.drain(share..));
        taken.extend(cells);
    }
    (taken, rest)
}

/// Notes in `touching` where fluids that settle in layers (see [`layers`])
/// touched in a step, from what its cells met (`meetings`) and its bodies'
/// levelling found, each with the fluid whose step they do it in, as
/// `slower` says of the two.
fn note_touching(
    cells: &impl CellView,
    meetings: &[(IVec3, IVec3)],
    levelled: &pool::Levelled,
    slower: impl Fn(BlockState, BlockState) -> BlockState,
    touching: &mut Vec<(BlockState, IVec3)>,
) {
    // (A lighter fluid lying on a denser is as it should be. But a body
    // notes it now and then along it, see `pool`, so only what cells met
    // is left out.)
    let met = (meetings.iter()).filter(|(pos, other)| {
        pos.y == other.y
            || matches!((layers::kind_at(cells, *pos), layers::kind_at(cells, *other)),
                (Some(a), Some(b)) if cells.sinks(a, b).is_some())
    });
    for &(pos, other) in met.chain(&levelled.touching) {
        if let (Some(a), Some(b)) = (layers::kind_at(cells, pos), layers::kind_at(cells, other))
            && layers::ordered(cells, a, b).is_some()
        {
            touching.push((slower(a, b), pos));
        }
    }
}

/// How many columns levelling may look at a tick for each cell visit the
/// tick's budget allows (see [`Simulation::tick`]): a big body's search
/// (a region of about 16,000 columns) then takes a few ticks, about a
/// step's worth at water's rate, rather than all of one. (Done in one, a
/// lake 200 across draining through its bed made ticks of 70 to 130 ms.)
const LEVEL_PER_VISIT: usize = 4;

/// Moves what `step`'s links carry, and sets it levelling the bodies it
/// touched (see [`finish_step`]).
fn begin_levelling(
    cells: &impl CellView,
    kind: BlockState,
    step: &mut Step,
    sea: Option<pool::SeaLevel>,
    limits: pool::Limits,
    round: u32,
) {
    for planned in step.plan.flows() {
        flow_through(cells, &mut step.changes, kind, &planned, planned.flow.abs());
    }
    // Then each body the step touched levels as one (see `pool`).
    // (The stacks fluid flowed into too, which may not have been woken.)
    let mut starts: Vec<IVec3> = step.plan.floors().collect();
    let mut into: Vec<IVec3> = step.changes.keys().copied().collect();
    into.sort_by_key(|p| (p.y, p.x, p.z));
    starts.extend(into);
    // (And the bodies left to level from the last step.)
    starts.extend(step.bodies.iter().copied());
    // Started from a different place each step, so when big bodies use up
    // a step's levelling (see `pool::MOST_A_STEP`), each gets its turn.
    if !starts.is_empty() {
        let turn = (round as usize).wrapping_mul(7919) % starts.len();
        starts.rotate_left(turn);
    }
    step.levelling = Some(pool::LevelJob::new(kind, starts, sea, round, limits));
}

/// Makes all `step`'s changes, its links' and what its bodies' levelling
/// came to (`levelled`), in the world, pushing each cell it touched onto
/// `changed`, and then lets the fluids it found touching others react,
/// adding what they used up and what seas gave and took in to `report`.
/// If the world has changed under the step since it began in a way its
/// changes can't be made on top of, it's dropped instead, and its cells go
/// back in `next` to step again.
fn finish_step(
    cells: &mut impl Cells,
    mut step: Step,
    levelled: pool::Levelled,
    next: &mut HashSet<IVec3>,
    bodies: &mut HashSet<IVec3>,
    changed: &mut Vec<IVec3>,
    report: &mut TickReport,
) {
    // Cells only levelling set, inside their bodies, wake nothing (see
    // `pool::Levelled::quiet`).
    let quiet: HashSet<IVec3> = levelled
        .quiet
        .iter()
        .filter(|&&pos| !step.changes.contains_key(&pos))
        .copied()
        .collect();
    for (pos, cell) in levelled.writes {
        change(&*cells, &mut step.changes, pos, cell);
    }
    // A cell something else changed since the step began (a film drying
    // up, a pump drawing from it) takes the step's change on top of that
    // one, if it can; if any can't, the step is dropped and goes again.
    // (Dropping a big step for any change in it starved a sea's breach:
    // some film always dried.)
    let mut shifted = Vec::new();
    let Some(writes) = merge(cells, &step.changes, &mut shifted) else {
        next.extend(step.cells);
        bodies.extend(step.bodies);
        return;
    };
    for (pos, current, now) in writes {
        if current != Some(now) {
            cells.set(pos, now);
        }
        // Even fluid that ended as it began moved: it fell and was refilled,
        // say, and will again.
        if !quiet.contains(&pos) {
            changed.push(pos);
        }
    }
    changed.extend(shifted);
    report.from_seas += levelled.from_seas;
    report.into_seas += levelled.into_seas;
    bodies.extend(levelled.waiting);
    bodies.extend(levelled.wake);
    report.reacted += step
        .meetings
        .into_iter()
        .map(|(from, to)| meet(cells, from, to, changed))
        .sum::<u64>();
}

/// `changes` made on top of the cells as they are now: each cell, what it
/// holds now, and what to set it to. `None` if they can't be, or if what's
/// short went further than this looks (through an opening to a cell two or
/// more below, as from a pond's thin top cell).
///
/// Both changes' amounts are kept. Where something took fluid that the step
/// moves on (a pump, from a cell it falls out of), or filled the room it
/// moves into (an outlet), the step moves that much less: what's short
/// comes off a cell beside or below that the step put fluid in, and what
/// doesn't fit stays in one beside or above that it took fluid from (up or
/// down a fall, past the cells that passed on as much as they got). Those
/// cells are pushed onto `shifted`.
fn merge(
    cells: &impl CellView,
    changes: &Changes,
    shifted: &mut Vec<IVec3>,
) -> Option<Vec<(IVec3, Option<Cell>, Cell)>> {
    let mut writes = Vec::with_capacity(changes.len());
    // The cells that would hold less than none, or more than their room.
    let mut wrong = Vec::new();
    for (&pos, &(was, now)) in changes {
        let current = cells.cell(pos);
        let sum = if current == was {
            Sum::of(now)?
        } else {
            on_top(was, now, current)?
        };
        if sum.off() != 0 {
            wrong.push((pos, sum));
        } else {
            writes.push((pos, current, sum.cell()?));
        }
    }
    if wrong.is_empty() {
        return Some(writes);
    }
    // Rare, so only now are the cells found by where they are.
    let index: HashMap<IVec3, usize> = (writes.iter().enumerate())
        .map(|(i, &(pos, ..))| (pos, i))
        .collect();
    wrong.sort_unstable_by_key(|(pos, _)| (pos.y, pos.x, pos.z));
    for (pos, mut sum) in wrong {
        // Fluid only moves down and sideways, so what's short went below
        // or beside, and what doesn't fit came from above or beside.
        let down = if sum.off() < 0 {
            IVec3::NEG_Y
        } else {
            IVec3::Y
        };
        let open = |pos: IVec3| !matches!(cells.cell(pos), None | Some(Cell::Closed));
        let column = (1..)
            .map(|n| pos + down * n)
            .take_while(|at| changes.contains_key(at));
        let beside = SIDES.map(|side| pos + side);
        // (Round a corner only if there's a way: not through a wall.)
        let round = beside
            .into_iter()
            .filter(|&at| open(at) || open(pos + down))
            .map(|at| at + down);
        for at in column.chain(beside).chain(round) {
            let Some(&i) = index.get(&at) else {
                continue;
            };
            let (at, _, there) = &mut writes[i];
            let (was, now) = changes[at];
            let moved = Sum::of(now)?.amount - Sum::of(was?)?.amount;
            let mut other = Sum::of(*there)?;
            if other.kind.is_some() && other.kind != sum.kind {
                continue;
            }
            // Less of what the step moved there, at most all of it.
            let back = if sum.off() < 0 {
                sum.off().max(-other.amount).max(-moved.max(0))
            } else {
                sum.off()
                    .min(other.room - other.amount)
                    .min((-moved).max(0))
            };
            other.kind = sum.kind;
            other.amount += back;
            sum.amount -= back;
            *there = other.cell()?;
            shifted.push(*at);
            if sum.off() == 0 {
                break;
            }
        }
        writes.push((pos, cells.cell(pos), sum.cell()?));
    }
    Some(writes)
}

/// A cell's fluid as a sum of changes to it, which may come to less than
/// none or more than the cell's `room`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Sum {
    kind: Option<BlockState>,
    amount: i32,
    room: i32,
}

impl Sum {
    fn of(cell: Cell) -> Option<Self> {
        let (kind, amount, room) = match cell {
            Cell::Open(room) => (None, 0, room),
            Cell::Fluid(kind, amount, room) => (Some(kind), amount, room),
            Cell::Closed => return None,
        };
        Some(Self {
            kind,
            amount: amount as i32,
            room: room as i32,
        })
    }

    /// How much it is over its room, or if it's less than none, below.
    fn off(self) -> i32 {
        self.amount - self.amount.clamp(0, self.room)
    }

    /// The cell holding it, if one can.
    fn cell(self) -> Option<Cell> {
        if self.off() != 0 {
            return None;
        }
        match self.kind {
            Some(kind) => Some(fill(kind, self.amount as u16, self.room as u16)),
            None => Some(Cell::Open(self.room as u16)),
        }
    }
}

/// The change from `was` to `now` made on top of the cell as it is now,
/// `current`, keeping both changes' amounts: if all three hold the same
/// fluid (or none) in the same room.
fn on_top(was: Option<Cell>, now: Cell, current: Option<Cell>) -> Option<Sum> {
    let (was, now, current) = (Sum::of(was?)?, Sum::of(now)?, Sum::of(current?)?);
    if was.room != now.room || current.room != now.room {
        return None;
    }
    let mut kinds = [was.kind, now.kind, current.kind].into_iter().flatten();
    let kind = kinds.next();
    if kinds.any(|other| Some(other) != kind) {
        return None;
    }
    Some(Sum {
        kind,
        amount: current.amount + now.amount - was.amount,
        room: now.room,
    })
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
    pub const LAVA: BlockState = BlockState(2);
    pub const OIL: BlockState = BlockState(4);

    pub fn water() -> Fluid {
        Fluid {
            rate: 20.0,
            speed: 20.0,
            fall: FULL_FLUID,
            film: 62,
            ripple: 2,
            move_speed: 0.5,
            view_color: Color::BLACK,
            view_distance: 10.0,
            evaporation: 0.0,
            temperature: None,
            density: None,
            sound: None,
        }
    }

    pub fn lava() -> Fluid {
        Fluid {
            rate: 4.0,
            speed: 1.2,
            fall: 500,
            film: 250,
            ripple: 50,
            ..water()
        }
    }

    /// Slower than water, and lighter: it floats on it.
    pub fn oil() -> Fluid {
        Fluid {
            rate: 6.0,
            speed: 3.0,
            fall: 600,
            film: 125,
            ripple: 10,
            ..water()
        }
    }

    /// How much of a denser fluid weighs as much as a block of a lighter
    /// one in a [`Grid`], as of the game's water and oil.
    pub const LIFTS: u16 = 850;

    /// Cells in a map: anything not in it is closed, and anything in
    /// `unloaded` isn't loaded.
    #[derive(Default, Clone)]
    pub struct Grid {
        pub cells: HashMap<IVec3, Cell>,
        pub unloaded: HashSet<IVec3>,
        /// The fluids that react, and how.
        pub reactions: Vec<(BlockState, BlockState, Reaction)>,
        /// The fluids that sink through others: the denser, then the
        /// lighter.
        pub sinks: Vec<(BlockState, BlockState)>,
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

        fn sinks(&self, a: BlockState, b: BlockState) -> Option<Sinks> {
            self.sinks.contains(&(a, b)).then(|| Sinks {
                needs: LIFTS,
                film: fluids(b).unwrap().film,
                ripple: fluids(a).unwrap().ripple,
            })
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
        static OIL_FLOW: std::sync::LazyLock<Fluid> = std::sync::LazyLock::new(oil);
        match state {
            WATER => Some(&WATER_FLOW),
            LAVA => Some(&LAVA_FLOW),
            OIL => Some(&OIL_FLOW),
            _ => None,
        }
    }

    /// Pours `amount` at `pos` and wakes it.
    pub fn pour(grid: &mut Grid, sim: &mut Simulation, pos: IVec3, kind: BlockState, amount: u16) {
        grid.set(pos, Cell::Fluid(kind, amount, FULL_FLUID));
        sim.wake_around(grid, pos);
    }

    /// Ticks until nothing's active, checking that each fluid's total never
    /// changes. Returns how many ticks it took. Fails if it doesn't settle
    /// within `limit`.
    pub fn settle(grid: &mut Grid, sim: &mut Simulation, limit: usize) -> usize {
        let totals = [WATER, LAVA, OIL].map(|kind| grid.total(kind));
        for ticks in 0..limit {
            if sim.active() == 0 {
                return ticks;
            }
            sim.tick(grid, fluids, 0.1, usize::MAX);
            assert_eq!([WATER, LAVA, OIL].map(|kind| grid.total(kind)), totals);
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

    /// Fluid put in a cell a step under way has changed (as a film drying
    /// up takes some away) doesn't throw the step away: the step's change
    /// is made on top of it, and the step shows when it's done, keeping
    /// both.
    #[test]
    fn a_step_takes_a_change_made_under_it() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::Y);
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::Y, WATER, 500);
        let under_way = |sim: &Simulation| sim.queues.values().any(|queue| queue.step.is_some());
        // Once the step has let the water fall (its first visit),
        while !under_way(&sim) {
            sim.tick(&mut grid, fluids, 0.01, usize::MAX);
        }
        assert_eq!(grid.amount(IVec3::Y), 500, "nothing shows mid-step");
        // ten units land under it.
        grid.set(IVec3::ZERO, Cell::Fluid(WATER, 10, FULL_FLUID));
        while under_way(&sim) {
            sim.tick(&mut grid, fluids, 0.01, usize::MAX);
        }
        assert_eq!((grid.amount(IVec3::Y), grid.amount(IVec3::ZERO)), (0, 510));
    }

    /// A pump that takes fluid a step under way lets fall, or an outlet
    /// that fills the room it falls into, doesn't throw the step away
    /// either: that much less falls, however long the fall.
    #[test]
    fn a_step_moves_less_where_its_fluid_or_room_is_taken() {
        // How many cells fall, 500 in each; what's changed under way, if
        // anything, and to what; and what each cell holds once the step
        // ends, from the bottom.
        let cases: [(i32, Option<(i32, u16)>, &[u16]); 6] = [
            (1, None, &[500, 0]),
            // 300 pumped out as it falls.
            (1, Some((1, 200)), &[200, 0]),
            // 700 poured in under it.
            (1, Some((0, 700)), &[1000, 200]),
            (3, None, &[500, 500, 500, 0]),
            (3, Some((3, 200)), &[200, 500, 500, 0]),
            (3, Some((0, 700)), &[1000, 500, 500, 200]),
        ];
        let mut took = 0;
        for (falling, change, expected) in cases {
            let mut grid = Grid::default();
            grid.open(IVec3::ZERO, IVec3::Y * falling);
            let mut sim = Simulation::default();
            for y in 1..=falling {
                pour(&mut grid, &mut sim, IVec3::Y * y, WATER, 500);
            }
            // Until the step has worked out what every cell does.
            let mut ticks = 0;
            let worked_out = |sim: &Simulation| {
                let step = sim.queues[&WATER].step.as_ref();
                step.is_some_and(|step| step.changes.len() == falling as usize + 1)
            };
            while !worked_out(&sim) {
                sim.tick(&mut grid, fluids, 0.001, usize::MAX);
                ticks += 1;
            }
            if let Some((y, amount)) = change {
                grid.set(IVec3::Y * y, Cell::Fluid(WATER, amount, FULL_FLUID));
            }
            let holds = |grid: &Grid| -> Vec<u16> {
                (0..=falling).map(|y| grid.amount(IVec3::Y * y)).collect()
            };
            // Until it ends, as soon as with nothing changed.
            let before = holds(&grid);
            while holds(&grid) == before {
                sim.tick(&mut grid, fluids, 0.001, usize::MAX);
                ticks += 1;
            }
            assert_eq!(holds(&grid), expected, "{falling} falling, {change:?}");
            match change {
                None => took = ticks,
                Some(_) => assert_eq!(ticks, took, "{falling} falling, {change:?}"),
            }
        }
    }

    /// Fluid a step can't move as planned never goes through a wall: the
    /// step is dropped rather than leaving it in water past one.
    #[test]
    fn what_doesnt_fit_stays_on_its_side_of_a_wall() {
        let water = |amount| Cell::Fluid(WATER, amount, FULL_FLUID);
        let mut grid = Grid::default();
        // Under a ceiling and beside a wall, with water on top of the wall.
        let (here, past) = (IVec3::ZERO, IVec3::new(1, 1, 0));
        grid.cells.insert(here, water(900));
        grid.cells.insert(past, water(500));
        let mut changes = Changes::default();
        changes.insert(here, (Some(Cell::OPEN), water(300)));
        changes.insert(past, (Some(water(700)), water(300)));
        assert_eq!(merge(&grid, &changes, &mut Vec::new()), None);
        // With the ceiling gone, there's a way between them.
        grid.cells.insert(IVec3::Y, Cell::OPEN);
        let writes = merge(&grid, &changes, &mut Vec::new()).unwrap();
        let now = |pos| writes.iter().find(|write| write.0 == pos).unwrap().2;
        assert_eq!((now(here), now(past)), (water(1000), water(300)));
    }

    /// A pump drawing from a thin fall doesn't hold up the same fluid
    /// elsewhere: a drop far away falls as fast as with no pump.
    #[test]
    fn a_pump_in_a_fall_doesnt_slow_other_flow() {
        let lands_after = |pumped: u16| {
            let mut grid = Grid::default();
            let (spring, pump) = (IVec3::new(0, 9, 0), IVec3::new(0, 5, 0));
            grid.open(IVec3::ZERO, spring);
            let far = IVec3::new(100, 0, 0);
            grid.open(far, far + IVec3::Y * 60);
            let mut sim = Simulation::default();
            pour(&mut grid, &mut sim, far + IVec3::Y * 60, WATER, 500);
            for tick in 0.. {
                // In drops, with gaps between them.
                if tick % 9 == 0 {
                    let here = (grid.amount(spring) + 120).min(FULL_FLUID);
                    pour(&mut grid, &mut sim, spring, WATER, here);
                }
                // As pumps run, a tick in three.
                if tick % 3 == 0 {
                    let left = grid.amount(pump).saturating_sub(pumped);
                    grid.set(pump, fill(WATER, left, FULL_FLUID));
                    sim.wake_around(&grid, pump);
                }
                sim.tick(&mut grid, fluids, 1.0 / 60.0, usize::MAX);
                if grid.amount(far) > 0 {
                    return tick;
                }
                assert!(tick < 5_000, "never landed");
            }
            unreachable!()
        };
        let unpumped = lands_after(0);
        for pumped in [10, 60, 1000] {
            // (Within a step's three ticks: when in them a step ends depends
            // on how many cells it has.)
            let landed = lands_after(pumped);
            assert!(
                landed <= unpumped + 3,
                "{pumped} pumped: {landed}, not {unpumped}"
            );
        }
    }

    /// A slab put in a cell a step under way let water fall into changes
    /// the room there, which the step's change can't be made on top of:
    /// the step is dropped, and nothing shows when it would have ended.
    #[test]
    fn a_step_under_a_new_slab_is_dropped() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::Y);
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::Y, WATER, 500);
        let under_way = |sim: &Simulation| sim.queues.values().any(|queue| queue.step.is_some());
        while !under_way(&sim) {
            sim.tick(&mut grid, fluids, 0.01, usize::MAX);
        }
        grid.set(IVec3::ZERO, Cell::Open(500));
        while under_way(&sim) {
            sim.tick(&mut grid, fluids, 0.01, usize::MAX);
        }
        assert_eq!((grid.amount(IVec3::Y), grid.amount(IVec3::ZERO)), (500, 0));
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
        for scene in 0..300 {
            let mut grid = Grid::default();
            // Every other scene across a corner of four areas, so a body's
            // levelling carried on apart from its step meets the steps and
            // searches of the areas beside it (#383).
            let origin = if scene % 2 == 1 {
                IVec3::new(AREA - 4, 0, AREA - 4)
            } else {
                IVec3::ZERO
            };
            for x in origin.x..origin.x + 8 {
                for y in 0..6 {
                    for z in origin.z..origin.z + 8 {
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

    /// Through an opening a fluid passes at most its `speed` a second for
    /// each block of it wet, a step: a column four deep beside an empty
    /// one, with a speed of 2 blocks a second at 20 steps a second, gives
    /// 400 units through the opening four high (not the quarter of the
    /// difference, 1,000).
    #[test]
    fn an_opening_passes_at_most_the_fluids_speed() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(1, 3, 0));
        flood(&mut grid, IVec3::ZERO, IVec3::new(0, 3, 0));
        let fluid = Fluid {
            speed: 2.0,
            ..water()
        };
        let mut plan = Plan::default();
        let stack = plan.stack(&grid, WATER, IVec3::ZERO).unwrap();
        plan.plan_stack(&grid, WATER, &fluid, stack);
        let flows: Vec<i64> = plan.flows().iter().map(|p| p.flow.abs()).collect();
        assert_eq!(flows, [400]);
    }

    /// A film on a ledge a cell from its edge, too thin to spread over dry
    /// ground, still runs onto the edge's cell, beside the drop, and over.
    #[test]
    fn a_film_runs_off_a_ledge_beside_it() {
        let mut grid = Grid::default();
        grid.open(IVec3::new(0, 1, 0), IVec3::new(3, 1, 0));
        grid.open(IVec3::new(4, -3, 0), IVec3::new(4, 1, 0));
        grid.set(IVec3::new(2, 1, 0), Cell::Fluid(WATER, 40, FULL_FLUID));
        let mut sim = Simulation::default();
        sim.wake(&grid, IVec3::new(2, 1, 0));
        settle(&mut grid, &mut sim, 400);
        let fell: u32 = (-3..1)
            .map(|y| grid.amount(IVec3::new(4, y, 0)) as u32)
            .sum();
        assert!(fell > 30, "{fell} ran off");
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
        assert!(grid.amount(IVec3::new(2, 0, 0)) >= FULL_FLUID - 2);
    }

    /// Half a bucket poured on the shore beside a pond full to the brim,
    /// level with the ground, runs into the pond: a film beside its own
    /// fluid isn't stopped from joining it.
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
            plan.plan_stack(&grid, WATER, fluids(WATER).unwrap(), s);
            let flows = plan.flows();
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
    /// side or at a corner: the pond fills the hole, and none spills onto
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
    /// beside it: the pond fills each, and none spills onto the shore.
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

    /// A pond filled a little over its brim, by less than a film, holds it
    /// as a thin layer over its surface (drawn as nothing, see #261), and a
    /// hole dug a block from its shore stays dry: the layer lies on the
    /// pond, not on the ground, so it doesn't run off toward a drop as a
    /// film on the ground would.
    #[test]
    fn a_pond_a_little_over_its_brim_keeps_it_from_a_hole_nearby() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(7, 2, 7));
        flood(&mut grid, IVec3::ZERO, IVec3::new(7, 0, 7));
        grid.open(IVec3::new(-4, 1, -4), IVec3::new(11, 2, 11));
        let mut sim = Simulation::default();
        // A block over the 64 columns: 15 or 16 units each.
        pour(&mut grid, &mut sim, IVec3::new(3, 1, 3), WATER, FULL_FLUID);
        settle(&mut grid, &mut sim, 4000);
        let layer: Vec<u16> = (0..8)
            .flat_map(|x| (0..8).map(move |z| IVec3::new(x, 1, z)))
            .map(|pos| grid.amount(pos))
            .collect();
        assert!(layer.iter().all(|&a| (15..=16).contains(&a)), "{layer:?}");
        // A hole a block from the shore, by the middle of a side.
        let hole = IVec3::new(9, 0, 4);
        grid.cells.insert(hole, Cell::OPEN);
        sim.wake_around(&grid, hole);
        for _ in 0..640 {
            sim.tick(&mut grid, fluids, 1.0 / 64.0, usize::MAX);
        }
        assert_eq!(grid.amount(hole), 0, "the hole stayed dry");
        assert_eq!(grid.amount(IVec3::new(8, 1, 4)), 0, "and the shore");
    }

    /// Two columns a ripple apart don't flow through their link, but as a
    /// body they level: `might_move` says they'd move (as a chunk loading
    /// asks), and they settle to the unit.
    #[test]
    fn columns_a_ripple_apart_level_as_a_body() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(1, 1, 0));
        grid.set(IVec3::ZERO, Cell::Fluid(WATER, 251, FULL_FLUID));
        grid.set(IVec3::X, Cell::Fluid(WATER, 249, FULL_FLUID));
        let mut plan = Plan::default();
        assert!(might_move(&grid, &water(), IVec3::ZERO, &mut plan));
        let mut sim = Simulation::default();
        sim.wake(&grid, IVec3::ZERO);
        settle(&mut grid, &mut sim, 100);
        assert_eq!(
            [grid.amount(IVec3::ZERO), grid.amount(IVec3::X)],
            [250, 250]
        );
    }

    /// The surface of a still lake along the edge of what's loaded is
    /// still: `might_move` says so from its neighbours, as it does in the
    /// middle, rather than looking through the lake for each cell (#185).
    #[test]
    fn a_still_surface_at_the_edge_of_whats_loaded_looks_no_further() {
        let mut grid = Grid::default();
        flood(&mut grid, IVec3::ZERO, IVec3::new(63, 3, 63));
        for y in 0..=4 {
            for z in 0..64 {
                grid.unloaded.insert(IVec3::new(64, y, z));
            }
        }
        let edge = IVec3::new(63, 3, 10);
        let counted = stack::Counted::new(&grid);
        let mut plan = Plan::default();
        assert!(!might_move(&counted, &water(), edge, &mut plan));
        assert!(
            counted.looked.get() < 30,
            "looked at {}",
            counted.looked.get()
        );
        // As one in the middle.
        let counted = stack::Counted::new(&grid);
        assert!(!might_move(
            &counted,
            &water(),
            IVec3::new(30, 3, 30),
            &mut plan
        ));
        assert!(
            counted.looked.get() < 30,
            "looked at {}",
            counted.looked.get()
        );
    }

    /// Two pits either side of a row of bottom slabs, the slabs' tops wet
    /// with a film: the pits are lower than the slabs' tops, so they don't
    /// meet there, and each keeps its own level as the film runs off into
    /// them.
    #[test]
    fn pits_beside_a_wet_slab_keep_their_own_levels() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(2, 1, 2));
        for z in 0..3 {
            grid.set(IVec3::new(0, 0, z), Cell::Fluid(WATER, 400, FULL_FLUID));
            grid.set(IVec3::new(1, 0, z), Cell::Fluid(WATER, 20, 500));
            grid.set(IVec3::new(2, 0, z), Cell::Fluid(WATER, 100, FULL_FLUID));
        }
        let mut sim = Simulation::default();
        for pos in grid.cells.keys().copied().collect::<Vec<_>>() {
            sim.wake(&grid, pos);
        }
        settle(&mut grid, &mut sim, 400);
        for z in 0..3 {
            assert!(
                grid.amount(IVec3::new(0, 0, z)) >= 400,
                "the high pit kept its own"
            );
            assert!(
                grid.amount(IVec3::new(2, 0, z)) <= 125,
                "the low pit took only the film"
            );
        }
    }

    /// Water falling down a well one wide, joined at its foot to a full one
    /// beside it, isn't written over as the well levels with it: levelling
    /// stops at the falling water, so nothing is lost.
    #[test]
    fn levelling_a_well_keeps_the_water_falling_down_it() {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(0, 29, 0));
        grid.open(IVec3::new(1, 0, 0), IVec3::new(1, 0, 0));
        grid.open(IVec3::new(2, 0, 0), IVec3::new(2, 31, 0));
        flood(&mut grid, IVec3::ZERO, IVec3::new(0, 29, 0));
        for y in (6..=30).step_by(3) {
            grid.set(
                IVec3::new(2, y, 0),
                Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID),
            );
        }
        let mut sim = Simulation::default();
        for pos in grid.cells.keys().copied().collect::<Vec<_>>() {
            sim.wake(&grid, pos);
        }
        // `settle` checks the total every tick.
        settle(&mut grid, &mut sim, 4000);
    }

    /// Another fluid lying on a body below y = 0 (that doesn't react with
    /// it) stays as the body levels under it.
    #[test]
    fn levelling_below_zero_leaves_another_fluid_on_it() {
        let mut grid = Grid::default();
        grid.open(IVec3::new(0, -3, 0), IVec3::new(1, -2, 0));
        grid.set(IVec3::new(0, -3, 0), Cell::Fluid(WATER, 300, FULL_FLUID));
        grid.set(IVec3::new(1, -3, 0), Cell::Fluid(WATER, 900, FULL_FLUID));
        grid.set(
            IVec3::new(0, -2, 0),
            Cell::Fluid(LAVA, FULL_FLUID, FULL_FLUID),
        );
        let mut sim = Simulation::default();
        for pos in grid.cells.keys().copied().collect::<Vec<_>>() {
            sim.wake(&grid, pos);
        }
        for _ in 0..40 {
            sim.tick(&mut grid, fluids, 0.05, usize::MAX);
        }
        assert_eq!(grid.total(LAVA), FULL_FLUID as u64);
        assert_eq!(grid.total(WATER), 1200);
    }

    /// A trench one wide dug off a pond fills about as fast as one two wide
    /// (it levels with the pond), while a gap one wide in a wall, short, is
    /// a passage that pours.
    #[test]
    fn a_long_trench_one_wide_levels_with_its_pond() {
        let filled = |width: i32| {
            let mut grid = Grid::default();
            grid.open(IVec3::ZERO, IVec3::new(11, 2, 11));
            flood(&mut grid, IVec3::ZERO, IVec3::new(11, 1, 11));
            grid.open(IVec3::new(12, 0, 4), IVec3::new(31, 2, 3 + width));
            flow_for(&mut grid, 3.0);
            let trench = blocks_in(&grid, IVec3::new(12, 0, 4), IVec3::new(31, 2, 3 + width));
            trench / (20.0 * width as f32 * 2.0)
        };
        let (one, two) = (filled(1), filled(2));
        assert!(
            one > 0.6 && one > 0.8 * two,
            "{one} full one wide, {two} two wide"
        );
    }

    /// A gap one wide through a wall up to [`pool::SHORT`] thick pours into
    /// a basin slowly, turning a corner or not; through a thicker one it's
    /// a tunnel, which levels the two; and a trench one wide dug off the
    /// pond, winding or widened a little partway, fills with it.
    #[test]
    fn a_gap_pours_and_a_trench_fills() {
        // A pond 12 across, two deep, `path` dug from its side at x = 12,
        // and with `basin`, a basin beyond the path's end.
        let dug = |path: &[IVec3], basin: bool| {
            let mut grid = Grid::default();
            grid.open(IVec3::ZERO, IVec3::new(11, 2, 11));
            flood(&mut grid, IVec3::ZERO, IVec3::new(11, 1, 11));
            for &pos in path {
                grid.open(pos, pos + IVec3::Y);
            }
            let end = *path.last().unwrap() + IVec3::X;
            let (low, high) = (end.with_z(0), end.with_z(11) + IVec3::new(7, 2, 0));
            if basin {
                grid.open(low, high);
            }
            flow_for(&mut grid, 2.0);
            let through = blocks_in(&grid, low, high);
            let along: f32 = path
                .iter()
                .map(|&pos| grid.amount(pos) as f32 / 1000.0)
                .sum();
            (through, along / path.len() as f32)
        };
        let straight =
            |long: i32| -> Vec<IVec3> { (12..12 + long).map(|x| IVec3::new(x, 0, 5)).collect() };
        let (short, _) = dug(&straight(pool::SHORT as i32), true);
        assert!(short < 10.0, "{short} through a gap");
        let (long, _) = dug(&straight(pool::SHORT as i32 + 3), true);
        assert!(
            long > 5.0 * short,
            "{long} through a tunnel, {short} through a gap"
        );
        let corner = [
            IVec3::new(12, 0, 5),
            IVec3::new(12, 0, 6),
            IVec3::new(13, 0, 6),
        ];
        let (corner, _) = dug(&corner, true);
        assert!(corner < 2.0 * short, "{corner} through a gap that turns");
        // East two, then a turn north or south, over and over.
        let winding: Vec<IVec3> = (0..5)
            .flat_map(|i| {
                let (x, z) = (12 + 2 * i, 5 + i % 2);
                let turn = 5 + (i + 1) % 2;
                [
                    IVec3::new(x, 0, z),
                    IVec3::new(x + 1, 0, z),
                    IVec3::new(x + 1, 0, turn),
                ]
            })
            .collect();
        let (_, full) = dug(&winding, false);
        assert!(full > 0.8, "a winding trench {full} full");
        // Thirty long, widened by two cells partway (a two by two with it):
        // still a trench.
        let mut widened = straight(30);
        widened.extend([IVec3::new(16, 0, 6), IVec3::new(17, 0, 6)]);
        let (_, full) = dug(&widened, false);
        assert!(full > 0.7, "a widened trench {full} full");
    }

    /// A cut dug beside the sea down below its bed fills to the sea's level
    /// as fast as the sea can level into it: the sea's edge above the drop
    /// isn't a heap of fallen water to it.
    #[test]
    fn a_cut_below_the_seas_bed_fills_from_it() {
        let mut grid = Grid::default();
        // The sea four deep on a bed at y 10, and a cut beside it to y 0.
        grid.open(IVec3::new(0, 10, 0), IVec3::new(199, 15, 199));
        flood(&mut grid, IVec3::new(0, 10, 0), IVec3::new(199, 13, 199));
        let cut = (IVec3::new(200, 0, 85), IVec3::new(229, 15, 114));
        grid.open(cut.0, cut.1);
        let mut sim = Simulation {
            sea: Some(pool::SeaLevel {
                fluid: WATER,
                base: 14_000,
                surface: 14_000,
            }),
            ..default()
        };
        for z in 0..200 {
            for y in 10..14 {
                sim.wake(&grid, IVec3::new(199, y, z));
            }
        }
        for _ in 0..12 * 64 {
            sim.tick(&mut grid, fluids, 1.0 / 64.0, usize::MAX);
        }
        // 30 by 30, 14 deep to the sea's level.
        let filled = blocks_in(&grid, cut.0, cut.1);
        assert!(filled > 0.9 * 12_600.0, "{filled} blocks in the cut");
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
    /// beside it, a little higher, can't flow in, and the scene settles.
    #[test]
    fn lava_beside_a_capped_stack_settles() {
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
    /// A block placed under a ledge in an open pond (a stone above it, or
    /// a slab full of water) pushes its water up the stacks beside the
    /// ledge to the pond's surface, rather than deleting it.
    #[test]
    fn pushing_aside_climbs_beside_a_ledge() {
        for ledge in [Cell::Closed, Cell::Fluid(WATER, 500, 500)] {
            let mut grid = Grid::default();
            grid.open(IVec3::ZERO, IVec3::new(4, 5, 4));
            flood(&mut grid, IVec3::ZERO, IVec3::new(4, 4, 4));
            grid.cells.insert(IVec3::new(2, 2, 2), ledge);
            let pos = IVec3::new(2, 1, 2);
            grid.cells.insert(pos, Cell::Closed);
            let (left, into) = push_aside(&mut grid, pos, WATER, 1000, &HashSet::new());
            assert_eq!(left, 0, "{ledge:?}");
            assert!(into.iter().all(|at| at.y == 5), "{ledge:?}: {into:?}");
        }
    }

    /// A full pond under a deck of slabs (cells with half a block's room),
    /// dry or full of water, open air above, has no room above it: a block
    /// placed in it pushes none up through the slabs, from its own column
    /// or one beside it.
    #[test]
    fn pushing_aside_goes_through_no_slab() {
        let half = FULL_FLUID / 2;
        for deck in [Cell::Open(half), Cell::Fluid(WATER, half, half)] {
            for ledge in [false, true] {
                let mut grid = Grid::default();
                grid.open(IVec3::ZERO, IVec3::new(4, 5, 4));
                flood(&mut grid, IVec3::ZERO, IVec3::new(4, 2, 4));
                for x in 0..5 {
                    for z in 0..5 {
                        grid.cells.insert(IVec3::new(x, 3, z), deck);
                    }
                }
                let pos = IVec3::new(2, 0, 2);
                grid.cells.insert(pos, Cell::Closed);
                if ledge {
                    grid.cells.insert(pos + IVec3::Y, Cell::Closed);
                }
                let (left, into) = push_aside(&mut grid, pos, WATER, 1000, &HashSet::new());
                assert_eq!((left, into), (1000, vec![]), "{deck:?} {ledge}");
            }
        }
    }

    /// A block placed at the bottom of a full column pushes its water up
    /// the column to its top, wherever that is within [`STACK_REACH`]; one
    /// deeper than that, or capped, has nowhere for it, and it's deleted.
    /// So the cost of a block is bounded however deep the body.
    #[test]
    fn pushing_aside_goes_up_the_stack_within_reach() {
        let pushed = |depth: i32, capped: bool| {
            let mut grid = Grid::default();
            grid.open(IVec3::ZERO, IVec3::new(0, depth + 1, 0));
            flood(&mut grid, IVec3::ZERO, IVec3::new(0, depth, 0));
            if capped {
                // Open ground beside the cap, which none may reach
                // through it.
                grid.cells.insert(IVec3::new(0, depth + 1, 0), Cell::Closed);
                grid.open(IVec3::new(1, depth + 1, 0), IVec3::new(2, depth + 2, 0));
            }
            // The block in the bottom cell, its water gone from there.
            grid.cells.insert(IVec3::ZERO, Cell::Closed);
            push_aside(&mut grid, IVec3::ZERO, WATER, 1000, &HashSet::new())
        };
        let reach = STACK_REACH as i32;
        assert_eq!(pushed(10, false), (0, vec![IVec3::new(0, 11, 0)]));
        assert_eq!(pushed(reach - 1, false), (0, vec![IVec3::new(0, reach, 0)]));
        assert_eq!(pushed(reach, false), (1000, vec![]), "out of reach");
        assert_eq!(pushed(10, true), (1000, vec![]), "sealed");
    }

    #[test]
    fn pushing_aside_looks_sideways_through_the_fluid_first() {
        let full = Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID);
        let push = |cells: &[(IVec3, Cell)], amount: u16| {
            let mut grid = Grid::default();
            grid.cells.extend(cells.iter().copied());
            let (left, _) = push_aside(&mut grid, IVec3::ZERO, WATER, amount, &HashSet::new());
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
            push_aside(&mut grid, IVec3::ZERO, WATER, 1000, &HashSet::new());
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
            let (left, mut into) = push_aside(&mut grid, pos, WATER, amount, &HashSet::new());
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
    pub const LAVA_WATER: Reaction = Reaction {
        fluid: LAVA,
        makes: STONE,
        at_least: FULL_FLUID / 2,
        uses: FULL_FLUID / 4,
        particles: None,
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

    /// A pond draining through a hole in its floor goes down steadily: no
    /// voxel's drawn height ever goes back up.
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
        for tick in 0..400 {
            sim.tick(&mut grid, fluids, 0.02, usize::MAX);
            let now = drawn(&grid, &last);
            for (i, (&before, &after)) in last.iter().zip(&now).enumerate() {
                assert!(
                    after <= before,
                    "tick {tick}: {} rose from {before} to {after}",
                    pond[i]
                );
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

    /// A lake `size` across and `depth` deep, at rest, and a channel 3
    /// wide and 60 long dug off it to its bed: when the channel holds nine
    /// tenths of what it will (none if not in a minute), and how many cells
    /// flow visited.
    pub fn channel_off_a_lake(size: i32, depth: i32) -> (Option<f32>, usize) {
        let mut grid = Grid::default();
        let top = depth + 1;
        grid.open(IVec3::ZERO, IVec3::new(size - 1, top, size - 1));
        flood(
            &mut grid,
            IVec3::ZERO,
            IVec3::new(size - 1, depth - 1, size - 1),
        );
        let z = size / 2;
        let (from, to) = (
            IVec3::new(size, 0, z - 1),
            IVec3::new(size + 59, top, z + 1),
        );
        grid.open(from, to);
        let area = (size * size + 180) as f32;
        let level = depth as f32 * (size * size) as f32 / area;
        let full: f32 = std::env::var("FULL").map_or(0.9, |s| s.parse().unwrap());
        let want = full * 180.0 * level;
        // The lake at rest, the channel just dug: what that wakes.
        let mut sim = Simulation::default();
        for y in 0..=top {
            for dz in -1..=1 {
                sim.wake_around(&grid, IVec3::new(size, y, z + dz));
            }
        }
        let dt = 1.0 / 64.0;
        let (mut time, mut filled) = (0.0, None);
        let total = grid.total(WATER);
        let mut visits = 0;
        while time < 60.0 && filled.is_none() {
            visits += sim.tick(&mut grid, fluids, dt, 4096).stepped;
            time += dt;
            if blocks_in(&grid, from, to) >= want {
                filled = Some(time);
            }
        }
        assert_eq!(grid.total(WATER), total);
        (filled, visits)
    }

    /// Water in a slab walled in over the middle of a lake falls onto the
    /// lake when it drains below it: levelling the column under it, inside
    /// the lake, wakes it. Once settled, woken, nothing moves.
    #[test]
    fn water_in_a_slab_over_a_lake_falls_when_it_drains() {
        let size = 12;
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(size - 1, 3, size - 1));
        flood(&mut grid, IVec3::ZERO, IVec3::new(size - 1, 1, size - 1));
        let z = size / 2;
        grid.open(IVec3::new(size, 0, z - 1), IVec3::new(size + 29, 3, z + 1));
        let slab = IVec3::new(5, 2, 5);
        for side in SIDES {
            grid.cells.insert(slab + side, Cell::Closed);
        }
        grid.cells.insert(slab, Cell::Fluid(WATER, 400, 500));
        let mut sim = Simulation::default();
        for y in 0..4 {
            for dz in -1..=1 {
                sim.wake_around(&grid, IVec3::new(size, y, z + dz));
            }
        }
        settle(&mut grid, &mut sim, 4000);
        let before = grid.cells.clone();
        let fluid: Vec<IVec3> = grid
            .cells
            .iter()
            .filter(|(_, cell)| matches!(cell, Cell::Fluid(..)))
            .map(|(&pos, _)| pos)
            .collect();
        for pos in fluid {
            sim.wake(&grid, pos);
        }
        settle(&mut grid, &mut sim, 400);
        assert!(grid.cells == before, "settled, but moved when woken");
    }

    /// A lake 20 across with a layer over its west half, woken at one
    /// cell, its levelling spread over ticks by a budget of one: a slab
    /// put in it (`edit`) once its levelling has paused three ticks loses
    /// none of its water. (A column whose room a slab changed was levelled
    /// as if it hadn't, and lost what didn't fit.)
    fn slab_while_paused(edit: Cell, at: IVec3) {
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(19, 3, 19));
        flood(&mut grid, IVec3::ZERO, IVec3::new(19, 0, 19));
        for x in 0..10 {
            for z in 0..20 {
                grid.set(IVec3::new(x, 1, z), Cell::Fluid(WATER, 400, FULL_FLUID));
            }
        }
        let mut sim = Simulation::default();
        sim.wake(&grid, IVec3::new(9, 1, 10));
        let total = grid.total(WATER);
        // (Carried on its own once its step finished.)
        let paused = |sim: &Simulation| {
            (sim.queues.get(&WATER)).is_some_and(|queue| !queue.carried.is_empty())
        };
        let mut paused_ticks = 0;
        for _ in 0..4000 {
            sim.tick(&mut grid, fluids, 0.05, 1);
            paused_ticks += paused(&sim) as usize;
            if paused_ticks == 3 {
                grid.set(at, edit);
                sim.wake_around(&grid, at);
                paused_ticks += 1;
            }
            if paused_ticks > 3 && sim.active() == 0 {
                break;
            }
        }
        assert!(paused_ticks > 3, "its levelling paused");
        assert_eq!(grid.total(WATER), total, "none lost or made");
    }

    #[test]
    fn a_slab_put_in_a_lake_while_its_levelling_is_paused_keeps_its_water() {
        // In a column's top cell, keeping the water that fits in it.
        slab_while_paused(
            Cell::Fluid(WATER, 400, FULL_FLUID / 2),
            IVec3::new(9, 1, 11),
        );
        // In the air a column would rise into.
        slab_while_paused(Cell::Open(FULL_FLUID / 2), IVec3::new(10, 1, 11));
    }

    /// A lake bigger than a region, tilted, levelled over several ticks a
    /// search (a small budget) still flattens in a few seconds: each
    /// levelling moves it as far as the steps it took would have.
    #[test]
    fn a_big_lake_levelled_over_many_ticks_flattens_soon() {
        let flatten = |budget: usize| {
            let size = 180;
            let mut grid = Grid::default();
            grid.open(IVec3::ZERO, IVec3::new(size - 1, 2, size - 1));
            flood(&mut grid, IVec3::ZERO, IVec3::new(size - 1, 0, size - 1));
            for x in 0..size {
                for z in 0..size {
                    let top = if x < size / 2 { 600 } else { 200 };
                    grid.set(IVec3::new(x, 1, z), Cell::Fluid(WATER, top, FULL_FLUID));
                }
            }
            let mut sim = Simulation::default();
            sim.wake(&grid, IVec3::new(size / 2, 1, size / 2));
            let corner = |grid: &Grid| grid.amount(IVec3::new(size - 1, 1, size - 1));
            let mut time = 0.0;
            while corner(&grid) < 350 {
                sim.tick(&mut grid, fluids, 1.0 / 64.0, budget);
                time += 1.0 / 64.0;
                assert!(time < 60.0, "never flattened at {budget}");
            }
            time
        };
        // (Levelled as often as each search took, it took 16 s.)
        let spread = flatten(1024);
        assert!(spread < 6.0, "flattened in {spread} s");
    }

    /// A big lake feeding a channel levels a region of it a few ticks at a
    /// time, never looking at more columns a tick than the budget allows,
    /// so no frame takes all of a region's search.
    #[test]
    fn a_big_lakes_levelling_is_spread_over_ticks() {
        let size = 150;
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(size - 1, 3, size - 1));
        flood(&mut grid, IVec3::ZERO, IVec3::new(size - 1, 1, size - 1));
        let z = size / 2;
        grid.open(IVec3::new(size, 0, z - 1), IVec3::new(size + 59, 3, z + 1));
        let mut sim = Simulation::default();
        for y in 0..4 {
            for dz in -1..=1 {
                sim.wake_around(&grid, IVec3::new(size, y, z + dz));
            }
        }
        let budget = 4096;
        let (mut most, mut ticks_looking) = (0, 0);
        for _ in 0..3 * 64 {
            let report = sim.tick(&mut grid, fluids, 1.0 / 64.0, budget);
            most = report.looked.max(most);
            ticks_looking += (report.looked > 0) as usize;
        }
        assert!(most <= budget * LEVEL_PER_VISIT, "{most} columns in a tick");
        assert!(most > budget, "a region's search fills a tick's budget");
        assert!(ticks_looking > 3 * 20, "spread over {ticks_looking} ticks");
    }

    /// A lake bigger than a region with a bridge across it, the columns
    /// under the bridge a block lower than those beside it, settles once
    /// what's poured on it has levelled: the regions either side of a
    /// pair of columns that stay apart don't wake each other for ever.
    #[test]
    fn a_big_lake_with_a_bridge_across_it_settles() {
        let size = 200;
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(size - 1, 3, size - 1));
        flood(&mut grid, IVec3::ZERO, IVec3::new(size - 1, 1, size - 1));
        for x in 0..size {
            grid.cells.insert(IVec3::new(x, 1, size / 2), Cell::Closed);
        }
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::new(5, 2, 5), WATER, 1000);
        settle(&mut grid, &mut sim, 400);
    }

    /// A channel fills as fast off a lake bigger than a region as off a
    /// pond, shallow or deep: levelling a body wakes only its edges, so a
    /// big one's steps don't spread over many ticks. (Waking its whole
    /// surface, a lake 130 across filled the channel in 16 s, a pond 30
    /// across in 4; with the edges of each region woken too, a lake 200
    /// across and 4 deep took 10 s.)
    #[test]
    fn a_channel_fills_as_fast_off_a_big_lake_as_off_a_pond() {
        for (depth, slack) in [(2, 1.15), (4, 1.3)] {
            let (pond, _) = channel_off_a_lake(24, depth);
            let (lake, _) = channel_off_a_lake(150, depth);
            let (pond, lake) = (pond.unwrap(), lake.unwrap());
            assert!(
                lake <= pond * slack,
                "{depth} deep: pond {pond} s, lake {lake} s"
            );
        }
    }

    /// A share of each area's active cells: an area with fewer than its
    /// share steps whole, a busy one steps the share, and which of its cells
    /// turns over, so each gets a turn. Nothing is lost or taken twice.
    #[test]
    fn busy_areas_step_a_fair_share() {
        let quiet: Vec<IVec3> = (0..10).map(|x| IVec3::new(x, 0, 0)).collect();
        let busy: Vec<IVec3> = (0..1000)
            .map(|i| IVec3::new(100 + i % 30, i / 30, 5))
            .collect();
        let all: Vec<IVec3> = quiet.iter().chain(&busy).copied().collect();
        let mut seen: HashSet<IVec3> = HashSet::new();
        for round in 0..30 {
            let (taken, rest) = fair_share(all.clone(), 110, round);
            assert_eq!(taken.len(), 110);
            assert!(
                quiet.iter().all(|pos| taken.contains(pos)),
                "the quiet area whole"
            );
            let mut both: Vec<IVec3> = taken.iter().chain(&rest).copied().collect();
            both.sort_by_key(|p| (p.y, p.x, p.z));
            let mut want = all.clone();
            want.sort_by_key(|p| (p.y, p.x, p.z));
            assert_eq!(both, want);
            seen.extend(taken);
        }
        assert_eq!(seen.len(), all.len(), "every cell had a turn");
        // Two busy areas share alike.
        let other: Vec<IVec3> = busy.iter().map(|p| *p + IVec3::new(64, 0, 0)).collect();
        let (taken, _) = fair_share(busy.iter().chain(&other).copied().collect(), 100, 0);
        let first = taken.iter().filter(|p| p.x < 164).count();
        assert_eq!((first, taken.len() - first), (50, 50));
    }

    /// A pond's channel fills nearly as fast with a busy area elsewhere
    /// (water falling down a wide shaft) using up the budget, as on its own
    /// (#274): before, the busy area made every step longer.
    #[test]
    fn a_busy_area_doesnt_slow_a_pond_elsewhere() {
        let fill = |busy: bool| {
            let mut grid = Grid::default();
            grid.open(IVec3::ZERO, IVec3::new(11, 3, 11));
            flood(&mut grid, IVec3::ZERO, IVec3::new(11, 1, 11));
            let (from, to) = (IVec3::new(12, 0, 5), IVec3::new(31, 3, 6));
            grid.open(from, to);
            let mut sim = Simulation::default();
            for y in 0..4 {
                for z in 5..7 {
                    sim.wake_around(&grid, IVec3::new(12, y, z));
                }
            }
            if busy {
                // Below the pond, so it isn't the lowest cells that step
                // first that keep the pond going.
                let (a, b) = (IVec3::new(200, -80, 200), IVec3::new(219, -20, 219));
                grid.open(a, b);
                flood(&mut grid, a.with_y(-40), b);
                for x in a.x..=b.x {
                    for z in a.z..=b.z {
                        for y in -40..=-20 {
                            sim.wake(&grid, IVec3::new(x, y, z));
                        }
                    }
                }
            }
            let cells = 40.0;
            let want = 0.9 * cells * 2.0 * 144.0 / (144.0 + cells);
            let dt = 1.0 / 64.0;
            let mut time = 0.0;
            while blocks_in(&grid, from, to) < want {
                sim.tick(&mut grid, fluids, dt, 512);
                time += dt;
                assert!(time < 30.0, "never filled (busy: {busy})");
            }
            time
        };
        // (Each step taking every active cell, it filled in 23 s against
        // 1.6; the busy area's levelling still shares the step.)
        let (alone, busy) = (fill(false), fill(true));
        assert!(
            busy <= alone * 1.6,
            "alone {alone} s, beside a busy area {busy} s"
        );
    }

    /// A pond's channel fills nearly as fast beside a lake elsewhere
    /// draining through its bed, whose levelling takes several ticks of a
    /// small budget, as on its own (#383): before, every step waited for
    /// the lake's search, the pond's with it.
    #[test]
    fn a_busy_lakes_levelling_doesnt_hold_up_a_pond_elsewhere() {
        let fill = |busy: bool| {
            let mut grid = Grid::default();
            grid.open(IVec3::ZERO, IVec3::new(11, 3, 11));
            flood(&mut grid, IVec3::ZERO, IVec3::new(11, 1, 11));
            let mut sim = Simulation::default();
            if busy {
                // A lake 100 across, 2 deep, draining through a hole in
                // its bed into a cave below.
                let (a, b) = (IVec3::new(100, 0, 100), IVec3::new(199, 3, 199));
                grid.open(a, b);
                flood(&mut grid, a, b.with_y(1));
                grid.open(IVec3::new(130, -12, 130), IVec3::new(169, -1, 169));
                grid.open(IVec3::new(147, -1, 147), IVec3::new(152, -1, 152));
                for x in 147..=152 {
                    for z in 147..=152 {
                        sim.wake_around(&grid, IVec3::new(x, -1, z));
                    }
                }
                // Draining a second already.
                for _ in 0..64 {
                    sim.tick(&mut grid, fluids, 1.0 / 64.0, 512);
                }
            }
            // The pond's channel, dug now.
            let (from, to) = (IVec3::new(12, 0, 5), IVec3::new(31, 3, 6));
            grid.open(from, to);
            for y in 0..4 {
                for z in 5..7 {
                    sim.wake_around(&grid, IVec3::new(12, y, z));
                }
            }
            let cells = 40.0;
            let want = 0.9 * cells * 2.0 * 144.0 / (144.0 + cells);
            let dt = 1.0 / 64.0;
            let mut time = 0.0;
            while blocks_in(&grid, from, to) < want {
                sim.tick(&mut grid, fluids, dt, 512);
                time += dt;
                assert!(time < 30.0, "never filled (busy: {busy})");
            }
            time
        };
        // (Waiting for the lake's search, it filled in 3.4 s against 1.6;
        // now 2.4: a body after the lake's in a step levels a step later.)
        let (alone, busy) = (fill(false), fill(true));
        assert!(
            busy <= alone * 1.8,
            "alone {alone} s, beside a busy lake {busy} s"
        );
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
            pond(&grid) < 0.2 * 768.0,
            "{} blocks left above",
            pond(&grid)
        );
        assert_eq!(grid.total(WATER), (512 + 768) * FULL_FLUID as u64);
    }
}

/// Measuring how a fluid's `speed` changes flow, for tuning:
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
    #[ignore = "prints how speed changes flow"]
    fn sweep() {
        for speed in [5.0, 10.0, 20.0, 40.0] {
            let fluid = Fluid { speed, ..water() };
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
            println!("speed {speed}");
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

    /// A pond 24 across and 2 deep fills a channel 3 wide and 40 long dug
    /// off it, alone and while a lake `SIZE` (200) across, 2 deep and
    /// 300 blocks away, drains through a hole `HOLE` (10) across in its
    /// bed into a cave below (#274): how long until the channel holds
    /// nine tenths of what it will, each way.
    #[test]
    #[ignore]
    fn a_busy_lake_elsewhere_and_a_ponds_channel() {
        let size: i32 = std::env::var("SIZE").map_or(200, |s| s.parse().unwrap());
        let hole: i32 = std::env::var("HOLE").map_or(10, |s| s.parse().unwrap());
        let fill = |busy: bool| {
            let mut grid = Grid::default();
            let mut sim = Simulation::default();
            let pond = IVec3::new(-300, 10, 0);
            grid.open(pond, pond + IVec3::new(23, 3, 23));
            flood(&mut grid, pond, pond + IVec3::new(23, 1, 23));
            if busy {
                grid.open(IVec3::new(0, 10, 0), IVec3::new(size - 1, 13, size - 1));
                flood(
                    &mut grid,
                    IVec3::new(0, 10, 0),
                    IVec3::new(size - 1, 11, size - 1),
                );
                let c = size / 2;
                let deep: i32 = std::env::var("DEEP").map_or(0, |s| s.parse().unwrap());
                grid.open(
                    IVec3::new(c - 30, -deep, c - 30),
                    IVec3::new(c + 29, 3 - deep, c + 29),
                );
                let (a, b) = (
                    IVec3::new(c - hole / 2, 4 - deep, c - hole / 2),
                    IVec3::new(c - hole / 2 + hole - 1, 9, c - hole / 2 + hole - 1),
                );
                grid.open(a, b);
                for x in a.x..=b.x {
                    for z in a.z..=b.z {
                        sim.wake_around(&grid, IVec3::new(x, 9, z));
                    }
                }
                // Draining a few seconds already.
                for _ in 0..3 * 64 {
                    sim.tick(&mut grid, fluids, 1.0 / 64.0, 4096);
                }
            }
            // The channel, dug now: its floor `DROP` (0) below the pond's bed, `WIDE` (3) wide.
            let drop: i32 = std::env::var("DROP").map_or(0, |s| s.parse().unwrap());
            let wide: i32 = std::env::var("WIDE").map_or(3, |s| s.parse().unwrap());
            let (from, to) = (
                pond + IVec3::new(24, -drop, 11),
                pond + IVec3::new(63, 3, 10 + wide),
            );
            grid.open(from, to);
            for y in 0..4 {
                for dz in 11..11 + wide {
                    sim.wake_around(&grid, pond + IVec3::new(24, y - drop, dz));
                }
            }
            let cells = (40 * wide) as f32;
            let level = (2.0 * 576.0 - drop as f32 * cells) / (576.0 + cells);
            let want = 0.9 * cells * (level + drop as f32);
            let dt = 1.0 / 64.0;
            let (mut time, mut stepped, mut most, mut ticks) = (0.0, 0, 0, 0);
            let mut filled = None;
            // The cave under the busy lake, and what it holds 10 s after
            // the channel was dug, to check the lake drains as fast.
            let c = size / 2;
            let deep: i32 = std::env::var("DEEP").map_or(0, |s| s.parse().unwrap());
            let cave = (
                IVec3::new(c - 30, -deep, c - 30),
                IVec3::new(c + 29, 3 - deep, c + 29),
            );
            let mut in_cave = None;
            while time < 60.0 && (filled.is_none() || (busy && in_cave.is_none())) {
                let report = sim.tick(&mut grid, fluids, dt, 4096);
                (stepped, most, ticks) =
                    (stepped + report.stepped, most.max(report.active), ticks + 1);
                time += dt;
                if filled.is_none() && blocks_in(&grid, from, to) >= want {
                    filled = Some(time);
                }
                if busy && in_cave.is_none() && time >= 10.0 {
                    in_cave = Some(blocks_in(&grid, cave.0, cave.1));
                }
            }
            println!(
                "  busy {busy}: {} cells stepped a tick, at most {most} active, \
                 {in_cave:?} blocks in the cave at 10 s",
                stepped / ticks
            );
            filled
        };
        println!(
            "channel off a pond: alone {:?} s, a lake draining elsewhere {:?} s",
            fill(false),
            fill(true)
        );
    }

    /// A channel 3 wide and 60 long opened off lakes of different sizes,
    /// 2 deep: how long until it holds nine tenths (`FULL`) of what it
    /// will, and what flow cost. `LAKES=30,130` picks the sizes.
    #[test]
    #[ignore]
    fn channel_off_lakes_of_any_size() {
        let sizes: Vec<i32> = std::env::var("LAKES")
            .ok()
            .map(|s| s.split(',').map(|n| n.parse().unwrap()).collect())
            .unwrap_or(vec![30, 60, 100, 130, 200]);
        let depth: i32 = std::env::var("DEPTH").map_or(2, |d| d.parse().unwrap());
        for size in sizes {
            let start = std::time::Instant::now();
            let (filled, visits) = channel_off_a_lake(size, depth);
            println!(
                "lake {size}x{depth}: channel full (FULL, 0.9) at {filled:?} s, {:.0} ms of flow, {visits} visits",
                start.elapsed().as_secs_f64() * 1000.0
            );
        }
    }

    /// A stream poured onto a lake `size` (200) across and 2 deep, a block
    /// a second, from 6 above its middle, for `SECONDS` (40): flow's cost,
    /// and how high the mound under it stands.
    #[test]
    #[ignore]
    fn a_stream_onto_a_big_lake() {
        let size: i32 = std::env::var("SIZE").map_or(200, |s| s.parse().unwrap());
        let seconds: f32 = std::env::var("SECONDS").map_or(40.0, |s| s.parse().unwrap());
        let mut grid = Grid::default();
        grid.open(IVec3::ZERO, IVec3::new(size - 1, 9, size - 1));
        flood(&mut grid, IVec3::ZERO, IVec3::new(size - 1, 1, size - 1));
        let c = size / 2;
        let spout = IVec3::new(c, 8, c);
        let mut sim = Simulation::default();
        let dt = 1.0 / 64.0;
        let (mut time, mut worst, mut poured) = (0.0, 0.0f64, 0.0f32);
        let (mut looked, mut stepped) = (0, 0);
        let start = std::time::Instant::now();
        let mut highest = 0.0f32;
        while time < seconds {
            highest = highest.max(
                (0..3)
                    .map(|y| grid.amount(IVec3::new(c, y, c)) as f32)
                    .sum::<f32>()
                    / FULL_FLUID as f32,
            );
            poured += dt * FULL_FLUID as f32;
            if poured >= 100.0 && grid.amount(spout) == 0 {
                grid.set(spout, Cell::Fluid(WATER, 100, FULL_FLUID));
                sim.wake(&grid, spout);
                poured -= 100.0;
            }
            let t = std::time::Instant::now();
            let report = sim.tick(&mut grid, fluids, dt, 4096);
            (looked, stepped) = (looked + report.looked, stepped + report.stepped);
            worst = worst.max(t.elapsed().as_secs_f64() * 1000.0);
            time += dt;
        }
        // The lake's surface, below where the stream falls through.
        let height = |x: i32, z: i32| -> f32 {
            (0..3)
                .map(|y| grid.amount(IVec3::new(x, y, z)) as f32)
                .sum::<f32>()
                / FULL_FLUID as f32
        };
        println!(
            "stream onto lake {size}: {:.0} ms of flow, worst tick {worst:.1} ms, {looked} columns levelling looked at, {stepped} cells stepped, under it {:.3} (at most {highest:.3}), 10 away {:.3}, at the edge {:.3}, {} active",
            start.elapsed().as_secs_f64() * 1000.0,
            height(c, c),
            height(c + 10, c),
            height(0, 0),
            sim.active()
        );
    }

    /// A lake `size` across and 2 deep draining through a hole `HOLE` (10)
    /// across in its bed into a cave 40 by 40 by 4 below: flow's cost, the worst
    /// tick, and how full the cave is, over `SECONDS` (40).
    #[test]
    #[ignore]
    fn a_big_lake_drains() {
        let size: i32 = std::env::var("SIZE").map_or(200, |s| s.parse().unwrap());
        let seconds: f32 = std::env::var("SECONDS").map_or(40.0, |s| s.parse().unwrap());
        let mut grid = Grid::default();
        grid.open(IVec3::new(0, 10, 0), IVec3::new(size - 1, 13, size - 1));
        flood(
            &mut grid,
            IVec3::new(0, 10, 0),
            IVec3::new(size - 1, 11, size - 1),
        );
        let c = size / 2;
        grid.open(IVec3::new(c - 20, 0, c - 20), IVec3::new(c + 19, 3, c + 19));
        let w: i32 = std::env::var("HOLE").map_or(10, |s| s.parse().unwrap());
        let hole = (
            IVec3::new(c - w / 2, 4, c - w / 2),
            IVec3::new(c - w / 2 + w - 1, 9, c - w / 2 + w - 1),
        );
        grid.open(hole.0, hole.1);
        let mut sim = Simulation::default();
        for x in hole.0.x..=hole.1.x {
            for z in hole.0.z..=hole.1.z {
                sim.wake_around(&grid, IVec3::new(x, 9, z));
            }
        }
        let dt = 1.0 / 64.0;
        let (mut time, mut worst, mut looked, mut stepped) = (0.0, 0.0f64, 0, 0);
        let start = std::time::Instant::now();
        while time < seconds {
            let t = std::time::Instant::now();
            let report = sim.tick(&mut grid, fluids, dt, 4096);
            (looked, stepped) = (looked + report.looked, stepped + report.stepped);
            worst = worst.max(t.elapsed().as_secs_f64() * 1000.0);
            time += dt;
        }
        let cave = blocks_in(
            &grid,
            IVec3::new(c - 20, 0, c - 20),
            IVec3::new(c + 19, 3, c + 19),
        );
        println!(
            "lake {size}: {:.0} ms of flow, worst tick {worst:.1} ms, {looked} columns levelling looked at, {stepped} cells stepped, cave {cave:.0} of 6400, {} active",
            start.elapsed().as_secs_f64() * 1000.0,
            sim.active()
        );
    }
}
