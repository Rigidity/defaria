//! Whether a ship's cabin is closed in, and which blocks would close it if
//! it isn't: a minimum cut between the pilot and the open air.
//!
//! Every voxel air gets to can be filled, at a cost ([`FILL`]), and what's
//! cheapest to fill of all that parts the pilot from the outside is the
//! gaps. The fewest blocks alone would wall the pilot in where they sit, so
//! leaving out what's plainly part of the room (it's in sight of the pilot,
//! with the ship on most sides of it) costs too. A cabin's second room is
//! out of sight, so an open one is closed off at its doorway.

use std::collections::{BTreeSet, HashSet, VecDeque};

use bevy::math::IVec3;

use super::{Direction, Space};
use crate::content::Content;

/// What filling a voxel costs.
const FILL: u32 = 10;
/// What each side of it that faces the cabin costs, so a roof is level
/// rather than wrapped around the pilot's head.
const SIDE: u32 = 1;
/// What it costs more level with the pilot's head in a room with no roof:
/// that's too low for one, though over machines it has fewer sides.
const TOO_LOW: u32 = 1;
/// What it costs to leave out a voxel in the pilot's sight, by how many of
/// its sides there's some of the ship on: five in a room with a wall or its
/// roof missing, four with both, but three under a roof that sticks out.
const LEAVE_OUT: [u32; 7] = [0, 0, 0, 0, 7, 10, 10];
/// More than everything else together.
const NEVER: u32 = 1 << 24;

/// What closes in a cabin.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Gaps {
    /// Blocks that, put there, would join the ship and close it in.
    pub fill: Vec<IVec3>,
    /// Whether it'd still be open where the pad's space ends.
    pub at_edge: bool,
}

/// Where air gets to: see [`Air::flood`].
struct Flood {
    reached: Vec<IVec3>,
    /// Each way it'd leave the voxels it's kept within: from one, by a side.
    ways_out: Vec<(IVec3, Direction)>,
}

/// The air in and around a ship.
pub(super) struct Air<'a> {
    space: &'a Space,
    /// Which voxels are the ship's, by [`Space::index`].
    ship: Vec<bool>,
    /// Which sides of each voxel the ship covers, as [`Direction::bit`]s.
    covered: Vec<u8>,
}

impl<'a> Air<'a> {
    pub fn new(space: &'a Space, content: &Content, ship: Vec<bool>) -> Self {
        let covered = (ship.iter().zip(&space.states))
            .map(|(&ship, &state)| match ship {
                true => (Direction::ALL.into_iter())
                    .filter(|&side| content.state(state).occludes(side))
                    .fold(0, |sides, side| sides | side.bit()),
                false => 0,
            })
            .collect();
        Self {
            space,
            ship,
            covered,
        }
    }

    pub fn is_ship(&self, pos: IVec3) -> bool {
        self.ship[self.space.index(pos)]
    }

    /// The air of the cabin over the `seat`, or what would close it in.
    pub fn cabin(&self, seat: IVec3) -> Result<Vec<IVec3>, Gaps> {
        let head = seat + IVec3::Y;
        if !self.space.contains(head) {
            return Err(Gaps {
                fill: Vec::new(),
                at_edge: true,
            });
        }
        let air = self.flood(head, |_| false);
        match air.ways_out.is_empty() {
            true => Ok(air.reached),
            false => Err(self.gaps(seat, &air.reached)),
        }
    }

    /// Whether the ship's block at `pos`, if there's one, covers its
    /// `side`.
    fn covers(&self, pos: IVec3, side: Direction) -> bool {
        self.covered[self.space.index(pos)] & side.bit() != 0
    }

    /// Whether air passes from `pos` to the voxel on its `side`.
    fn passes(&self, pos: IVec3, side: Direction) -> bool {
        !self.covers(pos, side) && !self.covers(pos + side.normal(), side.opposite())
    }

