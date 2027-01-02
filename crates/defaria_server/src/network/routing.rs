//! Which way things go along a network, conduit by conduit, so that one
//! slow conduit holds back only what has to go through it: a thin wire to
//! a lamp leaves the trunk line it's off alone.
//!
//! A network's conduits are boiled down to a [`Layout`]: the ones that
//! matter (where lines meet or end, and those on a machine), joined by runs
//! of the ones between, each as good as its slowest. On it, [`route`]
//! shares out a tick's energy as [`balance`](super::energy::balance) does
//! for a network whose conduits carry it all, but along ways that have
//! room: each conduit passes on no more than its own throughput. It pushes
//! along the shortest way with room left, turning back what went before
//! where that lets more through (augmenting paths), so what it can't
//! bring, no way could. What holds it back are the full conduits between
//! the energy that's left and those who need it ([`Routed::held_back_at`]).
//!
//! [`flows`] works out a way for what's known to have moved, to show it.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, PoisonError},
};

use bevy::{platform::collections::HashMap, prelude::*};

use super::{
    Network, NetworkId, Networks, Port,
    energy::{Flow, Member, Role, share_out},
};
use defaria_core::content::Content;

/// A network's conduits, as far as it matters which way things go.
#[derive(Debug, Clone, Default)]
pub struct Layout {
    /// Conduits where lines meet or end, or a machine is joined.
    pub joints: Vec<Joint>,
    /// What's between them.
    pub runs: Vec<Run>,
    /// Which joint each of them is, and which run each of the others is on.
    at: HashMap<IVec3, usize>,
    on: HashMap<IVec3, usize>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Joint {
    pub pos: IVec3,
    /// What it passes on in a second.
    pub throughput: u64,
}

/// Conduits in a row, from one joint to another: none for two joined
/// directly.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    /// The joints at its ends, as indices into [`Layout::joints`].
    pub ends: [usize; 2],
    /// The conduits between them, from the first end to the second.
    pub between: Vec<IVec3>,
    /// What its slowest pass on in a second: `u64::MAX` with none.
    pub throughput: u64,
    /// Which those are.
    pub slowest: Vec<IVec3>,
}

impl Layout {
    /// The layout of `network`, whose conduits pass on `throughput`.
    pub fn of(networks: &Networks, network: &Network, throughput: impl Fn(IVec3) -> u64) -> Self {
        let mut layout = Self::default();
        let next = |pos: IVec3| {
            networks
                .links(pos)
                .chain(networks.spans(pos).iter().copied())
        };
        let joined: bevy::platform::collections::HashSet<IVec3> = network
            .ports()
            .iter()
            .map(|port| conduit_of(*port))
            .collect();
        let mut joints: Vec<IVec3> = (network.conduits().iter().copied())
            .filter(|&pos| joined.contains(&pos) || next(pos).count() != 2)
            .collect();
        joints.sort_by_key(|pos| pos.to_array());
        for pos in joints {
            layout.at.insert(pos, layout.joints.len());
            layout.joints.push(Joint {
                pos,
                throughput: throughput(pos),
            });
        }
        for start in 0..layout.joints.len() {
            let from = layout.joints[start].pos;
            for first in next(from) {
                let (mut behind, mut at) = (from, first);
                let mut between = Vec::new();
                let (mut least, mut slowest) = (u64::MAX, Vec::new());
                let end = loop {
                    if let Some(&joint) = layout.at.get(&at) {
                        break Some(joint);
                    }
                    let passes = throughput(at);
                    if passes < least {
                        least = passes;
                        slowest.clear();
                    }
                    if passes == least {
                        slowest.push(at);
                    }
                    between.push(at);
                    // The other way out of one with two. (Two conduits may
                    // be joined twice, by a link and a cable.)
                    let mut on = next(at).filter(|&pos| pos != behind);
                    let Some(ahead) = on.next() else {
                        break None;
                    };
                    (behind, at) = (at, ahead);
                };
                // Each run from its first end only, and none that comes back
                // to where it began.
                let Some(end) = end.filter(|&end| end > start) else {
                    continue;
                };
                let run = layout.runs.len();
                layout.on.extend(between.iter().map(|&pos| (pos, run)));
                layout.runs.push(Run {
                    ends: [start, end],
                    between,
                    throughput: least,
                    slowest,
                });
            }
        }
        layout
    }

