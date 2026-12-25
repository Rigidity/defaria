//! Ships: what on a launch pad is one ([`find`]), what it adds up to
//! ([`ShipStats`]) and where that takes it ([`trips`]). Which blocks do
//! what on a ship, and where the planets are, is data (`content::ship`,
//! and a planet's `space`); see "Ships" in `docs/modding.md`.
//!
//! - **The pad** is a level rectangle of one launch pad block, and its
//!   space is the box over it, as high as the block says.
//! - **The ship** is every block in that space joined face to face to its
//!   one seat. Blocks nobody can mine and what placing a block replaces
//!   (grass) never join. A block joined to it from outside the space
//!   stops it, so a ship is never torn out of what it's part of.
//! - **The cabin** is the air over the seat, closed in by the ship's own
//!   blocks (the pad isn't one). Air passes between two voxels unless
//!   either's block covers the side between them, so a slab closes only
//!   the side it covers, and glass closes all of them.
//!
//! The server finds the ship and weighs what's in it
//! (`defaria_server::ship`); the client finds it too, to outline it.

use std::collections::{BTreeSet, HashSet};

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::content::{BlockState, Content, Direction, MAX_SHIP_SIZE, Planet};

/// Something that keeps a ship from flying anywhere.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Problem {
    /// The seat isn't over a launch pad.
    NoPad,
    /// Part of the pad or its space isn't loaded.
    NotLoaded,
    /// The pad's blocks aren't a full rectangle.
    PadShape,
    /// The pad is longer or wider than this many blocks.
    PadTooBig(i32),
    /// There's no seat in the pad's space.
    NoSeat,
    /// There are this many.
    ManySeats(u32),
    /// Blocks outside the pad's space, this many blocks high, are joined to
    /// the ship.
    SticksOut(i32),
    /// The voxel over the seat is filled, so there's no cabin.
    NoRoom,
    /// The cabin isn't closed in: this many gaps are outlined, or none if
    /// there's hardly a cabin at all.
    Gaps(u32),
    /// The cabin is open where the pad's space ends, so nothing there would
    /// close it.
    AtEdge,
    /// Nothing lifts it.
    NoThruster,
    /// It's this much too heavy to lift off here.
    TooHeavy(f32),
    /// There's life support for fewer than travel.
    LifeSupport { travellers: u32, room: u32 },
}

/// A launch pad and its space, found by [`find`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pad {
    pub block: BlockState,
    /// The lowest and highest voxels of the space over it, both included.
    pub min: IVec3,
    pub max: IVec3,
}

/// What [`find`] found on a launch pad.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layout {
    pub pad: Option<Pad>,
    /// The ship's blocks, which would lift.
    pub blocks: Vec<IVec3>,
    /// The voxels of its cabin's air; none if it isn't closed in.
    pub cabin: Vec<IVec3>,
    /// Voxels that, filled, would close the cabin: air, or a block that
    /// leaves a side open, such as a slab.
    pub gaps: Vec<IVec3>,
    /// Blocks that stop it: those outside the space that are joined to it,
    /// or the seats, if there's more than one.
    pub in_the_way: Vec<IVec3>,
    /// How many blocks in the space aren't joined to the ship, and would
    /// stay.
    pub loose: u32,
    pub problems: Vec<Problem>,
}

/// Whether `state` would be part of a ship it's joined to.
fn joins(content: &Content, state: BlockState) -> bool {
    !content.state(state).replaceable
        && !content.state(state).is_fluid()
        && content.is_mineable(state)
        && content.launch_pad(state).is_none()
}

/// The ship on the launch pad that the voxel at `at` is part of, or that
/// the seat at `at` is over, with `read` giving the world's blocks (`None`
/// where it isn't loaded).
pub fn find(
    content: &Content,
    at: IVec3,
    mut read: impl FnMut(IVec3) -> Option<BlockState>,
) -> Layout {
    let mut layout = Layout::default();
    match find_pad(content, at, &mut read) {
        Ok(pad) => {
            layout.pad = Some(pad);
            match Space::read(pad, &mut read) {
                Some(space) => space.find_ship(content, &mut layout),
                None => layout.problems.push(Problem::NotLoaded),
            }
        }
        Err(problem) => layout.problems.push(problem),
    }
    layout
}

