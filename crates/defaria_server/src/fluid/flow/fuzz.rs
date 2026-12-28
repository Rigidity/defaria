//! Random scenes, flowing with random edits, budgets and step lengths,
//! some levelling bodies a region of a few cells at a time (so even small
//! scenes have bodies bigger than a region) and some with a sea: fluid is
//! never made or lost (but by reactions and blocks placed into it, and what
//! the sea gives and takes in), every scene settles, and (levelling whole
//! bodies) [`might_move`] wakes exactly the cells that would move. Fluids
//! that don't react settle in layers in many scenes ([`Layers`]), and end
//! with nothing out of place ([`in_layers`]); and in all of a set of plainer
//! scenes made for it ([`layered_scenes_end_in_order`]).
//!
//! `FUZZ_N` sets how many scenes (200 by default, and as many with a pump
//! and an outlet), `FUZZ_START` the first, and `FUZZ_SEED` runs one scene by
//! its seed, as a failure prints it (with `FUZZ_MACHINES`, one with a pump):
//! `FUZZ_N=6000 cargo nextest run -p defaria_server flow::fuzz`. With
//! `FUZZ_LAYERS=none`, nothing sinks through anything in them.
//! `FUZZ_LAYERED` sets how many of the plainer scenes (100 by default), and
//! `FUZZ_LAYERED_SEED` runs one of those.

use std::collections::HashMap;

use bevy::prelude::*;

use defaria_core::{
    content::{BlockState, FULL_FLUID},
    perlin::splitmix64,
};

use super::layers::lifts;
use super::pool::{Limits, SeaLevel};
use super::tests::{Grid, LIFTS, OIL, WATER, fluids};
use super::{
    Cell, CellView, Cells, Plan, Reaction, SIDES, Simulation, fall, might_move, push_aside,
};

const LAVA: BlockState = BlockState(2);
const STONE: BlockState = BlockState(9);

/// Lava meeting water turns to stone.
const COOLS: Reaction = Reaction {
    fluid: LAVA,
    makes: STONE,
    at_least: 500,
    uses: 250,
    particles: None,
};

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u32) -> u32 {
        (splitmix64(&mut self.0) % n as u64) as u32
    }

    fn pick(&mut self, cells: &[IVec3]) -> IVec3 {
        cells[self.below(cells.len() as u32) as usize]
    }

    fn fluid(&mut self) -> BlockState {
        if self.below(3) == 0 { LAVA } else { WATER }
    }
}

fn total(grid: &Grid) -> u64 {
    [WATER, LAVA, OIL].map(|kind| grid.total(kind)).iter().sum()
}

fn fluid_cells(grid: &Grid) -> Vec<IVec3> {
    let mut cells: Vec<IVec3> = grid
        .cells
        .iter()
        .filter(|(_, cell)| matches!(cell, Cell::Fluid(..)))
        .map(|(pos, _)| *pos)
        .collect();
    cells.sort_by_key(|pos| (pos.y, pos.x, pos.z));
    cells
}

/// The fluid cells [`might_move`] says might move, as a chunk load asks,
/// a plan for each fluid shared by its cells, levelling bodies as `sim`
/// does.
fn movers(grid: &Grid, sim: &Simulation) -> Vec<IVec3> {
    let mut plans: HashMap<BlockState, Plan> = HashMap::new();
    fluid_cells(grid)
        .into_iter()
        .filter(|&pos| {
            let Some(Cell::Fluid(kind, ..)) = grid.cell(pos) else {
                unreachable!("a fluid cell");
            };
            might_move(
                grid,
                fluids(kind).unwrap(),
                pos,
                plans.entry(kind).or_insert_with(|| {
                    let mut plan = Plan::with_limits(sim.limits);
                    plan.sea = sim.sea;
                    plan
                }),
            )
        })
        .collect()
}

/// Which of [`LAVA`] and [`WATER`] sinks through the other, in a scene
/// where they don't react, and whether there's [`OIL`] too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layers {
    /// Neither: they stop where they meet.
    None,
    /// The slow one, through the quick one.
    LavaSinks,
    /// The quick one, through the slow one, as water does through oil.
    WaterSinks,
    /// Lava through water, and both through oil, which some of the lava is
    /// instead. Where lava and water react, both still sink through oil.
    Three,
}

