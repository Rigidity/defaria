//! Layers: a denser fluid sinks through a lighter one and spreads out under
//! it, and the lighter one floats ([`CellView::sinks`], from the fluids'
//! `density`). A cell holds one fluid, so they trade places a cell at a
//! time. Four moves do it, each of which only ever lowers the denser
//! fluid, or puts more of it in one place, or lowers the lighter, so they
//! end:
//!
//! - **Sinking** ([`sink`]): denser fluid over a lighter one is afloat. It
//!   isn't at rest ([`super::stack::resting`]), so it has no stack and
//!   flows nowhere sideways, but goes down a cell, with all that's on it.
//!   What it pushes out of the way goes beside first, to the nearest cells
//!   with room, and only what they don't take up into the cell it left: so
//!   a stream shoves a pool's surface aside rather than lifting it up the
//!   stream. It never lifts more than it weighs itself ([`lifts`]), so a
//!   trickle waits on top until there's enough of it.
//! - **Gathering**: afloat fluid too little to sink joins more of it on its
//!   level, or in a lower cell with room, so what can't sink is less than a
//!   block in one place and not a film over the whole pool.
//! - **Spreading**: a cell of the denser fluid that's come to rest, on top
//!   of its column, or full and beside the lighter one, trades places with
//!   the nearest cell of that lower down. If it isn't full, it takes along
//!   up to a block from those nearest on its level ([`Region::load`]). So
//!   what sinks in one spot doesn't pile up there, but fills the bottom of
//!   the pool a layer at a time. (Not the top of a heap or a stream, with
//!   open space beside it, or anything on a level that's still running out
//!   ([`Region::runs`]): that runs off by itself, and would lift the lighter
//!   fluid up to it, as up the steps it runs down.) What it trades places
//!   with rises where there's room lower than the top of the column the denser
//!   is in ([`Region::rise`]), a little in each cell, so a pond that drains
//!   into a pool, over it or under its surface, doesn't lift that up into
//!   itself.
//! - **Settling**: a cell of the denser fluid at rest that isn't full, under
//!   the lighter, goes into others on its level, if there's room for all of
//!   it, and the lighter comes down in its place, a little from the top of
//!   each column around but the last film of it, so no pit opens in its
//!   surface. So there's no gap over what doesn't fill its level. (Not where
//!   there's too little of the lighter to fill the level, or while the denser
//!   drains, to fill all of it: it would lie in pits, not over it all. Nor
//!   while the denser is running out from that level, until only its dregs
//!   are left: the lighter would come down in its way.)
//!
//! All but sinking look through the cells of both fluids that touch
//! ([`Region`]), never above the level they start from: fluid doesn't climb
//! out of a pit to get to a lower one, but goes round a bend under it.
//! They're found from where the two fluids touch, which every body of either
//! knows of itself (see [`super::pool`]), so a change anywhere in one looks
//! again.
//!
//! More than sinks in one place runs off the side of the column that's
//! sinking, to where it falls or sinks on its own ([`run_off`]). That's part
//! of falling, in the denser fluid's own steps, and ends as they do: what's
//! run off isn't on a column any more, so it only goes down from there.
//!
//! They're made at the end of a step of the slower of the two
//! ([`super::Simulation::tick`]), right in the world, as reactions are:
//! water sinks through oil as slowly as oil gets out of its way, and the
//! slower one's longer steps aren't dropped for what changed under them.

use std::cmp::Reverse;

use bevy::platform::collections::{HashMap, HashSet};

use bevy::prelude::*;

use defaria_core::content::{BlockState, FULL_FLUID, Sinks};

use super::{
    AROUND, Cell, CellView, Cells, SIDES, added, fill, room, sideways, spent_on,
    stack::{Counted, room_of},
};

/// The most cells of two touching fluids looked through at once, the
/// nearest to where they touch.
pub const REGION: usize = 4096;

/// How many columns apart a body notes where a lighter fluid lies on a
/// denser one (see [`super::pool`]). Everywhere would be the whole surface
/// under a pool of oil; once would leave out what's further off than a
/// region reaches.
pub const APART: usize = 256;

/// The most cells of a column that sink at once.
const COLUMN: i32 = 64;

/// The most of the lighter fluid that comes down from one column a step as
/// it settles: a dent in its surface too shallow to stand out.
const DENT: u16 = FULL_FLUID / 8;

/// How much of a denser fluid that has run out from under a lighter one is
/// next to none, in however few cells. As the lighter comes down, what's left
/// draws together, so there's soon more of it in each than its own `dregs`,
/// and the lighter would stop partway, in lumps.
pub const DREGS: u32 = FULL_FLUID as u32 / 4;

/// Among how many cells at least, if there are, what a block of the denser
/// fluid pushes away rises, so it's no lump on the surface.
const RISES: usize = 8;

/// The most cells that gather, spread or settle in a region a step: a
/// quarter of those that would, up to this many. So a pool turns over bit by
/// bit, not a layer at a jump, and a step's searches are bounded.
const MOST_MOVES: usize = 16;

/// Whether `below` holds a whole block's room of a fluid `kind` sinks
/// through.
pub fn lighter(cells: &(impl CellView + ?Sized), kind: BlockState, below: Option<Cell>) -> bool {
    matches!(below, Some(Cell::Fluid(other, _, FULL_FLUID))
        if other != kind && cells.sinks(kind, other).is_some())
}

/// Whether `kind` in a cell like `here`, over `below`, is afloat: over a
/// lighter fluid it sinks through. Both cells must have a whole block's
/// room: on a lighter fluid in a slab's room, it rests as on the slab.
pub fn afloat(
    cells: &impl CellView,
    kind: BlockState,
    here: Option<Cell>,
    below: Option<Cell>,
) -> bool {
    room_of(here) == FULL_FLUID && lighter(cells, kind, below)
}

/// Two fluids that settle in layers, the denser first, and how it sinks
/// through the other.
type Pair = (BlockState, BlockState, Sinks);

/// `a` and `b` as a [`Pair`], if they settle in layers.
pub fn ordered(cells: &impl CellView, a: BlockState, b: BlockState) -> Option<Pair> {
    if a == b {
        return None;
    }
    let sinks = |heavy, light| Some((heavy, light, cells.sinks(heavy, light)?));
    sinks(a, b).or_else(|| sinks(b, a))
}

/// Whether `kind` runs out into the cell at `beside`: a whole block of open
/// space, or after what's still running off slabs there ([`runs_off`], kept in
/// `slabs` for each cell it went through). Not over a dry slab: what's high
/// enough to run onto that has by the next step, and the rest stays.
pub fn runs_out(
    cells: &impl CellView,
    kind: BlockState,
    beside: IVec3,
    dregs: u16,
    most: usize,
    slabs: &mut HashMap<IVec3, bool>,
) -> bool {
    match cells.cell(beside) {
        Some(Cell::Open(room)) => room == FULL_FLUID,
        Some(Cell::Fluid(k, on, room)) if k == kind && on > dregs && room < FULL_FLUID => {
            if let Some(&runs) = slabs.get(&beside) {
                return runs;
            }
            let (runs, through) = runs_off(cells, kind, beside, dregs, most);
            slabs.extend(through.into_iter().map(|pos| (pos, runs)));
            runs
        }
        _ => false,
    }
}

/// Whether `amount` of `kind` at `pos` falls away through the open cell at
/// `beside`. A film stays on an edge where it's level, within its `ripple`,
/// with what's under the next cell, or would be used up by what's at the
/// bottom of the way there ([`spent_on`]).
fn spills(
    cells: &impl CellView,
    kind: BlockState,
    (pos, amount): (IVec3, u16),
    beside: IVec3,
    ripple: u16,
) -> bool {
    let below = cells.cell(beside - IVec3::Y);
    if room(kind, below).is_none_or(|room| room + amount <= ripple) {
        return false;
    }
    // (The way goes down as far as both columns are open to it.)
    let down = |i: i32| (pos - IVec3::Y * i, cells.cell(beside - IVec3::Y * i));
    let bottom = (1..COLUMN).map(down).find(|&(own, there)| {
        !matches!(there, Some(Cell::Open(_))) || kind_at(cells, own) != Some(kind)
    });
    !bottom.is_some_and(|(_, there)| spent_on(cells, kind, there))
}

/// Whether `kind`, on a slab at `start`, still runs off it or off those joined
/// to it, `most` at most, to somewhere lower; and the cells looked through.
/// Nothing on a slab is in a [`Region`], so that's looked for on its own.
/// Within `dregs`, fluid stands level.
fn runs_off(
    cells: &impl CellView,
    kind: BlockState,
    start: IVec3,
    dregs: u16,
    most: usize,
) -> (bool, Vec<IVec3>) {
    // How much is there, and how high it stands on what.
    let there = |pos: IVec3| match cells.cell(pos) {
        Some(Cell::Fluid(k, on, room)) if k == kind => Some((on, FULL_FLUID - room)),
        Some(Cell::Open(room)) => Some((0, FULL_FLUID - room)),
        _ => None,
    };
    let mut queue = vec![start];
    let mut seen = HashSet::from([start]);
    let mut next = 0;
    while next < queue.len() && next < most {
        let pos = queue[next];
        next += 1;
        let Some((on, slab)) = there(pos) else {
            continue;
        };
        for beside in SIDES.map(|side| pos + side) {
            match there(beside) {
                Some((more, higher)) if more > dregs && higher > 0 => {
                    if seen.insert(beside) {
                        queue.push(beside);
                    }
                }
                Some((less, lower)) if less + lower + dregs < on + slab => return (true, queue),
                _ => {}
            }
        }
    }
    (false, queue)
}

/// The fluid at `pos`, if there's any.
pub fn kind_at(cells: &impl CellView, pos: IVec3) -> Option<BlockState> {
    match cells.cell(pos) {
        Some(Cell::Fluid(kind, ..)) => Some(kind),
        _ => None,
    }
}

/// Where the fluid at `pos` goes that lies on a full column of its own
/// that's sinking, and how much has room there: off the column's side, to
/// where it falls, or sinks on its own. Otherwise it stays, and goes down
/// with the column: if it spread as fluid at rest does, it would run over
/// the rim of the pool before it had sunk.
pub fn run_off(cells: &impl CellView, kind: BlockState, pos: IVec3) -> Option<(IVec3, u16)> {
    let own = |cell: Option<Cell>| matches!(cell, Some(Cell::Fluid(k, ..)) if k == kind);
    let mut under = pos - IVec3::Y;
    if !own(cells.cell(under)) {
        return None;
    }
    let (_, at, room) = (SIDES.into_iter())
        .filter_map(|side| {
            let (beside, below) = (pos + side, under + side);
            let there = cells.cell(below);
            if lighter(cells, kind, there) {
                return Some((true, beside, room(kind, cells.cell(beside))?));
            }
            let room = room(kind, there)?;
            let way = cells.cell(beside);
            if !own(way) && !matches!(way, Some(Cell::Open(_))) {
                return None;
            }
            let on = cells.cell(below - IVec3::Y);
            let goes_on = own(on) || lighter(cells, kind, on) || matches!(on, Some(Cell::Open(_)));
            Some((goes_on, below, room))
        })
        // (Onto the rim last.)
        .max_by_key(|&(goes_on, at, _)| (goes_on, at.x, at.z))?;
    for _ in 0..COLUMN {
        let (here, below) = (cells.cell(under), cells.cell(under - IVec3::Y));
        if afloat(cells, kind, here, below) {
            return Some((at, room));
        }
        if !own(below) || room_of(here) < FULL_FLUID {
            break;
        }
        under -= IVec3::Y;
    }
    None
}

/// Whether `amount` of a denser fluid weighs as much as `other` of a
/// lighter one, a block of which weighs as much as `needs` of it.
pub fn lifts(amount: u16, other: u16, needs: u16) -> bool {
    u32::from(amount) * u32::from(FULL_FLUID) >= u32::from(other) * u32::from(needs)
}

/// What changes as the fluid at `pos` sinks a cell: `None` if it isn't
/// afloat, or would lift more of the lighter fluid than it weighs itself.
///
/// What it pushes away goes beside, else where `lower` has room for the rest of
/// it, else up.
pub fn sink(
    cells: &impl CellView,
    pos: IVec3,
    lower: impl FnOnce((BlockState, BlockState), u16, &[(IVec3, Cell)]) -> Vec<(IVec3, u16)>,
) -> Option<Vec<(IVec3, Cell)>> {
    let below = pos - IVec3::Y;
    let (here, under) = (cells.cell(pos), cells.cell(below));
    let (Some(Cell::Fluid(heavy, amount, _)), Some(Cell::Fluid(light, mut left, _))) =
        (here, under)
    else {
        return None;
    };
    if !afloat(cells, heavy, here, under) {
        return None;
    }
    let mut writes = vec![(below, Cell::Fluid(heavy, amount, FULL_FLUID))];
    let give =
        |writes: &mut Vec<(IVec3, Cell)>, left: &mut u16, ring: Vec<(u16, IVec3)>, among: usize| {
            for (i, (room, at)) in ring.into_iter().enumerate() {
                let share = left.div_ceil((among - i) as u16).min(room);
                if share > 0 {
                    writes.push((at, added(light, cells.cell(at), share)));
                    *left -= share;
                }
            }
        };
    for ring in sideways(cells, below, light, &HashSet::new()) {
        let among = ring.len();
        give(&mut writes, &mut left, ring, among);
    }
    if !lifts(amount, left, cells.sinks(heavy, light)?.needs) {
        return None;
    }
    if left > 0 {
        for (at, share) in lower((heavy, light), left, &writes) {
            writes.push((at, added(light, cells.cell(at), share)));
            left -= share;
        }
        if left == 0 {
            writes.push((pos, Cell::Open(FULL_FLUID)));
            return Some(writes);
        }
    }
    // Up into the cell it leaves and those right beside that, alike, so it
    // isn't left as a hole in the surface.
    let mut beside: Vec<(u16, IVec3)> = (SIDES.iter())
        .filter_map(|&side| Some((room(light, cells.cell(pos + side))?, pos + side)))
        .collect();
    beside.sort_unstable_by_key(|&(room, at)| (room, at.x, at.z));
    let among = beside.len() + 1;
    give(&mut writes, &mut left, beside, among);
    writes.push((pos, fill(light, left, FULL_FLUID)));
    Some(writes)
}

/// Where `left` of the lighter fluid in `from` has room lower than `high`, and
/// how much goes where: the nearest it reaches through both of `kinds`, denser
/// first, a little in each. Nothing if there isn't room for all of it. `vain`
/// keeps what's been looked through without finding enough, and under what
/// level.
fn lower(
    cells: &impl CellView,
    (from, high): (IVec3, i32),
    (heavy, light): (BlockState, BlockState),
    left: u16,
    taken: &[(IVec3, Cell)],
    vain: &mut HashMap<IVec3, i32>,
) -> Vec<(IVec3, u16)> {
    if vain.get(&from).is_some_and(|&under| under >= high) {
        return Vec::new();
    }
    let mut queue = vec![from];
    let mut seen = HashSet::from([from]);
    let (mut found, mut has, mut next) = (Vec::new(), 0, 0);
    while next < queue.len() && next < REGION && (has < u32::from(left) || found.len() < RISES) {
        let at = queue[next];
        next += 1;
        if at != from
            && let Some((room, to)) = rises(cells, at, light)
            && to.y < high
            && !taken.iter().any(|&(pos, _)| pos == to)
        {
            has += u32::from(room);
            found.push((room, to));
        }
        for there in AROUND.map(|offset| at + offset) {
            let through = kind_at(cells, there).is_some_and(|kind| {
                let falls = || room(heavy, cells.cell(there - IVec3::Y)).is_some();
                kind == light || (kind == heavy && !falls())
            });
            if there.y < high && through && seen.insert(there) {
                queue.push(there);
            }
        }
    }
    if has < u32::from(left) {
        vain.extend(queue.into_iter().map(|at| (at, high)));
        return Vec::new();
    }
    found.sort_unstable_by_key(|&(room, at)| (room, at.y, at.x, at.z));
    let among = found.len();
    shares(left, found.into_iter(), among)
}

/// How much more of the lighter fluid `kind` has room in the cell at `pos`
/// that holds some at rest, or on it if it's full, under open space; and where
/// that is.
fn rises(cells: &impl CellView, pos: IVec3, kind: BlockState) -> Option<(u16, IVec3)> {
    let Some(Cell::Fluid(k, amount, FULL_FLUID)) = cells.cell(pos) else {
        return None;
    };
    if k != kind || room(kind, cells.cell(pos - IVec3::Y)).is_some() {
        return None;
    }
    let over = pos + IVec3::Y;
    match cells.cell(over) {
        _ if amount < FULL_FLUID => Some((FULL_FLUID - amount, pos)),
        Some(Cell::Open(FULL_FLUID)) => Some((FULL_FLUID, over)),
        _ => None,
    }
}

/// `left` shared among `among` places by the room each has, least first.
fn shares<T>(mut left: u16, room: impl Iterator<Item = (u16, T)>, among: usize) -> Vec<(T, u16)> {
    let mut given = Vec::new();
    for (i, (room, at)) in room.enumerate() {
        let share = left.div_ceil((among - i) as u16).min(room);
        left -= share;
        if share > 0 {
            given.push((at, share));
        }
    }
    given
}