fn find_pad(
    content: &Content,
    at: IVec3,
    read: &mut impl FnMut(IVec3) -> Option<BlockState>,
) -> Result<Pad, Problem> {
    let mut start = None;
    // The pad itself, or under the seat.
    for down in 0..=MAX_SHIP_SIZE as i32 {
        let pos = at - IVec3::Y * down;
        let state = read(pos).ok_or(Problem::NotLoaded)?;
        if let Some(pad) = content.launch_pad(state) {
            start = Some((pos, state, pad));
            break;
        }
    }
    let (start, state, def) = start.ok_or(Problem::NoPad)?;
    let block = content.state(state).block;
    let (mut min, mut max) = (start, start);
    let mut found = vec![start];
    let mut next = 0;
    while let Some(&pos) = found.get(next) {
        next += 1;
        for step in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
            let side = pos + step;
            if content.state(read(side).ok_or(Problem::NotLoaded)?).block != block
                || found.contains(&side)
            {
                continue;
            }
            found.push(side);
            (min, max) = (min.min(side), max.max(side));
            if (max - min).max_element() >= def.max_size {
                return Err(Problem::PadTooBig(def.max_size));
            }
        }
    }
    let size = max - min + IVec3::ONE;
    if found.len() as i32 != size.x * size.z {
        return Err(Problem::PadShape);
    }
    Ok(Pad {
        block: state,
        min: min + IVec3::Y,
        max: max + IVec3::Y * def.height,
    })
}

/// The blocks of a pad's space, and of the voxels around it.
struct Space {
    pad: Pad,
    /// The corner of what's read: a voxel out from the space's.
    min: IVec3,
    size: IVec3,
    states: Vec<BlockState>,
}

impl Space {
    fn read(pad: Pad, read: &mut impl FnMut(IVec3) -> Option<BlockState>) -> Option<Self> {
        let min = pad.min - IVec3::ONE;
        let size = pad.max - pad.min + IVec3::splat(3);
        let states = (0..size.element_product())
            .map(|i| read(min + unpack(i, size)))
            .collect::<Option<_>>()?;
        Some(Self {
            pad,
            min,
            size,
            states,
        })
    }

    fn index(&self, pos: IVec3) -> usize {
        let IVec3 { x, y, z } = pos - self.min;
        (x + self.size.x * (z + self.size.z * y)) as usize
    }

    fn at(&self, pos: IVec3) -> BlockState {
        self.states[self.index(pos)]
    }

    /// Whether `pos` is in the pad's space, not in the voxels around it.
    fn contains(&self, pos: IVec3) -> bool {
        pos.cmpge(self.pad.min).all() && pos.cmple(self.pad.max).all()
    }

