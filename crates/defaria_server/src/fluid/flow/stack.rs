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

/// How far a body stands above its brim, in units, before it spills over
/// onto dry ground (an eighth of a block): more than ripples crossing it
/// reach.
pub const BRIM: i64 = FULL_FLUID as i64 / 8;

/// A link whose momentum carries more than this, in units a step, uphill
/// (into the side that stands higher) is overshooting: a wave's crest, or a
/// rush into a hole rising past the water feeding it. Water over a body's
/// brim spills onto dry ground only from a column with none: overfilled,
/// not sloshing. A basin a stream fills is fed downhill, and overflows.
pub const MOVING: f32 = (FULL_FLUID / 64) as f32;

/// How far momentum may carry fluid above the side it flows from, in units
/// (an eighth of a block): waves slosh, but don't climb far.
pub const OVERSHOOT: i64 = FULL_FLUID as i64 / 4;

/// The most a body stands above its brim, in units, while it's kept from
/// spilling because it's moving (half a block): an overshoot reaches less,
/// and water fed so hard it keeps sloshing as it fills doesn't build up as
/// a tower.
pub const HELD: i64 = FULL_FLUID as i64 / 2;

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
    /// Steps left before it counts as at rest, after its momentum last
    /// carried more than [`MOVING`] uphill: a wave's crest stands still for
    /// a moment at its height, and is still moving water.
    pub stirred: u8,
}

/// How many steps a link counts as moving water after its momentum last
/// carried more than [`MOVING`] uphill.
pub const STIRRED: u8 = 10;

impl LinkState {
    /// Whether it's moving water (see [`MOVING`]).
    pub fn moving(&self) -> bool {
        self.stirred > 0
    }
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
    /// Steps left of being stirred, as last step left them.
    pub stirred: u8,
    /// Its momentum carries it uphill, into the side that stands higher.
    pub uphill: bool,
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
    /// The links of each stack planned.
    links_of: HashMap<usize, Vec<LinkKey>>,
    /// Which stacks stand above their own fluid beside them, as found.
    above_own: HashMap<usize, bool>,
    /// The columns a link flowing last step faster than [`MOVING`] has a
    /// side in, once asked about.
    moving: Option<HashSet<IVec2>>,
    /// The floors of stacks kept from spilling over a brim because they
    /// were moving: they plan again next step.
    held_back: Vec<IVec3>,
}

/// One side of a link.
#[derive(Debug, Clone, Copy)]
struct Side {
    /// The opening's bottom cell on this side.
    bottom: IVec3,
    /// The stack of the fluid there, if it holds some at rest.
    stack: Option<usize>,
    /// Its surface, in units, or the opening's bottom if it has none.
    head: i64,
    /// It has no stack, and room below the opening's bottom: what reaches
    /// it falls away, so however thin, it runs over.
    edge: bool,
}

/// The bottom and top of a link's opening, in units: from the bottom
/// cell's floor (above the part a block takes) up through the cells open
/// in both columns, at most [`MAX_DEPTH`] of them.
fn opening(cells: &impl CellView, kind: BlockState, key: LinkKey) -> (i64, i64) {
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
    (low, high as i64 * UNIT)
}

/// Whether the cell at `pos` is beside a drop: a side it could run off,
/// open to `kind` over open space. A film on a step reaches the step's
/// edge this way, and runs off it, rather than stopping a cell short. A
/// hole holding the fluid already isn't one, so the shore beside a hole by
/// a pond stays dry, nor is a slab over air, whose floor a film can't
/// climb onto.
fn by_a_drop(cells: &impl CellView, kind: BlockState, pos: IVec3) -> bool {
    SIDES.iter().any(|&side| {
        let beside = cells.cell(pos + side);
        passable(kind, beside)
            && !partial(beside)
            && matches!(cells.cell(pos + side - IVec3::Y), Some(Cell::Open(_)))
    })
}

