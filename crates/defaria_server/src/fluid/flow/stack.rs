//! Sideways flow: stacks of fluid, and the links between them that carry
//! it with momentum (see the module docs of [`super`]).
//!
//! A **stack** is a run of one fluid up a column, resting at its bottom
//! (its floor, on a closed cell, another fluid, a block with partial
//! room, or the edge of the loaded world) and full through every cell but
//! its top: one surface, one height. A **link** is an opening between two
//! neighbouring columns: a run of cells open to the fluid in both, from
//! its bottom up to [`MAX_DEPTH`] cells. Which cells an opening is made of
//! depends only on the two columns, so it's the same link from either
//! side, and keeps its flow between steps by its [`LinkKey`].

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;

use defaria_core::content::{BlockState, FULL_FLUID, Fluid};

use super::{Cell, CellView, SIDES, level, room, spent_on};

const UNIT: i64 = FULL_FLUID as i64;

/// The deepest an opening counts, in cells: deeper water doesn't flow
/// through it any faster, which keeps a step stable.
pub const MAX_DEPTH: i32 = 4;

/// The fastest fluid goes through an opening, in blocks a second.
pub const TOP_SPEED: f32 = 8.0;

/// What share of the difference across a link spreads through it each
/// step on top of its momentum: one over this.
pub const SPREAD: f32 = 12.0;

/// Differences smaller than this, in units (a quarter of a drawn
/// sixteenth), are too small to see: a link sloshing back across one keeps
/// only half its momentum a step, so the last ripples die out quickly
/// instead of sloshing on unseen.
pub const QUIET: i64 = FULL_FLUID as i64 / 64;

/// The most cells a stack is followed up or down, so a step's cost is
/// bounded however deep the fluid.
const MAX_SCAN: i32 = 256;

/// The fastest `speed` a fluid stepping `rate` times a second flows at:
/// faster, an opening's flow would swing back and forth wider each step.
/// A fluid's own `speed` is capped at this.
pub fn stable_speed(rate: f32) -> f32 {
    0.3 * rate * rate / MAX_DEPTH as f32
}

/// Which link: the opening between the column at `(x, z)` and the next one
/// along `axis` (0 for x, 1 for z), whose bottom cell is at `y`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LinkKey {
    pub x: i32,
    pub z: i32,
    pub axis: u8,
    pub y: i32,
}

impl LinkKey {
    /// The link between `here` and `there`, a cell beside it.
    fn between(here: IVec3, there: IVec3) -> Self {
        let (a, b) = if (here.x, here.z) < (there.x, there.z) {
            (here, there)
        } else {
            (there, here)
        };
        Self {
            x: a.x,
            z: a.z,
            axis: if b.x != a.x { 0 } else { 1 },
            y: a.y,
        }
    }

    /// The opening's bottom cell on its first side.
    pub fn a(&self) -> IVec3 {
        IVec3::new(self.x, self.y, self.z)
    }

    /// The opening's bottom cell on its second side.
    pub fn b(&self) -> IVec3 {
        self.a() + if self.axis == 0 { IVec3::X } else { IVec3::Z }
    }
}

/// What a link keeps between steps.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LinkState {
    /// Units a step, from [`LinkKey::a`]'s side to [`LinkKey::b`]'s if
    /// positive.
    pub flow: f32,
    /// The part of a unit it has moved but not yet carried.
    pub carry: f32,
}

/// The links of one fluid that are flowing.
pub type Links = HashMap<LinkKey, LinkState>;

/// A stack, as a step found it.
#[derive(Debug, Clone, Copy)]
pub struct Stack {
    pub floor: IVec3,
    /// Its top cell's height.
    pub top: i32,
    /// Its surface, in units from y = 0.
    pub surface: i64,
}

/// Where fluid going through a link goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Onto the top of the stack with this floor: the opening is under
    /// its surface.
    Stack(IVec3),
    /// Into this cell, the opening's bottom on the far side, which is
    /// open or holds falling fluid. It falls on from there.
    Cell(IVec3),
}

/// A link's flow for this step.
#[derive(Debug, Clone, Copy)]
pub struct Planned {
    pub key: LinkKey,
    /// Units a step, from `a` to `b` if positive.
    pub flow: f32,
    /// What of it carries into the next step: the flow without what's
    /// added to it (the spread, or what goes over an edge), which would
    /// otherwise push the fluid harder each time it swings.
    pub momentum: f32,
    pub carry: f32,
    /// The opening's bottom, in units: the source gives only what's above.
    pub low: i64,
    /// The floor of the stack it comes from.
    pub from: IVec3,
    pub to: Target,
    /// Two stacks within a ripple of each other levelling off: it carries
    /// no momentum into the next step.
    pub creep: bool,
}

