//! Layers: a denser fluid sinks through a lighter one and spreads out under
//! it, and the lighter one floats ([`CellView::sinks`], from the fluids'
//! `density`). A cell holds one fluid, so they trade places a cell at a
//! time. Three moves do it, each of which only ever lowers the denser
//! fluid, so they end:
//!
//! - **Sinking** ([`sink`]): denser fluid over a lighter one is afloat. It
//!   isn't at rest ([`super::stack::resting`]), so it has no stack and
//!   flows nowhere sideways, but goes down a cell, with all that's on it.
//!   (What lies on a full cell of it does flow: more than sinks in one
//!   place spreads over the pool, and sinks there.) What it pushes out of
//!   the way goes beside first, into cells with room, and only the rest up
//!   into the cell it left: so a stream shoves a pool's surface aside
//!   rather than lifting it up the stream. It never lifts more than it
//!   holds itself, so a trickle waits on top until there's enough of it.
//! - **Gathering**: afloat fluid too little to sink joins more of it on its
//!   level, or in a lower cell with room, so what can't sink is less than a
//!   block in one place and not a film over the whole pool.
//! - **Spreading**: a full cell of the denser fluid that's come to rest,
//!   on top of its column or beside the lighter one, trades places with the
//!   nearest cell of that lower down. So what sinks in one spot doesn't pile
//!   up there, but fills the bottom of the pool a layer at a time.
//!
//! The last two look through the cells of both fluids that touch
//! ([`Region`]), never above the level they start from: fluid doesn't climb
//! out of a pit to get to a lower one, but goes round a bend under it.
//! They're found from where the two fluids touch, which every body of either
//! knows of itself (see [`super::pool`]), so a change anywhere in one looks
//! again.
//!
//! They're made at the end of a step of the slower of the two
//! ([`super::Simulation::tick`]), right in the world, as reactions are:
//! water sinks through oil as slowly as oil gets out of its way, and the
//! slower one's longer steps aren't dropped for what changed under them.

use std::cmp::Reverse;

use bevy::platform::collections::{HashMap, HashSet};

use bevy::prelude::*;

use defaria_core::content::{BlockState, FULL_FLUID};

use super::{
    AROUND, Cell, CellView, Cells, SIDES, added, fill, room,
    stack::{Counted, room_of},
};

/// The most cells of two touching fluids looked through at once, the
/// nearest to where they touch.
pub const REGION: usize = 4096;

/// The most cells of a column that sink at once.
const COLUMN: i32 = 64;

/// The most cells that gather or spread in a region a step: a quarter of
/// those that would, up to this many.
const MOST_MOVES: usize = 16;