    /// The joint a machine's `port` is on.
    pub fn joint(&self, port: Port) -> Option<usize> {
        self.at.get(&conduit_of(port)).copied()
    }

    /// What goes through the conduit at `pos`, of `flows` on it.
    pub fn through(&self, flows: &Flows, pos: IVec3) -> u64 {
        let joint = self.at.get(&pos).map(|&joint| flows.joints[joint]);
        let run = || self.on.get(&pos).map(|&run| flows.runs[run].unsigned_abs());
        joint.or_else(run).unwrap_or(0)
    }
}

/// The conduit joined to a machine's `port`.
fn conduit_of(port: Port) -> IVec3 {
    port.pos + port.face.normal()
}

/// The layouts worked out since the networks last changed: behind a lock,
/// so whoever needs one works it out for the rest.
#[derive(Resource, Debug, Default)]
pub struct Layouts(Mutex<Known>);

#[derive(Debug, Default)]
struct Known {
    /// The networks' revision they're of.
    revision: u64,
    layouts: HashMap<NetworkId, Arc<Layout>>,
}

impl Layouts {
    /// The layout of network `id`.
    pub fn get(
        &self,
        networks: &Networks,
        content: &Content,
        id: NetworkId,
    ) -> Option<Arc<Layout>> {
        let network = networks.get(id)?;
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if known.revision != networks.revision() {
            known.revision = networks.revision();
            known.layouts.clear();
        }
        let layout = known.layouts.entry(id).or_insert_with(|| {
            Arc::new(Layout::of(networks, network, |pos| {
                let conduit = networks.state(pos).and_then(|state| content.conduit(state));
                conduit.map_or(0, |conduit| conduit.throughput.max(0.0).floor() as u64)
            }))
        });
        Some(layout.clone())
    }
}

/// What a network tick moved, and what held it back.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Routed {
    pub flow: Flow,
    /// The full conduits that some of what's needed couldn't get past, the
    /// first on each way, sorted: none if nothing went short for want of a way.
    pub held_back_at: Vec<IVec3>,
}

/// A machine on a layout.
#[derive(Debug, Clone)]
pub struct Placed {
    pub member: Member,
    /// The joints it gives at, and those it takes at.
    pub gives_at: Vec<usize>,
    pub takes_at: Vec<usize>,
}