/// The stacks and links a step has found so far.
#[derive(Debug, Default)]
pub struct Plan {
    stacks: Vec<Stack>,
    stack_of: HashMap<IVec3, usize>,
    planned: HashSet<usize>,
    /// Every link looked at, and its flow if it has one.
    links: HashMap<LinkKey, Option<Planned>>,
}

/// A grid that counts the cells looked up in it, for flow's budget.
pub struct Counted<'a, C> {
    pub cells: &'a C,
    pub looked: std::cell::Cell<usize>,
}

impl<'a, C: CellView> Counted<'a, C> {
    pub fn new(cells: &'a C) -> Self {
        Self {
            cells,
            looked: std::cell::Cell::new(0),
        }
    }
}

impl<C: CellView> CellView for Counted<'_, C> {
    fn cell(&self, pos: IVec3) -> Option<Cell> {
        self.looked.set(self.looked.get() + 1);
        self.cells.cell(pos)
    }

    fn reaction(&self, a: BlockState, b: BlockState) -> Option<super::Reaction> {
        self.cells.reaction(a, b)
    }
}

/// Whether `kind` can be in or pass through a cell: it's open, or holds
/// `kind`.
fn passable(kind: BlockState, cell: Option<Cell>) -> bool {
    match cell {
        Some(Cell::Open(_)) => true,
        Some(Cell::Fluid(k, ..)) => k == kind,
        _ => false,
    }
}

/// The room a cell has for fluid, whatever's in it.
fn room_of(cell: Option<Cell>) -> u16 {
    match cell {
        Some(Cell::Open(room) | Cell::Fluid(_, _, room)) => room,
        _ => 0,
    }
}

/// Whether a cell's block takes part of it (a slab).
fn partial(cell: Option<Cell>) -> bool {
    room_of(cell) < FULL_FLUID
}

/// Whether the cell at `pos` holds `kind` resting on what's below it.
pub fn resting(cells: &impl CellView, kind: BlockState, pos: IVec3) -> bool {
    matches!(cells.cell(pos), Some(Cell::Fluid(k, ..)) if k == kind)
        && room(kind, cells.cell(pos - IVec3::Y)).is_none()
}

/// The top of the stack of `kind` whose floor is at `floor`, if there's
/// one: its height, and that cell's amount and room.
pub fn top_of(cells: &impl CellView, kind: BlockState, floor: IVec3) -> Option<(i32, u16, u16)> {
    if !resting(cells, kind, floor) {
        return None;
    }
    let mut pos = floor;
    for _ in 0..MAX_SCAN {
        let Some(Cell::Fluid(_, amount, room)) = cells.cell(pos) else {
            unreachable!("a stack's cells hold its fluid");
        };
        if amount < room {
            return Some((pos.y, amount, room));
        }
        match cells.cell(pos + IVec3::Y) {
            Some(Cell::Fluid(k, _, FULL_FLUID)) if k == kind => pos += IVec3::Y,
            _ => return Some((pos.y, amount, room)),
        }
    }
    let Some(Cell::Fluid(_, amount, room)) = cells.cell(pos) else {
        unreachable!("a stack's cells hold its fluid");
    };
    Some((pos.y, amount, room))
}

/// The surface of a stack whose top cell is at `top` holding `amount` of
/// `room`, in units from y = 0.
fn surface(top: i32, amount: u16, room: u16) -> i64 {
    top as i64 * UNIT + level(amount, room) as i64
}

impl Plan {
    /// The stack the cell at `pos` is part of, if it holds `kind` at rest.
    pub fn stack(&mut self, cells: &impl CellView, kind: BlockState, pos: IVec3) -> Option<usize> {
        if let Some(&stack) = self.stack_of.get(&pos) {
            return Some(stack);
        }
        if !resting(cells, kind, pos) {
            return None;
        }
        // Down through full cells to the floor: a cell continues the one
        // below if it takes a whole cell's room and the one below is full.
        let mut floor = pos;
        for _ in 0..MAX_SCAN {
            if partial(cells.cell(floor)) {
                break;
            }
            match cells.cell(floor - IVec3::Y) {
                Some(Cell::Fluid(k, amount, room)) if k == kind && amount == room => {
                    floor -= IVec3::Y;
                }
                _ => break,
            }
        }
        let (top, amount, room) = top_of(cells, kind, floor)?;
        let index = self.stacks.len();
        self.stacks.push(Stack {
            floor,
            top,
            surface: surface(top, amount, room),
        });
        for y in floor.y..=top {
            self.stack_of.insert(floor.with_y(y), index);
        }
        Some(index)
    }