    /// The voxels air passes to from `pos`, and by which side.
    fn ways(&self, pos: IVec3) -> impl Iterator<Item = (IVec3, Direction)> + '_ {
        (Direction::ALL.into_iter())
            .filter(move |&side| self.passes(pos, side))
            .map(move |side| (pos + side.normal(), side))
    }

    /// Where air gets to from `start` in the pad's space, but for what's
    /// `filled`.
    fn flood(&self, start: IVec3, filled: impl Fn(IVec3) -> bool) -> Flood {
        let (mut reached, mut ways_out) = (vec![start], Vec::new());
        let mut seen = vec![false; self.ship.len()];
        seen[self.space.index(start)] = true;
        let mut next = 0;
        while let Some(&pos) = reached.get(next) {
            next += 1;
            for (to, side) in self.ways(pos) {
                if !self.space.contains(to) || filled(to) {
                    ways_out.push((pos, side));
                } else if !std::mem::replace(&mut seen[self.space.index(to)], true) {
                    reached.push(to);
                }
            }
        }
        Flood { reached, ways_out }
    }

    /// What to fill to close in the cabin over the `seat`, whose `air` gets
    /// out; nothing if the ship is hardly around it.
    fn gaps(&self, seat: IVec3, air: &[IVec3]) -> Gaps {
        let head = seat + IVec3::Y;
        let filled = self.cut(seat, air);
        let cabin = self.flood(head, |pos| filled[self.space.index(pos)]);
        // Two walls and a floor don't make a cabin.
        let sides = 6 * cabin.reached.len();
        let open = cabin.ways_out.len();
        let between = (cabin.reached.iter())
            .flat_map(|&pos| self.ways(pos))
            .count()
            - open;
        if open * 2 >= sides - between {
            return Gaps::default();
        }

        let gaps = (cabin.ways_out.iter()).map(|&(pos, side)| (pos + side.normal()).to_array());
        let (gaps, beyond): (BTreeSet<_>, BTreeSet<_>) =
            gaps.partition(|&gap| self.space.contains(gap.into()));
        // Nor do walls so low that only a hat on the pilot would close it.
        let beside = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z].map(|step| head + step);
        let is_gap = |pos: &IVec3| gaps.contains(&pos.to_array());
        if is_gap(&(head + IVec3::Y))
            && beside.iter().filter(|&pos| is_gap(pos)).count() >= 2
            && !beside.iter().any(|pos| cabin.reached.contains(pos))
            && cabin.reached.len() > 2
        {
            return Gaps::default();
        }
        match self.joined(gaps, &cabin.reached) {
            Some(gaps) => Gaps {
                fill: gaps.into_iter().map(IVec3::from).collect(),
                at_edge: !beyond.is_empty(),
            },
            None => Gaps::default(),
        }
    }

    /// The `gaps`, and what joins them to the ship, face to face, where they
    /// aren't: a roof on top of the walls rests on them only with its rim.
    /// `None` if they can't be joined outside the `cabin`.
    fn joined(&self, mut gaps: BTreeSet<[i32; 3]>, cabin: &[IVec3]) -> Option<BTreeSet<[i32; 3]>> {
        let beside = |pos: IVec3| Direction::ALL.map(|side| pos + side.normal());
        let mut is_cabin = vec![false; self.ship.len()];
        for &pos in cabin {
            is_cabin[self.space.index(pos)] = true;
        }
        let mut ship = self.ship.clone();
        loop {
            let mut left: Vec<IVec3> = gaps.iter().copied().map(IVec3::from).collect();
            left.retain(|&gap| !ship[self.space.index(gap)]);
            loop {
                let before = left.len();
                left.retain(|&gap| {
                    let joins = beside(gap).iter().any(|&pos| ship[self.space.index(pos)]);
                    ship[self.space.index(gap)] |= joins;
                    !joins
                });
                if left.len() == before {
                    break;
                }
            }
            if left.is_empty() {
                return Some(gaps);
            }
            let before = gaps.len();
            let links = (left.iter().flat_map(|&gap| beside(gap))).filter(|&pos| {
                self.space.contains(pos)
                    && !is_cabin[self.space.index(pos)]
                    && beside(pos).iter().any(|&pos| ship[self.space.index(pos)])
            });
            gaps.extend(links.map(|pos| pos.to_array()));
            if gaps.len() == before {
                return None;
            }
        }
    }

    /// Which voxels, by [`Space::index`], are cheapest to fill of all that
    /// keep the pilot's `air` from getting out of the pad's space.
    fn cut(&self, seat: IVec3, air: &[IVec3]) -> Vec<bool> {
        let head = seat + IVec3::Y;
        let pilot = [head, seat];
        let around = self.around();
        // Nothing can be built past the pad's space, but if the pilot's at
        // its edge, nothing else would do.
        let at_edge = pilot
            .iter()
            .flat_map(|&pos| self.ways(pos))
            .any(|(to, _)| !self.space.contains(to));
        // Closing it in further out than right around the ship takes no
        // fewer blocks.
        let ship = || (self.space.positions()).filter(|&pos| self.is_ship(pos));
        let min = ship().fold(head, IVec3::min) - IVec3::ONE;
        let max = ship().fold(head, IVec3::max) + IVec3::ONE;
        let near = |pos: &IVec3| pos.cmpge(min).all() && pos.cmple(max).all();
        let air = || air.iter().copied().filter(near);
        let beyond: HashSet<IVec3> = air()
            .flat_map(|pos| self.ways(pos))
            .map(|(to, _)| to)
            .filter(|to| at_edge && near(to) && !self.space.contains(*to))
            .collect();

        // Two nodes a voxel, one that air comes in by and one it leaves by:
        // it's filled if the cheapest cut is between them. Those still on
        // the pilot's side of it are in the cabin.
        let (pilots, outside) = (2 * self.ship.len(), 2 * self.ship.len() + 1);
        let leaves = |pos: IVec3| 2 * self.space.index(pos) + 1;
        let mut flow = Flow::new(outside + 1);
        let mut enters = vec![outside; self.ship.len()];
        for pos in air().chain(beyond.iter().copied()) {
            let index = self.space.index(pos);
            if pilot.contains(&pos) {
                enters[index] = pilots;
                flow.join(pilots, leaves(pos), NEVER);
                continue;
            }
            let leave_out = LEAVE_OUT[around[index].count_ones() as usize];
            let seen = leave_out > 0 && pilot.iter().any(|&eye| self.sees(eye, pos));
            enters[index] = 2 * index;
            if seen && leave_out >= FILL {
                // Filling it costs hardly more, so it's never left out.
                enters[index] = pilots;
            } else if seen {
                flow.join(pilots, enters[index], leave_out);
            }
            let too_low = seen && pos.y == head.y && around[index] & Direction::Up.bit() == 0;
            let fill = if too_low { FILL + TOO_LOW } else { FILL };
            flow.join(enters[index], leaves(pos), fill);
        }
        for pos in air() {
            for (to, _) in self.ways(pos) {
                let enters = enters[self.space.index(to)];
                if enters != pilots {
                    flow.join(leaves(pos), enters, NEVER);
                }
                if enters != outside {
                    flow.join(leaves(pos), leaves(to), SIDE);
                }
            }
        }
        for pos in beyond {
            flow.join(leaves(pos), outside, NEVER);
        }

        let inside = flow.cut(pilots, outside);
        (0..self.ship.len())
            .map(|i| inside[enters[i]] && !inside[2 * i + 1])
            .collect()
    }

    /// On which sides of each voxel there's some of the ship, however far,
    /// as [`Direction::bit`]s.
    fn around(&self) -> Vec<u8> {
        let mut around = vec![0; self.ship.len()];
        let positions: Vec<IVec3> = self.space.positions().collect();
        for side in Direction::ALL {
            let mut look = |pos: IVec3| {
                let next = self.space.index(pos + side.normal());
                if self.ship[next] || around[next] & side.bit() != 0 {
                    around[self.space.index(pos)] |= side.bit();
                }
            };
            // From the far end, so what's next has been looked at.
            match side.normal().element_sum() > 0 {
                true => positions.iter().rev().for_each(|&pos| look(pos)),
                false => positions.iter().for_each(|&pos| look(pos)),
            }
        }
        around
    }

    /// Whether the voxel at `pos` is in sight from `eye`, in the same room:
    /// not through one of the ship's blocks, nor from a room out through a
    /// doorway or a hole.
    fn sees(&self, eye: IVec3, pos: IVec3) -> bool {
        // A block wide or high, as all of a small cockpit can be.
        let is_narrow = |pos: IVec3| {
            (IVec3::AXES.iter()).any(|&side| self.is_ship(pos + side) && self.is_ship(pos - side))
        };
        let wide = !is_narrow(pos);
        let step = pos - eye;
        let steps = step.abs().max_element();
        (1..steps).all(|i| {
            // The nearest voxel to the line, that far along it.
            let at = eye + (2 * i * step + steps).div_euclid(IVec3::splat(2 * steps));
            !self.is_ship(at) && !(wide && is_narrow(at))
        })
    }
}

