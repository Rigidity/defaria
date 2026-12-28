//! Sideways flow: stacks of fluid, and the links between them (see the
//! module docs of [`super`]).
//!
//! A **stack** is a run of one fluid up a column, resting at its bottom
//! (its floor, on a closed cell, another fluid it doesn't sink through, a
//! block with partial room, or the edge of the loaded world) and full through every cell but
//! its top: one surface, one height. A **link** is an opening between two
//! neighbouring columns: a run of cells open to the fluid in both, from
//! its bottom up to [`MAX_DEPTH`] cells. Which cells an opening is made of
//! depends only on the two columns, so it's the same link from either
//! side, and is planned once a step by its [`LinkKey`].

use bevy::platform::collections::{HashMap, HashSet};

use bevy::prelude::*;

use defaria_core::content::{BlockState, FULL_FLUID, Fluid};

use super::{Cell, CellView, SIDES, layers::afloat, level, room, spent_on};

const UNIT: i64 = FULL_FLUID as i64;

/// The deepest an opening counts, in cells: deeper water doesn't pass
/// through it any faster.
pub const MAX_DEPTH: i32 = 4;

/// What share of the difference across a link moves through it a step, at
/// most: one over this. A column gives to its four sides at once, so a
/// quarter each never takes it below the lowest of them.
pub const SHARE: i64 = 4;

/// The most cells a stack is followed up or down, so a step's cost is
/// bounded however deep the fluid.
const MAX_SCAN: i32 = 256;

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
    /// Units, from `a` to `b` if positive.
    pub flow: i64,
    /// The opening's bottom, in units: the source gives only what's above.
    pub low: i64,
    /// The floor of the stack it comes from.
    pub from: IVec3,
    pub to: Target,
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
    /// Whether the body each stack (by its floor) is part of would level
    /// (see [`super::pool::would_level`]).
    pub(super) levels: HashMap<IVec3, bool>,
    /// Whether anything would sink or spread among the two fluids that
    /// touch at each cell looked at (see [`super::layers::would_settle`]).
    pub(super) layers: HashMap<(BlockState, BlockState, IVec3), bool>,
    /// The world's sea, for working out whether a body would level.
    pub sea: Option<super::pool::SeaLevel>,
    /// How far bodies are levelled at once.
    pub limits: super::pool::Limits,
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
    /// It has no stack, and room below the opening's bottom, or a lighter
    /// fluid it sinks through: what reaches it falls away, so however thin,
    /// it runs over.
    edge: bool,
}