/// A cell of a [`Region`].
#[derive(Debug, Clone, Copy)]
struct Part {
    pos: IVec3,
    /// Whether it holds the denser of the two.
    heavy: bool,
    amount: u16,
    /// Whether there's room below it for what it holds, so it's falling:
    /// no place to go to or from. (The lighter fluid falling down a drain
    /// would be lifted out of it again, and over the rim of a full pool.)
    falling: bool,
    /// Whether it's the denser fluid, right over one it sinks through.
    afloat: bool,
    /// Whether it's the still top of its column: not under a full cell of
    /// its own, or beside open space (a heap or a stream, which runs off,
    /// and would lift the lighter fluid up itself).
    top: bool,
    /// Whether it's of the denser fluid, beside open space: it's running
    /// out, or has run out as far as it will.
    leaves: bool,
    /// Whether that's over a drop, so it's still running.
    spills: bool,
    /// How much more of the lighter fluid has room in it, or on it, and at
    /// what height.
    rises: Option<(u16, i32)>,
}

/// The cells of two fluids that touch, joined through each other, each with
/// a whole block's room.
#[derive(Debug)]
struct Region {
    /// How the denser sinks through the lighter. Of the lighter's `film`,
    /// that much must be left in each cell over a level it settles on:
    /// thinner, it doesn't flow into the pits it leaves as it comes down.
    sinks: Sinks,
    parts: Vec<Part>,
    /// The parts around each, in the order of [`AROUND`].
    around: Vec<[Option<usize>; 6]>,
    /// Whether each is on a level the denser is still running out from: over
    /// an edge, or down a column that's falling. Not where it lies still
    /// beside open space, too thin to spread.
    runs: Vec<bool>,
    /// Whether any of the denser is falling: it's draining, or being poured.
    drains: bool,
    /// The lowest level where the lighter has room to rise, if any.
    room: Option<i32>,
}

/// Something to move in a region, by which cells.
#[derive(Debug)]
enum Move {
    /// What waits in `from` is added to what's in `to`.
    Gather { from: usize, to: usize },
    /// What's in `from` and, where that isn't full, what else is on its
    /// level (`load`: how much from which) trades places with `to`. What of
    /// the lighter has room lower than `from` rises there instead (`rise`:
    /// how much in which).
    Spread {
        from: usize,
        to: usize,
        load: Vec<(usize, u16)>,
        rise: Vec<(usize, u16)>,
    },
    /// What's in `from` goes `into` others on its level, and some of the
    /// lighter fluid (`down`: how much from which) comes down into its place.
    Settle {
        from: usize,
        into: Vec<(usize, u16)>,
        down: Vec<(usize, u16)>,
    },
}

impl Region {
    /// The region of the two fluids around `start`, about `most` cells of it
    /// at most, nearest first.
    fn find(cells: &impl CellView, (heavy, light, sinks): Pair, start: IVec3, most: usize) -> Self {
        let held = |pos: IVec3| match cells.cell(pos) {
            Some(Cell::Fluid(kind, amount, FULL_FLUID)) if kind == heavy || kind == light => {
                Some((kind, amount))
            }
            _ => None,
        };
        let mut parts: Vec<Part> = Vec::new();
        let mut index: HashMap<IVec3, usize> = HashMap::new();
        let mut seen = HashSet::from([start]);
        let mut slabs = HashMap::new();
        let mut push = |parts: &mut Vec<Part>, pos: IVec3| {
            let Some((kind, amount)) = held(pos) else {
                return;
            };
            let here = Some(Cell::Fluid(kind, amount, FULL_FLUID));
            let below = cells.cell(pos - IVec3::Y);
            let falling = room(kind, below).is_some();
            // The cells beside it that it runs out into, or has.
            let mut out = SIDES.map(|side| pos + side).to_vec();
            out.retain(|&beside| {
                kind == heavy && runs_out(cells, kind, beside, sinks.dregs(), most, &mut slabs)
            });
            let drop = |&beside: &IVec3| spills(cells, kind, (pos, amount), beside, sinks.ripple);
            index.insert(pos, parts.len());
            parts.push(Part {
                pos,
                heavy: kind == heavy,
                amount,
                falling,
                afloat: kind == heavy && afloat(cells, kind, here, below),
                top: kind == heavy
                    && !matches!(cells.cell(pos + IVec3::Y),
                        Some(Cell::Fluid(k, FULL_FLUID, _)) if k == kind)
                    && out.is_empty(),
                leaves: !out.is_empty(),
                spills: out.iter().any(drop),
                rises: rises(cells, pos, light).map(|(room, at)| (room, at.y)),
            });
        };
        push(&mut parts, start);
        let mut next = 0;
        while next < parts.len() && parts.len() < most {
            let pos = parts[next].pos;
            next += 1;
            for offset in AROUND {
                if seen.insert(pos + offset) {
                    push(&mut parts, pos + offset);
                }
            }
        }
        let around: Vec<_> = (parts.iter())
            .map(|part| AROUND.map(|offset| index.get(&(part.pos + offset)).copied()))
            .collect();
        let runs = running_out(&parts, &around);
        let drains = parts.iter().any(|part| part.heavy && part.falling);
        let room = (parts.iter())
            .filter_map(|part| part.rises.map(|(_, high)| high))
            .min();
        Self {
            sinks,
            parts,
            around,
            runs,
            drains,
            room,
        }
    }

    /// The parts that needn't be looked around themselves, of a region of
    /// `most` cells at most: all of it, or if there's more past it, those
    /// nearest its start, since the others may reach something it doesn't.
    fn near(&self, most: usize) -> impl Iterator<Item = &Part> {
        let whole = self.parts.len() < most;
        let count = if whole { most } else { most.div_ceil(8) };
        self.parts.iter().take(count)
    }

    /// Whether `part`, afloat, has too little in it to sink on its own.
    fn waits(&self, part: &Part) -> bool {
        part.heavy && part.afloat && part.amount < self.sinks.needs
    }

    /// Whether the part would spread to a lower cell: one of the denser
    /// fluid at rest, on top of its column, or full and beside the lighter
    /// one. (The top of a column goes first. But one can be too high to be
    /// in the region.)
    fn spreads(&self, i: usize) -> bool {
        let part = &self.parts[i];
        let light = |offset: usize| {
            self.around[i][offset].is_some_and(|i| AROUND[offset].y == 0 && !self.parts[i].heavy)
        };
        self.rests(part)
            && !self.runs[i]
            && (part.top || (part.amount == FULL_FLUID && (0..AROUND.len()).any(light)))
    }

    /// Whether the part is of the denser fluid, and at rest.
    fn rests(&self, part: &Part) -> bool {
        part.heavy && !part.afloat && !part.falling
    }

    /// Up to a block of the denser fluid that `from`, which spreads, takes
    /// along: what's in it, and to fill that up, what's in the nearest cells
    /// at rest on its level, but those in `busy`; and every part looked at.
    /// A pool's top layer is seldom quite full, and would never go down a
    /// cell at a time.
    fn load(&self, from: usize, busy: &[bool]) -> (Vec<(usize, u16)>, Vec<usize>) {
        let mut load = Vec::new();
        let mut left = FULL_FLUID;
        let queue = self.along(from, |there| {
            let part = &self.parts[there];
            if !busy[there] && self.rests(part) {
                let taken = part.amount.min(left);
                left -= taken;
                load.push((there, taken));
            }
            left > 0
        });
        (load, queue)
    }

    /// Whether `i` is of the denser fluid, at rest and not full, right under
    /// the lighter, which could come down into its place. (Beside open space
    /// too, where it wouldn't spread.)
    fn covered(&self, i: usize) -> bool {
        let part = &self.parts[i];
        self.rests(part) && part.amount < FULL_FLUID && self.lighter_over(i).is_some()
    }

    /// The part right over `i`, if it's of the lighter fluid.
    fn lighter_over(&self, i: usize) -> Option<usize> {
        let up = AROUND.iter().position(|&offset| offset == IVec3::Y)?;
        self.around[i][up].filter(|&over| !self.parts[over].heavy)
    }

    /// The parts of the lighter fluid in the column over `i`, bottom up.
    fn column_over(&self, i: usize) -> impl Iterator<Item = usize> {
        std::iter::successors(self.lighter_over(i), |&over| self.lighter_over(over))
    }

    /// Whether the level of `from` settles: there's enough of the lighter
    /// fluid over it to fill it and leave a film over it all. (Settling takes
    /// as much from what's over the level as from the space left on it, so
    /// then there still is.) While the denser drains, enough to fill it once
    /// that's all gone, or it would run short partway. But where the denser is
    /// running out, not until only its dregs are left, since the lighter would
    /// shut the rest in; and then the lighter runs out after it, so it needn't
    /// fill the level: all but a film of it comes down.
    /// Every part on the level, and how many were looked at.
    fn settles(&self, from: usize) -> (bool, Vec<usize>, usize) {
        let (mut denser, mut lighter, mut space, mut held) = (0, 0, 0, 0);
        let (mut leaves, mut looked) = (self.runs[from], 0);
        let level = self.along(from, |there| {
            let part = &self.parts[there];
            leaves |= part.leaves;
            space += u32::from(FULL_FLUID - part.amount);
            if part.heavy {
                denser += u32::from(part.amount);
                held += 1;
            }
            looked += 1;
            for over in self.column_over(there) {
                lighter += u32::from(self.parts[over].amount);
                looked += 1;
            }
            true
        });
        let cells = level.len() as u32;
        let settles = if leaves {
            denser <= (held * u32::from(self.sinks.dregs())).max(DREGS)
        } else {
            let room = if self.drains { space + denser } else { space };
            lighter >= room + cells * u32::from(self.sinks.film)
        };
        (settles, level, looked)
    }

    /// Where on its level all that's in `from` has room, how much in which,
    /// nearest first, but in `busy`: `None` if there isn't room for it all.
    /// And every part looked at.
    fn beside(&self, from: usize, busy: &[bool]) -> (Option<Vec<(usize, u16)>>, Vec<usize>) {
        let mut left = self.parts[from].amount;
        let mut into = Vec::new();
        let queue = self.along(from, |there| {
            let part = &self.parts[there];
            if there != from && !busy[there] && self.rests(part) && part.amount < FULL_FLUID {
                let given = left.min(FULL_FLUID - part.amount);
                left -= given;
                into.push((there, given));
            }
            left > 0
        });
        ((left == 0).then_some(into), queue)
    }

    /// What of the lighter fluid comes down as `from` empties, how much from
    /// which: up to a block, a little from the top of each column over its
    /// level, nearest first, but none in `busy`. Each keeps a film, or the
    /// denser under it would be bare. And how many parts were looked at.
    fn down(&self, from: usize, busy: &[bool]) -> (Vec<(usize, u16)>, usize) {
        let mut left = FULL_FLUID;
        let mut down = Vec::new();
        let mut looked = 0;
        self.along(from, |there| {
            looked += 1;
            let (mut over, mut top) = (0, None);
            for part in self.column_over(there) {
                over += u32::from(self.parts[part].amount);
                top = Some(part);
                looked += 1;
            }
            let spare = over.saturating_sub(self.sinks.film.into()).min(DENT.into()) as u16;
            if let Some(top) = top.filter(|&top| spare > 0 && !busy[top]) {
                let taken = self.parts[top].amount.min(spare).min(left);
                left -= taken;
                down.push((top, taken));
            }
            left > 0
        });
        (down, looked)
    }

    /// Visits the parts on the level of `from`, itself first, nearest first,
    /// until `visit` says there's no need for more. Returns those looked at.
    fn along(&self, from: usize, mut visit: impl FnMut(usize) -> bool) -> Vec<usize> {
        let mut queue = vec![from];
        let mut seen = HashSet::from([from]);
        let mut next = 0;
        while next < queue.len() && visit(queue[next]) {
            for (there, offset) in self.around[queue[next]].into_iter().zip(AROUND) {
                if let Some(there) = there.filter(|&i| offset.y == 0 && seen.insert(i)) {
                    queue.push(there);
                }
            }
            next += 1;
        }
        queue
    }

    /// The order those that wait on one level gather in: each into one that
    /// comes after it.
    fn rank(part: &Part) -> (u16, i32, i32) {
        (part.amount, part.pos.x, part.pos.z)
    }

    /// Whether what's in `from`, `amount` with what it takes along, would
    /// go to `to`, if there's a way there.
    fn wants(&self, from: &Part, amount: u16, to: &Part) -> bool {
        if to.falling {
            return false;
        }
        if !self.waits(from) {
            return !to.heavy
                && to.pos.y < from.pos.y
                && lifts(amount, to.amount, self.sinks.needs);
        }
        // (On its own level, into where there's more, so that they end up
        // in one place.)
        to.heavy
            && to.amount < FULL_FLUID
            && (to.pos.y < from.pos.y
                || (to.pos.y == from.pos.y && to.afloat && Self::rank(to) > Self::rank(from)))
    }

    /// The nearest part that `amount` in `from` would go to, but those in
    /// `busy`, through the region no higher than `from`; and every part
    /// looked at. `seen` is who looked at each part last.
    fn way(
        &self,
        from: usize,
        amount: u16,
        busy: &[bool],
        seen: &mut [usize],
    ) -> (Option<usize>, Vec<usize>) {
        let level = self.parts[from].pos.y;
        seen[from] = from;
        let mut queue = vec![from];
        let mut next = 0;
        while next < queue.len() {
            let around = self.around[queue[next]];
            next += 1;
            for there in around.into_iter().flatten() {
                if self.parts[there].pos.y > level || seen[there] == from {
                    continue;
                }
                seen[there] = from;
                queue.push(there);
                if !busy[there] && self.wants(&self.parts[from], amount, &self.parts[there]) {
                    return (Some(there), queue);
                }
            }
        }
        (None, queue)
    }

    /// What moves this step, no cell of it twice, and how many parts were
    /// looked at for it.
    fn moves(&self) -> (Vec<Move>, usize) {
        let count = self.parts.len();
        let mut movers: Vec<usize> = (0..count)
            .filter(|&i| self.waits(&self.parts[i]) || self.spreads(i) || self.covered(i))
            .collect();
        // Highest first, and on a level those that others gather in last.
        movers.sort_unstable_by_key(|&i| {
            let part = &self.parts[i];
            (Reverse(part.pos.y), Self::rank(part))
        });
        let most = movers.len().div_ceil(4).min(MOST_MOVES);
        let mut search = Tried {
            busy: vec![false; count],
            seen: vec![usize::MAX; count],
            stuck: std::array::from_fn(|_| vec![false; count]),
            settles: vec![false; count],
            full: None,
            looked: 0,
        };
        let mut moves = Vec::new();
        for from in movers {
            if moves.len() == most {
                break;
            }
            if search.busy[from] {
                continue;
            }
            let found = if self.waits(&self.parts[from]) {
                self.gather(from, &mut search)
            } else {
                let spread = self.spreads(from).then(|| self.spread(from, &mut search));
                (spread.flatten()).or_else(|| self.settle(from, &mut search))
            };
            let Some(step) = found else {
                continue;
            };
            match &step {
                Move::Gather { from, to } => {
                    (search.busy[*from], search.busy[*to]) = (true, true);
                }
                Move::Spread { to, load, rise, .. } => {
                    (search.busy[from], search.busy[*to]) = (true, true);
                    for &(part, _) in load.iter().chain(rise) {
                        search.busy[part] = true;
                    }
                }
                Move::Settle { into, down, .. } => {
                    search.busy[from] = true;
                    for &(part, _) in into.iter().chain(down) {
                        search.busy[part] = true;
                    }
                }
            }
            moves.push(step);
        }
        (moves, search.looked)
    }

    /// Where what waits in `from` gathers.
    fn gather(&self, from: usize, search: &mut Tried) -> Option<Move> {
        let to = self.go(from, self.parts[from].amount, WAITS, search)?;
        Some(Move::Gather { from, to })
    }

    /// Where what's in `from` spreads, and with what else.
    fn spread(&self, from: usize, search: &mut Tried) -> Option<Move> {
        let head = self.head(from);
        if search.stuck[SPREADS][from] || search.full.is_some_and(|full| full >= head) {
            return None;
        }
        let (load, level) = self.load(from, &search.busy);
        search.looked += level.len();
        let amount = load.iter().map(|&(_, amount)| amount).sum();
        let to = self.go(from, amount, SPREADS, search);
        if to.is_none() && amount < self.sinks.needs {
            // (All there is on the level, and too light for some.)
            for part in level {
                search.stuck[SPREADS][part] = true;
            }
        }
        let to = to?;
        let (rise, looked) = self.rise(to, head, &search.busy);
        search.looked += looked;
        if rise.is_none() {
            search.full = search.full.max(Some(head));
        }
        let rise = rise?;
        Some(Move::Spread {
            from,
            to,
            load,
            rise,
        })
    }

    /// The height of the top of the denser fluid that stands on `i`.
    fn head(&self, i: usize) -> i32 {
        let up = AROUND.iter().position(|&offset| offset == IVec3::Y);
        let over = |&i: &usize| up.and_then(|up| self.around[i][up]);
        let column = std::iter::successors(Some(i), |i| over(i).filter(|&i| self.parts[i].heavy));
        column.last().map_or(0, |i| self.parts[i].pos.y)
    }

    /// Where the lighter fluid in `to` rises, how much where, as some of the
    /// denser from under `head` takes its place: the nearest room lower than
    /// that, a little in each. Only what has none goes up into where the denser
    /// was, or a pond that drains would lift a pool under it up into itself.
    /// `None` if others have taken that room this step. And how many parts were
    /// looked at. (Not up what falls: it would end on the pond.)
    fn rise(&self, to: usize, head: i32, busy: &[bool]) -> (Option<Vec<(usize, u16)>>, usize) {
        if self.room.is_none_or(|room| room >= head) {
            return (Some(Vec::new()), 0);
        }
        let left = self.parts[to].amount;
        let (mut queue, mut seen) = (vec![to], HashSet::from([to]));
        let (mut found, mut room, mut taken, mut next) = (Vec::new(), 0, false, 0);
        while next < queue.len() && (room < u32::from(left) || found.len() < RISES) {
            let at = queue[next];
            next += 1;
            let part = &self.parts[at];
            if let Some((more, _)) = part.rises.filter(|&(_, high)| at != to && high < head) {
                if busy[at] {
                    taken = true;
                } else {
                    room += u32::from(more);
                    found.push((more, at));
                }
            }
            for there in self.around[at].into_iter().flatten() {
                let part = &self.parts[there];
                let falls = part.heavy && part.falling;
                if !falls && part.pos.y < head && seen.insert(there) {
                    queue.push(there);
                }
            }
        }
        if taken && room < u32::from(left) {
            return (None, queue.len());
        }
        // Alike in each, those with little room first.
        found.sort_unstable();
        let among = found.len();
        let rise = shares(left, found.into_iter(), among);
        (Some(rise), queue.len())
    }