    fn positions(&self) -> impl Iterator<Item = IVec3> + '_ {
        (0..self.size.element_product())
            .map(|i| self.min + unpack(i, self.size))
            .filter(|&pos| self.contains(pos))
    }

    fn find_ship(&self, content: &Content, layout: &mut Layout) {
        let seats: Vec<IVec3> = self
            .positions()
            .filter(|&pos| content.is_ship_seat(self.at(pos)) && joins(content, self.at(pos)))
            .collect();
        let &[seat] = &seats[..] else {
            layout.problems.push(match seats.len() {
                0 => Problem::NoSeat,
                many => Problem::ManySeats(many as u32),
            });
            layout.in_the_way = seats;
            return;
        };

        let mut ship = vec![false; self.states.len()];
        ship[self.index(seat)] = true;
        layout.blocks.push(seat);
        let mut next = 0;
        while let Some(&pos) = layout.blocks.get(next) {
            next += 1;
            for side in Direction::ALL {
                let pos = pos + side.normal();
                let index = self.index(pos);
                if ship[index] || !joins(content, self.states[index]) {
                    continue;
                }
                if self.contains(pos) {
                    ship[index] = true;
                    layout.blocks.push(pos);
                } else if !layout.in_the_way.contains(&pos) {
                    layout.in_the_way.push(pos);
                }
            }
        }
        let all = (self.positions())
            .filter(|&pos| joins(content, self.at(pos)))
            .count();
        layout.loose = (all - layout.blocks.len()) as u32;
        if !layout.in_the_way.is_empty() {
            let high = self.pad.max.y - self.pad.min.y + 1;
            layout.problems.push(Problem::SticksOut(high));
        }

        let air = Air::new(self, content, ship);
        let head = seat + IVec3::Y;
        if air.ship[self.index(head)] {
            layout.problems.push(Problem::NoRoom);
            return;
        }
        let (cabin, ways_out) = air.flood(head, |pos| self.contains(pos));
        if ways_out.is_empty() {
            layout.cabin = cabin;
        } else {
            let (gaps, beyond): (Vec<_>, Vec<_>) =
                (air.gaps(seat).into_iter()).partition(|&gap| self.contains(gap));
            let at_edge = !beyond.is_empty() || !self.contains(head);
            if at_edge {
                layout.problems.push(Problem::AtEdge);
            }
            if !gaps.is_empty() || !at_edge {
                layout.problems.push(Problem::Gaps(gaps.len() as u32));
            }
            layout.gaps = gaps;
        }
    }
}

/// Gaps in a cabin, in order, so it's the same ones every time.
type Gaps = BTreeSet<[i32; 3]>;

/// The bit for `side` in a set of a voxel's sides.
fn bit(side: Direction) -> u8 {
    1 << side as u8
}

/// The voxel at index `i` of a box of `size`.
fn unpack(i: i32, size: IVec3) -> IVec3 {
    IVec3::new(i % size.x, i / (size.x * size.z), i / size.x % size.z)
}

/// The air in and around a ship.
struct Air<'a> {
    space: &'a Space,
    /// Which voxels are the ship's, by [`Space::index`].
    ship: Vec<bool>,
    /// Which sides of each voxel the ship covers, as [`bit`]s.
    covered: Vec<u8>,
    /// On which sides of each voxel there's some of the ship, however far.
    around: Vec<u8>,
}

impl<'a> Air<'a> {
    fn new(space: &'a Space, content: &Content, ship: Vec<bool>) -> Self {
        let covered = (ship.iter().zip(&space.states))
            .map(|(&ship, &state)| match ship {
                true => (Direction::ALL.into_iter())
                    .filter(|&side| content.state(state).occludes(side))
                    .fold(0, |sides, side| sides | bit(side)),
                false => 0,
            })
            .collect();
        let mut around = vec![0; ship.len()];
        for side in Direction::ALL {
            let mut look = |pos: IVec3| {
                let next = space.index(pos + side.normal());
                if ship[next] || around[next] & bit(side) != 0 {
                    around[space.index(pos)] |= bit(side);
                }
            };
            // From the far end, so what's next has been looked at.
            let positions: Vec<IVec3> = space.positions().collect();
            match side.normal().element_sum() > 0 {
                true => positions.iter().rev().for_each(|&pos| look(pos)),
                false => positions.iter().for_each(|&pos| look(pos)),
            }
        }
        Self {
            space,
            ship,
            covered,
            around,
        }
    }

    /// Whether the ship's block at `pos`, if there's one, covers its
    /// `side`.
    fn covers(&self, pos: IVec3, side: Direction) -> bool {
        self.covered[self.space.index(pos)] & bit(side) != 0
    }

    /// Whether air passes from `pos` to the voxel on its `side`.
    fn passes(&self, pos: IVec3, side: Direction) -> bool {
        !self.covers(pos, side) && !self.covers(pos + side.normal(), side.opposite())
    }