    /// Works out the flow of every link of `stack` not yet looked at this
    /// step, from what `old` says they carried last step.
    pub fn plan_stack(
        &mut self,
        cells: &impl CellView,
        kind: BlockState,
        fluid: &Fluid,
        old: &Links,
        stack: usize,
    ) {
        if !self.planned.insert(stack) {
            return;
        }
        let Stack { floor, top, .. } = self.stacks[stack];
        for side in SIDES {
            for y in floor.y..=top {
                let here = floor.with_y(y);
                let there = here + side;
                let (cell_here, cell_there) = (cells.cell(here), cells.cell(there));
                if !passable(kind, cell_here) || !passable(kind, cell_there) {
                    continue;
                }
                // An opening's bottom: a cell open in both columns, over
                // one that isn't, or that a block takes part of.
                let bottom = partial(cell_here)
                    || partial(cell_there)
                    || !passable(kind, cells.cell(here - IVec3::Y))
                    || !passable(kind, cells.cell(there - IVec3::Y));
                if !bottom {
                    continue;
                }
                let key = LinkKey::between(here, there);
                if self.links.contains_key(&key) {
                    continue;
                }
                let planned = self.plan_link(cells, kind, fluid, old, key);
                self.links.insert(key, planned);
            }
        }
    }

    /// A link's flow this step: last step's, slowed by friction, sped up
    /// by the difference across it, capped, and none if nothing can go.
    fn plan_link(
        &mut self,
        cells: &impl CellView,
        kind: BlockState,
        fluid: &Fluid,
        old: &Links,
        key: LinkKey,
    ) -> Option<Planned> {
        let (a, b) = (key.a(), key.b());
        let low = key.y as i64 * UNIT
            + (FULL_FLUID - room_of(cells.cell(a)).min(room_of(cells.cell(b)))) as i64;
        let mut high = key.y + 1;
        while high < key.y + MAX_DEPTH {
            let (above_a, above_b) = (cells.cell(a.with_y(high)), cells.cell(b.with_y(high)));
            if !passable(kind, above_a)
                || !passable(kind, above_b)
                || partial(above_a)
                || partial(above_b)
            {
                break;
            }
            high += 1;
        }
        let stack_a = self.stack(cells, kind, a);
        let stack_b = self.stack(cells, kind, b);
        let head = |stack: Option<usize>| stack.map_or(low, |s| self.stacks[s].surface);
        let (head_a, head_b) = (head(stack_a), head(stack_b));
        // Fluid below the opening's bottom neither pushes nor pulls.
        let difference = head_a.max(low) - head_b.max(low);
        let wetted = (head_a.max(head_b).min(high as i64 * UNIT) - low).max(0);
        if wetted == 0 || difference == 0 {
            return None;
        }
        let stacks = [stack_a, stack_b];
        let (higher, lower) = if difference > 0 { (0, 1) } else { (1, 0) };
        let state = old.get(&key).copied().unwrap_or_default();
        // A side with no stack whose opening has room below it is an edge:
        // what reaches it falls away, so however thin, it runs over.
        let bottoms = [a, b];
        let over_edge =
            stacks[lower].is_none() && room(kind, cells.cell(bottoms[lower] - IVec3::Y)).is_some();
        if difference.abs() <= fluid.ripple as i64 && !over_edge {
            // Within a ripple, two stacks level off, so a long channel
            // settles flat rather than in a staircase of ripples.
            let (Some(from), Some(to)) = (stacks[higher], stacks[lower]) else {
                return None;
            };
            if difference.abs() < 2 {
                return None;
            }
            return Some(Planned {
                key,
                // Half the difference levels two single columns.
                flow: (difference / 2) as f32,
                momentum: 0.0,
                carry: 0.0,
                low,
                from: self.stacks[from].floor,
                to: Target::Stack(self.stacks[to].floor),
                creep: true,
            });
        }
        let dt = 1.0 / fluid.rate;
        let speed = fluid.speed.min(stable_speed(fluid.rate));
        let mut kept = (1.0 - fluid.friction * dt).max(0.0);
        if difference.abs() < QUIET && state.flow * (difference as f32) < 0.0 {
            kept *= 0.5;
        }
        let area = wetted.min(MAX_DEPTH as i64 * UNIT) as f32;
        let most = area * TOP_SPEED * dt;
        let push = dt * dt * speed * area / UNIT as f32 * difference as f32;
        let momentum = (state.flow * kept + push).clamp(-most, most);
        let mut with_momentum = momentum;
        // A share of the difference spreads on top, carrying no momentum:
        // thin water, where little of the opening is wet, still levels off,
        // and the shortest waves, from one column to the next, die out
        // rather than chopping back and forth.
        let share = difference as f32 / SPREAD;
        with_momentum = (with_momentum + share).clamp(-most, most);
        if over_edge {
            // At least a quarter of what's above the lip goes over it.
            let heads = [head_a, head_b];
            let least = ((heads[higher] - low) / 4).max(1) as f32 * difference.signum() as f32;
            if with_momentum * least <= 0.0 || with_momentum.abs() < least.abs() {
                with_momentum = least;
            }
        }
        // Momentum that would carry it the wrong way (out of a side with
        // nothing to give, say) is lost, and it flows as from rest.
        let (flow, momentum, from, to) = match self.direction(
            cells,
            kind,
            fluid,
            low,
            with_momentum,
            [stack_a, stack_b],
            [head_a, head_b],
            [a, b],
        ) {
            Some((from, to)) => (with_momentum, momentum, from, to),
            None => {
                let from_rest = push.clamp(-most, most);
                let (from, to) = self.direction(
                    cells,
                    kind,
                    fluid,
                    low,
                    from_rest,
                    [stack_a, stack_b],
                    [head_a, head_b],
                    [a, b],
                )?;
                (from_rest, from_rest, from, to)
            }
        };
        Some(Planned {
            key,
            flow,
            momentum,
            carry: if flow * state.flow > 0.0 {
                state.carry
            } else {
                0.0
            },
            low,
            from,
            to,
            creep: false,
        })
    }