    /// Where what's in `from` goes on its level, for the lighter fluid over
    /// it to come down.
    fn settle(&self, from: usize, search: &mut Tried) -> Option<Move> {
        if !self.covered(from) || search.stuck[SETTLES][from] {
            return None;
        }
        if !search.settles[from] {
            let (settles, level, looked) = self.settles(from);
            search.looked += looked;
            for part in level {
                search.settles[part] = settles;
                search.stuck[SETTLES][part] |= !settles;
            }
            if !settles {
                return None;
            }
        }
        let (into, level) = self.beside(from, &search.busy);
        search.looked += level.len();
        if into.is_none() {
            // (None of them can empty unless there's a block of room on the
            // level in all.)
            for part in level {
                search.stuck[SETTLES][part] = true;
            }
        }
        let into = into?;
        let (down, looked) = self.down(from, &search.busy);
        search.looked += looked;
        (!down.is_empty()).then_some(Move::Settle { from, into, down })
    }

    /// The nearest part that `amount` in `from` would go to, if it isn't
    /// `stuck` as those of its `kind` are.
    fn go(&self, from: usize, amount: u16, kind: usize, search: &mut Tried) -> Option<usize> {
        if search.stuck[kind][from] {
            return None;
        }
        let (to, through) = self.way(from, amount, &search.busy, &mut search.seen);
        search.looked += through.len();
        if to.is_none() && (kind == WAITS || amount >= self.sinks.needs) {
            for part in through {
                search.stuck[kind][part] = true;
            }
        }
        to
    }

    /// What the cells of `step` hold once it's made.
    fn moved(&self, step: &Move, heavy: BlockState, light: BlockState) -> Vec<(IVec3, Cell)> {
        let left = |&(part, taken): &(usize, u16)| {
            let part = self.parts[part];
            let kind = if part.heavy { heavy } else { light };
            (part.pos, fill(kind, part.amount - taken, FULL_FLUID))
        };
        let holds = |part: usize, kind, amount| {
            (self.parts[part].pos, Cell::Fluid(kind, amount, FULL_FLUID))
        };
        match step {
            &Move::Gather { from, to } => {
                let there = self.parts[to].amount;
                let given = self.parts[from].amount.min(FULL_FLUID - there);
                vec![left(&(from, given)), holds(to, heavy, there + given)]
            }
            Move::Spread {
                from,
                to,
                load,
                rise,
            } => {
                let amount = load.iter().map(|&(_, amount)| amount).sum();
                let risen: u16 = rise.iter().map(|&(_, amount)| amount).sum();
                let up = fill(light, self.parts[*to].amount - risen, FULL_FLUID);
                let mut writes = vec![holds(*to, heavy, amount), (self.parts[*from].pos, up)];
                for &(part, given) in rise {
                    let Part { pos, amount, .. } = self.parts[part];
                    writes.push(match amount {
                        FULL_FLUID => (pos + IVec3::Y, Cell::Fluid(light, given, FULL_FLUID)),
                        _ => holds(part, light, amount + given),
                    });
                }
                // (The first of them is `from`.)
                writes.extend(load.iter().skip(1).map(left));
                writes
            }
            Move::Settle { from, into, down } => {
                let amount = down.iter().map(|&(_, amount)| amount).sum();
                let mut writes = vec![holds(*from, light, amount)];
                writes.extend(down.iter().map(left));
                writes.extend(
                    into.iter()
                        .map(|&(part, given)| holds(part, heavy, self.parts[part].amount + given)),
                );
                writes
            }
        }
    }
}

/// What a [`Region`] has found so far of what moves in it.
struct Tried {
    /// The parts something moves from or to.
    busy: Vec<bool>,
    /// Who looked at each part last.
    seen: Vec<usize>,
    /// Where one that waits, spreads or settles ([`WAITS`] and so on) found
    /// nowhere to go. The ones after it, if it looked at them, would look
    /// through some of the same cells for some of the same places, so they
    /// don't: with one place to go, a whole lake would look for it otherwise.
    stuck: [Vec<bool>; 3],
    /// The parts on levels that settle ([`Region::settles`]).
    settles: Vec<bool>,
    /// The highest head (see [`Region::head`]) of one that spreads for which
    /// others had taken the room for the lighter to rise to: those under it
    /// would look through it all again.
    full: Option<i32>,
    /// How many parts were looked at.
    looked: usize,
}

const WAITS: usize = 0;
const SPREADS: usize = 1;
const SETTLES: usize = 2;

/// Which of `parts`, each with those `around` it, are on a level the denser
/// fluid is running out from (see [`Region::runs`]).
fn running_out(parts: &[Part], around: &[[Option<usize>; 6]]) -> Vec<bool> {
    let running = |i: &usize| parts[*i].spills || (parts[*i].heavy && parts[*i].falling);
    let mut queue: Vec<usize> = (0..parts.len()).filter(running).collect();
    let mut runs = vec![false; parts.len()];
    while let Some(at) = queue.pop() {
        if std::mem::replace(&mut runs[at], true) {
            continue;
        }
        for (there, offset) in around[at].into_iter().zip(AROUND) {
            queue.extend(there.filter(|&i| offset.y == 0 && !runs[i]));
        }
    }
    runs
}

/// The pairs of fluids, denser first, that the fluid at `pos` settles in
/// layers with, of those beside and under it.
fn pairs_at(cells: &impl CellView, pos: IVec3) -> Vec<Pair> {
    let Some(Cell::Fluid(kind, _, FULL_FLUID)) = cells.cell(pos) else {
        return Vec::new();
    };
    let mut pairs = Vec::new();
    for offset in SIDES.into_iter().chain([IVec3::NEG_Y]) {
        if let Some(Cell::Fluid(other, _, FULL_FLUID)) = cells.cell(pos + offset)
            && let Some(pair) = ordered(cells, kind, other)
            && !pairs.contains(&pair)
        {
            pairs.push(pair);
        }
    }
    pairs
}

/// Whether anything would sink, gather, spread or settle where the fluid at
/// `pos` touches another. `looked` keeps what was found, for the next cells
/// asked about while the world is as it is.
pub fn would_settle(
    cells: &impl CellView,
    pos: IVec3,
    most: usize,
    looked: &mut HashMap<(BlockState, BlockState, IVec3), bool>,
) -> bool {
    if sink(cells, pos, |_, _, _| Vec::new()).is_some() {
        return true;
    }
    pairs_at(cells, pos).into_iter().any(|pair| {
        let (heavy, light, _) = pair;
        if let Some(&settles) = looked.get(&(heavy, light, pos)) {
            return settles;
        }
        let region = Region::find(cells, pair, pos, most);
        let settles = !region.moves().0.is_empty();
        looked.extend((region.near(most)).map(|part| ((heavy, light, part.pos), settles)));
        settles
    })
}

/// Makes the moves (see the module docs) of the fluids that touch at each
/// of `touching`, those `ours` says are this step's, pushing the cells they
/// change onto `changed`. Looks through at most about two regions of `most`
/// cells, around those noted first (the round each was, by `now`), and
/// leaves in `touching` where it didn't get to. Returns how many cells it
/// looked at.
pub fn settle(
    cells: &mut impl Cells,
    touching: &mut HashMap<IVec3, u32>,
    now: u32,
    ours: impl Fn(BlockState, BlockState) -> bool,
    most: usize,
    changed: &mut Vec<IVec3>,
) -> usize {
    let mut starts: Vec<(IVec3, u32)> = touching.drain().collect();
    starts.sort_unstable_by_key(|(pos, _)| (pos.y, pos.x, pos.z));
    let mut looks = sink_columns(cells, starts.iter().map(|&(pos, _)| pos), &ours, changed);
    // (Each gets its turn, however many are noted anew every step.)
    starts.sort_by_key(|&(_, noted)| Reverse(now.wrapping_sub(noted)));
    let mut looked: HashSet<(BlockState, BlockState, IVec3)> = HashSet::new();
    let mut left = 2 * most;
    for (pos, noted) in starts {
        for pair in pairs_at(cells, pos) {
            let (heavy, light, _) = pair;
            if !ours(heavy, light) || looked.contains(&(heavy, light, pos)) {
                continue;
            }
            if left == 0 {
                touching.insert(pos, noted);
                break;
            }
            let counted = Counted::new(&*cells);
            let region = Region::find(&counted, pair, pos, most);
            looks += counted.looked.get();
            left = left.saturating_sub(region.parts.len());
            looked.extend(region.near(most).map(|part| (heavy, light, part.pos)));
            let (moves, looked_at) = region.moves();
            looks += looked_at;
            for step in moves {
                write(cells, region.moved(&step, heavy, light), changed);
            }
        }
    }
    looks
}

/// Sinks what's afloat at each of `starts` that's `ours`, bottom up, a
/// column of it at once, each cell of it a cell: what it sinks through goes
/// up past all of it, if there's no way out beside. Returns how many cells
/// it looked at, about.
fn sink_columns(
    cells: &mut impl Cells,
    starts: impl IntoIterator<Item = IVec3>,
    ours: impl Fn(BlockState, BlockState) -> bool,
    changed: &mut Vec<IVec3>,
) -> usize {
    let mut sunk: HashSet<IVec3> = HashSet::new();
    let mut looks = 0;
    let mut vain = HashMap::new();
    for start in starts {
        for pos in (0..COLUMN).map(|up| start + IVec3::Y * up) {
            let (Some(heavy), Some(light)) = (kind_at(cells, pos), kind_at(cells, pos - IVec3::Y))
            else {
                break;
            };
            if !ours(heavy, light) || !sunk.insert(pos) {
                break;
            }
            let counted = Counted::new(&*cells);
            let writes = sink(&counted, pos, |kinds, left, taken| {
                let head = (1..COLUMN).map(|up| pos + IVec3::Y * up);
                let over = head.take_while(|&at| kind_at(&counted, at) == Some(heavy));
                let from = (pos - IVec3::Y, pos.y + over.count() as i32);
                lower(&counted, from, kinds, left, taken, &mut vain)
            });
            looks += counted.looked.get();
            let Some(writes) = writes else {
                break;
            };
            write(cells, writes, changed);
        }
    }
    looks
}