/// Whether the cell at `pos` has `kind` on two of its sides or more, lying
/// on the ground at its height as a puddle does: a dry cell in the middle
/// of a puddle, which a film still fills. Fluid on top of more of itself
/// doesn't count: beside a hole by a pond, it's the pond and the water
/// overshooting into the hole, and the shore between them stays dry.
fn surrounded(cells: &impl CellView, kind: BlockState, pos: IVec3) -> bool {
    let lying = |at: IVec3| {
        matches!(cells.cell(at), Some(Cell::Fluid(k, ..)) if k == kind)
            && !matches!(cells.cell(at - IVec3::Y), Some(Cell::Fluid(k, ..)) if k == kind)
    };
    SIDES.iter().filter(|&&side| lying(pos + side)).count() >= 2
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
pub(super) fn partial(cell: Option<Cell>) -> bool {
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
    let Some(Cell::Fluid(_, mut amount, mut room)) = cells.cell(pos) else {
        unreachable!("a resting cell holds its fluid");
    };
    for _ in 0..MAX_SCAN {
        if amount < room {
            break;
        }
        match cells.cell(pos + IVec3::Y) {
            Some(Cell::Fluid(k, above, FULL_FLUID)) if k == kind => {
                pos += IVec3::Y;
                (amount, room) = (above, FULL_FLUID);
            }
            _ => break,
        }
    }
    Some((pos.y, amount, room))
}

/// The surface of a stack whose top cell is at `top` holding `amount` of
/// `room`, in units from y = 0.
pub(super) fn surface(top: i32, amount: u16, room: u16) -> i64 {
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
        if !resting(cells, kind, floor) {
            return None;
        }
        // Up from `pos`: the cells between it and the floor are full.
        let (top, amount, room) = top_of(cells, kind, pos)?;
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
        // Heights on the outside, so each cell is read once and is the
        // next height's cell below.
        let mut below_here = cells.cell(floor - IVec3::Y);
        let mut below_there = SIDES.map(|side| cells.cell(floor - IVec3::Y + side));
        for y in floor.y..=top {
            let here = floor.with_y(y);
            let cell_here = cells.cell(here);
            for (side, below_there) in SIDES.into_iter().zip(&mut below_there) {
                let there = here + side;
                let cell_there = cells.cell(there);
                // An opening's bottom: a cell open in both columns, over
                // one that isn't, or that a block takes part of.
                let bottom = passable(kind, cell_here)
                    && passable(kind, cell_there)
                    && (partial(cell_here)
                        || partial(cell_there)
                        || !passable(kind, below_here)
                        || !passable(kind, *below_there));
                *below_there = cell_there;
                if !bottom {
                    continue;
                }
                let key = LinkKey::between(here, there);
                self.links_of.entry(stack).or_default().push(key);
                if !self.links.contains_key(&key) {
                    let planned = self.plan_link(cells, kind, fluid, old, key);
                    self.links.insert(key, planned);
                }
            }
            below_here = cell_here;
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
        let (low, high) = opening(cells, kind, key);
        let sides = [
            self.side(cells, kind, key.a(), low),
            self.side(cells, kind, key.b(), low),
        ];
        // Fluid below the opening's bottom neither pushes nor pulls.
        let difference = sides[0].head.max(low) - sides[1].head.max(low);
        let wetted = (sides[0].head.max(sides[1].head).min(high) - low).max(0);
        if wetted == 0 || difference == 0 {
            return None;
        }
        let (higher, lower) = if difference > 0 { (0, 1) } else { (1, 0) };
        let state = old.get(&key).copied().unwrap_or_default();
        if difference.abs() <= fluid.ripple as i64 && !sides[lower].edge {
            return self.creep(cells, kind, key, low, difference, &sides, state.stirred);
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
        // A share of the difference spreads on top, carrying no momentum:
        // thin water, where little of the opening is wet, still levels off,
        // and the shortest waves, from one column to the next, die out
        // rather than chopping back and forth.
        let share = difference as f32 / SPREAD;
        let mut momentum = (state.flow * kept + push).clamp(-most, most);
        // Momentum carries fluid uphill, past the level of the side it
        // comes from, only so far: [`OVERSHOOT`], a step at most half of
        // what's left of it. A wave still sloshes, but water rushing into a
        // dead end doesn't climb far past the body feeding it.
        if momentum * (difference as f32) < 0.0 && difference.abs() > OVERSHOOT / 2 {
            let room = (OVERSHOOT - difference.abs()).max(0) as f32;
            momentum = momentum.clamp(-room, room);
        }
        let mut flow = (momentum + share).clamp(-most, most);
        if sides[lower].edge {
            // At least a quarter of what's above the lip goes over it.
            let least = ((sides[higher].head - low) / 4).max(1) as f32 * difference.signum() as f32;
            if flow * least <= 0.0 || flow.abs() < least.abs() {
                flow = least;
            }
        }
        // Momentum that would carry it the wrong way (out of a side with
        // nothing to give, say) is lost, and it flows as from rest.
        let (from, to) = match self.direction(cells, kind, fluid, old, low, flow, &sides) {
            Some(direction) => direction,
            None => {
                momentum = push.clamp(-most, most);
                flow = (momentum + share).clamp(-most, most);
                self.direction(cells, kind, fluid, old, low, flow, &sides)?
            }
        };
        Some(Planned {
            key,
            flow,
            momentum,
            stirred: state.stirred,
            uphill: momentum * (difference as f32) < 0.0,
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

    /// The side of a link whose opening's bottom cell is `bottom`.
    fn side(&mut self, cells: &impl CellView, kind: BlockState, bottom: IVec3, low: i64) -> Side {
        let stack = self.stack(cells, kind, bottom);
        Side {
            bottom,
            stack,
            head: stack.map_or(low, |stack| self.stacks[stack].surface),
            edge: stack.is_none() && room(kind, cells.cell(bottom - IVec3::Y)).is_some(),
        }
    }

    /// Two stacks within a ripple of each other level off by half their
    /// difference, so a long channel settles flat rather than in a
    /// staircase of ripples; it carries no momentum.
    fn creep(
        &self,
        cells: &impl CellView,
        kind: BlockState,
        key: LinkKey,
        low: i64,
        difference: i64,
        sides: &[Side; 2],
        stirred: u8,
    ) -> Option<Planned> {
        let (higher, lower) = if difference > 0 { (0, 1) } else { (1, 0) };
        let (from, to) = (sides[higher].stack?, sides[lower].stack?);
        if difference.abs() < 2 || !self.takes_more(cells, kind, to) {
            return None;
        }
        Some(Planned {
            key,
            // Half the difference levels two single columns.
            flow: (difference / 2) as f32,
            momentum: 0.0,
            stirred,
            uphill: false,
            carry: 0.0,
            low,
            from: self.stacks[from].floor,
            to: Target::Stack(self.stacks[to].floor),
            creep: true,
        })
    }

    /// Whether `stack` stands more than a ripple above a stack of its own
    /// fluid beside it, at its top; worked out once a step.
    fn above_its_own(
        &mut self,
        cells: &impl CellView,
        kind: BlockState,
        fluid: &Fluid,
        stack: usize,
    ) -> bool {
        if let Some(&above) = self.above_own.get(&stack) {
            return above;
        }
        let Stack {
            floor,
            top,
            surface,
        } = self.stacks[stack];
        let above = SIDES.iter().any(|&side| {
            let beside = floor.with_y(top) + side;
            let under = match cells.cell(beside) {
                Some(Cell::Fluid(k, ..)) if k == kind => beside,
                Some(Cell::Open(_)) => beside - IVec3::Y,
                _ => return false,
            };
            self.stack(cells, kind, under)
                .is_some_and(|other| self.stacks[other].surface + (fluid.ripple as i64) < surface)
        });
        self.above_own.insert(stack, above);
        above
    }

    /// The columns moving water flows through (see [`MOVING`]), from the
    /// links as last step left them.
    /// Links whose opening holds none of the fluid any more don't count.
    fn moving(&mut self, cells: &impl CellView, kind: BlockState, old: &Links) -> &HashSet<IVec2> {
        let holds = |pos: IVec3| matches!(cells.cell(pos), Some(Cell::Fluid(k, ..)) if k == kind);
        self.moving.get_or_insert_with(|| {
            old.iter()
                .filter(|(key, state)| state.moving() && (holds(key.a()) || holds(key.b())))
                .flat_map(|(key, _)| [key.a().xz(), key.b().xz()])
                .collect()
        })
    }

    /// The floors of the stacks kept from spilling because they were
    /// moving, to plan again next step.
    pub fn held_back(&self) -> &[IVec3] {
        &self.held_back
    }

    /// Whether `stack` has room for more of `kind`: in its top cell, or,
    /// if that's full, in a whole cell above it (a cell a block takes part
    /// of starts a stack of its own, so a full stack under one is capped).
    fn takes_more(&self, cells: &impl CellView, kind: BlockState, stack: usize) -> bool {
        let Stack { floor, top, .. } = self.stacks[stack];
        if room(kind, cells.cell(floor.with_y(top))).is_some() {
            return true;
        }
        match cells.cell(floor.with_y(top + 1)) {
            Some(Cell::Open(room)) => room == FULL_FLUID,
            Some(Cell::Fluid(k, amount, room)) => k == kind && room == FULL_FLUID && amount < room,
            _ => false,
        }
    }

    /// Where `flow` through a link with the opening's bottom at `low`
    /// comes from (the floor of the stack) and goes, or `None` if nothing
    /// can go that way.
    fn direction(
        &mut self,
        cells: &impl CellView,
        kind: BlockState,
        fluid: &Fluid,
        old: &Links,
        low: i64,
        flow: f32,
        sides: &[Side; 2],
    ) -> Option<(IVec3, Target)> {
        let (from, to) = if flow > 0.0 {
            (0, 1)
        } else if flow < 0.0 {
            (1, 0)
        } else {
            return None;
        };
        let source = sides[from].stack?;
        if sides[from].head <= low {
            return None;
        }
        let target = match sides[to].stack {
            Some(stack) if self.takes_more(cells, kind, stack) => {
                Target::Stack(self.stacks[stack].floor)
            }
            Some(_) => return None,
            None => {
                let at = sides[to].bottom;
                let below = cells.cell(at - IVec3::Y);
                let open = matches!(cells.cell(at), Some(Cell::Open(_)));
                // A fluid a reaction would use up whole doesn't spread out
                // over the fluid it reacts with, each sliver cooling away
                // and the next following: it stops at the edge, where it
                // meets the other side by side.
                if open && spent_on(cells, kind, below) {
                    return None;
                }
                let dry_ground = open
                    && !sides[to].edge
                    && !matches!(below, Some(Cell::Fluid(k, ..)) if k == kind);
                if dry_ground {
                    // A film doesn't spread onto dry ground, unless it's a
                    // hole in its puddle or the way to a drop it runs off.
                    let above = sides[from].head - low;
                    let film = above >= fluid.film as i64
                        || surrounded(cells, kind, at)
                        || by_a_drop(cells, kind, at);
                    // Over a body's brim (the opening on top of more of it)
                    // it takes more than a film, so a wave crossing the
                    // pond doesn't spill.
                    let brim = matches!(
                        cells.cell(sides[from].bottom - IVec3::Y),
                        Some(Cell::Fluid(k, ..)) if k == kind
                    );
                    // A stack at its top that stands above its own fluid
                    // beside it doesn't spill either: water rushing into a
                    // hole by a pond overshoots, and drains back into the
                    // pond rather than onto the shore.
                    let floor = self.stacks[source].floor;
                    let moving = brim
                        && (BRIM..HELD).contains(&above)
                        && self.moving(cells, kind, old).contains(&floor.xz());
                    if moving {
                        self.held_back.push(floor);
                    }
                    if !film
                        || brim && (above < BRIM || moving)
                        || at.y == self.stacks[source].top
                            && self.above_its_own(cells, kind, fluid, source)
                    {
                        return None;
                    }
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
    /// A plan used only for this can be kept for many cells (those of a
    /// chunk that's loaded), so each stack is worked out once.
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
        self.links_of
            .get(&stack)
            .is_some_and(|keys| keys.iter().any(|key| self.links[key].is_some()))
    }
}