    /// The voxels air reaches from `start` without leaving those `within`,
    /// and each way it'd leave them.
    fn flood(
        &self,
        start: IVec3,
        within: impl Fn(IVec3) -> bool,
    ) -> (Vec<IVec3>, Vec<(IVec3, Direction)>) {
        let (mut reached, mut ways_out) = (Vec::new(), Vec::new());
        if !within(start) {
            return (reached, vec![(start, Direction::Up)]);
        }
        let mut seen = vec![false; self.ship.len()];
        seen[self.space.index(start)] = true;
        reached.push(start);
        let mut next = 0;
        while let Some(&pos) = reached.get(next) {
            next += 1;
            for side in Direction::ALL {
                let to = pos + side.normal();
                let index = self.space.index(to);
                if seen[index] || !self.passes(pos, side) {
                    continue;
                }
                if within(to) {
                    seen[index] = true;
                    reached.push(to);
                } else {
                    ways_out.push((pos, side));
                }
            }
        }
        (reached, ways_out)
    }

    /// What to fill to close in the cabin over the `seat`; nothing if the
    /// ship is hardly around it.
    ///
    /// The inside is what has the ship on most sides, near or far, and the
    /// gaps are the last of it on the ways out. How many sides are most
    /// depends on the hull: past a hole under a roof that sticks out, or in
    /// a floor between tall engines, there's still ship on three. So it's
    /// tried with more too, keeping those gaps that are pieces of a wall, if
    /// that leaves fewer to fill.
    fn gaps(&self, seat: IVec3) -> Vec<IVec3> {
        let head = seat + IVec3::Y;
        // Two walls and a floor don't make a cabin.
        if !self.space.contains(head) || (self.sides(head) < 4 && self.sides(seat) < 5) {
            return Vec::new();
        }
        let pilot = [head, seat];
        let touching = |gaps: &Gaps| -> usize {
            (gaps.iter())
                .map(|&gap| IVec3::from(gap))
                .filter(|&gap| self.space.contains(gap))
                .map(|gap| self.touching(gap))
                .sum()
        };
        // Three, as in a wide hole in a wall with no corner post: what's
        // over and under it, and the wall across the cabin.
        let mut best = self.closing(3, pilot, &Gaps::new());
        for least in [4, 5] {
            let mut walls = self.closing(least, pilot, &Gaps::new());
            loop {
                let flat = |&gap: &[i32; 3]| self.is_flat(gap.into(), pilot, &walls);
                let kept: Gaps = walls.iter().copied().filter(flat).collect();
                if kept.len() == walls.len() {
                    break;
                }
                walls = kept;
            }
            if walls.is_empty() {
                continue;
            }
            let gaps = self.closing(3, pilot, &walls);
            // As many can be a hole in a floor or what's under it, which
            // touches far less of the ship.
            if gaps.len() < best.len()
                || (gaps.len() == best.len() && touching(&gaps) >= (3 * touching(&best)).max(1))
            {
                best = gaps;
            }
        }
        best.into_iter().map(IVec3::from).collect()
    }

    /// What closes in the cabin of the `pilot` (the voxel over the seat, and
    /// the seat's), its inside being what has the ship on at `least` so many
    /// sides. The `walls` are filled already, and are among what's returned
    /// if they're part of what closes it.
    fn closing(&self, least: u32, pilot: [IVec3; 2], walls: &Gaps) -> Gaps {
        let [head, _] = pilot;
        let is_wall = |pos: IVec3| walls.contains(&pos.to_array());
        let (_, mut ways_out) = self.flood(head, |pos| {
            self.space.contains(pos)
                && !is_wall(pos)
                && (pilot.contains(&pos) || self.sides(pos) >= least)
        });
        ways_out.retain(|&(pos, side)| !is_wall(pos + side.normal()));
        // The pilot needs their voxels. If that's where the inside ends, as
        // under a missing roof, what's filled is one further out, and so is
        // what's level with it.
        let pilots: Vec<(IVec3, Direction)> = (ways_out.iter().copied())
            .filter(|(pos, _)| pilot.contains(pos))
            .collect();
        let past_pilot = |pos: IVec3, side: Direction| {
            (pilots.iter()).any(|&(from, out)| out == side && (pos - from).dot(side.normal()) == 0)
        };
        let ends: HashSet<IVec3> = (ways_out.iter())
            .map(|&(pos, side)| match past_pilot(pos, side) {
                true => pos + side.normal(),
                false => pos,
            })
            .collect();
        // Less those behind others.
        let (cabin, ways) = self.flood(head, |pos| {
            self.space.contains(pos)
                && (pilot.contains(&pos) || !(ends.contains(&pos) || is_wall(pos)))
        });
        let cabin: HashSet<IVec3> = cabin.into_iter().collect();
        (ways.into_iter())
            .map(|(pos, side)| pos + side.normal())
            .map(|gap| match is_wall(gap) {
                true => gap,
                false => self.back_from(gap, pilot, &cabin),
            })
            .map(|gap| gap.to_array())
            .collect()
    }