/// The bottom and top of a link's opening, in units: from the bottom
/// cell's floor (above the part a block takes) up through the cells open
/// in both columns, at most [`MAX_DEPTH`] of them.
fn opening(cells: &impl CellView, kind: BlockState, key: LinkKey) -> (i64, i64) {
    let (a, b) = (key.a(), key.b());
    let low = bottom_of(key.y, room_of(cells.cell(a)).min(room_of(cells.cell(b))));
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
/// open to `kind` over open space or a fluid it sinks through. A film on a step reaches the step's
/// edge this way, and runs off it, rather than stopping a cell short; a
/// slab over air isn't one, since a film can't climb onto its floor.
fn by_a_drop(cells: &impl CellView, kind: BlockState, pos: IVec3) -> bool {
    SIDES.iter().any(|&side| {
        let beside = cells.cell(pos + side);
        let below = cells.cell(pos + side - IVec3::Y);
        passable(kind, beside)
            && !partial(beside)
            && (matches!(below, Some(Cell::Open(_))) || afloat(cells, kind, beside, below))
    })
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

    fn sinks(&self, a: BlockState, b: BlockState) -> bool {
        self.cells.sinks(a, b)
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

/// Where fluid's bottom stands in the cell at height `y` whose block leaves
/// it `room`, in units from y = 0: above the part the block takes.
pub(super) fn bottom_of(y: i32, room: u16) -> i64 {
    y as i64 * UNIT + (UNIT - room as i64)
}

/// The room a cell has for fluid, whatever's in it.
pub(super) fn room_of(cell: Option<Cell>) -> u16 {
    match cell {
        Some(Cell::Open(room) | Cell::Fluid(_, _, room)) => room,
        _ => 0,
    }
}

/// Whether a cell's block takes part of it (a slab).
pub(super) fn partial(cell: Option<Cell>) -> bool {
    room_of(cell) < FULL_FLUID
}

/// Whether the cell at `pos` holds `kind` resting on what's below it: not
/// on a fluid it sinks through, however little of it waits there to (see
/// [`super::layers`]).
pub fn resting(cells: &impl CellView, kind: BlockState, pos: IVec3) -> bool {
    let (here, below) = (cells.cell(pos), cells.cell(pos - IVec3::Y));
    matches!(here, Some(Cell::Fluid(k, ..)) if k == kind)
        && room(kind, below).is_none()
        && !afloat(cells, kind, here, below)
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
    /// A plan for a world with `sea` (see [`super::pool`]).
    pub fn with_sea(sea: Option<super::pool::SeaLevel>) -> Self {
        Self { sea, ..default() }
    }

    /// A plan levelling bodies as far as `limits` say.
    pub fn with_limits(limits: super::pool::Limits) -> Self {
        Self {
            limits,
            ..default()
        }
    }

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
                // (But not into one afloat: what's on that spreads over
                // the fluid it's sinking through, rather than piling up.)
                Some(Cell::Fluid(k, amount, room))
                    if k == kind
                        && amount == room
                        && !afloat(
                            cells,
                            kind,
                            cells.cell(floor - IVec3::Y),
                            cells.cell(floor - IVec3::Y * 2),
                        ) =>
                {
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

    /// The stack found as `index`.
    pub fn stack_at(&self, index: usize) -> Stack {
        self.stacks[index]
    }

    /// The floors of the stacks found so far.
    pub fn floors(&self) -> impl Iterator<Item = IVec3> + '_ {
        self.stacks.iter().map(|stack| stack.floor)
    }

    /// Works out the flow of every link of `stack` not yet looked at this
    /// step.
    pub fn plan_stack(
        &mut self,
        cells: &impl CellView,
        kind: BlockState,
        fluid: &Fluid,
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
                    let planned = self.plan_link(cells, kind, fluid, key);
                    self.links.insert(key, planned);
                }
            }
            below_here = cell_here;
        }
    }

    /// A link's flow this step: a share of the difference across it (see
    /// [`SHARE`]), at most what the fluid's `speed` moves through so much
    /// of an opening, and none if nothing can go. Never more than levels
    /// the two sides, so fluid never ends higher than where it came from.
    fn plan_link(
        &mut self,
        cells: &impl CellView,
        kind: BlockState,
        fluid: &Fluid,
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
        // Within a ripple, they're level (bodies level as one, see `pool`),
        // but over an edge, however thin it runs off.
        if difference.abs() <= fluid.ripple as i64 && !sides[lower].edge {
            return None;
        }
        // What the fluid's speed moves through the wet part of the opening
        // in a step: `speed` blocks a second for each block of opening.
        let area = wetted.min(MAX_DEPTH as i64 * UNIT);
        let most = (fluid.speed / fluid.rate * area as f32) as i64;
        let mut amount = (difference.abs() / SHARE).min(most).max(1);
        if sides[lower].edge {
            // At least a quarter of what's above the lip goes over it.
            amount = amount.max(((sides[higher].head - low) / 4).max(1));
        }
        let flow = amount * difference.signum();
        let (from, to) = self.direction(cells, kind, fluid, low, flow, &sides)?;
        Some(Planned {
            key,
            flow,
            low,
            from,
            to,
        })
    }

    /// The side of a link whose opening's bottom cell is `bottom`.
    fn side(&mut self, cells: &impl CellView, kind: BlockState, bottom: IVec3, low: i64) -> Side {
        let stack = self.stack(cells, kind, bottom);
        let falls = || {
            let below = cells.cell(bottom - IVec3::Y);
            room(kind, below).is_some() || afloat(cells, kind, cells.cell(bottom), below)
        };
        Side {
            bottom,
            stack,
            head: stack.map_or(low, |stack| self.stacks[stack].surface),
            edge: stack.is_none() && falls(),
        }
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
        &self,
        cells: &impl CellView,
        kind: BlockState,
        fluid: &Fluid,
        low: i64,
        flow: i64,
        sides: &[Side; 2],
    ) -> Option<(IVec3, Target)> {
        let (from, to) = if flow > 0 { (0, 1) } else { (1, 0) };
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
                // A film doesn't spread onto dry ground, unless it's the
                // way to a drop it runs off. A film lying on more of its
                // fluid is part of that body (a pond a little over its
                // brim), and never does.
                let dry_ground = open
                    && !sides[to].edge
                    && !matches!(below, Some(Cell::Fluid(k, ..)) if k == kind);
                let on_its_own = matches!(
                    cells.cell(sides[from].bottom - IVec3::Y),
                    Some(Cell::Fluid(k, amount, room)) if k == kind && amount == room
                );
                if dry_ground
                    && sides[from].head - low < fluid.film as i64
                    && (on_its_own || !by_a_drop(cells, kind, at))
                {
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
    pub fn flows(&self) -> Vec<Planned> {
        let mut planned: Vec<Planned> = self.links.values().flatten().copied().collect();
        planned.sort_unstable_by_key(|planned| planned.key);
        let mut out: HashMap<IVec3, (i64, i64)> = HashMap::new();
        for p in &planned {
            let entry = out.entry(p.from).or_insert((0, i64::MAX));
            entry.0 += p.flow.abs();
            entry.1 = entry.1.min(p.low);
        }
        // Sources that have less than their links would take share what
        // they have, in whole units, largest remainders first, so it all
        // goes.
        let signs: Vec<i64> = planned.iter().map(|p| p.flow.signum()).collect();
        let mut short: HashMap<IVec3, (i64, Vec<(i64, usize)>)> = HashMap::new();
        for (i, p) in planned.iter_mut().enumerate() {
            let (total, low) = out[&p.from];
            let surface = self.stacks[self.stack_of[&p.from]].surface;
            let has = (surface - low).max(0);
            if total > has {
                let exact = p.flow.abs() * has;
                p.flow = signs[i] * (exact / total);
                let entry = short.entry(p.from).or_insert((has, Vec::new()));
                entry.0 -= p.flow.abs();
                entry.1.push((exact % total, i));
            }
        }
        for (_, (mut left, mut shares)) in short {
            shares.sort_by_key(|&(remainder, i)| (std::cmp::Reverse(remainder), planned[i].key));
            for (_, i) in shares {
                if left <= 0 {
                    break;
                }
                planned[i].flow += signs[i];
                left -= 1;
            }
        }
        planned.retain(|p| p.flow != 0);
        planned
    }

    /// Whether any link of the stack holding `pos` would flow. A plan used
    /// only for this can be kept for many cells (those of a chunk that's
    /// loaded), so each stack is worked out once.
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
        self.plan_stack(cells, kind, fluid, stack);
        self.links_of
            .get(&stack)
            .is_some_and(|keys| keys.iter().any(|key| self.links[key].is_some()))
    }
}