/// A network that something flows through from one node to another, to find
/// the cheapest cut between them (Dinic's algorithm).
struct Flow {
    /// The last arc from each node.
    last: Vec<u32>,
    /// Each with the one back beside it, at its index with the lowest bit
    /// flipped.
    arcs: Vec<Arc>,
}

struct Arc {
    to: u32,
    /// How much more can flow along it.
    room: u32,
    /// The one before it from the same node.
    before: u32,
}

const NONE: u32 = u32::MAX;

impl Flow {
    fn new(nodes: usize) -> Self {
        Self {
            last: vec![NONE; nodes],
            arcs: Vec::new(),
        }
    }

    fn join(&mut self, from: usize, to: usize, room: u32) {
        for (from, to, room) in [(from, to, room), (to, from, 0)] {
            let before = std::mem::replace(&mut self.last[from], self.arcs.len() as u32);
            let to = to as u32;
            self.arcs.push(Arc { to, room, before });
        }
    }

    /// Which nodes are on the `source`'s side of the cheapest cut between it
    /// and the `sink`; of several, the nearest to the `source`.
    fn cut(mut self, source: usize, sink: usize) -> Vec<bool> {
        loop {
            let depths = self.depths(source);
            if depths[sink] == NONE {
                return depths.into_iter().map(|depth| depth != NONE).collect();
            }
            self.fill(source, sink, &depths);
        }
    }

