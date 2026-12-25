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
//! - **The cabin** is the air the seat is in, closed in by the ship's own
//!   blocks (the pad isn't one). Air passes between two voxels unless
//!   either's block covers the side between them, so a slab closes only
//!   the side it covers, and glass closes all of them.
//!
//! The server finds the ship and weighs what's in it
//! (`defaria_server::ship`); the client finds it too, to outline it.

use std::collections::VecDeque;

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::content::{BlockState, Content, Direction, MAX_SHIP_SIZE, Planet};

/// The most gaps [`find`] points out in a cabin at once.
pub const MAX_GAPS: usize = 32;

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
    /// The cabin isn't closed in: this many gaps are outlined, or none if
    /// there's hardly a cabin at all.
    Gaps(u32),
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

        let mut air = Air::new(self, content, ship);
        match air.closed_in(seat) {
            Ok(cabin) => layout.cabin = cabin,
            Err(ways) => {
                layout.gaps = air.gaps(seat, ways);
                let gaps = layout.gaps.len() as u32;
                layout.problems.push(Problem::Gaps(gaps));
            }
        }
    }
}

/// The bit for `side` in a set of a voxel's sides.
fn bit(side: Direction) -> u8 {
    1 << side as u8
}

/// The voxel at index `i` of a box of `size`.
fn unpack(i: i32, size: IVec3) -> IVec3 {
    IVec3::new(i % size.x, i / (size.x * size.z), i / size.x % size.z)
}

/// The air in and around a ship. Its gaps are filled in as they're found,
/// to look for more.
struct Air<'a> {
    space: &'a Space,
    /// Which voxels are the ship's or filled in, by [`Space::index`].
    ship: Vec<bool>,
    /// Which sides of each voxel are covered, a bit for each of
    /// [`Direction::ALL`].
    covered: Vec<u8>,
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
        Self {
            space,
            ship,
            covered,
        }
    }

    fn fill_in(&mut self, pos: IVec3) {
        let index = self.space.index(pos);
        self.ship[index] = true;
        self.covered[index] = u8::MAX;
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

    /// Where a cabin with this seat may start: the seat's own voxel, or
    /// those beside and over it if it fills its own.
    fn starts(&self, seat: IVec3) -> Vec<IVec3> {
        if Direction::ALL.iter().any(|&side| !self.covers(seat, side)) {
            return vec![seat];
        }
        (Direction::ALL.into_iter())
            .filter(|&side| side != Direction::Down)
            .filter(|&side| !self.covers(seat + side.normal(), side.opposite()))
            .map(|side| seat + side.normal())
            .collect()
    }

    /// The way out from `start`: the voxels air passes through, the first
    /// one outside the space last. Or all the voxels it reaches, if
    /// there's none.
    fn way_out(&self, start: IVec3) -> Result<Vec<IVec3>, Vec<IVec3>> {
        if !self.space.contains(start) {
            return Ok(vec![start]);
        }
        let mut from: Vec<Option<IVec3>> = vec![None; self.ship.len()];
        from[self.space.index(start)] = Some(start);
        let mut reached = vec![start];
        let mut queue = VecDeque::from([start]);
        while let Some(pos) = queue.pop_front() {
            for side in Direction::ALL {
                let next = pos + side.normal();
                let index = self.space.index(next);
                if from[index].is_some() || !self.passes(pos, side) {
                    continue;
                }
                from[index] = Some(pos);
                if !self.space.contains(next) {
                    let mut way = vec![next];
                    let mut at = next;
                    while at != start {
                        at = from[self.space.index(at)].expect("it came from somewhere");
                        way.push(at);
                    }
                    way.reverse();
                    return Ok(way);
                }
                reached.push(next);
                queue.push_back(next);
            }
        }
        Err(reached)
    }

    /// The closed-in air by the seat, or if there's none, the ways out of
    /// where it might be.
    fn closed_in(&self, seat: IVec3) -> Result<Vec<IVec3>, Vec<Vec<IVec3>>> {
        let mut ways = Vec::new();
        for start in self.starts(seat) {
            match self.way_out(start) {
                Ok(way) => ways.push(way),
                Err(cabin) => return Ok(cabin),
            }
        }
        Err(ways)
    }

    /// What to fill to close in the seat, given its `ways` out: one voxel
    /// for each in turn, and none if the ship is hardly around it anywhere.
    fn gaps(&mut self, seat: IVec3, mut ways: Vec<Vec<IVec3>>) -> Vec<IVec3> {
        let mut gaps = Vec::new();
        while gaps.len() < MAX_GAPS && !ways.is_empty() {
            // One of a seat's sides closed in is enough.
            let Some(gap) = ways.iter().find_map(|way| self.gap_on(seat, way)) else {
                return Vec::new();
            };
            gaps.push(gap);
            self.fill_in(gap);
            match self.closed_in(seat) {
                Ok(_) => break,
                Err(more) => ways = more,
            }
        }
        gaps
    }

    /// The voxel furthest along a way out that the ship is around: on at
    /// least three of the four sides across the way.
    fn gap_on(&self, seat: IVec3, way: &[IVec3]) -> Option<IVec3> {
        (0..way.len()).rev().find_map(|i| {
            let pos = way[i];
            let along = pos - if i > 0 { way[i - 1] } else { seat };
            if along == IVec3::ZERO || !self.space.contains(pos) {
                return None;
            }
            let around = (Direction::ALL.iter())
                .map(|side| side.normal())
                .filter(|side| side.dot(along) == 0)
                .filter(|&side| self.sees_ship(pos, side))
                .count();
            (around >= 3).then_some(pos)
        })
    }

    /// Whether there's a block of the ship from `pos` along `step`.
    fn sees_ship(&self, pos: IVec3, step: IVec3) -> bool {
        (1..=self.space.size.max_element())
            .map(|i| pos + step * i)
            .take_while(|&pos| self.space.contains(pos))
            .any(|pos| self.ship[self.space.index(pos)])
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