impl Layers {
    /// One for a scene, by its seed. (Not by its dice, so scenes are the
    /// same whichever it is.)
    fn of(mut seed: u64) -> Self {
        match splitmix64(&mut seed) % 5 {
            0 => Self::None,
            1 => Self::LavaSinks,
            2 => Self::WaterSinks,
            _ => Self::Three,
        }
    }
}

/// A box of air, slabs' rooms and blocks, some of it unloaded, with full
/// bodies of water and lava and some partial cells of them; and its cells
/// that aren't blocks, for edits.
fn scene(rng: &mut Rng, layers: Layers) -> (Grid, Vec<IVec3>) {
    let mut grid = Grid::default();
    if rng.below(2) == 0 {
        grid.reactions = vec![(LAVA, WATER, COOLS)];
        if layers == Layers::Three {
            grid.sinks = vec![(LAVA, OIL), (WATER, OIL)];
        }
    } else {
        grid.sinks = match layers {
            Layers::None => vec![],
            Layers::LavaSinks => vec![(LAVA, WATER)],
            Layers::WaterSinks => vec![(WATER, LAVA)],
            Layers::Three => vec![(LAVA, WATER), (LAVA, OIL), (WATER, OIL)],
        };
    }
    // (By where it is and not the dice, as [`Layers::of`] has it.)
    let with_oil = |kind, at: IVec3| {
        let swaps = layers == Layers::Three && (at.x ^ at.y ^ at.z) & 1 == 0;
        if swaps && kind == LAVA { OIL } else { kind }
    };
    let size = IVec3::new(
        3 + rng.below(7) as i32,
        2 + rng.below(6) as i32,
        1 + rng.below(7) as i32,
    );
    // Half the scenes across a corner of four areas, so a body's levelling
    // carried on apart from its step meets the steps and searches of the
    // areas beside it (#383).
    let origin = if rng.below(2) == 0 {
        IVec3::ZERO
    } else {
        IVec3::new(super::AREA - 4, 0, super::AREA - 4)
    };
    for x in 0..size.x {
        for y in 0..size.y {
            for z in 0..size.z {
                let cell = match rng.below(14) {
                    0..3 => continue,
                    3 => Cell::Open(500),
                    4 => Cell::Open(900),
                    5 => Cell::Open(200),
                    _ => Cell::OPEN,
                };
                grid.cells.insert(origin + IVec3::new(x, y, z), cell);
            }
        }
    }
    let mut open: Vec<IVec3> = grid.cells.keys().copied().collect();
    open.sort_by_key(|pos| (pos.x, pos.y, pos.z));
    if open.is_empty() {
        return (grid, open);
    }
    for _ in 0..rng.below(4) {
        let pos = rng.pick(&open);
        grid.unloaded.insert(pos);
    }
    for _ in 0..rng.below(3) {
        let corner = rng.pick(&open);
        let kind = with_oil(rng.fluid(), corner);
        let far = corner
            + IVec3::new(
                rng.below(4) as i32,
                rng.below(3) as i32,
                rng.below(4) as i32,
            );
        for x in corner.x..=far.x {
            for y in corner.y..=far.y {
                for z in corner.z..=far.z {
                    let pos = IVec3::new(x, y, z);
                    if let (false, Some(&Cell::Open(room))) =
                        (grid.unloaded.contains(&pos), grid.cells.get(&pos))
                    {
                        grid.cells.insert(pos, Cell::Fluid(kind, room, room));
                    }
                }
            }
        }
    }
    for _ in 0..rng.below(10) + 1 {
        let pos = rng.pick(&open);
        let kind = with_oil(rng.fluid(), pos);
        if let (false, Some(&Cell::Open(room))) =
            (grid.unloaded.contains(&pos), grid.cells.get(&pos))
        {
            let amount = rng.below(room as u32) as u16 + 1;
            grid.cells.insert(pos, Cell::Fluid(kind, amount, room));
        }
    }
    (grid, open)
}