    /// How many arcs with room each node is from the `source`.
    fn depths(&self, source: usize) -> Vec<u32> {
        let mut depths = vec![NONE; self.last.len()];
        depths[source] = 0;
        let mut queue = VecDeque::from([source]);
        while let Some(node) = queue.pop_front() {
            let mut arc = self.last[node];
            while let Some(Arc { to, room, before }) = self.arcs.get(arc as usize) {
                let to = *to as usize;
                if *room > 0 && depths[to] == NONE {
                    depths[to] = depths[node] + 1;
                    queue.push_back(to);
                }
                arc = *before;
            }
        }
        depths
    }

    /// Sends what it can from the `source` to the `sink`, along arcs that
    /// each lead a step deeper.
    fn fill(&mut self, source: usize, sink: usize, depths: &[u32]) {
        // The first arc from each node that may still take more.
        let mut next = self.last.clone();
        // The arcs taken to get to the `node`: a loop rather than recursion,
        // as a winding cabin makes for thousands.
        let mut path: Vec<usize> = Vec::new();
        let mut node = source;
        loop {
            if node == sink {
                let most = path.iter().map(|&arc| self.arcs[arc].room).min();
                let most = most.unwrap_or(0);
                for &arc in &path {
                    self.arcs[arc].room -= most;
                    self.arcs[arc ^ 1].room += most;
                }
                // On from the first that's full.
                let full = path.iter().position(|&arc| self.arcs[arc].room == 0);
                path.truncate(full.unwrap_or(0));
            } else if next[node] == NONE {
                // Nowhere from here: back, and past the arc that led here.
                let Some(arc) = path.pop() else {
                    return;
                };
                let from = self.arcs[arc ^ 1].to as usize;
                next[from] = self.arcs[arc].before;
            } else {
                let arc = next[node] as usize;
                let Arc { to, room, before } = self.arcs[arc];
                if room > 0 && depths[to as usize] == depths[node] + 1 {
                    path.push(arc);
                } else {
                    next[node] = before;
                }
            }
            node = path
                .last()
                .map_or(source, |&arc| self.arcs[arc].to as usize);
        }
    }
}