/// Makes `writes`, pushing where onto `changed`.
fn write(
    cells: &mut impl Cells,
    writes: impl IntoIterator<Item = (IVec3, Cell)>,
    changed: &mut Vec<IVec3>,
) {
    for (at, cell) in writes {
        cells.set(at, cell);
        changed.push(at);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        LOOKS_PER_VISIT, Plan, Simulation, might_move, push_aside,
        tests::{Grid, LAVA, LAVA_WATER, LIFTS, OIL, WATER, fluids, pour, settle},
    };
    use super::*;

    /// Air, where water sinks through oil.
    fn grid(min: IVec3, max: IVec3) -> Grid {
        let mut grid = Grid {
            sinks: vec![(WATER, OIL)],
            ..default()
        };
        grid.open(min, max);
        grid
    }

    fn water_and_oil(grid: &Grid) -> Pair {
        ordered(grid, OIL, WATER).expect("water sinks through oil")
    }

    /// Fills the box from `min` to `max`, both included, with `kind`.
    fn full(grid: &mut Grid, min: IVec3, max: IVec3, kind: BlockState) {
        for x in min.x..=max.x {
            for y in min.y..=max.y {
                for z in min.z..=max.z {
                    let cell = Cell::Fluid(kind, FULL_FLUID, FULL_FLUID);
                    grid.cells.insert(IVec3::new(x, y, z), cell);
                }
            }
        }
    }

    /// A column up from y 0 as a letter a cell: `W` and `O` full of water
    /// and oil, `w` and `o` part full, `.` air.
    fn column(grid: &Grid, x: i32, z: i32, height: i32) -> String {
        (0..height)
            .map(|y| match grid.cell(IVec3::new(x, y, z)) {
                Some(Cell::Fluid(WATER, FULL_FLUID, _)) => 'W',
                Some(Cell::Fluid(WATER, ..)) => 'w',
                Some(Cell::Fluid(OIL, FULL_FLUID, _)) => 'O',
                Some(Cell::Fluid(OIL, ..)) => 'o',
                Some(Cell::Open(_)) => '.',
                _ => '#',
            })
            .collect()
    }

    /// How much of `kind` is at each height, from 0 up.
    fn by_height(grid: &Grid, kind: BlockState, height: i32) -> Vec<u64> {
        let mut found = vec![0; height as usize];
        for (pos, cell) in &grid.cells {
            if let Cell::Fluid(k, amount, _) = cell
                && *k == kind
            {
                found[pos.y as usize] += u64::from(*amount);
            }
        }
        found
    }

    /// The water that lies on oil.
    fn on_oil(grid: &Grid) -> u64 {
        (grid.cells.iter())
            .filter(|(pos, cell)| {
                matches!(cell, Cell::Fluid(WATER, ..))
                    && matches!(grid.cell(**pos - IVec3::Y), Some(Cell::Fluid(OIL, ..)))
            })
            .map(|(pos, _)| u64::from(grid.amount(*pos)))
            .sum()
    }

    /// The letters of [`column`], from y 0 up, as cells at `x`.
    fn set_column(grid: &mut Grid, x: i32, cells: &str) {
        for (y, letter) in cells.chars().enumerate() {
            let cell = match letter {
                'W' => Cell::Fluid(WATER, FULL_FLUID, FULL_FLUID),
                'O' => Cell::Fluid(OIL, FULL_FLUID, FULL_FLUID),
                '.' => Cell::OPEN,
                _ => Cell::Closed,
            };
            grid.cells.insert(IVec3::new(x, y as i32, 0), cell);
        }
    }

    /// Nothing would move if it were all woken.
    fn still(grid: &Grid) {
        for (&pos, cell) in &grid.cells {
            if let Cell::Fluid(kind, ..) = *cell {
                let mut plan = Plan::default();
                let moves = might_move(grid, fluids(kind).unwrap(), pos, &mut plan);
                assert!(!moves, "{kind:?} at {pos} would move");
            }
        }
    }

    /// Three blocks of water down a shaft of oil four deep end up under it,
    /// poured one after another or all at once.
    #[test]
    fn water_sinks_to_the_bottom_of_a_shaft_of_oil() {
        for at_once in [false, true] {
            let mut grid = grid(IVec3::ZERO, IVec3::Y * 9);
            full(&mut grid, IVec3::ZERO, IVec3::Y * 3, OIL);
            let mut sim = Simulation::default();
            for i in 0..3 {
                let y = if at_once { 7 + i } else { 9 };
                pour(&mut grid, &mut sim, IVec3::Y * y, WATER, FULL_FLUID);
                if !at_once {
                    settle(&mut grid, &mut sim, 4000);
                }
            }
            settle(&mut grid, &mut sim, 4000);
            assert_eq!(column(&grid, 0, 0, 8), "WWWOOOO.");
            still(&grid);
        }
    }

    /// Twenty blocks of water poured in one place into a pool of oil 7 by
    /// 7 and three deep lie flat on its floor, and the oil on them.
    #[test]
    fn water_poured_into_a_pool_of_oil_spreads_over_its_floor() {
        for pause in [4000, 3, 1] {
            let mut grid = grid(IVec3::ZERO, IVec3::new(6, 12, 6));
            full(&mut grid, IVec3::ZERO, IVec3::new(6, 2, 6), OIL);
            let mut sim = Simulation::default();
            let mut poured = 0;
            for _ in 0..4000 {
                if poured == 20 {
                    break;
                }
                let spout = IVec3::new(3, 11, 3);
                if grid.cell(spout) == Some(Cell::OPEN) {
                    pour(&mut grid, &mut sim, spout, WATER, FULL_FLUID);
                    poured += 1;
                }
                for _ in 0..pause {
                    sim.tick(&mut grid, fluids, 0.05, usize::MAX);
                }
            }
            assert_eq!(poured, 20, "the spout jammed");
            settle(&mut grid, &mut sim, 8000);
            let water = by_height(&grid, WATER, 13);
            assert_eq!(water[0], 20 * u64::from(FULL_FLUID), "{water:?}");
            assert_eq!(on_oil(&grid), 0);
            still(&grid);
        }
    }

    /// Water poured without a break into a deep pool, more than a layer of
    /// it, while it's sinking: the oil never goes up the stream, but a cell
    /// over its surface at most, and ends on top.
    #[test]
    fn a_stream_of_water_lifts_no_oil_up_itself() {
        // Full cells, or a tenth of a block at a time.
        for amount in [FULL_FLUID, FULL_FLUID / 10] {
            let mut grid = grid(IVec3::ZERO, IVec3::new(8, 14, 8));
            full(&mut grid, IVec3::ZERO, IVec3::new(8, 3, 8), OIL);
            let mut sim = Simulation::default();
            let mut left = 100 * u32::from(FULL_FLUID);
            let mut highest = 0;
            for _ in 0..20_000 {
                if left == 0 {
                    break;
                }
                let spout = IVec3::new(4, 13, 4);
                if grid.cell(spout) == Some(Cell::OPEN) {
                    pour(&mut grid, &mut sim, spout, WATER, amount);
                    left -= u32::from(amount);
                }
                sim.tick(&mut grid, fluids, 0.05, usize::MAX);
                let oil = by_height(&grid, OIL, 15);
                highest = highest.max(oil.iter().rposition(|&oil| oil > 0).unwrap());
            }
            assert_eq!(left, 0, "the spout jammed");
            settle(&mut grid, &mut sim, 8000);
            still(&grid);
            // (100 blocks raise the pool of 81 columns a bit over a block.)
            assert!(highest <= 7, "oil went up to {highest}");
            assert!(on_oil(&grid) < u64::from(FULL_FLUID), "{}", on_oil(&grid));
            let water = by_height(&grid, WATER, 15);
            assert_eq!(water[0], 81 * u64::from(FULL_FLUID), "{water:?}");
        }
    }

    /// Oil poured on water, or let up from under it, floats.
    #[test]
    fn oil_floats_on_water() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(4, 6, 4));
        full(&mut grid, IVec3::ZERO, IVec3::new(4, 1, 4), WATER);
        // A block of oil on the bed, and one poured on top.
        full(&mut grid, IVec3::new(2, 0, 2), IVec3::new(2, 0, 2), OIL);
        let mut sim = Simulation::default();
        sim.wake_around(&grid, IVec3::new(2, 0, 2));
        pour(&mut grid, &mut sim, IVec3::new(1, 5, 1), OIL, FULL_FLUID);
        settle(&mut grid, &mut sim, 4000);
        let oil = by_height(&grid, OIL, 7);
        assert_eq!(oil[0], 0, "{oil:?}");
        for (&pos, cell) in &grid.cells {
            let above = grid.cell(pos + IVec3::Y);
            assert!(
                !(matches!(cell, Cell::Fluid(OIL, ..))
                    && matches!(above, Some(Cell::Fluid(WATER, FULL_FLUID, _)))),
                "water on oil at {pos}"
            );
        }
        still(&grid);
    }

    /// Films of water on oil, each too little to sink, gather, and sink
    /// once there's a block.
    #[test]
    fn films_on_oil_gather_and_sink() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(5, 4, 5));
        full(&mut grid, IVec3::ZERO, IVec3::new(5, 1, 5), OIL);
        let mut sim = Simulation::default();
        for x in 0..6 {
            for z in 0..6 {
                pour(&mut grid, &mut sim, IVec3::new(x, 2, z), WATER, 40);
            }
        }
        settle(&mut grid, &mut sim, 4000);
        // 1440 of it: a block on the floor, and the rest in one cell.
        assert_eq!(by_height(&grid, WATER, 5), [1000, 0, 440, 0, 0]);
        assert_eq!(on_oil(&grid), 440);
        let cells = (grid.cells.values()).filter(|cell| matches!(cell, Cell::Fluid(WATER, ..)));
        assert_eq!(cells.count(), 2);
        still(&grid);
    }

    /// Water behind a wall runs under the oil beside it once the wall's
    /// gone, and the oil over it.
    #[test]
    fn water_and_oil_side_by_side_turn_over() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(8, 4, 3));
        full(&mut grid, IVec3::ZERO, IVec3::new(3, 2, 3), WATER);
        full(&mut grid, IVec3::new(5, 0, 0), IVec3::new(8, 2, 3), OIL);
        for y in 0..5 {
            for z in 0..4 {
                grid.cells.insert(IVec3::new(4, y, z), Cell::Closed);
            }
        }
        still(&grid);
        let mut sim = Simulation::default();
        for y in 0..5 {
            for z in 0..4 {
                grid.cells.insert(IVec3::new(4, y, z), Cell::OPEN);
                sim.wake_around(&grid, IVec3::new(4, y, z));
            }
        }
        settle(&mut grid, &mut sim, 8000);
        // 48 blocks of water over 36 columns: the floor's all water.
        let water = by_height(&grid, WATER, 5);
        assert_eq!(water[0], 36 * u64::from(FULL_FLUID), "{water:?}");
        assert!(on_oil(&grid) < u64::from(FULL_FLUID));
        still(&grid);
    }

    /// Through one block out of the wall between them, water and oil turn
    /// over too, though the water's top layer is never quite full: what's
    /// left on top is less than a block.
    #[test]
    fn pools_turn_over_through_a_hole() {
        // (Below a hole at the top, the water stays: a layer of 28 blocks.)
        for (water, oil, holes, left) in [
            (2, 2, 0..1, 0),
            (4, 4, 0..1, 0),
            (4, 4, 0..5, 0),
            (4, 4, 3..4, 28_000),
        ] {
            let mut grid = grid(IVec3::ZERO, IVec3::new(8, 5, 6));
            full(&mut grid, IVec3::ZERO, IVec3::new(3, water - 1, 6), WATER);
            full(
                &mut grid,
                IVec3::new(5, 0, 0),
                IVec3::new(8, oil - 1, 6),
                OIL,
            );
            for y in 0..6 {
                for z in 0..7 {
                    grid.cells.insert(IVec3::new(4, y, z), Cell::Closed);
                }
            }
            let mut sim = Simulation::default();
            for y in holes.clone() {
                let hole = IVec3::new(4, y, 3);
                grid.cells.insert(hole, Cell::OPEN);
                sim.wake_around(&grid, hole);
            }
            settle(&mut grid, &mut sim, 20_000);
            still(&grid);
            let case = format!("{water} of water, {oil} of oil, open at {holes:?}");
            assert_eq!(grid.total(WATER), 28 * water as u64 * 1000, "{case}");
            assert_eq!(grid.total(OIL), 28 * oil as u64 * 1000, "{case}");
            let water = by_height(&grid, WATER, 6);
            let oil = by_height(&grid, OIL, 6);
            let over = water[2..].iter().sum::<u64>();
            assert!(over < 1000 + left, "{case}: {water:?}");
            assert!(oil[0] <= 1000, "{case}: {oil:?}");
        }
    }

    /// Water too little to fill its level under oil draws together there, and
    /// the oil comes down beside it: over a film left on the floor, or a
    /// layer that isn't full.
    #[test]
    fn oil_comes_down_beside_what_does_not_fill_its_level() {
        for (amount, floor) in [(2, 1), (600, 22), (999, 36)] {
            let mut grid = grid(IVec3::ZERO, IVec3::new(5, 4, 5));
            for x in 0..6 {
                for z in 0..6 {
                    let part = Cell::Fluid(WATER, amount, FULL_FLUID);
                    grid.cells.insert(IVec3::new(x, 0, z), part);
                }
            }
            full(&mut grid, IVec3::Y, IVec3::new(5, 2, 5), OIL);
            let mut sim = Simulation::default();
            sim.wake_around(&grid, IVec3::Y);
            settle(&mut grid, &mut sim, 4000);
            still(&grid);
            let oil = by_height(&grid, OIL, 5);
            assert_eq!(grid.total(WATER), 36 * u64::from(amount));
            assert_eq!(oil.iter().sum::<u64>(), 72_000);
            assert_eq!(oil[0], (36 - floor) * 1000, "{amount} in each: {oil:?}");
        }
    }

    /// While water runs out from under oil, the oil doesn't come down in its
    /// way and shut some of it in.
    #[test]
    fn oil_does_not_shut_in_water_that_drains() {
        let mut grid = grid(IVec3::new(0, 1, 0), IVec3::new(5, 3, 5));
        full(&mut grid, IVec3::Y, IVec3::new(5, 1, 5), WATER);
        full(&mut grid, IVec3::Y * 2, IVec3::new(5, 2, 5), OIL);
        // A doorway in the wall, and wide flat ground past it.
        grid.open(IVec3::new(6, 1, 0), IVec3::new(6, 1, 5));
        grid.open(IVec3::new(7, 1, -12), IVec3::new(30, 2, 17));
        let mut sim = Simulation::default();
        for z in 0..6 {
            sim.wake_around(&grid, IVec3::new(6, 1, z));
        }
        settle(&mut grid, &mut sim, 8000);
        still(&grid);
        // (No more than a film in each.)
        for (pos, cell) in &grid.cells {
            assert!(
                pos.y < 1 || !matches!(cell, Cell::Fluid(WATER, 250.., _)),
                "{cell:?} is shut in at {pos}"
            );
        }
    }

    /// A layered pool runs out of a doorway over a drop, the water first and
    /// the oil after it, and doesn't hang over what the water leaves. Onto
    /// flat ground, or through a passage, the water does.
    #[test]
    fn a_layered_pool_runs_out_of_a_doorway() {
        for (oil, wide, long, down) in [
            (1, 1, 1, -8),
            (1, 4, 1, -8),
            (2, 1, 2, -8),
            (3, 1, 1, 1),
            (1, 1, 1, 0),
            (3, 1, 1, 0),
        ] {
            let mut grid = grid(IVec3::Y, IVec3::new(3, 6, 3));
            full(&mut grid, IVec3::Y, IVec3::new(3, 1, 3), WATER);
            full(&mut grid, IVec3::Y * 2, IVec3::new(3, 1 + oil, 3), OIL);
            grid.open(IVec3::new(4, 1, 0), IVec3::new(3 + long, 1, wide - 1));
            grid.open(IVec3::new(4 + long, down, -8), IVec3::new(20, 2, 11));
            let mut sim = Simulation::default();
            for z in 0..wide {
                sim.wake_around(&grid, IVec3::new(4, 1, z));
            }
            settle(&mut grid, &mut sim, 20_000);
            still(&grid);
            let inside = |kind| -> u32 {
                (grid.cells.iter())
                    .filter(|(pos, _)| pos.x < 4)
                    .filter_map(|(_, cell)| match *cell {
                        Cell::Fluid(k, amount, _) if k == kind => Some(u32::from(amount)),
                        _ => None,
                    })
                    .sum()
            };
            // Nor does any stand in the oil that's left.
            let stands = (grid.cells.iter())
                .find(|(pos, cell)| pos.x < 4 && matches!(cell, Cell::Fluid(WATER, 500.., _)));
            assert!(down != 0 || stands.is_none(), "{oil}: {stands:?}");
            let most = if down < 0 { 250 } else { 1500 };
            assert!(inside(WATER) < most, "{oil}, {long}: {}", inside(WATER));
            if down < 0 && long == 1 {
                assert!(inside(OIL) < 1000, "{wide}: {}", inside(OIL));
            }
        }
    }

    /// Nor does oil stay behind in lumps, stopped partway down by the last of
    /// the water, once that has drawn together under it.
    #[test]
    fn oil_over_the_last_of_the_water_all_runs_out() {
        for (water, wide) in [(400, 3), (800, 3)] {
            let mut grid = grid(IVec3::ZERO, IVec3::new(4, 3, wide - 1));
            full(&mut grid, IVec3::ZERO, IVec3::new(4, 0, wide - 1), WATER);
            for (x, z) in (0..5).flat_map(|x| (0..wide).map(move |z| (x, z))) {
                for (y, kind, amount) in [(1, WATER, water), (2, OIL, 800)] {
                    let part = Cell::Fluid(kind, amount, FULL_FLUID);
                    grid.cells.insert(IVec3::new(x, y, z), part);
                }
            }
            let doorway = IVec3::new(5, 1, wide / 2);
            grid.open(doorway, doorway + IVec3::Y * 2);
            grid.open(IVec3::new(6, -4, 0), IVec3::new(13, 3, wide - 1));
            let mut sim = Simulation::default();
            sim.wake_around(&grid, doorway);
            // (In the game's steps: at longer ones, it all comes down at once.)
            for _ in 0..12_000 {
                sim.tick(&mut grid, fluids, 1.0 / 60.0, usize::MAX);
            }
            still(&grid);
            let left: u32 = (grid.cells.iter())
                .filter_map(|(pos, cell)| match *cell {
                    Cell::Fluid(OIL, amount, _) if pos.x < 5 => Some(u32::from(amount)),
                    _ => None,
                })
                .sum();
            assert!(left < 500, "{water} of water: {left} of oil left");
        }
    }

    /// Over a slab in the doorway, the water runs out until it's down to the
    /// slab, as it would with no oil on it, and most of the oil after it.
    #[test]
    fn a_layered_pool_runs_out_over_a_slab() {
        for (wide, long, room) in [(2, 1, 500), (1, 1, 750), (1, 6, 500), (2, 3, 500)] {
            let left = |layered: bool| {
                let mut grid = grid(IVec3::Y, IVec3::new(5, 6, 5));
                if !layered {
                    grid.sinks.clear();
                }
                full(&mut grid, IVec3::Y, IVec3::new(5, 1, 5), WATER);
                full(&mut grid, IVec3::Y * 2, IVec3::new(5, 3, 5), OIL);
                for (x, z) in (0..long).flat_map(|x| (0..wide).map(move |z| (x, z))) {
                    (grid.cells).insert(IVec3::new(6 + x, 1, z), Cell::Open(room));
                }
                grid.open(IVec3::new(6 + long, -8, -8), IVec3::new(24, 2, 13));
                let mut sim = Simulation::default();
                for z in 0..wide {
                    sim.wake_around(&grid, IVec3::new(6, 1, z));
                }
                settle(&mut grid, &mut sim, 20_000);
                still(&grid);
                let inside = |kind| -> u32 {
                    (grid.cells.iter())
                        .filter(|(pos, _)| pos.x < 6)
                        .filter_map(|(_, cell)| match *cell {
                            Cell::Fluid(k, amount, _) if k == kind => Some(u32::from(amount)),
                            _ => None,
                        })
                        .sum()
                };
                (inside(WATER), inside(OIL))
            };
            let ((bare, _), (water, oil)) = (left(false), left(true));
            let what = format!("{wide} wide, {long} long, {room} of room");
            assert!(water <= bare + 1000, "{what}: {water} left, not {bare}");
            // (A film of water in a longer passage keeps the oil in.)
            assert!(long > 1 || oil < 36_000, "{what}: {oil} of oil left");
        }
    }

    /// Water that falls away through holes in the floor leaves none shut in
    /// under the oil.
    #[test]
    fn oil_does_not_shut_in_water_that_falls_away() {
        let mut grid = grid(IVec3::Y, IVec3::new(5, 5, 5));
        full(&mut grid, IVec3::Y, IVec3::new(5, 1, 5), WATER);
        full(&mut grid, IVec3::Y * 2, IVec3::new(5, 3, 5), OIL);
        grid.open(IVec3::new(2, -20, 3), IVec3::new(4, 0, 3));
        let mut sim = Simulation::default();
        for x in 2..5 {
            sim.wake_around(&grid, IVec3::new(x, 0, 3));
        }
        settle(&mut grid, &mut sim, 8000);
        still(&grid);
        let left: u32 = (grid.cells.iter())
            .filter_map(|(pos, cell)| match *cell {
                Cell::Fluid(WATER, amount, _) if pos.y == 1 => Some(u32::from(amount)),
                _ => None,
            })
            .sum();
        assert!(left < 250, "{left} is shut in");
    }

    /// Too little oil to fill the space on a pond's top level lies over it
    /// all: poured on a shallow pond, or as the pond drains from under it.
    #[test]
    fn a_slick_leaves_no_pits() {
        // How deep the pond is, the oil poured on each cell of it, and what's
        // drained from under each.
        for (water, oil, drained) in [
            (1100, 200, 0),
            (1100, 300, 0),
            (1700, 500, 0),
            (1700, 400, 0),
            (2000, 200, 700),
            (2000, 500, 800),
        ] {
            let mut grid = grid(IVec3::ZERO, IVec3::new(14, 7, 14));
            let columns = || (0..15).flat_map(|x| (0..15).map(move |z| IVec3::new(x, 0, z)));
            full(&mut grid, IVec3::ZERO, IVec3::new(14, 0, 14), WATER);
            for column in columns() {
                let top = Cell::Fluid(WATER, water - FULL_FLUID, FULL_FLUID);
                grid.cells.insert(column + IVec3::Y, top);
            }
            let mut sim = Simulation::default();
            for column in columns() {
                pour(&mut grid, &mut sim, column + IVec3::Y * 5, OIL, oil);
            }
            settle(&mut grid, &mut sim, 8000);
            let mut left: u32 = drained * 15 * 15;
            while left > 0 {
                let here = grid.amount(IVec3::ZERO);
                let gone = here.min(left.min(500) as u16);
                left -= u32::from(gone);
                grid.set(IVec3::ZERO, fill(WATER, here - gone, FULL_FLUID));
                sim.wake_around(&grid, IVec3::ZERO);
                for _ in 0..10 {
                    sim.tick(&mut grid, fluids, 0.05, usize::MAX);
                }
            }
            settle(&mut grid, &mut sim, 20_000);
            still(&grid);
            let top = |column: IVec3| {
                let up = (0..8).rfind(|&y| grid.amount(column + IVec3::Y * y) > 0);
                let up = up.unwrap();
                let at = column + IVec3::Y * up;
                assert!(matches!(grid.cell(at), Some(Cell::Fluid(OIL, ..))), "{at}");
                up * 1000 + i32::from(grid.amount(at))
            };
            let low = columns().map(top).min().unwrap();
            let high = columns().map(top).max().unwrap();
            assert!(
                high - low < 250,
                "{water}, {oil}, {drained}: {low} to {high}"
            );
        }
    }

    /// Oil that comes down as the water under it closes round where a block
    /// was dug out comes off the surface all around: no pits open in it.
    #[test]
    fn no_pits_open_as_oil_comes_down() {
        for (water, oil) in [(1, 1), (2, 1), (1, 3)] {
            let high = water + oil - 1;
            let mut grid = grid(IVec3::ZERO, IVec3::new(12, 5, 12));
            full(&mut grid, IVec3::ZERO, IVec3::new(12, high, 12), OIL);
            full(&mut grid, IVec3::ZERO, IVec3::new(12, water - 1, 12), WATER);
            grid.open(IVec3::new(4, 0, 4), IVec3::new(7, high, 6));
            let mut sim = Simulation::default();
            for (x, z) in (3..9).flat_map(|x| (3..8).map(move |z| (x, z))) {
                for y in 0..=high {
                    sim.wake(&grid, IVec3::new(x, y, z));
                }
            }
            let top = |grid: &Grid, column: IVec3| {
                (0..6)
                    .rfind(|&y| grid.amount(column + IVec3::Y * y) > 0)
                    .map_or(0, |y| {
                        y * 1000 + i32::from(grid.amount(column + IVec3::Y * y))
                    })
            };
            while sim.active() > 0 {
                sim.tick(&mut grid, fluids, 0.05, usize::MAX);
                for column in (0..13).flat_map(|x| (0..13).map(move |z| IVec3::new(x, 0, z))) {
                    let around = (SIDES.iter())
                        .map(|&side| column + side)
                        .filter(|beside| (0..13).contains(&beside.x) && (0..13).contains(&beside.z))
                        .map(|beside| top(&grid, beside));
                    let pit = around.min().unwrap() - top(&grid, column);
                    assert!(pit < 250, "{pit} deep at {column}, {water} of water");
                    // Nor any space inside it.
                    for y in 0..5 {
                        let cell = |y| grid.cell(column + IVec3::Y * y);
                        let gap = matches!(cell(y), Some(Cell::Fluid(OIL, 0..900, _)))
                            && matches!(cell(y + 1), Some(Cell::Fluid(OIL, ..)));
                        assert!(!gap, "a gap in the oil {y} up at {column}");
                    }
                }
            }
            still(&grid);
        }
    }

    /// A slick on a pond lies over all of it while the pond drains through a
    /// hole in its floor, and if that's plugged partway.
    #[test]
    fn a_slick_stays_whole_as_its_pond_drains() {
        for (deep, oil, plugged) in [(2, 300, 150), (2, 400, 300), (2, 250, 6000), (4, 400, 250)] {
            let mut grid = grid(IVec3::ZERO, IVec3::new(10, deep + 2, 10));
            full(&mut grid, IVec3::ZERO, IVec3::new(10, deep - 1, 10), WATER);
            for (x, z) in (0..11).flat_map(|x| (0..11).map(move |z| (x, z))) {
                let slick = Cell::Fluid(OIL, oil, FULL_FLUID);
                grid.cells.insert(IVec3::new(x, deep, z), slick);
            }
            let hole = IVec3::new(5, -1, 5);
            grid.open(hole - IVec3::Y * 6, hole);
            grid.open(IVec3::new(-10, -9, -10), IVec3::new(20, -7, 20));
            let mut sim = Simulation::default();
            sim.wake_around(&grid, hole);
            let mut ticks = 0;
            while sim.active() > 0 && ticks < 6000 {
                if ticks == plugged {
                    grid.cells.retain(|pos, _| pos.y >= 0);
                    sim.wake_around(&grid, hole);
                }
                sim.tick(&mut grid, fluids, 1.0 / 60.0, usize::MAX);
                ticks += 1;
                let bare = (0..11)
                    .flat_map(|x| (0..11).map(move |z| IVec3::new(x, 0, z)))
                    .find(|&column| {
                        let top = (0..=deep)
                            .rev()
                            .find_map(|y| kind_at(&grid, column + IVec3::Y * y));
                        top == Some(WATER)
                    });
                assert_eq!(bare, None, "{oil} of oil on {deep}, after {ticks}");
            }
            if plugged < 6000 {
                still(&grid);
            }
        }
    }

    /// Nor as it drains through a hole in its side, onto flat ground, so that
    /// none of it falls: the oil comes down only with a film to spare over the
    /// whole level.
    #[test]
    fn a_slick_stays_whole_as_its_pond_drains_sideways() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(9, 5, 9));
        full(&mut grid, IVec3::ZERO, IVec3::new(9, 2, 9), WATER);
        let columns = || (0..10).flat_map(|x| (0..10).map(move |z| IVec3::new(x, 0, z)));
        for column in columns() {
            let slick = Cell::Fluid(OIL, 300, FULL_FLUID);
            grid.cells.insert(column + IVec3::Y * 3, slick);
        }
        let hole = IVec3::new(10, 0, 5);
        grid.open(hole, hole);
        grid.open(IVec3::new(11, 0, -10), IVec3::new(40, 3, 25));
        let mut sim = Simulation::default();
        sim.wake_around(&grid, hole);
        for tick in 0..12_000 {
            sim.tick(&mut grid, fluids, 1.0 / 60.0, usize::MAX);
            let top = |column: IVec3| (0..5).rev().find_map(|y| kind_at(&grid, column.with_y(y)));
            let bare = columns().filter(|&column| top(column) == Some(WATER));
            assert_eq!(bare.count(), 0, "after {tick}");
        }
    }

    /// Nor does it open where a pump takes water from the bottom, so that none
    /// of it falls.
    #[test]
    fn a_slick_stays_whole_as_its_pond_is_pumped() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(13, 4, 13));
        full(&mut grid, IVec3::ZERO, IVec3::new(13, 1, 13), WATER);
        let columns = || (0..14).flat_map(|x| (0..14).map(move |z| IVec3::new(x, 0, z)));
        for column in columns() {
            let slick = Cell::Fluid(OIL, 300, FULL_FLUID);
            grid.cells.insert(column + IVec3::Y * 2, slick);
        }
        let pump = IVec3::new(7, 0, 7);
        let mut sim = Simulation::default();
        for tick in 0..2000 {
            if tick % 3 == 0
                && let Some(Cell::Fluid(WATER, amount, _)) = grid.cell(pump)
            {
                let left = Cell::Fluid(WATER, amount.saturating_sub(100).max(1), FULL_FLUID);
                grid.cells.insert(pump, left);
                sim.wake_around(&grid, pump);
            }
            sim.tick(&mut grid, fluids, 1.0 / 60.0, usize::MAX);
            let top = |column: IVec3| (0..5).rev().find_map(|y| kind_at(&grid, column.with_y(y)));
            let bare = columns().find(|&column| top(column) == Some(WATER));
            assert_eq!(bare, None, "after {tick}");
        }
    }

    /// Water that runs down steps into a pool of oil doesn't lift the oil up
    /// them, though the steps are wet from side to side.
    #[test]
    fn water_down_steps_lifts_no_oil_up_them() {
        for (pours, every) in [(8, 30), (20, 15)] {
            let mut grid = grid(IVec3::new(0, -3, 0), IVec3::new(9, 0, 5));
            full(&mut grid, IVec3::new(0, -3, 0), IVec3::new(9, 0, 5), OIL);
            grid.open(IVec3::Y, IVec3::new(20, 9, 5));
            for step in 1..5 {
                let floor = IVec3::new(-2 * step, step, 0);
                grid.open(floor, IVec3::new(floor.x + 1, 9, 5));
            }
            let mut sim = Simulation::default();
            for tick in 0..5000 {
                if tick % every == 0 && tick < pours * every {
                    pour(&mut grid, &mut sim, IVec3::new(-7, 5, 3), WATER, FULL_FLUID);
                }
                sim.tick(&mut grid, fluids, 1.0 / 60.0, usize::MAX);
                // (Onto the ground by the pool, pushed out of it.)
                let up = (grid.cells.iter())
                    .find(|(pos, cell)| pos.y > 1 && matches!(cell, Cell::Fluid(OIL, ..)));
                assert_eq!(up, None, "{pours} pours, tick {tick}");
            }
            assert_eq!(sim.active(), 0);
        }
    }

    /// What's on an edge still spills over it from a little higher than what's
    /// under the next cell, though that's no more than its dregs.
    #[test]
    fn a_thick_fluid_spills_until_its_level_with_whats_under_the_edge() {
        let ripple = fluids(LAVA).unwrap().ripple;
        for (higher, falls) in [(ripple, false), (ripple * 2, true)] {
            let mut grid = grid(IVec3::Y, IVec3::Y);
            grid.sinks = vec![(LAVA, OIL)];
            grid.open(IVec3::X, IVec3::new(1, 1, 0));
            full(&mut grid, IVec3::X, IVec3::X, LAVA);
            let under = Cell::Fluid(LAVA, FULL_FLUID - ripple / 2, FULL_FLUID);
            grid.cells.insert(IVec3::X, under);
            let on = Cell::Fluid(LAVA, higher - ripple / 2, FULL_FLUID);
            grid.cells.insert(IVec3::Y, on);
            let pair = ordered(&grid, OIL, LAVA).expect("lava sinks through oil");
            let region = Region::find(&grid, pair, IVec3::Y, REGION);
            assert_eq!(region.parts[0].spills, falls, "{higher} higher");
        }
    }

    /// What spills over an edge anywhere on its level doesn't spread, but what
    /// lies beside open floor does.
    #[test]
    fn what_spills_does_not_spread() {
        for (drop, spreads) in [(true, false), (false, true)] {
            // A ledge, its water joined to the oil below it down one side.
            let mut grid = grid(IVec3::new(0, 2, 0), IVec3::new(3, 2, 1));
            grid.open(IVec3::new(3, 1, 1), IVec3::new(5, 1, 1));
            for (x, z) in [(0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1)] {
                let part = Cell::Fluid(WATER, 500, FULL_FLUID);
                grid.cells.insert(IVec3::new(x, 2, z), part);
            }
            full(&mut grid, IVec3::new(3, 1, 1), IVec3::new(3, 2, 1), WATER);
            full(&mut grid, IVec3::new(4, 1, 1), IVec3::new(5, 1, 1), OIL);
            // Beside it, what's still open is over a film or over the ground.
            if drop {
                let film = Cell::Fluid(WATER, 60, FULL_FLUID);
                grid.cells.insert(IVec3::new(3, 1, 0), film);
            }
            let region = Region::find(&grid, water_and_oil(&grid), IVec3::new(4, 1, 1), REGION);
            let (moves, _) = region.moves();
            let found = moves.iter().any(|step| matches!(step, Move::Spread { .. }));
            assert_eq!(found, spreads, "over a drop: {drop}");
        }
    }

    /// Lava keeps to an edge if it runs down a wall of itself to water that
    /// would use it up, but not if it would fall there from a ledge.
    #[test]
    fn lava_spills_from_a_ledge_to_the_water_under_it() {
        for (wall, falls) in [(true, false), (false, true)] {
            let mut grid = grid(IVec3::X, IVec3::new(1, 3, 0));
            grid.reactions = vec![(LAVA, WATER, LAVA_WATER)];
            full(&mut grid, IVec3::X, IVec3::X, WATER);
            let ledge = IVec3::Y * 3;
            let lowest = if wall { IVec3::ZERO } else { ledge };
            grid.open(lowest, ledge);
            full(&mut grid, lowest, ledge, LAVA);
            let found = spills(&grid, LAVA, (ledge, 500), ledge + IVec3::X, 50);
            assert_eq!(found, falls, "down a wall of it: {wall}");
        }
    }

    /// Runs `grid`, checking that no oil goes up to where a pond was, at `pond`
    /// and up. Returns what's left of the pond. `scene` is what to call it.
    fn falls(grid: &mut Grid, pond: i32, scene: impl std::fmt::Debug) -> u32 {
        let mut sim = Simulation::default();
        let cells: Vec<IVec3> = grid.cells.keys().copied().collect();
        for pos in cells {
            sim.wake(grid, pos);
        }
        // (Not over the pool a cliff ends in.)
        let up = |grid: &Grid, oil: bool| -> u32 {
            (grid.cells.keys())
                .filter(|&&pos| pos.x < 12 && pos.y >= pond)
                .filter(|&&pos| kind_at(grid, pos).is_some_and(|kind| (kind == OIL) == oil))
                .map(|&pos| u32::from(grid.amount(pos)))
                .sum()
        };
        for tick in 0..3600 {
            if sim.active() == 0 {
                break;
            }
            sim.tick(grid, fluids, 1.0 / 60.0, usize::MAX);
            let lifted = up(grid, true);
            assert!(lifted < 500, "{scene:?}: {lifted} lifted after {tick}");
        }
        up(grid, false)
    }

    /// A pond that falls through a hole into a pool of oil, or off a cliff, as
    /// a stream thick enough to fill its cells, all goes down and lifts none of
    /// the oil up to where it was. Nor does a thick fluid that still runs from
    /// a heap a little lower than the edge.
    #[test]
    fn what_falls_into_oil_lifts_none_of_it_to_the_top() {
        // How deep the pond and the oil are, how far it is between them, how
        // long the hole is, and how wide.
        let ponds = [
            (2, 1, 4, 2, 2),
            (4, 3, 8, 1, 1),
            (3, 3, 6, 3, 1),
            (4, 1, 4, 1, 1),
            (4, 1, 5, 2, 1),
        ];
        for (deep, oil, drop, hole, wide) in ponds {
            for heavy in [WATER, LAVA] {
                let pond = oil + drop;
                let mut grid = Grid {
                    sinks: vec![(heavy, OIL)],
                    ..default()
                };
                grid.open(IVec3::ZERO, IVec3::new(8, pond - hole - 1, 2));
                grid.open(IVec3::Y * pond, IVec3::new(5, pond + 5, 2));
                let top = IVec3::new(5, pond + deep - 1, 2);
                full(&mut grid, IVec3::Y * pond, top, heavy);
                full(&mut grid, IVec3::ZERO, IVec3::new(8, oil - 1, 2), OIL);
                let edge = IVec3::new(2, pond - hole, 1);
                grid.open(edge, IVec3::new(2, pond - 1, wide));
                let left = falls(&mut grid, pond, (heavy, deep, oil, drop, hole));
                assert!(left < 3500, "{left} of {heavy:?} left, {deep} deep");
            }
        }
        // Through the floor into a passage that opens over the pool or under
        // its surface, or a hole at the foot of a wall.
        for (deep, floor, oil) in [(1, 1, 2), (3, 1, 2), (3, 0, 2), (3, 6, 3), (4, 4, 4)] {
            let mut grid = grid(IVec3::Y * 7, IVec3::new(4, 13, 2));
            full(&mut grid, IVec3::Y * 7, IVec3::new(4, 6 + deep, 2), WATER);
            grid.open(IVec3::new(4, 7 - floor, 1), IVec3::new(4, 7, 1));
            grid.open(IVec3::new(5, 7 - floor, 1), IVec3::new(7, 7 - floor, 1));
            grid.open(IVec3::X * 8, IVec3::new(19, 13, 2));
            full(&mut grid, IVec3::X * 8, IVec3::new(19, oil - 1, 2), OIL);
            let left = falls(&mut grid, 7, (deep, floor, oil));
            assert!(left < 1200, "{left} left, {deep} deep, {floor} down");
        }
        // Through a wide shaft and a passage that oil fills from the start.
        let mut grid = grid(IVec3::Y * 8, IVec3::new(1, 15, 1));
        grid.open(IVec3::Y * 2, IVec3::new(1, 7, 1));
        grid.open(IVec3::new(2, 2, 0), IVec3::new(5, 2, 1));
        grid.open(IVec3::X * 6, IVec3::new(15, 15, 2));
        full(&mut grid, IVec3::Y * 8, IVec3::new(1, 11, 1), WATER);
        full(&mut grid, IVec3::Y * 2, IVec3::new(1, 5, 1), OIL);
        full(&mut grid, IVec3::new(2, 2, 0), IVec3::new(5, 2, 1), OIL);
        full(&mut grid, IVec3::X * 6, IVec3::new(15, 5, 2), OIL);
        falls(&mut grid, 8, "a passage full of oil");
        // Off a cliff.
        let mut grid = Grid {
            sinks: vec![(LAVA, OIL)],
            ..default()
        };
        grid.open(IVec3::Y * 3, IVec3::new(11, 7, 5));
        grid.open(IVec3::X * 12, IVec3::new(23, 7, 5));
        full(&mut grid, IVec3::Y * 3, IVec3::new(11, 4, 5), LAVA);
        full(&mut grid, IVec3::X * 12, IVec3::new(23, 0, 5), OIL);
        falls(&mut grid, 3, (LAVA, 2, 1, 2, 0));
    }

    /// A pond under oil drains through its floor before the oil does, and
    /// none of the oil goes back up, or over the rim of a brim-full pool.
    #[test]
    fn water_drains_through_a_floor_before_oil() {
        for (water, oil) in [(1, 3), (2, 2)] {
            let high = water + oil - 1;
            let mut grid = grid(IVec3::ZERO, IVec3::new(13, high, 7));
            full(&mut grid, IVec3::ZERO, IVec3::new(13, high, 7), OIL);
            full(&mut grid, IVec3::ZERO, IVec3::new(13, water - 1, 7), WATER);
            let hole = IVec3::new(7, -1, 4);
            grid.open(IVec3::new(-6, high + 1, -6), IVec3::new(19, high + 2, 13));
            grid.open(hole - IVec3::Y * 2, hole);
            grid.open(IVec3::new(-10, -12, -10), IVec3::new(20, -4, 18));
            let mut sim = Simulation::default();
            sim.wake_around(&grid, hole);
            let inside = |grid: &Grid, kind| -> u32 {
                (grid.cells.iter())
                    .filter_map(|(pos, cell)| match *cell {
                        Cell::Fluid(k, amount, _) if k == kind && pos.y >= 0 => {
                            Some(u32::from(amount))
                        }
                        _ => None,
                    })
                    .sum()
            };
            let spilt = |grid: &Grid| -> u32 {
                (grid.cells.keys())
                    .filter(|&&pos| pos.y > high && kind_at(grid, pos) == Some(OIL))
                    .map(|&pos| u32::from(grid.amount(pos)))
                    .sum()
            };
            let all = inside(&grid, OIL);
            let mut left = all;
            for _ in 0..20_000 {
                if sim.active() == 0 {
                    break;
                }
                sim.tick(&mut grid, fluids, 1.0 / 60.0, usize::MAX);
                let now = inside(&grid, OIL);
                if inside(&grid, WATER) > 1000 {
                    assert_eq!(now, all, "oil out before the water, of {water}");
                }
                assert!(now <= left, "oil back up through the hole");
                left = now;
                assert!(spilt(&grid) < 300, "{} over the rim", spilt(&grid));
            }
            assert_eq!(inside(&grid, WATER), 0);
            assert!(left < 1000, "{left} of the oil is still in");
        }
    }

    /// Water in one corner of a wide pool of oil runs out from under it: how
    /// much is its dregs doesn't grow with the oil beside it.
    #[test]
    fn a_patch_of_water_runs_out_of_a_wide_pool() {
        let mut grid = grid(IVec3::Y, IVec3::new(29, 4, 29));
        full(&mut grid, IVec3::Y, IVec3::new(29, 2, 29), OIL);
        full(&mut grid, IVec3::Y, IVec3::new(4, 1, 4), WATER);
        grid.open(IVec3::new(-2, 1, 0), IVec3::new(-1, 1, 0));
        grid.open(IVec3::new(-20, -8, -8), IVec3::new(-3, 2, 11));
        let mut sim = Simulation::default();
        sim.wake_around(&grid, IVec3::new(-1, 1, 0));
        settle(&mut grid, &mut sim, 20_000);
        still(&grid);
        let left: u32 = (grid.cells.iter())
            .filter_map(|(pos, cell)| match *cell {
                Cell::Fluid(WATER, amount, _) if pos.x >= 0 => Some(u32::from(amount)),
                _ => None,
            })
            .sum();
        assert!(left < 500, "{left} is shut in");
    }

    /// Oil comes down over the dregs of water that has run out as far as it
    /// will, though all of them are beside open space.
    #[test]
    fn oil_comes_down_on_dregs_by_open_space() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(3, 2, 0));
        grid.open(IVec3::Z, IVec3::new(3, 0, 8));
        for x in 0..4 {
            let dregs = Cell::Fluid(WATER, 8, FULL_FLUID);
            grid.cells.insert(IVec3::new(x, 0, 0), dregs);
        }
        full(&mut grid, IVec3::Y, IVec3::new(3, 1, 0), OIL);
        let mut sim = Simulation::default();
        sim.wake_around(&grid, IVec3::ZERO);
        settle(&mut grid, &mut sim, 8000);
        still(&grid);
        let down = by_height(&grid, OIL, 2)[0];
        assert!(down >= 3000, "{down} of 4000 came down");
    }

    /// Water that's lower than a slab beside it isn't running out over it, nor
    /// is what stands on slabs, level to within a ripple: the oil comes down.
    #[test]
    fn a_still_slab_does_not_hold_oil_up() {
        for (water, on) in [(400, [0, 0]), (550, [0, 0]), (700, [202, 201])] {
            let mut grid = grid(IVec3::ZERO, IVec3::new(5, 4, 5));
            for (x, z) in (0..6).flat_map(|x| (0..6).map(move |z| (x, z))) {
                let part = Cell::Fluid(WATER, water, FULL_FLUID);
                grid.cells.insert(IVec3::new(x, 0, z), part);
            }
            full(&mut grid, IVec3::Y, IVec3::new(5, 2, 5), OIL);
            for (z, on) in on.into_iter().enumerate() {
                let slab = IVec3::new(6, 0, 2 + z as i32);
                let cell = match on {
                    0 => Cell::Open(FULL_FLUID / 2),
                    _ => Cell::Fluid(WATER, on, FULL_FLUID / 2),
                };
                grid.cells.insert(slab, cell);
            }
            let all = by_height(&grid, WATER, 5)[0];
            let mut sim = Simulation::default();
            sim.wake_around(&grid, IVec3::ZERO);
            settle(&mut grid, &mut sim, 4000);
            still(&grid);
            assert_eq!(by_height(&grid, WATER, 5)[0], all);
            // (Not all that fits: water drawn together by the slab is over it.)
            let down = by_height(&grid, OIL, 5)[0];
            assert!(
                down * 3 > u64::from(36 * (FULL_FLUID - water)),
                "{water}: {down}"
            );
        }
    }

    /// Water running out of one basin doesn't keep the oil up in the one next
    /// to it, joined to it only by the oil over both.
    #[test]
    fn a_leak_next_door_does_not_hold_oil_up() {
        for leak in [false, true] {
            let mut grid = grid(IVec3::ZERO, IVec3::new(12, 5, 3));
            for z in 0..4 {
                grid.cells.remove(&IVec3::new(6, 0, z));
                for x in (0..6).chain(7..13) {
                    let part = Cell::Fluid(WATER, 600, FULL_FLUID);
                    grid.cells.insert(IVec3::new(x, 0, z), part);
                }
            }
            full(&mut grid, IVec3::Y, IVec3::new(12, 2, 3), OIL);
            if leak {
                grid.open(IVec3::new(-20, 0, -9), IVec3::new(-1, 1, 9));
            }
            let mut sim = Simulation::default();
            sim.wake_around(&grid, IVec3::ZERO);
            sim.wake_around(&grid, IVec3::X * 7);
            settle(&mut grid, &mut sim, 8000);
            let oil: u32 = (grid.cells.iter())
                .filter_map(|(pos, cell)| match *cell {
                    Cell::Fluid(OIL, amount, _) if pos.y == 0 && pos.x > 6 => {
                        Some(u32::from(amount))
                    }
                    _ => None,
                })
                .sum();
            assert_eq!(oil, 9000, "leak: {leak}");
        }
    }

    /// A slick on a pond whose surface isn't full stays on top of it, not in
    /// pits in it.
    #[test]
    fn a_slick_stays_on_a_pond() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(5, 3, 5));
        for x in 0..6 {
            for z in 0..6 {
                for (y, kind, amount) in [(0, WATER, 600), (1, OIL, 300)] {
                    let part = Cell::Fluid(kind, amount, FULL_FLUID);
                    grid.cells.insert(IVec3::new(x, y, z), part);
                }
            }
        }
        still(&grid);
    }

    /// A block of water that has dried a little still weighs more than a
    /// block of oil, and sinks. One that's lighter than that waits.
    #[test]
    fn what_outweighs_oil_sinks() {
        for (amount, end) in [(999, "wOOO"), (LIFTS, "wOOO"), (LIFTS - 1, "OOOw")] {
            let mut grid = grid(IVec3::ZERO, IVec3::Y * 4);
            full(&mut grid, IVec3::ZERO, IVec3::Y * 2, OIL);
            let mut sim = Simulation::default();
            pour(&mut grid, &mut sim, IVec3::Y * 3, WATER, amount);
            settle(&mut grid, &mut sim, 4000);
            assert_eq!(column(&grid, 0, 0, 4), end, "{amount}");
            still(&grid);
        }
    }

    /// Water stops at the edge of what's loaded, and goes on under the oil
    /// past it once that is, whether what's there is woken or asked first
    /// (as a chunk that loads is).
    #[test]
    fn water_spreads_on_into_a_chunk_that_loads() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(9, 8, 0));
        full(&mut grid, IVec3::ZERO, IVec3::new(9, 2, 0), OIL);
        for x in 5..10 {
            for y in 0..9 {
                grid.unloaded.insert(IVec3::new(x, y, 0));
            }
        }
        let mut sim = Simulation::default();
        for _ in 0..8 {
            pour(&mut grid, &mut sim, IVec3::new(2, 8, 0), WATER, FULL_FLUID);
            settle(&mut grid, &mut sim, 4000);
        }
        assert_eq!(by_height(&grid, WATER, 3), [5000, 3000, 0]);
        still(&grid);
        grid.unloaded.clear();
        let mut plans: HashMap<BlockState, Plan> = HashMap::new();
        let cells: Vec<_> = grid.cells.iter().map(|(&pos, &cell)| (pos, cell)).collect();
        for (pos, cell) in cells {
            if let Cell::Fluid(kind, ..) = cell
                && (4..=5).contains(&pos.x)
                && might_move(
                    &grid,
                    fluids(kind).unwrap(),
                    pos,
                    plans.entry(kind).or_default(),
                )
            {
                sim.wake(&grid, pos);
            }
        }
        settle(&mut grid, &mut sim, 4000);
        assert_eq!(by_height(&grid, WATER, 3), [8000, 0, 0]);
        still(&grid);
    }

    /// Water waiting on oil in a shaft goes down through it once there's
    /// room in the water under the oil, however far down that is.
    #[test]
    fn water_waiting_on_oil_wakes_for_room_under_it() {
        let mut grid = grid(IVec3::ZERO, IVec3::Y * 4);
        for (y, kind) in [(0, WATER), (1, OIL), (2, OIL)] {
            full(&mut grid, IVec3::Y * y, IVec3::Y * y, kind);
        }
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::Y * 3, WATER, FULL_FLUID / 2);
        settle(&mut grid, &mut sim, 4000);
        assert_eq!(column(&grid, 0, 0, 5), "WOOw.");
        // Some of what's at the bottom is taken: what waits on top fills it.
        grid.set(IVec3::ZERO, Cell::Fluid(WATER, 200, FULL_FLUID));
        sim.wake_around(&grid, IVec3::ZERO);
        settle(&mut grid, &mut sim, 4000);
        assert_eq!(grid.amount(IVec3::ZERO), 700);
        assert_eq!(column(&grid, 0, 0, 5), "wOO..");
        // And a block in place of it changes nothing over it.
        grid.cells.insert(IVec3::ZERO, Cell::Closed);
        sim.wake_around(&grid, IVec3::ZERO);
        settle(&mut grid, &mut sim, 4000);
        still(&grid);
    }

    /// In the half of a voxel a slab leaves, water lies on oil as on the
    /// slab, and spreads.
    #[test]
    fn water_spreads_over_oil_in_slabs() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(6, 4, 6));
        for x in 0..7 {
            for z in 0..7 {
                let half = FULL_FLUID / 2;
                let cell = Cell::Fluid(OIL, half, half);
                grid.cells.insert(IVec3::new(x, 0, z), cell);
            }
        }
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::new(3, 3, 3), WATER, FULL_FLUID);
        settle(&mut grid, &mut sim, 4000);
        assert_eq!(by_height(&grid, OIL, 1), [49 * 500]);
        assert!(grid.amount(IVec3::new(3, 1, 3)) < 200);
        still(&grid);
    }

    /// Fluids that say nothing of their density stop where they meet, as
    /// they do beside ones that sink.
    #[test]
    fn fluids_without_a_density_stop_where_they_meet() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(0, 6, 0));
        full(&mut grid, IVec3::ZERO, IVec3::Y, OIL);
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::Y * 2, LAVA, FULL_FLUID);
        pour(&mut grid, &mut sim, IVec3::Y * 4, WATER, FULL_FLUID);
        settle(&mut grid, &mut sim, 2000);
        assert_eq!(grid.total(LAVA), 1000);
        assert_eq!(grid.cell(IVec3::Y * 2), Some(Cell::Fluid(LAVA, 1000, 1000)));
        assert_eq!(column(&grid, 0, 0, 5), "OO#W.");
    }

    /// The same however little is done a tick, but for how long it takes.
    #[test]
    fn what_settles_is_the_same_on_any_budget() {
        let run = |budget: usize| {
            let mut grid = grid(IVec3::ZERO, IVec3::new(6, 9, 6));
            full(&mut grid, IVec3::ZERO, IVec3::new(6, 2, 6), OIL);
            let mut sim = Simulation::default();
            for i in 0..12 {
                pour(&mut grid, &mut sim, IVec3::new(i % 3, 8, 2), WATER, 700);
                for _ in 0..10 {
                    sim.tick(&mut grid, fluids, 0.05, budget);
                }
            }
            for _ in 0..200_000 {
                if sim.active() == 0 {
                    break;
                }
                sim.tick(&mut grid, fluids, 0.05, budget);
            }
            still(&grid);
            by_height(&grid, WATER, 10)
        };
        for budget in [40, 400, usize::MAX] {
            assert_eq!(run(budget), [8000, 0, 0, 400, 0, 0, 0, 0, 0, 0], "{budget}");
        }
    }

    /// Poured in one of two shafts joined at the floor, water goes under the
    /// oil in the other and up into it as far as in the first, however long
    /// the way there.
    #[test]
    fn water_goes_round_a_bend_under_oil() {
        for far in [2, 6] {
            let mut grid = grid(IVec3::ZERO, IVec3::Y * 12);
            grid.open(IVec3::X * far, IVec3::new(far, 12, 0));
            full(&mut grid, IVec3::ZERO, IVec3::X * far, WATER);
            full(&mut grid, IVec3::new(far, 1, 0), IVec3::new(far, 3, 0), OIL);
            let mut sim = Simulation::default();
            for _ in 0..6 {
                pour(&mut grid, &mut sim, IVec3::Y * 12, WATER, FULL_FLUID);
                settle(&mut grid, &mut sim, 4000);
                still(&grid);
            }
            let floor = 1000 * (far as u64 + 1);
            assert_eq!(
                by_height(&grid, WATER, 5),
                [floor, 2000, 2000, 2000, 0],
                "{far}"
            );
        }
    }

    /// Water in a tank runs out through a hole in its wall at the floor,
    /// under the oil outside, though only that at the hole touches any.
    #[test]
    fn water_runs_out_of_a_hole_under_oil() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(2, 5, 0));
        grid.open(IVec3::X * 3, IVec3::X * 3);
        grid.open(IVec3::X * 4, IVec3::new(9, 5, 0));
        full(&mut grid, IVec3::ZERO, IVec3::new(2, 2, 0), WATER);
        full(&mut grid, IVec3::X * 4, IVec3::X * 9, OIL);
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::X * 3, WATER, FULL_FLUID);
        settle(&mut grid, &mut sim, 8000);
        still(&grid);
        // (The last of it may lie on the rest as a film.)
        let water = by_height(&grid, WATER, 4);
        assert!(water[0] >= 9000 && water[2..] == [0, 0], "{water:?}");
    }

    /// What loads out of place, all of it at rest and level, is woken by
    /// [`might_move`] alone, whichever of the moves puts it right.
    #[test]
    fn what_loads_out_of_place_settles() {
        let loaded = |at: &[(IVec3, u16)]| {
            let mut grid = grid(IVec3::ZERO, IVec3::new(4, 5, 4));
            full(&mut grid, IVec3::ZERO, IVec3::new(4, 1, 4), OIL);
            for &(pos, amount) in at {
                let cell = Cell::Fluid(WATER, amount, FULL_FLUID);
                grid.cells.insert(pos, cell);
            }
            let mut sim = Simulation::default();
            for (&pos, cell) in &grid.cells {
                if let Cell::Fluid(kind, ..) = *cell {
                    let flow = fluids(kind).unwrap();
                    if might_move(&grid, flow, pos, &mut Plan::default()) {
                        sim.wake(&grid, pos);
                    }
                }
            }
            settle(&mut grid, &mut sim, 4000);
            still(&grid);
            grid
        };
        let water = |at: &[(IVec3, u16)]| {
            let grid = loaded(at);
            let most = (grid.cells.values())
                .filter_map(|cell| match *cell {
                    Cell::Fluid(WATER, amount, _) => Some(amount),
                    _ => None,
                })
                .max();
            (by_height(&grid, WATER, 4), most.unwrap())
        };
        // Sinking.
        let middle = IVec3::new(2, 2, 2);
        assert_eq!(water(&[(middle, 1000)]).0, [1000, 0, 0, 0]);
        // Gathering.
        let corners = [(IVec3::new(0, 2, 0), 300), (IVec3::new(4, 2, 4), 400)];
        assert_eq!(water(&corners), (vec![0, 0, 700, 0], 700));
        // Spreading.
        let pile = [(IVec3::ZERO, 1000), (IVec3::Y, 1000)];
        assert_eq!(water(&pile).0, [2000, 0, 0, 0]);
        // Settling.
        let level: Vec<_> = (0..25)
            .map(|i| (IVec3::new(i % 5, 0, i / 5), 600))
            .collect();
        assert_eq!(by_height(&loaded(&level), OIL, 4)[0], 10_000);
    }

    /// Water sinks a voxel a step of the oil it sinks through, the slower
    /// of the two: six a second.
    #[test]
    fn water_sinks_as_fast_as_oil_steps() {
        let mut grid = grid(IVec3::ZERO, IVec3::Y * 40);
        full(&mut grid, IVec3::ZERO, IVec3::Y * 29, OIL);
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::Y * 30, WATER, FULL_FLUID);
        for second in 1..=4 {
            for _ in 0..20 {
                sim.tick(&mut grid, fluids, 0.05, usize::MAX);
            }
            let depth = (0..=30).find(|&down| {
                grid.amount(IVec3::Y * (30 - down)) > 0
                    && matches!(
                        grid.cell(IVec3::Y * (30 - down)),
                        Some(Cell::Fluid(WATER, ..))
                    )
            });
            let depth = depth.unwrap();
            assert!(
                (6 * second - 2..=6 * second).contains(&depth),
                "{depth} in {second} s"
            );
        }
    }

    /// A column of water goes down through oil whole, with no oil up through
    /// it.
    #[test]
    fn a_column_sinks_whole() {
        let mut grid = grid(IVec3::ZERO, IVec3::Y * 12);
        set_column(&mut grid, 0, "OOOOOOOOWWW..");
        let mut sim = Simulation::default();
        sim.wake_around(&grid, IVec3::Y * 8);
        let mut seen = HashSet::new();
        for _ in 0..100 {
            sim.tick(&mut grid, fluids, 0.05, usize::MAX);
            let now = column(&grid, 0, 0, 13);
            assert!(now.contains("WWW"), "{now}");
            seen.insert(now);
        }
        assert_eq!(column(&grid, 0, 0, 13), "WWWOOOOOOOO..");
        assert_eq!(seen.len(), 9, "a cell at a time: {seen:?}");
    }

    /// What's on a column that's sinking has no stack to spread from, but
    /// runs off its side: to where it sinks or falls, or else onto the rim,
    /// but through no wall.
    #[test]
    fn what_is_on_a_sinking_column_runs_off() {
        let top = IVec3::Y * 3;
        let (left, right) = (top - IVec3::X, top + IVec3::X);
        let down = IVec3::NEG_Y;
        for (sides, goes) in [
            // Onto oil it sinks through, off a ledge, onto a rim, and over a
            // slab or a wall.
            (["####", "OOO."], Some(right)),
            (["OOO.", "####"], Some(left)),
            (["####", "#..."], Some(right + down)),
            (["####", "##.."], Some(right + down)),
            (["OOO.", "##.."], Some(left)),
            (["#...", "##.."], Some(left + down)),
            (["####", "#..#"], None),
            (["####", "###."], None),
        ] {
            let mut grid = grid(IVec3::ZERO, IVec3::ZERO);
            set_column(&mut grid, 0, "OWWW");
            set_column(&mut grid, -1, sides[0]);
            set_column(&mut grid, 1, sides[1]);
            let to = run_off(&grid, WATER, top);
            assert_eq!(to, goes.map(|at| (at, FULL_FLUID)), "{sides:?}");
            for y in 1..=3 {
                let stack = Plan::default().stack(&grid, WATER, IVec3::Y * y);
                assert_eq!(stack, None, "at {y}, {sides:?}");
            }
        }
        // However far down it's sinking, but not on a slab in the oil, or on
        // the bed.
        for (cells, sinks) in [("OWWWWWWW", true), ("WWWWWWWW", false)] {
            let mut grid = grid(IVec3::ZERO, IVec3::ZERO);
            set_column(&mut grid, 0, cells);
            set_column(&mut grid, 1, "#######.");
            grid.cells.insert(IVec3::new(1, 6, 0), Cell::OPEN);
            let top = IVec3::Y * 7;
            assert_eq!(run_off(&grid, WATER, top).is_some(), sinks, "{cells}");
            grid.cells
                .insert(IVec3::Y * 2, Cell::Fluid(WATER, 500, 500));
            assert_eq!(run_off(&grid, WATER, top), None, "{cells}, on a slab");
        }
    }

    /// Water in a slab's room rests as on the slab, whatever is under it.
    #[test]
    fn water_in_a_slab_stays_over_oil() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(3, 1, 0));
        for x in 0..4 {
            let part = Cell::Fluid(OIL, 800, FULL_FLUID);
            grid.cells.insert(IVec3::X * x, part);
            grid.cells.insert(IVec3::new(x, 1, 0), Cell::Closed);
        }
        let slab = IVec3::new(1, 1, 0);
        grid.cells.insert(slab, Cell::Fluid(WATER, 500, 500));
        still(&grid);
        let mut sim = Simulation::default();
        sim.wake_around(&grid, slab);
        settle(&mut grid, &mut sim, 1000);
        assert_eq!(grid.cell(slab), Some(Cell::Fluid(WATER, 500, 500)));
    }

    /// Where fluids touch keeps its place in the queue when it's noted
    /// again before its turn.
    #[test]
    fn what_is_noted_again_keeps_its_turn() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(1, 1, 0));
        set_column(&mut grid, 0, "W.");
        set_column(&mut grid, 1, "O.");
        let mut sim = Simulation::default();
        let queue = sim.queues.entry(OIL).or_default();
        queue.rounds = 7;
        queue.touching.insert(IVec3::ZERO, 2);
        sim.wake(&grid, IVec3::ZERO);
        let mut noted = 0;
        for _ in 0..20 {
            sim.tick(&mut grid, fluids, 0.05, usize::MAX);
            let Some(queue) = sim.queues.get(&OIL).filter(|queue| queue.rounds == 7) else {
                break;
            };
            noted += usize::from(!sim.queues.contains_key(&WATER));
            assert_eq!(queue.touching.get(&IVec3::ZERO), Some(&2));
        }
        assert!(noted > 0, "water never stepped first");
    }

    /// A film on the shore of a pool of oil level with it runs off onto the
    /// oil, as off a ledge, and gathers there.
    #[test]
    fn a_film_runs_off_the_shore_onto_oil() {
        let mut grid = grid(IVec3::new(0, 2, 0), IVec3::new(6, 2, 0));
        grid.open(IVec3::X * 4, IVec3::new(6, 1, 0));
        full(&mut grid, IVec3::X * 4, IVec3::new(6, 1, 0), OIL);
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::new(2, 2, 0), WATER, 40);
        settle(&mut grid, &mut sim, 4000);
        assert!(on_oil(&grid) > 30, "{} ran off", on_oil(&grid));
        let films = (4..7).filter(|&x| grid.amount(IVec3::new(x, 2, 0)) > 0);
        assert_eq!(films.count(), 1);
        still(&grid);
    }

    /// Water poured on oil right beside a wall a block higher than it, a
    /// block after another, doesn't pile up over the wall, nor does the oil
    /// it pushes away.
    #[test]
    fn water_poured_by_the_rim_stays_in() {
        // (Every so many ticks: eight blocks a second, six, and two.)
        for pause in [7, 10, 30] {
            let mut grid = grid(IVec3::new(-3, 0, -3), IVec3::new(15, 9, 10));
            for (pos, cell) in &mut grid.cells {
                let inside = (0..=12).contains(&pos.x) && (0..=7).contains(&pos.z);
                let wall = (-1..=13).contains(&pos.x) && (-1..=8).contains(&pos.z);
                if wall && !inside && pos.y <= 4 {
                    *cell = Cell::Closed;
                }
            }
            full(&mut grid, IVec3::ZERO, IVec3::new(12, 3, 7), OIL);
            let mut sim = Simulation::default();
            for _ in 0..48 {
                pour(&mut grid, &mut sim, IVec3::new(6, 7, 7), WATER, FULL_FLUID);
                for _ in 0..pause {
                    sim.tick(&mut grid, fluids, 1.0 / 60.0, 4096);
                }
            }
            settle(&mut grid, &mut sim, 8000);
            let spilt = |kind| {
                let out = |pos: &IVec3| pos.x < 0 || pos.x > 12 || pos.z < 0 || pos.z > 7;
                (grid.cells.iter())
                    .filter(|(pos, cell)| {
                        out(pos) && matches!(cell, Cell::Fluid(k, ..) if *k == kind)
                    })
                    .map(|(pos, _)| u64::from(grid.amount(*pos)))
                    .sum::<u64>()
            };
            assert_eq!([spilt(WATER), spilt(OIL)], [0, 0], "every {pause}");
            assert_eq!(by_height(&grid, WATER, 10)[0], 48_000);
        }
    }

    /// A block placed into water under oil pushes the water up through the
    /// oil, and it sinks back, in a pool and beside a cap over the oil.
    #[test]
    fn a_block_placed_under_oil_loses_no_water() {
        for film in [0, 300] {
            for capped in [false, true] {
                let mut grid = grid(IVec3::ZERO, IVec3::new(4, 5, 4));
                full(&mut grid, IVec3::ZERO, IVec3::new(4, 0, 4), WATER);
                full(&mut grid, IVec3::Y, IVec3::new(4, 1, 4), OIL);
                let at = IVec3::new(2, 0, 2);
                for (pos, cell) in &mut grid.cells {
                    if pos.y == 2 && film > 0 {
                        *cell = Cell::Fluid(OIL, film, FULL_FLUID);
                    }
                    if capped && *pos == at + IVec3::Y * 2 {
                        *cell = Cell::Closed;
                    }
                }
                let (water, oil) = (grid.total(WATER), grid.total(OIL));
                grid.set(at, Cell::Closed);
                let (lost, into) = push_aside(&mut grid, at, WATER, FULL_FLUID, &HashSet::new());
                assert_eq!(lost, 0, "film {film}, capped {capped}");
                let mut sim = Simulation::default();
                for pos in into {
                    sim.wake_around(&grid, pos);
                }
                settle(&mut grid, &mut sim, 4000);
                still(&grid);
                assert_eq!((grid.total(WATER), grid.total(OIL)), (water, oil));
                assert_eq!(on_oil(&grid), 0);
            }
        }
    }

    /// Water never goes up over a wall to lower oil past it, however much
    /// oil joins the two.
    #[test]
    fn water_stays_behind_a_wall_under_oil() {
        // A bed at 1 with water on it, and one at 0, either side of a wall
        // up to 1, all under oil.
        let mut resting = grid(IVec3::Y, IVec3::Y * 3);
        resting.open(IVec3::new(1, 2, 0), IVec3::new(1, 3, 0));
        resting.open(IVec3::X * 2, IVec3::new(2, 3, 0));
        full(&mut resting, IVec3::Y, IVec3::Y, WATER);
        full(&mut resting, IVec3::Y * 2, IVec3::new(1, 2, 0), OIL);
        full(&mut resting, IVec3::X * 2, IVec3::new(2, 2, 0), OIL);
        // Less than a block waiting on oil, with room for it in the water
        // on the lower bed, but only over the wall.
        let mut waiting = grid(IVec3::Y, IVec3::Y * 4);
        waiting.open(IVec3::new(1, 3, 0), IVec3::new(1, 4, 0));
        waiting.open(IVec3::X * 2, IVec3::new(2, 4, 0));
        full(&mut waiting, IVec3::Y, IVec3::Y * 3, OIL);
        full(&mut waiting, IVec3::new(1, 3, 0), IVec3::new(1, 3, 0), OIL);
        full(&mut waiting, IVec3::X * 2, IVec3::new(2, 3, 0), OIL);
        for (at, amount) in [(IVec3::Y * 2, 400), (IVec3::X * 2, 300)] {
            let part = Cell::Fluid(WATER, amount, FULL_FLUID);
            waiting.cells.insert(at, part);
        }
        for mut grid in [resting, waiting] {
            still(&grid);
            let before = grid.cells.clone();
            let mut sim = Simulation::default();
            for pos in before.keys() {
                sim.wake(&grid, *pos);
            }
            settle(&mut grid, &mut sim, 4000);
            assert!(grid.cells == before);
        }
    }

    /// The cell that a block sinks out of gets as much of what it pushed up
    /// as those beside it, so there's no hole in the surface.
    #[test]
    fn a_block_that_sinks_leaves_no_hole() {
        let mut grid = grid(IVec3::new(-1, 0, -1), IVec3::new(1, 1, 1));
        full(&mut grid, IVec3::new(-1, 0, -1), IVec3::new(1, 0, 1), OIL);
        full(&mut grid, IVec3::Y, IVec3::Y, WATER);
        for (at, cell) in sink(&grid, IVec3::Y, |_, _, _| Vec::new()).expect("it sinks") {
            grid.set(at, cell);
        }
        assert_eq!(kind_at(&grid, IVec3::ZERO), Some(WATER));
        for at in [IVec3::ZERO].into_iter().chain(SIDES) {
            assert_eq!(grid.amount(at + IVec3::Y), 200, "{at}");
        }
    }

    /// Less than a block goes down through as little of the lighter fluid,
    /// or less.
    #[test]
    fn a_little_water_sinks_through_less_oil() {
        let mut grid = grid(IVec3::ZERO, IVec3::Y * 4);
        let mut sim = Simulation::default();
        pour(&mut grid, &mut sim, IVec3::ZERO, OIL, 200);
        pour(&mut grid, &mut sim, IVec3::Y * 3, WATER, 500);
        settle(&mut grid, &mut sim, 4000);
        assert_eq!(by_height(&grid, WATER, 3), [500, 0, 0]);
        assert_eq!(by_height(&grid, OIL, 3), [0, 200, 0]);
        still(&grid);
    }

    /// Three fluids end in the order of their densities, and what's left
    /// over of the densest gathers whichever of the others it's on.
    #[test]
    fn three_fluids_settle_in_order() {
        let sinks = vec![(LAVA, WATER), (LAVA, OIL), (WATER, OIL)];
        let mut pool = grid(IVec3::ZERO, IVec3::new(3, 5, 3));
        pool.sinks = sinks.clone();
        let mut sim = Simulation::default();
        for (y, kind) in [(0, OIL), (1, WATER), (2, LAVA)] {
            full(&mut pool, IVec3::Y * y, IVec3::new(3, y, 3), kind);
        }
        for pos in pool.cells.keys() {
            sim.wake(&pool, *pos);
        }
        settle(&mut pool, &mut sim, 8000);
        assert_eq!(by_height(&pool, LAVA, 3), [16_000, 0, 0]);
        assert_eq!(by_height(&pool, WATER, 3), [0, 16_000, 0]);
        assert_eq!(by_height(&pool, OIL, 3), [0, 0, 16_000]);
        still(&pool);

        let mut films = grid(IVec3::ZERO, IVec3::new(1, 3, 0));
        films.sinks = sinks;
        full(&mut films, IVec3::ZERO, IVec3::ZERO, WATER);
        full(&mut films, IVec3::X, IVec3::X, OIL);
        let mut sim = Simulation::default();
        for x in 0..2 {
            pour(&mut films, &mut sim, IVec3::new(x, 1, 0), LAVA, 400);
        }
        settle(&mut films, &mut sim, 4000);
        let mut left = [0, 1].map(|x| films.amount(IVec3::new(x, 1, 0)));
        left.sort_unstable();
        assert_eq!(left, [0, 800]);
        still(&films);
    }

    /// With one place to go, a whole lake of water under oil doesn't each
    /// look for it: only the first few do.
    #[test]
    fn a_lake_with_nowhere_to_go_looks_once() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(29, 3, 29));
        full(&mut grid, IVec3::ZERO, IVec3::new(29, 1, 29), WATER);
        full(&mut grid, IVec3::Y * 2, IVec3::new(29, 2, 29), OIL);
        full(&mut grid, IVec3::new(7, 0, 9), IVec3::new(7, 0, 9), OIL);
        let region = Region::find(&grid, water_and_oil(&grid), IVec3::Y * 2, REGION);
        assert_eq!(region.parts.len(), 30 * 30 * 3);
        let (moves, looked) = region.moves();
        assert_eq!(moves.len(), 1);
        let parts = region.parts.len();
        assert!(looked <= 3 * parts, "{looked}");
        // And all of what a step looks at counts.
        let mut touching = HashMap::from([(IVec3::Y * 2, 0)]);
        let looks = super::settle(
            &mut grid,
            &mut touching,
            0,
            |_, _| true,
            REGION,
            &mut Vec::new(),
        );
        assert!((parts..20 * parts).contains(&looks), "{looks}");
        // Toward the tick's budget too, though few cells are active.
        let mut sim = Simulation::default();
        sim.wake(&grid, IVec3::new(7, 0, 9));
        let ticks = (0..10).map(|_| {
            let active = sim.active();
            let report = sim.tick(&mut grid, fluids, 0.05, usize::MAX);
            report.stepped.saturating_sub(active)
        });
        let most = ticks.max();
        assert!(most >= Some(parts / LOOKS_PER_VISIT), "{most:?}");

        // Nor does a level where none has room to empty, or one under too
        // little oil to fill it.
        for (water, oil) in [(999, FULL_FLUID), (600, 300)] {
            for (x, z) in (0..30).flat_map(|x| (0..30).map(move |z| (x, z))) {
                let cells = [(0, WATER, FULL_FLUID), (1, WATER, water), (2, OIL, oil)];
                for (y, kind, amount) in cells {
                    let part = Cell::Fluid(kind, amount, FULL_FLUID);
                    grid.cells.insert(IVec3::new(x, y, z), part);
                }
            }
            let region = Region::find(&grid, water_and_oil(&grid), IVec3::Y * 2, REGION);
            let (moves, looked) = region.moves();
            assert!(moves.is_empty(), "{water}");
            assert!(
                (parts / 2..4 * parts).contains(&looked),
                "{water}: {looked}"
            );
        }
    }

    /// Nor does each cell beside wet slabs look through all of those, or each
    /// of a level that's too light for a lower one look for that.
    #[test]
    fn what_has_been_tried_is_not_looked_for_again() {
        let mut pool = grid(IVec3::ZERO, IVec3::new(19, 2, 19));
        full(&mut pool, IVec3::ZERO, IVec3::new(19, 0, 19), WATER);
        full(&mut pool, IVec3::Y, IVec3::new(19, 1, 19), OIL);
        for (x, z) in (20..60).flat_map(|x| (-20..40).map(move |z| (x, z))) {
            let wet = Cell::Fluid(WATER, 500, 500);
            pool.cells.insert(IVec3::new(x, 0, z), wet);
        }
        let counted = Counted::new(&pool);
        Region::find(&counted, water_and_oil(&pool), IVec3::Y, REGION);
        assert!(counted.looked.get() < 60_000, "{}", counted.looked.get());

        let mut ledge = grid(IVec3::Y, IVec3::new(19, 3, 19));
        full(&mut ledge, IVec3::Y * 2, IVec3::new(19, 2, 19), OIL);
        for (x, z) in (0..20).flat_map(|x| (0..20).map(move |z| (x, z))) {
            let film = Cell::Fluid(WATER, 1, FULL_FLUID);
            ledge.cells.insert(IVec3::new(x, 1, z), film);
        }
        full(&mut ledge, IVec3::ZERO, IVec3::ZERO, OIL);
        full(&mut ledge, IVec3::Y, IVec3::Y, OIL);
        let region = Region::find(&ledge, water_and_oil(&ledge), IVec3::Y * 2, REGION);
        let (_, looked) = region.moves();
        assert!(looked < 10_000, "{looked}");

        // A pond over oil that has room for only a little.
        let mut pond = grid(IVec3::ZERO, IVec3::new(19, 1, 19));
        full(&mut pond, IVec3::ZERO, IVec3::new(19, 1, 19), OIL);
        let slick = Cell::Fluid(OIL, 500, FULL_FLUID);
        pond.cells.insert(IVec3::new(9, 1, 9), slick);
        pond.open(IVec3::Y * 4, IVec3::new(19, 5, 19));
        full(&mut pond, IVec3::Y * 4, IVec3::new(19, 4, 19), WATER);
        pond.open(IVec3::Y * 2, IVec3::Y * 3);
        full(&mut pond, IVec3::ZERO, IVec3::Y * 3, WATER);
        let region = Region::find(&pond, water_and_oil(&pond), IVec3::Y, REGION);
        let (moves, looked) = region.moves();
        assert!(moves.len() < 5, "{}", moves.len());
        assert!(looked < 10_000, "{looked}");
    }

    /// What water pushes away rises a little in each of the nearest cells with
    /// room, but none level with where the water was.
    #[test]
    fn what_is_pushed_away_rises_a_little_in_each() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(5, 1, 5));
        full(&mut grid, IVec3::ZERO, IVec3::new(5, 0, 5), OIL);
        for (x, z) in (0..6).flat_map(|x| (0..6).map(move |z| (x, z))) {
            let slick = Cell::Fluid(OIL, 400, FULL_FLUID);
            grid.cells.insert(IVec3::new(x, 1, z), slick);
        }
        // Beside the column of water, oil up to its top.
        grid.open(IVec3::ZERO, IVec3::new(1, 3, 0));
        full(&mut grid, IVec3::ZERO, IVec3::Y * 2, WATER);
        full(&mut grid, IVec3::X, IVec3::new(1, 1, 0), OIL);
        let beside = Cell::Fluid(OIL, 100, FULL_FLUID);
        grid.cells.insert(IVec3::new(1, 2, 0), beside);
        let region = Region::find(&grid, water_and_oil(&grid), IVec3::ZERO, REGION);
        let part = |pos| region.parts.iter().position(|part| part.pos == pos);
        // (All of the column pushes.)
        let from = part(IVec3::ZERO).unwrap();
        let to = part(IVec3::X).unwrap();
        let (rise, _) = region.rise(to, region.head(from), &vec![false; region.parts.len()]);
        let rise = rise.unwrap();
        let shares = || rise.iter().map(|&(_, share)| share);
        assert_eq!(shares().sum::<u16>(), FULL_FLUID);
        assert!(rise.len() >= 8, "{rise:?}");
        assert!(shares().max() <= shares().min().map(|least| least + 1));
        assert!(rise.iter().all(|&(at, _)| region.parts[at].pos.y == 1));
    }

    /// Nor does it go through a stream to room far under the pool.
    #[test]
    fn nothing_is_pushed_down_a_stream() {
        let mut grid = grid(IVec3::ZERO, IVec3::X * 3);
        grid.open(IVec3::Y, IVec3::Y * 4);
        grid.open(IVec3::Y * 4, IVec3::new(3, 4, 0));
        grid.open(IVec3::new(3, 5, 0), IVec3::new(3, 6, 0));
        full(&mut grid, IVec3::new(1, 4, 0), IVec3::new(3, 4, 0), OIL);
        full(&mut grid, IVec3::new(3, 5, 0), IVec3::new(3, 6, 0), WATER);
        for y in 0..5 {
            let kind = if y == 0 { OIL } else { WATER };
            let half = Cell::Fluid(kind, 500, FULL_FLUID);
            grid.cells.insert(IVec3::Y * y, half);
        }
        let start = IVec3::new(3, 4, 0);
        let region = Region::find(&grid, water_and_oil(&grid), start, REGION);
        assert_eq!(region.room, Some(0));
        let to = region.parts.iter().position(|part| part.pos == start);
        let (rise, _) = region.rise(to.unwrap(), 6, &vec![false; region.parts.len()]);
        assert_eq!(rise, Some(Vec::new()));
    }

    /// What water in a shaft sinks through goes out to the pool beside it, on
    /// top of that if it's full, and past water between them: the column over
    /// it reaches higher.
    #[test]
    fn a_column_pushes_oil_out_of_a_shaft() {
        for plugged in [false, true] {
            let mut grid = grid(IVec3::ZERO, IVec3::Y * 4);
            grid.open(IVec3::ZERO, IVec3::X * 4);
            grid.open(IVec3::X * 2, IVec3::new(4, 4, 0));
            full(&mut grid, IVec3::ZERO, IVec3::X * 4, OIL);
            full(&mut grid, IVec3::new(2, 1, 0), IVec3::new(4, 1, 0), OIL);
            full(&mut grid, IVec3::Y, IVec3::Y * 3, WATER);
            if plugged {
                full(&mut grid, IVec3::X, IVec3::X, WATER);
            }
            let mut changed = Vec::new();
            let looks = sink_columns(&mut grid, [IVec3::Y], |_, _| true, &mut changed);
            assert!(looks > 0);
            let shaft = (0..5).filter(|&y| kind_at(&grid, IVec3::Y * y) == Some(OIL));
            assert_eq!(shaft.count(), 0, "plugged: {plugged}");
            let on: u16 = (2..5).map(|x| grid.amount(IVec3::new(x, 2, 0))).sum();
            assert_eq!(on, FULL_FLUID, "plugged: {plugged}");
            // (At once, with the rest of the column still to come down.)
            assert_eq!(kind_at(&grid, IVec3::Y * 3), Some(WATER));
        }
    }

    /// A lake of water over oil with no room doesn't look through all of the
    /// oil for each cell that sinks.
    #[test]
    fn a_lake_looks_for_room_once() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(19, 2, 19));
        full(&mut grid, IVec3::ZERO, IVec3::new(19, 1, 19), OIL);
        full(&mut grid, IVec3::Y * 2, IVec3::new(19, 2, 19), WATER);
        let starts = (0..20).flat_map(|x| (0..20).map(move |z| IVec3::new(x, 2, z)));
        let looks = sink_columns(&mut grid, starts, |_, _| true, &mut Vec::new());
        assert_eq!(by_height(&grid, WATER, 3), [0, 400_000, 0]);
        assert!(looks < 60_000, "{looks}");
    }

    /// Water poured into one end of a pool of oil spreads out over the floor
    /// while more falls through it, down a drain at the other: it doesn't pile
    /// up, or go over the rim.
    #[test]
    fn water_spreads_beside_a_stream_down_a_drain() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(11, 9, 2));
        full(&mut grid, IVec3::ZERO, IVec3::new(11, 2, 2), OIL);
        grid.open(IVec3::new(0, -6, 1), IVec3::new(0, -1, 1));
        grid.open(IVec3::new(0, -9, 0), IVec3::new(31, -7, 22));
        let mut sim = Simulation::default();
        for tick in 0..3600 {
            for (x, amount, every) in [(0, 200, 6), (11, FULL_FLUID, 30)] {
                let pos = IVec3::new(x, 8, 1);
                if tick % every == 0 && grid.cell(pos) == Some(Cell::OPEN) {
                    pour(&mut grid, &mut sim, pos, WATER, amount);
                }
            }
            sim.tick(&mut grid, fluids, 1.0 / 60.0, usize::MAX);
            let heap: u32 = (grid.cells.keys())
                .filter(|&&pos| (1..7).contains(&pos.y) && kind_at(&grid, pos) == Some(WATER))
                .map(|&pos| u32::from(grid.amount(pos)))
                .sum();
            assert!(heap < 8000, "{heap} over the floor after {tick}");
        }
        // (Nor is the oil pushed down the drain.)
        let oil: u32 = (grid.cells.keys())
            .filter(|&&pos| pos.y >= 0 && kind_at(&grid, pos) == Some(OIL))
            .map(|&pos| u32::from(grid.amount(pos)))
            .sum();
        assert!(oil > 80_000, "{oil} left");
    }

    /// In a pool bigger than a region, water still gets away from under
    /// where it's poured, a region at a time.
    #[test]
    fn water_spreads_past_a_region() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(14, 9, 14));
        full(&mut grid, IVec3::ZERO, IVec3::new(14, 2, 14), OIL);
        let mut sim = Simulation::default();
        sim.limits.region = 100;
        for _ in 0..80 {
            pour(&mut grid, &mut sim, IVec3::new(7, 8, 7), WATER, FULL_FLUID);
            for _ in 0..20 {
                sim.tick(&mut grid, fluids, 0.05, usize::MAX);
            }
        }
        settle(&mut grid, &mut sim, 8000);
        assert_eq!(on_oil(&grid), 0);
        let water = by_height(&grid, WATER, 10);
        assert!(water[0] >= 60_000 && water[2] == 0, "{water:?}");
    }

    /// Poured in the corner of a pool several regions wide, nearly all of it
    /// gets to the floor, the far corner's too, and no block of it is left
    /// on oil.
    #[test]
    fn water_crosses_a_pool_of_a_few_regions() {
        let mut grid = grid(IVec3::ZERO, IVec3::new(29, 9, 29));
        full(&mut grid, IVec3::ZERO, IVec3::new(29, 1, 29), OIL);
        let mut sim = Simulation::default();
        sim.limits.region = 1024;
        for _ in 0..700 {
            pour(&mut grid, &mut sim, IVec3::new(1, 8, 1), WATER, FULL_FLUID);
            for _ in 0..3 {
                sim.tick(&mut grid, fluids, 0.05, usize::MAX);
            }
        }
        settle(&mut grid, &mut sim, 8000);
        assert!(on_oil(&grid) < FULL_FLUID.into());
        let water = by_height(&grid, WATER, 10);
        assert!(water[0] >= 670_000, "{water:?}");
    }

    /// Where fluids touch gets its turn in the order it was noted, so what's
    /// noted anew every step doesn't keep the rest waiting.
    #[test]
    fn those_noted_first_settle_first() {
        // Water a block higher than the oil beside it, in three places.
        let mut grid = grid(IVec3::ZERO, IVec3::new(7, 1, 0));
        for x in [0, 3, 6] {
            full(&mut grid, IVec3::X * x, IVec3::new(x, 1, 0), WATER);
            full(&mut grid, IVec3::X * (x + 1), IVec3::new(x + 1, 1, 0), OIL);
        }
        for x in [2, 5] {
            grid.cells.remove(&IVec3::new(x, 0, 0));
            grid.cells.remove(&IVec3::new(x, 1, 0));
        }
        let mut touching = HashMap::from([(IVec3::ZERO, 5), (IVec3::X * 3, 5), (IVec3::X * 6, 2)]);
        // With time for two of them.
        super::settle(&mut grid, &mut touching, 9, |_, _| true, 4, &mut Vec::new());
        assert_eq!(kind_at(&grid, IVec3::X * 7), Some(WATER));
        // (And the one left keeps its turn.)
        assert_eq!(touching.values().collect::<Vec<_>>(), [&5]);
        assert_eq!(by_height(&grid, WATER, 2), [5000, 1000]);
    }

    /// Water poured in one corner of a wide floor of it comes up under the
    /// oil in a shaft at the other, though its levelling takes several ticks.
    #[test]
    fn water_goes_round_a_wide_bend_on_any_budget() {
        for budget in [64, usize::MAX] {
            let far = IVec3::new(60, 0, 60);
            let mut grid = grid(IVec3::ZERO, far);
            grid.open(IVec3::ZERO, IVec3::Y * 12);
            grid.open(far, far + IVec3::Y * 12);
            full(&mut grid, IVec3::ZERO, far, WATER);
            full(&mut grid, far + IVec3::Y, far + IVec3::Y * 3, OIL);
            let mut sim = Simulation::default();
            for _ in 0..6 {
                pour(&mut grid, &mut sim, IVec3::Y * 12, WATER, FULL_FLUID);
                for _ in 0..40_000 {
                    if sim.active() == 0 {
                        break;
                    }
                    sim.tick(&mut grid, fluids, 0.05, budget);
                }
            }
            let ends = [column(&grid, 0, 0, 8), column(&grid, 60, 60, 8)];
            // (On both sides, since some of the oil goes up the other.)
            let ends = ends.map(|end| end.trim_end_matches('.').to_owned());
            let water = ends.iter().all(|end| end.trim_end_matches('O') == "WWWW");
            assert!(water, "{budget}: {ends:?}");
        }
    }

    /// What waits on two pools of oil gathers, once they're joined by more
    /// oil far under it.
    #[test]
    fn what_waits_apart_gathers_once_joined() {
        let mut grid = grid(IVec3::ZERO, IVec3::Y * 6);
        grid.open(IVec3::X * 2, IVec3::new(2, 6, 0));
        let tops = [IVec3::Y * 5, IVec3::new(2, 5, 0)];
        for top in tops {
            full(&mut grid, top.with_y(0), top - IVec3::Y, OIL);
            grid.cells.insert(top, Cell::Fluid(WATER, 400, FULL_FLUID));
        }
        still(&grid);
        let mut sim = Simulation::default();
        grid.cells.insert(IVec3::X, Cell::OPEN);
        pour(&mut grid, &mut sim, IVec3::X, OIL, FULL_FLUID);
        settle(&mut grid, &mut sim, 4000);
        let mut waits = tops.map(|top| grid.amount(top));
        waits.sort();
        assert_eq!(waits, [0, 800]);
        still(&grid);
    }

    /// Water beside oil goes down once that's joined to a deeper pool, though
    /// what changed is far from where they touch.
    #[test]
    fn water_goes_down_far_along_the_oil_beside_it() {
        let mut grid = grid(IVec3::Y, IVec3::new(6, 1, 0));
        grid.open(IVec3::X * 8, IVec3::new(8, 1, 0));
        full(&mut grid, IVec3::Y, IVec3::new(1, 1, 0), WATER);
        full(&mut grid, IVec3::new(2, 1, 0), IVec3::new(6, 1, 0), OIL);
        full(&mut grid, IVec3::X * 8, IVec3::new(8, 1, 0), OIL);
        still(&grid);
        let mut sim = Simulation::default();
        let gap = IVec3::new(7, 1, 0);
        grid.cells.insert(gap, Cell::OPEN);
        pour(&mut grid, &mut sim, gap, OIL, FULL_FLUID);
        settle(&mut grid, &mut sim, 4000);
        assert_eq!(by_height(&grid, WATER, 2), [1000, 1000]);
        still(&grid);
    }

    /// A tank of water higher than a region reaches still drains under the
    /// oil it opens to.
    #[test]
    fn a_high_tank_drains_under_oil() {
        let mut grid = grid(IVec3::new(0, 2, 0), IVec3::new(1, 30, 1));
        grid.open(IVec3::new(2, 2, 0), IVec3::new(2, 2, 0));
        grid.open(IVec3::new(3, 0, 0), IVec3::new(8, 6, 3));
        full(&mut grid, IVec3::Y * 2, IVec3::new(1, 29, 1), WATER);
        full(&mut grid, IVec3::X * 3, IVec3::new(8, 3, 3), OIL);
        let mut sim = Simulation::default();
        sim.limits.region = 40;
        sim.wake_around(&grid, IVec3::new(2, 2, 0));
        settle(&mut grid, &mut sim, 20_000);
        let water = by_height(&grid, WATER, 31);
        assert!(water[0] + water[1] > 24_000, "{water:?}");
    }

    /// How long ticks take while water pours into a big pool of oil, and
    /// then while it settles, beside oil poured in as fast.
    #[test]
    #[ignore = "prints how long ticks take"]
    fn a_stream_into_a_big_pool_of_oil() {
        for size in [40, 100, 160] {
            for kind in [OIL, WATER] {
                let mut grid = grid(IVec3::ZERO, IVec3::new(size, 9, size));
                full(&mut grid, IVec3::ZERO, IVec3::new(size, 3, size), OIL);
                let mut sim = Simulation::default();
                let mut times = [Vec::new(), Vec::new()];
                let mut settled = None;
                for tick in 0..64 * 300 {
                    // Six blocks a second for twenty seconds.
                    let spout = IVec3::new(size / 2, 9, size / 2);
                    if tick < 64 * 20 && tick % 11 == 0 && grid.cell(spout) == Some(Cell::OPEN) {
                        pour(&mut grid, &mut sim, spout, kind, FULL_FLUID);
                    }
                    let start = std::time::Instant::now();
                    sim.tick(&mut grid, fluids, 1.0 / 64.0, 4096);
                    times[usize::from(tick >= 64 * 20)].push(start.elapsed().as_secs_f64() * 1e3);
                    if tick > 64 * 20 && sim.active() == 0 {
                        settled = Some(tick as f32 / 64.0);
                        break;
                    }
                }
                for (when, mut times) in ["pouring", "settling"].into_iter().zip(times) {
                    let mean = times.iter().sum::<f64>() / times.len() as f64;
                    times.sort_by(f64::total_cmp);
                    println!(
                        "{size} across, {kind:?} {when}: mean {mean:.3} ms, p95 {:.3}, p99 {:.3}, worst {:.3}",
                        times[times.len() * 95 / 100],
                        times[times.len() * 99 / 100],
                        times[times.len() - 1],
                    );
                }
                println!(
                    "{size} across, {kind:?}: settled at {settled:?} s, {} active; water {:?}, {} on oil",
                    sim.active(),
                    by_height(&grid, WATER, 6),
                    on_oil(&grid),
                );
            }
        }
    }
}