/// Shares out a tick's energy among the machines on `layout`, each conduit
/// passing on what `share` makes of its throughput: first what consumers
/// need, whole and the smallest first, from producers and then storage;
/// then topping them up; then charging storage with what producers have
/// left.
pub fn route(layout: &Layout, machines: &[Placed], share: impl Fn(u64) -> u64) -> Routed {
    let mut pipes = Pipes::of(layout, machines, share);
    let count = machines.len();
    let member = |i: usize| machines[i].member;
    let with = |role: Role| (0..count).filter(move |&i| machines[i].member.role == role);
    for i in with(Role::Producer) {
        pipes.supply(i, member(i).offer);
    }
    let mut needy: Vec<usize> = with(Role::Consumer).collect();
    let need = |i: usize| member(i).need.min(member(i).demand);
    needy.sort_by_key(|&i| (need(i), i));
    let mut taken = vec![0; count];
    for &i in &needy {
        taken[i] += pipes.push(i, need(i));
    }
    for i in with(Role::Storage) {
        pipes.supply(i, member(i).offer);
    }
    for &i in &needy {
        taken[i] += pipes.push(i, need(i) - taken[i]);
    }
    // Top-ups, from producers before storage: each its share of what's
    // left first, then whatever more there's a way for.
    for storage in [false, true] {
        for i in with(Role::Storage) {
            pipes.open(i, storage);
        }
        let wants: Vec<u64> = (0..count)
            .map(|i| match member(i).role {
                Role::Consumer => member(i).demand - taken[i],
                _ => 0,
            })
            .collect();
        let total = pipes.left().min(wants.iter().sum());
        for (i, part) in share_out(total, &wants).into_iter().enumerate() {
            taken[i] += pipes.push(i, part);
        }
        for &i in &needy {
            taken[i] += pipes.push(i, member(i).demand - taken[i]);
        }
    }
    let unmet: Vec<usize> = (needy.iter().copied())
        .filter(|&i| taken[i] < need(i))
        .collect();
    let held_back_at = if unmet.is_empty() || pipes.left() == 0 {
        Vec::new()
    } else {
        pipes.full_before(layout, &unmet)
    };
    for i in with(Role::Storage) {
        pipes.open(i, false);
    }
    let room: Vec<u64> = (0..count)
        .map(|i| match member(i).role {
            Role::Storage => member(i).demand,
            _ => 0,
        })
        .collect();
    let mut charge = vec![0; count];
    let total = pipes.left().min(room.iter().sum());
    for (i, part) in share_out(total, &room).into_iter().enumerate() {
        charge[i] += pipes.push(i, part);
    }
    for i in with(Role::Storage) {
        charge[i] += pipes.push(i, room[i] - charge[i]);
    }
    let given: Vec<u64> = (0..count).map(|i| pipes.given(i)).collect();
    let sum = |role: Role, of: &[u64]| with(role).map(|i| of[i]).sum::<u64>();
    Routed {
        flow: Flow {
            produced: sum(Role::Producer, &given),
            discharged: sum(Role::Storage, &given),
            consumed: taken.iter().sum(),
            charged: charge.iter().sum(),
            taken: taken.iter().zip(&charge).map(|(a, b)| a + b).collect(),
            given,
        },
        held_back_at,
    }
}

/// What goes through each part of a layout.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Flows {
    /// Through each joint.
    pub joints: Vec<u64>,
    /// Along each run, from its first end to its second, or back if it's
    /// below 0.
    pub runs: Vec<i64>,
}

/// A way for what each machine gave and took to have gone: each a list of
/// the joints it's on and how much. Conduits that are full don't matter:
/// it may be what moved over a while. What was given and not taken, or the
/// other way, is left out.
pub fn flows(layout: &Layout, gave: &[(Vec<usize>, u64)], took: &[(Vec<usize>, u64)]) -> Flows {
    let nobody = Member {
        role: Role::Storage,
        offer: 0,
        demand: 0,
        need: 0,
    };
    let machines: Vec<Placed> = (gave.iter())
        .map(|(at, _)| (at.clone(), Vec::new()))
        .chain(took.iter().map(|(at, _)| (Vec::new(), at.clone())))
        .map(|(gives_at, takes_at)| Placed {
            member: nobody,
            gives_at,
            takes_at,
        })
        .collect();
    let mut pipes = Pipes::of(layout, &machines, |_| NO_LIMIT);
    for (i, (_, amount)) in gave.iter().enumerate() {
        pipes.supply(i, *amount);
    }
    for (i, (_, amount)) in took.iter().enumerate() {
        pipes.push(gave.len() + i, *amount);
    }
    pipes.flows(layout)
}

/// As much as anything passes on: far more than there is, and adds up
/// without running over.
const NO_LIMIT: u64 = u64::MAX / 8;

/// One way through, with its way back beside it (its index's other in the
/// pair).
#[derive(Debug, Clone, Copy)]
struct Pipe {
    to: usize,
    /// What more may go this way.
    room: u64,
}

/// A layout as a graph to push energy through. Each joint is two nodes, in
/// and out, with its own throughput between them, so what goes through it
/// counts against it once; then each machine is one it gives from and one
/// it takes at, and last what supplies them all.
struct Pipes {
    pipes: Vec<Pipe>,
    /// Each node's ways out, as indices into `pipes`.
    from: Vec<Vec<usize>>,
    joints: usize,
    machines: usize,
    /// The way from the source to each machine, and what it's closed to,
    /// for now.
    supplies: Vec<usize>,
    closed: Vec<u64>,
    offers: Vec<u64>,
    /// The first pipe of each run, and of each joint.
    runs: Vec<usize>,
    through: Vec<usize>,
    /// How each node was reached on the last search, and the nodes to look
    /// from next.
    came: Vec<Option<usize>>,
    queue: VecDeque<usize>,
}