/// One edit, as the server makes it: a block placed (pushing its fluid
/// aside) or broken, a slab put in a cell (keeping what fits, pushing the
/// rest aside) or broken out of one, a cell loaded or unloaded, or water
/// poured. Returns what it lost and what it added.
fn edit(grid: &mut Grid, sim: &mut Simulation, rng: &mut Rng, open: &[IVec3]) -> (u64, u64) {
    let pos = rng.pick(open);
    match rng.below(5) {
        0 if !grid.unloaded.contains(&pos) => {
            let cell = grid.cell(pos);
            grid.cells.insert(pos, Cell::Closed);
            let mut lost = 0;
            if let Some(Cell::Fluid(kind, amount, _)) = cell {
                let (deleted, into) = push_aside(
                    grid,
                    pos,
                    kind,
                    amount,
                    &bevy::platform::collections::HashSet::new(),
                );
                for at in into {
                    sim.wake_around(grid, at);
                }
                lost = deleted as u64;
            }
            sim.wake_around(grid, pos);
            (lost, 0)
        }
        1 if !grid.unloaded.contains(&pos) && grid.cell(pos) == Some(Cell::Closed) => {
            grid.cells.insert(pos, Cell::OPEN);
            sim.wake_around(grid, pos);
            (0, 0)
        }
        2 => {
            if grid.unloaded.remove(&pos) {
                sim.wake_around(grid, pos);
            } else if !matches!(grid.cell(pos), Some(Cell::Fluid(..))) {
                grid.unloaded.insert(pos);
            }
            (0, 0)
        }
        3 => {
            let Some(Cell::Open(room)) = grid.cell(pos) else {
                return (0, 0);
            };
            let amount = rng.below(room as u32) as u16 + 1;
            grid.set(pos, Cell::Fluid(WATER, amount, room));
            sim.wake_around(grid, pos);
            (0, amount as u64)
        }
        4 if !grid.unloaded.contains(&pos) => {
            let half = FULL_FLUID / 2;
            let (cell, lost) = match grid.cell(pos) {
                Some(Cell::Open(FULL_FLUID)) => (Cell::Open(half), 0),
                Some(Cell::Open(room)) => (Cell::Open(FULL_FLUID.max(room)), 0),
                Some(Cell::Fluid(kind, amount, FULL_FLUID)) => {
                    let kept = amount.min(half);
                    grid.cells.insert(pos, Cell::Fluid(kind, kept, half));
                    let (deleted, into) = push_aside(
                        grid,
                        pos,
                        kind,
                        amount - kept,
                        &bevy::platform::collections::HashSet::new(),
                    );
                    for at in into {
                        sim.wake_around(grid, at);
                    }
                    (Cell::Fluid(kind, kept, half), deleted as u64)
                }
                Some(Cell::Fluid(kind, amount, _)) => (Cell::Fluid(kind, amount, FULL_FLUID), 0),
                _ => return (0, 0),
            };
            grid.cells.insert(pos, cell);
            sim.wake_around(grid, pos);
            (lost, 0)
        }
        _ => (0, 0),
    }
}