    /// Whether `gap` is a piece of a wall, with others of the `gaps`: the
    /// only ways on from it, but to them, are through the wall.
    fn is_flat(&self, gap: IVec3, pilot: [IVec3; 2], gaps: &Gaps) -> bool {
        if !self.space.contains(gap) || pilot.contains(&gap) {
            return false;
        }
        let mut through = (Direction::ALL.into_iter())
            .filter(|&side| self.passes(gap, side))
            .map(|side| side.normal())
            .filter(|&step| !gaps.contains(&(gap + step).to_array()))
            .map(IVec3::abs);
        match through.next() {
            Some(axis) => through.all(|other| other == axis),
            None => true,
        }
    }

    /// `gap`, or the voxel before it on the way out if that leads straight
    /// through to it, and has more of the ship right around it: a hole in a
    /// floor, not the space between the thrusters under it.
    fn back_from(&self, gap: IVec3, pilot: [IVec3; 2], cabin: &HashSet<IVec3>) -> IVec3 {
        let ways = |pos: IVec3| {
            (Direction::ALL.into_iter())
                .filter(move |&side| self.passes(pos, side))
                .map(move |side| pos + side.normal())
        };
        if !self.space.contains(gap) {
            return gap;
        }
        let mut before = ways(gap).filter(|pos| cabin.contains(pos));
        match (before.next(), before.next()) {
            (Some(pos), None)
                if !pilot.contains(&pos)
                    && ways(pos).count() == 2
                    && ways(pos).sum::<IVec3>() == 2 * pos
                    && self.touching(pos) > self.touching(gap) =>
            {
                pos
            }
            _ => gap,
        }
    }

    /// How many of the voxels beside `pos` are the ship's.
    fn touching(&self, pos: IVec3) -> usize {
        (Direction::ALL.iter())
            .filter(|side| self.ship[self.space.index(pos + side.normal())])
            .count()
    }

    /// On how many of its sides there's some of the ship, however far.
    fn sides(&self, pos: IVec3) -> u32 {
        self.around[self.space.index(pos)].count_ones()
    }
}

/// What a ship adds up to.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct ShipStats {
    pub blocks: u32,
    /// Blocks in the pad's space that would stay.
    pub loose: u32,
    /// What its blocks weigh, what its machines hold weighs, and what its
    /// travellers carry.
    pub hull: f32,
    pub cargo: f32,
    pub carried: f32,
    /// What its thrusters lift at a gravity of 1.
    pub lift: f32,
    /// Blocks of fuel it burns for each unit of its weight and each step.
    pub burn: f32,
    /// Blocks of fuel in its tanks, how many more they'd take, and what
    /// each weighs.
    pub fuel: f32,
    pub fuel_room: f32,
    pub fuel_weight: f32,
    pub travellers: u32,
    pub life_support: u32,
}

impl ShipStats {
    pub fn weight(&self) -> f32 {
        self.hull + self.cargo + self.carried
    }

    /// What stops it lifting off at this `gravity`, whatever its fuel.
    pub fn problems(&self, gravity: f32) -> Vec<Problem> {
        let mut problems = Vec::new();
        let over = too_heavy(self.weight(), self.lift, gravity);
        if self.lift <= 0.0 {
            problems.push(Problem::NoThruster);
        } else if let Some(over) = over {
            problems.push(Problem::TooHeavy(over));
        }
        if self.life_support < self.travellers {
            problems.push(Problem::LifeSupport {
                travellers: self.travellers,
                room: self.life_support,
            });
        }
        problems
    }
}