impl Pipes {
    fn of(layout: &Layout, machines: &[Placed], share: impl Fn(u64) -> u64) -> Self {
        let joints = layout.joints.len();
        let nodes = 2 * joints + 2 * machines.len() + 1;
        let mut pipes = Self {
            pipes: Vec::new(),
            from: vec![Vec::new(); nodes],
            joints,
            machines: machines.len(),
            supplies: Vec::new(),
            closed: vec![0; machines.len()],
            offers: vec![0; machines.len()],
            runs: Vec::new(),
            through: Vec::new(),
            came: vec![None; nodes],
            queue: VecDeque::new(),
        };
        let passes = |throughput: u64| share(throughput).min(NO_LIMIT);
        for (i, joint) in layout.joints.iter().enumerate() {
            let pipe = pipes.add(2 * i, 2 * i + 1, passes(joint.throughput));
            pipes.through.push(pipe);
        }
        for run in &layout.runs {
            let [a, b] = run.ends;
            let most = match run.throughput {
                u64::MAX => NO_LIMIT,
                throughput => passes(throughput),
            };
            let pipe = pipes.add(2 * a + 1, 2 * b, most);
            pipes.add(2 * b + 1, 2 * a, most);
            pipes.runs.push(pipe);
        }
        for (i, machine) in machines.iter().enumerate() {
            let (gives, takes) = (pipes.gives(i), pipes.takes(i));
            for &joint in &machine.gives_at {
                pipes.add(gives, 2 * joint, NO_LIMIT);
            }
            for &joint in &machine.takes_at {
                pipes.add(2 * joint + 1, takes, NO_LIMIT);
            }
        }
        let source = nodes - 1;
        for i in 0..machines.len() {
            let pipe = pipes.add(source, pipes.gives(i), 0);
            pipes.supplies.push(pipe);
        }
        pipes
    }

    fn gives(&self, machine: usize) -> usize {
        2 * self.joints + machine
    }

    fn takes(&self, machine: usize) -> usize {
        2 * self.joints + self.machines + machine
    }

    fn source(&self) -> usize {
        self.from.len() - 1
    }

    fn add(&mut self, from: usize, to: usize, room: u64) -> usize {
        let pipe = self.pipes.len();
        self.pipes.push(Pipe { to, room });
        self.pipes.push(Pipe { to: from, room: 0 });
        self.from[from].push(pipe);
        self.from[to].push(pipe + 1);
        pipe
    }

    /// Lets machine `i` give `amount`.
    fn supply(&mut self, i: usize, amount: u64) {
        let amount = amount.min(NO_LIMIT);
        self.offers[i] = amount;
        self.pipes[self.supplies[i]].room = amount;
    }

    /// Lets machine `i` give what it has left, or keeps it back for now.
    fn open(&mut self, i: usize, open: bool) {
        let room = &mut self.pipes[self.supplies[i]].room;
        if open {
            *room += std::mem::take(&mut self.closed[i]);
        } else {
            self.closed[i] += std::mem::take(room);
        }
    }

    /// What machines that may give have left.
    fn left(&self) -> u64 {
        self.supplies
            .iter()
            .map(|&pipe| self.pipes[pipe].room)
            .sum()
    }

    /// What machine `i` has given.
    fn given(&self, i: usize) -> u64 {
        self.offers[i] - self.pipes[self.supplies[i]].room - self.closed[i]
    }