/// Waking every fluid cell of `grid` and waking only those [`might_move`]
/// says might move step the same, a tick each from fresh simulations,
/// once nothing is falling (a chunk loads with its fluid at rest). (Not
/// with bodies levelled a region of a few cells at a time: which region
/// levels depends on where it was started from. And a tick is too short for
/// anything to settle in layers: `layers` tests that what loads does.)
fn wakes_agree(grid: &Grid, like: &Simulation, seed: u64, tick: usize) {
    if like.limits != Limits::default() {
        return;
    }
    // (Nor where something's about to react.)
    let reacting = !grid.reactions.is_empty();
    let mut meetings = Vec::new();
    let falling = fluid_cells(grid).into_iter().any(|pos| {
        let Some(Cell::Fluid(kind, ..)) = grid.cell(pos) else {
            unreachable!("a fluid cell");
        };
        fall(grid, fluids(kind).unwrap(), pos, &mut meetings).is_some()
    });
    if falling || (reacting && !meetings.is_empty()) {
        return;
    }
    let (mut all, mut some) = (grid.clone(), grid.clone());
    let fresh = || Simulation {
        sea: like.sea,
        limits: like.limits,
        ..Simulation::default()
    };
    let (mut all_sim, mut some_sim) = (fresh(), fresh());
    for pos in fluid_cells(grid) {
        all_sim.wake(&all, pos);
    }
    for pos in movers(grid, like) {
        some_sim.wake(&some, pos);
    }
    all_sim.tick(&mut all, fluids, 0.05, usize::MAX);
    some_sim.tick(&mut some, fluids, 0.05, usize::MAX);
    let differ: Vec<_> = all
        .cells
        .iter()
        .filter(|(pos, cell)| some.cells.get(*pos) != Some(*cell))
        .map(|(pos, cell)| (*pos, grid.cell(*pos), *cell, some.cell(*pos)))
        .collect();
    assert!(
        differ.is_empty(),
        "seed {seed:#x}, tick {tick}: waking all and waking movers differ \
         (where, before, all woken, movers woken): {differ:?} ({:?}, sea {:?})",
        like.limits,
        like.sea
    );
}

/// A pump and an outlet of water, joined by a tank, as in the game: they
/// change cells between ticks, whatever step is under way.
struct Moving {
    rng: Rng,
    pump: IVec3,
    outlet: IVec3,
    tank: u64,
}

impl Moving {
    fn new(seed: u64, open: &[IVec3]) -> Self {
        // (Its own dice, so scenes are the same with and without it.)
        let mut rng = Rng(!seed);
        let (pump, outlet) = (rng.pick(open), rng.pick(open));
        Self {
            rng,
            pump,
            outlet,
            tank: 0,
        }
    }
}

/// Runs the pump and the outlet for a tick, a random amount each, now and
/// then somewhere else.
fn machine(grid: &mut Grid, sim: &mut Simulation, moving: &mut Moving, open: &[IVec3]) {
    if moving.rng.below(50) == 0 {
        (moving.pump, moving.outlet) = (moving.rng.pick(open), moving.rng.pick(open));
    }
    let most = moving.rng.below(200) as u16 + 1;
    if let Some(Cell::Fluid(WATER, amount, room)) = grid.cell(moving.pump) {
        let taken = amount.min(most);
        grid.set(moving.pump, super::fill(WATER, amount - taken, room));
        moving.tank += u64::from(taken);
        sim.wake_around(grid, moving.pump);
    }
    let cell = grid.cell(moving.outlet);
    let room = super::room(WATER, cell).unwrap_or(0);
    let poured = room.min(most).min(moving.tank.min(1000) as u16);
    if poured > 0 {
        grid.set(moving.outlet, super::added(WATER, cell, poured));
        moving.tank -= u64::from(poured);
        sim.wake_around(grid, moving.outlet);
    }
}

/// The cells of `kind` at rest on the level of `pos`, that one first, joined
/// to it through `light`, and how much each holds; and every cell of the two
/// on that level.
fn level_of(
    grid: &Grid,
    pos: IVec3,
    kind: BlockState,
    light: BlockState,
) -> (Vec<(IVec3, u16)>, Vec<IVec3>) {
    let mut level = vec![pos];
    let mut found = Vec::new();
    let mut next = 0;
    while next < level.len() {
        let here = level[next];
        next += 1;
        let below = grid.cell(here - IVec3::Y);
        let floats = matches!(below, Some(Cell::Fluid(k, _, FULL_FLUID)) if k != kind
            && grid.sinks(kind, k).is_some());
        if let Some(Cell::Fluid(k, amount, _)) = grid.cell(here)
            && k == kind
            && !floats
            && super::room(kind, below).is_none()
        {
            found.push((here, amount));
        }
        for there in SIDES.map(|side| here + side) {
            if matches!(grid.cell(there), Some(Cell::Fluid(k, _, FULL_FLUID))
                if k == kind || k == light)
                && !level.contains(&there)
            {
                level.push(there);
            }
        }
    }
    (found, level)
}