/// Whether `below` holds a whole block's room of a fluid `kind` sinks
/// through.
pub fn lighter(cells: &impl CellView, kind: BlockState, below: Option<Cell>) -> bool {
    matches!(below, Some(Cell::Fluid(other, _, FULL_FLUID))
        if other != kind && cells.sinks(kind, other))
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

/// `a` and `b`, the denser first, if they settle in layers.
pub fn ordered(
    cells: &impl CellView,
    a: BlockState,
    b: BlockState,
) -> Option<(BlockState, BlockState)> {
    if a == b {
        None
    } else if cells.sinks(a, b) {
        Some((a, b))
    } else {
        cells.sinks(b, a).then_some((b, a))
    }
}

/// The fluid at `pos`, if there's any.
pub fn kind_at(cells: &impl CellView, pos: IVec3) -> Option<BlockState> {
    match cells.cell(pos) {
        Some(Cell::Fluid(kind, ..)) => Some(kind),
        _ => None,
    }
}

/// What changes as the fluid at `pos` sinks a cell: `None` if it isn't
/// afloat, or would lift more of the lighter fluid than there is of it.
pub fn sink(cells: &impl CellView, pos: IVec3) -> Option<Vec<(IVec3, Cell)>> {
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
    for level in [below, pos] {
        if level == pos && left > amount {
            return None;
        }
        // Shared, those with the least room first, so the rest share what
        // they can't take.
        let mut beside: Vec<(u16, IVec3)> = (SIDES.iter())
            .filter_map(|&side| Some((room(light, cells.cell(level + side))?, level + side)))
            .collect();
        beside.sort_by_key(|&(room, at)| (room, at.x, at.z));
        let count = beside.len();
        for (i, (room, at)) in beside.into_iter().enumerate() {
            let share = left.div_ceil((count - i) as u16).min(room);
            if share > 0 {
                writes.push((at, added(light, cells.cell(at), share)));
                left -= share;
            }
        }
    }
    writes.push((pos, fill(light, left, FULL_FLUID)));
    Some(writes)
}

/// A cell of a [`Region`].
#[derive(Debug, Clone, Copy)]
struct Part {
    pos: IVec3,
    /// Whether it holds the denser of the two.
    heavy: bool,
    amount: u16,
    /// Whether there's room below it for what it holds, so it's falling:
    /// no place to go to or from.
    falling: bool,
    /// Whether it's the denser fluid, right over one it sinks through.
    afloat: bool,
    /// Whether it's the still top of its column: not under a full cell of
    /// its own, or beside open space (a heap or a stream, which runs off,
    /// and would lift the lighter fluid up itself).
    top: bool,
}

/// The cells of two fluids that touch, joined through each other, each with
/// a whole block's room.
#[derive(Debug)]
struct Region {
    parts: Vec<Part>,
    /// The parts around each, in the order of [`AROUND`].
    around: Vec<[Option<usize>; 6]>,
}

/// Something to move in a region: the cells it goes from and to.
type Move = (usize, usize);

impl Region {
    /// The region of `heavy` and `light` around `start`, about `most` cells
    /// of it at most, nearest first.
    fn find(
        cells: &impl CellView,
        heavy: BlockState,
        light: BlockState,
        start: IVec3,
        most: usize,
    ) -> Self {
        let held = |pos: IVec3| match cells.cell(pos) {
            Some(Cell::Fluid(kind, amount, FULL_FLUID)) if kind == heavy || kind == light => {
                Some((kind, amount))
            }
            _ => None,
        };
        let mut parts: Vec<Part> = Vec::new();
        let mut index: HashMap<IVec3, usize> = HashMap::new();
        let mut seen = HashSet::from([start]);
        let mut push = |parts: &mut Vec<Part>, pos: IVec3| {
            let Some((kind, amount)) = held(pos) else {
                return;
            };
            let here = Some(Cell::Fluid(kind, amount, FULL_FLUID));
            let below = cells.cell(pos - IVec3::Y);
            index.insert(pos, parts.len());
            parts.push(Part {
                pos,
                heavy: kind == heavy,
                amount,
                falling: room(kind, below).is_some(),
                afloat: kind == heavy && afloat(cells, kind, here, below),
                top: kind == heavy
                    && !matches!(cells.cell(pos + IVec3::Y),
                        Some(Cell::Fluid(k, FULL_FLUID, _)) if k == kind)
                    && !(SIDES.into_iter())
                        .any(|side| matches!(cells.cell(pos + side), Some(Cell::Open(_)))),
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
        let around = (parts.iter())
            .map(|part| AROUND.map(|offset| index.get(&(part.pos + offset)).copied()))
            .collect();
        Self { parts, around }
    }

    /// Whether `part`, afloat, has too little in it to sink on its own.
    fn waits(part: &Part) -> bool {
        part.heavy && part.afloat && part.amount < FULL_FLUID
    }

    /// Whether the part would spread to a lower cell: a full cell of the
    /// denser fluid at rest, on top of its column or beside the lighter one.
    /// (The top of a column goes first. But one can be too high to be in the
    /// region.)
    fn spreads(&self, i: usize) -> bool {
        let part = &self.parts[i];
        let light = |offset: usize| {
            self.around[i][offset].is_some_and(|i| AROUND[offset].y == 0 && !self.parts[i].heavy)
        };
        part.heavy
            && part.amount == FULL_FLUID
            && !part.afloat
            && !part.falling
            && (part.top || (0..AROUND.len()).any(light))
    }

    /// The order those that wait on one level gather in: each into one that
    /// comes after it.
    fn rank(part: &Part) -> (u16, i32, i32) {
        (part.amount, part.pos.x, part.pos.z)
    }

    /// Whether what's in `from` would go to `to`, if there's a way there.
    fn wants(from: &Part, to: &Part) -> bool {
        if to.falling {
            return false;
        }
        if !Self::waits(from) {
            return !to.heavy && to.pos.y < from.pos.y;
        }
        // (On its own level, into where there's more, so that they end up
        // in one place.)
        to.heavy
            && to.amount < FULL_FLUID
            && (to.pos.y < from.pos.y
                || (to.pos.y == from.pos.y && to.afloat && Self::rank(to) > Self::rank(from)))
    }

    /// The nearest part that `from` would go to, but those in `busy`,
    /// through the region no higher than `from`; and every part looked at.
    /// `seen` is who looked at each part last.
    fn way(&self, from: usize, busy: &[bool], seen: &mut [usize]) -> (Option<usize>, Vec<usize>) {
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
                if !busy[there] && Self::wants(&self.parts[from], &self.parts[there]) {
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
            .filter(|&i| Self::waits(&self.parts[i]) || self.spreads(i))
            .collect();
        // Highest first, and on a level those that others gather in last.
        movers.sort_unstable_by_key(|&i| {
            let part = &self.parts[i];
            (Reverse(part.pos.y), Self::rank(part))
        });
        let most = movers.len().div_ceil(4).min(MOST_MOVES);
        let mut busy = vec![false; count];
        let mut seen = vec![usize::MAX; count];
        // Where one that spreads, and one that waits, found nowhere to go.
        // The ones after it, if it looked at them, would look through some
        // of the same cells for some of the same places, so they don't:
        // with one place to go, a whole lake would look for it otherwise.
        let mut stuck = [vec![false; count], vec![false; count]];
        let mut moves = Vec::new();
        let mut looked = 0;
        for from in movers {
            if moves.len() == most {
                break;
            }
            let stuck = &mut stuck[usize::from(Self::waits(&self.parts[from]))];
            if busy[from] || stuck[from] {
                continue;
            }
            let (to, through) = self.way(from, &busy, &mut seen);
            looked += through.len();
            if let Some(to) = to {
                (busy[from], busy[to]) = (true, true);
                moves.push((from, to));
            } else {
                for part in through {
                    stuck[part] = true;
                }
            }
        }
        (moves, looked)
    }
}

/// The pairs of fluids, denser first, that the fluid at `pos` settles in
/// layers with, of those beside and under it.
fn pairs_at(cells: &impl CellView, pos: IVec3) -> Vec<(BlockState, BlockState)> {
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

/// Whether anything would sink, gather or spread where the fluid at `pos`
/// touches another. `looked` keeps what was found, for the next cells asked
/// about while the world is as it is.
pub fn would_settle(
    cells: &impl CellView,
    pos: IVec3,
    most: usize,
    looked: &mut HashMap<(BlockState, BlockState, IVec3), bool>,
) -> bool {
    if sink(cells, pos).is_some() {
        return true;
    }
    pairs_at(cells, pos).into_iter().any(|(heavy, light)| {
        if let Some(&settles) = looked.get(&(heavy, light, pos)) {
            return settles;
        }
        let region = Region::find(cells, heavy, light, pos, most);
        let settles = !region.moves().0.is_empty();
        looked.extend((region.parts.iter()).map(|part| ((heavy, light, part.pos), settles)));
        settles
    })
}

/// Makes the moves (see the module docs) of the fluids that touch at each
/// of `touching`, those `ours` says are this step's, pushing the cells they
/// change onto `changed`. Looks through at most about two regions of `most`
/// cells, and leaves in `touching` where it didn't get to. Returns how many
/// cells it looked at.
pub fn settle(
    cells: &mut impl Cells,
    touching: &mut HashSet<IVec3>,
    ours: impl Fn(BlockState, BlockState) -> bool,
    most: usize,
    changed: &mut Vec<IVec3>,
) -> usize {
    let mut starts: Vec<IVec3> = touching.drain().collect();
    starts.sort_unstable_by_key(|pos| (pos.y, pos.x, pos.z));
    // Bottom up, a column of it at once, each cell of it a cell: what it
    // sinks through goes up past all of it, if there's no way out beside.
    let mut sunk: HashSet<IVec3> = HashSet::new();
    for &start in &starts {
        for pos in (0..COLUMN).map(|up| start + IVec3::Y * up) {
            let (Some(heavy), Some(light)) = (kind_at(cells, pos), kind_at(cells, pos - IVec3::Y))
            else {
                break;
            };
            if !ours(heavy, light) || !sunk.insert(pos) {
                break;
            }
            let Some(writes) = sink(cells, pos) else {
                break;
            };
            for (at, cell) in writes {
                cells.set(at, cell);
                changed.push(at);
            }
        }
    }
    let mut looked: HashSet<(BlockState, BlockState, IVec3)> = HashSet::new();
    let mut left = 2 * most;
    let mut looks = sunk.len() * AROUND.len();
    for pos in starts {
        for (heavy, light) in pairs_at(cells, pos) {
            if !ours(heavy, light) || looked.contains(&(heavy, light, pos)) {
                continue;
            }
            if left == 0 {
                touching.insert(pos);
                break;
            }
            let counted = Counted::new(&*cells);
            let region = Region::find(&counted, heavy, light, pos, most);
            looks += counted.looked.get();
            left = left.saturating_sub(region.parts.len());
            looked.extend(region.parts.iter().map(|part| (heavy, light, part.pos)));
            let (moves, looked_at) = region.moves();
            looks += looked_at;
            for (from, to) in moves {
                let (from, to) = (region.parts[from], region.parts[to]);
                let (was, there) = if Region::waits(&from) {
                    let given = from.amount.min(FULL_FLUID - to.amount);
                    (
                        fill(heavy, from.amount - given, FULL_FLUID),
                        Cell::Fluid(heavy, to.amount + given, FULL_FLUID),
                    )
                } else {
                    (
                        Cell::Fluid(light, to.amount, FULL_FLUID),
                        Cell::Fluid(heavy, from.amount, FULL_FLUID),
                    )
                };
                cells.set(from.pos, was);
                cells.set(to.pos, there);
                changed.extend([from.pos, to.pos]);
            }
        }
    }
    looks
}

#[cfg(test)]
mod tests {
    use super::super::{
        Plan, Simulation, might_move,
        tests::{Grid, LAVA, OIL, WATER, fluids, pour, settle},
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
            settle(&mut grid, &mut sim, 8000);
            still(&grid);
            by_height(&grid, WATER, 10)
        };
        for budget in [40, 400, usize::MAX] {
            assert_eq!(run(budget), [8000, 0, 0, 400, 0, 0, 0, 0, 0, 0], "{budget}");
        }
    }

    /// Water goes under the oil in a bend between two shafts, and up into
    /// the other one, as far as in the first.
    #[test]
    fn water_goes_round_a_bend_under_oil() {
        let mut grid = grid(IVec3::ZERO, IVec3::Y * 12);
        grid.open(IVec3::X * 2, IVec3::new(2, 12, 0));
        for x in [0, 2] {
            full(&mut grid, IVec3::X * x, IVec3::new(x, 3, 0), OIL);
        }
        full(&mut grid, IVec3::X, IVec3::X, OIL);
        let mut sim = Simulation::default();
        for i in 0..5 {
            let y = IVec3::Y * (5 + i);
            pour(&mut grid, &mut sim, y, WATER, FULL_FLUID);
        }
        settle(&mut grid, &mut sim, 4000);
        assert_eq!(by_height(&grid, WATER, 3), [3000, 2000, 0]);
        still(&grid);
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
        let water = |at: &[(IVec3, u16)]| {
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
        let region = Region::find(&grid, WATER, OIL, IVec3::Y * 2, REGION);
        assert_eq!(region.parts.len(), 30 * 30 * 3);
        let (moves, looked) = region.moves();
        assert_eq!(moves.len(), 1);
        assert!(looked <= 3 * region.parts.len(), "{looked}");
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