    /// Brings machine `i` up to `amount` more, and returns how much it got.
    fn push(&mut self, i: usize, amount: u64) -> u64 {
        let to = self.takes(i);
        let mut got = 0;
        while got < amount && self.search(to) {
            let mut most = amount - got;
            let mut at = to;
            while let Some(pipe) = self.came[at] {
                most = most.min(self.pipes[pipe].room);
                at = self.pipes[pipe ^ 1].to;
            }
            let mut at = to;
            while let Some(pipe) = self.came[at] {
                self.pipes[pipe].room -= most;
                self.pipes[pipe ^ 1].room += most;
                at = self.pipes[pipe ^ 1].to;
            }
            got += most;
        }
        got
    }

    /// Finds the shortest way with room from the source to `to`, into
    /// `came`: whether there's one.
    fn search(&mut self, to: usize) -> bool {
        let source = self.source();
        self.came.fill(None);
        self.queue.clear();
        self.queue.push_back(source);
        while let Some(at) = self.queue.pop_front() {
            for &pipe in &self.from[at] {
                let Pipe { to: next, room } = self.pipes[pipe];
                if room == 0 || next == source || self.came[next].is_some() {
                    continue;
                }
                self.came[next] = Some(pipe);
                if next == to {
                    return true;
                }
                self.queue.push_back(next);
            }
        }
        false
    }

    /// The full conduits between what's left to give and the machines
    /// `short`: those with what's left right behind them and `short` right
    /// ahead, or, where there are several in a row, the first.
    fn full_before(&mut self, layout: &Layout, short: &[usize]) -> Vec<IVec3> {
        // Nothing gets to them: so this looks everywhere it can.
        let found = self.search(self.takes(short[0]));
        debug_assert!(!found, "it was pushed as much as went");
        let source = self.source();
        let behind: Vec<bool> = (0..self.from.len())
            .map(|node| node == source || self.came[node].is_some())
            .collect();
        let mut ahead = vec![false; self.from.len()];
        let mut queue: Vec<usize> = short.iter().map(|&i| self.takes(i)).collect();
        for &node in &queue {
            ahead[node] = true;
        }
        while let Some(at) = queue.pop() {
            for &back in &self.from[at] {
                // The way into `at` from the other end.
                let from = self.pipes[back].to;
                if self.pipes[back ^ 1].room > 0 && !ahead[from] {
                    ahead[from] = true;
                    queue.push(from);
                }
            }
        }
        // (A joint of two nodes, and a run, which may be full either way.)
        let joints =
            (self.through.iter().enumerate()).map(|(i, &pipe)| (pipe, vec![layout.joints[i].pos]));
        let runs = (self.runs.iter().zip(&layout.runs)).flat_map(|(&pipe, run)| {
            [(pipe, run.slowest.clone()), (pipe + 2, run.slowest.clone())]
        });
        let full: Vec<(bool, Vec<IVec3>)> = joints
            .chain(runs)
            .filter(|(pipe, _)| {
                let Pipe { to, room } = self.pipes[*pipe];
                room == 0 && behind[self.pipes[pipe ^ 1].to] && !behind[to]
            })
            .map(|(pipe, conduits)| (ahead[self.pipes[pipe].to], conduits))
            .collect();
        let any = full.iter().any(|(right_before, _)| *right_before);
        let mut conduits: Vec<IVec3> = (full.into_iter())
            .filter(|(right_before, _)| *right_before || !any)
            .flat_map(|(_, conduits)| conduits)
            .collect();
        conduits.sort_by_key(|pos| pos.to_array());
        conduits.dedup();
        conduits
    }

    fn flows(&self, layout: &Layout) -> Flows {
        let went = |pipe: usize| self.pipes[pipe ^ 1].room as i64;
        let runs: Vec<i64> = (self.runs.iter())
            .map(|&pipe| went(pipe) - went(pipe + 2))
            .collect();
        // What went both ways along a run didn't go through its ends.
        let mut back = vec![0; layout.joints.len()];
        for (&pipe, run) in self.runs.iter().zip(&layout.runs) {
            for end in run.ends {
                back[end] += went(pipe).min(went(pipe + 2));
            }
        }
        let joints = (self.through.iter().zip(&back))
            .map(|(&pipe, back)| (went(pipe) - back).max(0) as u64)
            .collect();
        Flows { joints, runs }
    }
}

#[cfg(test)]
mod tests;