/// Checks that, settled, no cell of a denser fluid lies on as much of a
/// lighter one it sinks through, or less, and what's too little to sink
/// isn't beside more of it that is too. And if regions are `whole`, by a
/// search of its own: that no cell on top of its column (with what it takes
/// along from its level), or full and beside the lighter fluid, has a lower
/// cell of that to go to; that what's too little to sink has no lower cell
/// with room, or more of it on its level; and that no cell under the lighter
/// fluid has room for what's in it on its level, once none of it is leaving
/// that, if there's enough of the lighter to fill the level and cover it.
fn in_layers(grid: &Grid, whole: bool, seed: u64) {
    let held = |pos: IVec3| match grid.cell(pos) {
        Some(Cell::Fluid(kind, amount, FULL_FLUID)) => Some((kind, amount)),
        _ => None,
    };
    let afloat = |pos: IVec3| match (held(pos), held(pos - IVec3::Y)) {
        (Some((kind, amount)), Some((under, _))) if grid.sinks(kind, under).is_some() => {
            Some((kind, amount))
        }
        _ => None,
    };
    for pos in fluid_cells(grid) {
        let Some((kind, amount)) = held(pos) else {
            continue;
        };
        let waits = afloat(pos).is_some();
        if waits {
            let under = held(pos - IVec3::Y).map_or(0, |(_, amount)| amount);
            let sinks = lifts(amount, under, LIFTS);
            assert!(!sinks, "seed {seed:#x}: left unsunk at {pos}");
            let beside = (SIDES.into_iter())
                .find(|&side| afloat(pos + side).is_some_and(|(other, _)| other == kind));
            assert_eq!(beside, None, "seed {seed:#x}: left apart at {pos}");
        }
        if !whole {
            continue;
        }
        // Nor does more of a lighter one hang over a cell of it that has room
        // on its level.
        let leaves = |there: IVec3, dregs: u16| {
            let runs = |side| {
                let (slabs, most) = (&mut default(), usize::MAX);
                super::layers::runs_out(grid, kind, there + side, dregs, most, slabs)
            };
            held(there).is_some_and(|(k, _)| k == kind) && SIDES.into_iter().any(runs)
        };
        if !waits
            && amount < FULL_FLUID
            && let Some((light, _)) = held(pos + IVec3::Y)
            && let Some(sinks) = grid.sinks(kind, light)
        {
            let (rest, level) = level_of(grid, pos, kind, light);
            let film = u32::from(sinks.film) * level.len() as u32;
            let room: u32 = (rest.iter().skip(1))
                .map(|&(_, amount)| u32::from(FULL_FLUID - amount))
                .sum();
            // (Enough of it to fill the level, and lie over it all; or where
            // `kind` is running out, next to none left of that,
            // and more than a film over some of it.)
            let space: u32 = (level.iter())
                .map(|&there| u32::from(FULL_FLUID - grid.amount(there)))
                .sum();
            let over = |there: IVec3| -> u32 {
                (1..)
                    .map_while(|up| held(there + IVec3::Y * up))
                    .take_while(|&(k, _)| k == light)
                    .map(|(_, amount)| u32::from(amount))
                    .sum()
            };
            let denser: Vec<u32> = (level.iter().filter_map(|&there| held(there)))
                .filter(|&(k, _)| k == kind)
                .map(|(_, amount)| amount.into())
                .collect();
            let enough = if level.iter().any(|&there| leaves(there, sinks.dregs())) {
                let thick = |&there: &IVec3| over(there) > sinks.film.into();
                let dregs = u32::from(sinks.dregs()) * denser.len() as u32;
                denser.iter().sum::<u32>() <= dregs.max(super::layers::DREGS)
                    && level.iter().any(thick)
            } else {
                level.iter().map(|&there| over(there)).sum::<u32>() >= space + film
            };
            assert!(
                !enough || room < u32::from(amount),
                "seed {seed:#x}: {light:?} hangs over {pos}"
            );
        }
        for &(_, light) in grid.sinks.iter().filter(|(heavy, _)| *heavy == kind) {
            let is = |pos: IVec3, kind| held(pos).is_some_and(|(k, _)| k == kind);
            let top = held(pos + IVec3::Y) != Some((kind, FULL_FLUID))
                && !(SIDES.into_iter())
                    .any(|side| matches!(grid.cell(pos + side), Some(Cell::Open(_))));
            let beside = amount == FULL_FLUID && SIDES.iter().any(|&side| is(pos + side, light));
            if !waits && !top && !beside {
                continue;
            }
            let (level, _) = level_of(grid, pos, kind, light);
            let total: u32 = level.iter().map(|&(_, amount)| u32::from(amount)).sum();
            let total = total.min(u32::from(FULL_FLUID)) as u16;
            let mut seen = vec![pos];
            let mut next = 0;
            while next < seen.len() {
                let here = seen[next];
                next += 1;
                for there in super::AROUND.map(|offset| here + offset) {
                    let fluid = is(there, kind) || is(there, light);
                    if there.y > pos.y || !fluid || seen.contains(&there) {
                        continue;
                    }
                    seen.push(there);
                    let goes = if waits {
                        held(there).is_some_and(|(k, amount)| k == kind && amount < FULL_FLUID)
                            && (there.y < pos.y || afloat(there).is_some())
                    } else {
                        let lifted = |(k, amount)| k == light && lifts(total, amount, LIFTS);
                        there.y < pos.y && held(there).is_some_and(lifted)
                    };
                    assert!(
                        !goes,
                        "seed {seed:#x}: {kind:?} at {pos} would go to {there}"
                    );
                }
            }
        }
    }
}