/// How much `weight` is over what `lift` lifts at this `gravity`.
fn too_heavy(weight: f32, lift: f32, gravity: f32) -> Option<f32> {
    let over = weight - lift / gravity;
    (over > 0.0).then_some(over)
}

/// What the server tells a client of the ship on a pad.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ShipReport {
    /// What keeps it from flying anywhere; none, and it's down to fuel.
    pub problems: Vec<Problem>,
    /// None if there's no ship to add up.
    pub stats: Option<ShipStats>,
}

/// A trip to another planet, for a ship as it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trip<'a> {
    pub to: &'a Planet,
    /// Blocks of fuel it takes: with what's missing on board, if it's
    /// short.
    pub fuel: f32,
    pub short: Option<Short>,
    /// How much too heavy to lift off the fuel it's short of would make it.
    pub over: Option<f32>,
    /// Why it couldn't come straight back with what it has: worked out
    /// only for a trip there's fuel for.
    pub back: Option<Back>,
}

/// How a trip is short of fuel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Short {
    /// It takes this many more blocks, counting what they weigh.
    By(f32),
    /// Fuel weighs more than it's worth over this far: no amount does.
    Never,
}

/// What a ship lacks to come back.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Back {
    TooHeavy(f32),
    Fuel(Short),
}

/// Steps of fuel from one planet to another; `None` if either isn't
/// reached by ships.
fn steps(from: &Planet, to: &Planet) -> Option<f32> {
    let (here, there) = (from.space?, to.space?);
    Some(here.climb * from.gravity + (here.orbit - there.orbit).abs())
}

/// The fuel a ship of this `weight`, with `fuel` in its tanks, burns over
/// `steps` once it has enough, and how it's short of it.
fn needs(stats: &ShipStats, weight: f32, fuel: f32, steps: f32) -> (f32, Option<Short>) {
    let each = stats.burn * steps;
    let needed = weight * each;
    if needed <= fuel {
        return (needed, None);
    }
    // What's added has to be lifted too.
    let worth = 1.0 - stats.fuel_weight * each;
    if worth <= 0.0 {
        return (needed, Some(Short::Never));
    }
    let more = (needed - fuel) / worth;
    (fuel + more, Some(Short::By(more)))
}

/// The trips a ship could make from the planet the world is on, nearest
/// first (as `content` lists them, where two are as far): none if it isn't
/// one ships leave.
pub fn trips<'a>(content: &'a Content, stats: &ShipStats) -> Vec<Trip<'a>> {
    let Some(here) = content.planet() else {
        return Vec::new();
    };
    let mut trips: Vec<(f32, Trip)> = (content.planets.iter())
        .filter(|there| there.id != here.id)
        .filter_map(|there| {
            let away = steps(here, there)?;
            let (fuel, short) = needs(stats, stats.weight(), stats.fuel, away);
            let back = match short {
                Some(_) => None,
                None => {
                    let weight = stats.weight() - fuel * stats.fuel_weight;
                    let (_, short) = needs(stats, weight, stats.fuel - fuel, steps(there, here)?);
                    too_heavy(weight, stats.lift, there.gravity)
                        .map(Back::TooHeavy)
                        .or(short.map(Back::Fuel))
                }
            };
            let over = match short {
                Some(Short::By(more)) => {
                    let weight = stats.weight() + more * stats.fuel_weight;
                    too_heavy(weight, stats.lift, here.gravity)
                }
                _ => None,
            };
            let trip = Trip {
                to: there,
                fuel,
                short,
                over,
                back,
            };
            Some((away, trip))
        })
        .collect();
    trips.sort_by(|a, b| a.0.total_cmp(&b.0));
    trips.into_iter().map(|(_, trip)| trip).collect()
}

#[cfg(test)]
mod tests;