    /// Where `flow` through a link with the opening's bottom at `low`
    /// comes from (the floor of the stack) and goes, or `None` if nothing
    /// can go that way.
    #[allow(clippy::too_many_arguments)]
    fn direction(
        &self,
        cells: &impl CellView,
        kind: BlockState,
        fluid: &Fluid,
        low: i64,
        flow: f32,
        stacks: [Option<usize>; 2],
        heads: [i64; 2],
        bottoms: [IVec3; 2],
    ) -> Option<(IVec3, Target)> {
        let (from, to) = if flow > 0.0 {
            (0, 1)
        } else if flow < 0.0 {
            (1, 0)
        } else {
            return None;
        };
        let source = stacks[from]?;
        if heads[from] <= low {
            return None;
        }
        let target = match stacks[to] {
            Some(stack) => Target::Stack(self.stacks[stack].floor),
            None => {
                let at = bottoms[to];
                let below = cells.cell(at - IVec3::Y);
                // Over an edge, however thin: it falls away.
                let edge = room(kind, below).is_some();
                let open = matches!(cells.cell(at), Some(Cell::Open(_)));
                // A fluid a reaction would use up whole doesn't spread out
                // over the fluid it reacts with, each sliver cooling away
                // and the next following: it stops at the edge, where it
                // meets the other side by side.
                if open && spent_on(cells, kind, below) {
                    return None;
                }
                // A film doesn't spread onto dry ground.
                if open && !edge && heads[from] - low < fluid.film as i64 {
                    return None;
                }
                Target::Cell(at)
            }
        };
        Some((self.stacks[source].floor, target))
    }

    /// The links that flow this step, in a fixed order, each source's
    /// scaled so that together they never take more than it has above the
    /// lowest of their openings.
    /// A stack creeps through at most one link a step, so what it gives or
    /// takes a unit at a time never overshoots; the links that wait for
    /// another step come back second.
    pub fn flows(&self) -> (Vec<Planned>, Vec<LinkKey>) {
        let mut planned: Vec<Planned> = self.links.values().flatten().copied().collect();
        planned.sort_unstable_by_key(|planned| planned.key);
        let mut creeping = HashSet::new();
        let mut waiting = Vec::new();
        planned.retain(|p| {
            let Target::Stack(to) = p.to else {
                return true;
            };
            if !p.creep || (!creeping.contains(&p.from) && !creeping.contains(&to)) {
                if p.creep {
                    creeping.extend([p.from, to]);
                }
                true
            } else {
                waiting.push(p.key);
                false
            }
        });
        let mut out: HashMap<IVec3, (f32, i64)> = HashMap::new();
        for p in &planned {
            let entry = out.entry(p.from).or_insert((0.0, i64::MAX));
            entry.0 += p.flow.abs();
            entry.1 = entry.1.min(p.low);
        }
        for p in &mut planned {
            let (total, low) = out[&p.from];
            let surface = self.stacks[self.stack_of[&p.from]].surface;
            let has = (surface - low).max(0) as f32;
            if total > has {
                p.flow *= has / total;
            }
        }
        (planned, waiting)
    }

    /// Whether any link of the stack holding `pos` would flow from rest.
    pub fn would_flow(
        &mut self,
        cells: &impl CellView,
        kind: BlockState,
        fluid: &Fluid,
        pos: IVec3,
    ) -> bool {
        let Some(stack) = self.stack(cells, kind, pos) else {
            return false;
        };
        self.plan_stack(cells, kind, fluid, &Links::new(), stack);
        self.links.values().any(Option::is_some)
    }
}