/// Runs the scene `seed` makes until it settles, checking as it goes; with
/// `machines`, a pump and an outlet move fluid in it for a while.
fn run(seed: u64, machines: bool, layers: Layers) {
    let mut rng = Rng(seed);
    let (mut grid, open) = scene(&mut rng, layers);
    if open.is_empty() {
        return;
    }
    let mut sim = Simulation::default();
    // Bodies levelled a region of a few cells at a time, often.
    if rng.below(2) == 0 {
        let reach = 4 + rng.below(40) as usize;
        sim.limits = Limits {
            reach,
            most_a_step: reach * (1 + rng.below(3) as usize),
            small: (reach / (1 + rng.below(4) as usize)).max(1),
            region: reach,
        };
    }
    // And sometimes a sea of water, its level somewhere in the scene,
    // perhaps moved from where its planet put it.
    if rng.below(3) == 0 {
        let base = rng.below(6000) as i64;
        let surface = base + rng.below(600) as i64 - 300;
        sim.sea = Some(SeaLevel {
            fluid: WATER,
            base,
            surface,
        });
    }
    for pos in fluid_cells(&grid) {
        sim.wake(&grid, pos);
    }
    let mut moving = Moving::new(seed, &open);
    let mut expected = total(&grid);
    let (mut from_sea, mut into_sea) = (0, 0);
    let mut reacted = 0;
    let seconds = [0.004, 1.0 / 60.0, 0.05, 0.25][rng.below(4) as usize];
    let budget = [1, 3, 7, 50, 400, usize::MAX][rng.below(6) as usize];
    let mut edits: Vec<usize> = (0..rng.below(3)).map(|_| rng.below(300) as usize).collect();
    edits.sort();
    let check_until = rng.below(200) as usize;
    let mut tick = 0;
    loop {
        if tick % 7 == 0 && tick <= check_until * 3 {
            wakes_agree(&grid, &sim, seed, tick);
        }
        while edits.first() == Some(&tick) {
            edits.remove(0);
            let (lost, added) = edit(&mut grid, &mut sim, &mut rng, &open);
            expected = expected + added - lost;
        }
        if sim.active() == 0 && edits.is_empty() && tick > check_until {
            break;
        }
        if machines && tick < 300 {
            machine(&mut grid, &mut sim, &mut moving, &open);
        }
        let report = sim.tick(&mut grid, fluids, seconds, budget);
        reacted += report.reacted;
        (from_sea, into_sea) = (from_sea + report.from_seas, into_sea + report.into_seas);
        assert_eq!(
            total(&grid) + moving.tank + reacted + into_sea,
            expected + from_sea,
            "seed {seed:#x}, tick {tick}: fluid made or lost"
        );
        tick += 1;
        assert!(
            tick <= 400_000,
            "seed {seed:#x}: never settled, {:?} active ({:?}, sea {:?})",
            sim.active_cells(),
            sim.limits,
            sim.sea
        );
    }
    in_layers(&grid, sim.limits == Limits::default(), seed);
    // A body bigger than a region settles a region at a time, each level
    // within itself, so another start's region may find more to level:
    // with small regions, only that it settles.
    if sim.limits != Limits::default() {
        return;
    }
    let movers = movers(&grid, &sim);
    assert!(
        movers.is_empty(),
        "seed {seed:#x}: settled, but might_move says {movers:?} might move (sea {:?})",
        sim.sea
    );
    // And woken, nothing moves.
    let before = grid.cells.clone();
    for pos in fluid_cells(&grid) {
        sim.wake(&grid, pos);
    }
    for _ in 0..40 {
        sim.tick(&mut grid, fluids, 0.25, usize::MAX);
    }
    assert!(
        grid.cells == before,
        "seed {seed:#x}: settled, but moved when woken"
    );
}

/// A scene whose body levelled from a film that then wasn't at rest, which
/// it went on levelling only from its deepest column: settles, then moves
/// nothing woken.
#[test]
fn a_body_levelled_from_a_film_levels_on() {
    run(0x93e737f63e3, false, Layers::None);
}

/// A scene where levelling filled a cell of the denser fluid over the
/// lighter one without waking it, so it was left unsunk.
#[test]
fn what_levelling_fills_sinks() {
    for layers in [Layers::LavaSinks, Layers::WaterSinks, Layers::Three] {
        run(0x9931faf3fe0, false, layers);
    }
}

/// Scenes of a few walls and heaps of three fluids that sink through each
/// other, with nothing else going on, end in layers.
#[test]
fn layered_scenes_end_in_order() {
    let var = |name: &str| std::env::var(name).ok();
    let one = var("FUZZ_LAYERED_SEED")
        .map(|seed| u64::from_str_radix(seed.trim_start_matches("0x"), 16).expect("a hex seed"));
    let n: u64 = var("FUZZ_LAYERED")
        .and_then(|n| n.parse().ok())
        .unwrap_or(100);
    let seeds: Vec<u64> = match one {
        Some(seed) => vec![seed],
        None => (0..n).map(|i| 0x1A7E ^ (i * 0x9E37_79B9)).collect(),
    };
    let touching = seeds.iter().filter(|&&seed| layered(seed)).count();
    assert!(
        one.is_some() || touching > seeds.len() / 3,
        "{touching} with anything to sink"
    );
}

/// A scene where levelling emptied a cell inside a body of the densest fluid
/// without waking a film of the lightest two cells off, which could then run
/// into it.
#[test]
fn what_levelling_empties_wakes_films() {
    layered(0xcc2ed7b7b88);
}

/// Scenes that end with a film of a denser fluid still on an edge, level with
/// what's under that or kept back by what would use it up. It's not running
/// out, so what else is on its level spreads as ever.
#[test]
fn a_still_film_on_an_edge_holds_nothing_up() {
    layered(0x24978a89cc33);
    let seed = 0xc61d6d1f5624f3;
    run(seed, false, Layers::of(seed));
}

/// Runs a layered scene, and says whether anything in it lay on what it sinks
/// through at first.
fn layered(seed: u64) -> bool {
    let mut rng = Rng(seed);
    let mut grid = Grid {
        sinks: vec![(LAVA, WATER), (LAVA, OIL), (WATER, OIL)],
        ..Grid::default()
    };
    let size = IVec3::new(4 + rng.below(6) as i32, 6, 2 + rng.below(5) as i32);
    grid.open(IVec3::ZERO, size);
    for _ in 0..rng.below(20) {
        let at = |rng: &mut Rng| rng.below(9) as i32;
        let pos = IVec3::new(at(&mut rng), at(&mut rng) / 2, at(&mut rng));
        if grid.cells.contains_key(&pos) {
            // (Now and then a slab.)
            let slab = rng.below(4) == 0;
            let cell = if slab { Cell::Open(500) } else { Cell::Closed };
            grid.cells.insert(pos, cell);
        }
    }
    for _ in 0..4 + rng.below(5) {
        let kind = [WATER, LAVA, OIL][rng.below(3) as usize];
        let corner = IVec3::new(
            rng.below(size.x as u32) as i32,
            rng.below(4) as i32,
            rng.below(size.z as u32) as i32,
        );
        let far = corner + IVec3::new(rng.below(5) as i32, 1, rng.below(4) as i32);
        for x in corner.x..=far.x {
            for y in corner.y..=far.y {
                for z in corner.z..=far.z {
                    let pos = IVec3::new(x, y, z);
                    if let Some(&Cell::Open(room)) = grid.cells.get(&pos) {
                        let part = rng.below(4) == 0;
                        let amount = if part {
                            1 + rng.below(u32::from(room) - 1) as u16
                        } else {
                            room
                        };
                        grid.cells.insert(pos, Cell::Fluid(kind, amount, room));
                    }
                }
            }
        }
    }
    let cells = fluid_cells(&grid);
    let kind = |pos: IVec3| super::layers::kind_at(&grid, pos);
    let touching = cells.iter().any(|&pos| {
        matches!((kind(pos), kind(pos - IVec3::Y)),
            (Some(a), Some(b)) if grid.sinks.contains(&(a, b)))
    });
    let rooms = |grid: &Grid| -> HashMap<IVec3, u16> {
        (grid.cells.iter())
            .map(|(&pos, &cell)| (pos, super::stack::room_of(Some(cell))))
            .collect()
    };
    let before = rooms(&grid);
    let mut sim = Simulation::default();
    for pos in movers(&grid, &sim) {
        sim.wake(&grid, pos);
    }
    let totals = [WATER, LAVA, OIL].map(|kind| grid.total(kind));
    for _ in 0..40_000 {
        if sim.active() == 0 {
            break;
        }
        sim.tick(&mut grid, fluids, 0.1, usize::MAX);
    }
    assert_eq!(sim.active(), 0, "seed {seed:#x}: never settled");
    let left = [WATER, LAVA, OIL].map(|kind| grid.total(kind));
    assert_eq!(left, totals, "seed {seed:#x}");
    assert!(rooms(&grid) == before, "seed {seed:#x}: rooms changed");
    in_layers(&grid, true, seed);
    assert_eq!(movers(&grid, &sim), [], "seed {seed:#x}");
    touching
}

#[test]
fn random_scenes_conserve_settle_and_wake_what_moves() {
    let var = |name: &str| std::env::var(name).ok();
    let layers = |seed| match var("FUZZ_LAYERS").as_deref() {
        Some("none") => Layers::None,
        _ => Layers::of(seed),
    };
    if let Some(seed) = var("FUZZ_SEED") {
        let seed = u64::from_str_radix(seed.trim_start_matches("0x"), 16).expect("a hex seed");
        run(seed, var("FUZZ_MACHINES").is_some(), layers(seed));
        return;
    }
    let n: u64 = var("FUZZ_N").and_then(|n| n.parse().ok()).unwrap_or(200);
    let start: u64 = var("FUZZ_START").and_then(|n| n.parse().ok()).unwrap_or(0);
    let failed: Vec<String> = (start..start + n)
        .flat_map(|i| [(0xC0FFEE, false), (0xBEEF, true)].map(|(s, m)| (s ^ (i * 0x9E37_79B9), m)))
        .filter(|&(seed, machines)| {
            std::panic::catch_unwind(|| run(seed, machines, layers(seed))).is_err()
        })
        .take(5)
        .map(|(seed, machines)| format!("{seed:#x}{}", if machines { " (machines)" } else { "" }))
        .collect();
    assert!(failed.is_empty(), "failed: {failed:?}");
}
