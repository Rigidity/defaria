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

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use bevy::{platform::collections::HashMap, prelude::*};

use super::{
    Network, NetworkId, Networks, Port,
    energy::{Flow, Member, Role, share_out},
};
use crate::machine::MachinePortRef;
use defaria_core::content::{Conduit, Content, PortRole};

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
    /// See [`Layout::weakest`].
    weakest: OnceLock<Arc<[IVec3]>>,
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

    /// The joints each machine gives at, and those it takes at, by where the
    /// machine is, of a network's `ports`.
    pub fn machine_joints(&self, ports: &[MachinePortRef]) -> [HashMap<IVec3, Vec<usize>>; 2] {
        [PortRole::gives, PortRole::takes].map(|which: fn(PortRole) -> bool| {
            self.joints_of(ports.iter().filter(|port| which(port.role)))
        })
    }

    /// The joints each machine's `ports` are on, by where the machine is.
    pub fn joints_of<'a>(
        &self,
        ports: impl Iterator<Item = &'a MachinePortRef>,
    ) -> HashMap<IVec3, Vec<usize>> {
        let mut machines: HashMap<IVec3, Vec<usize>> = HashMap::new();
        for &MachinePortRef { pos, face, .. } in ports {
            if let Some(joint) = self.joint(Port { pos, face }) {
                machines.entry(pos).or_default().push(joint);
            }
        }
        machines
    }

    /// The conduits that pass on the least, sorted: worked out once.
    pub fn weakest(&self) -> Arc<[IVec3]> {
        self.weakest.get_or_init(|| self.find_weakest()).clone()
    }

    fn find_weakest(&self) -> Arc<[IVec3]> {
        let conduits = || {
            let joints = (self.joints.iter())
                .map(|joint| (joint.throughput, std::slice::from_ref(&joint.pos)));
            joints.chain((self.runs.iter()).map(|run| (run.throughput, &run.slowest[..])))
        };
        let least = conduits().map(|(throughput, _)| throughput).min();
        let mut weakest: Vec<IVec3> = conduits()
            .filter(|(throughput, _)| Some(*throughput) == least)
            .flat_map(|(_, conduits)| conduits)
            .copied()
            .collect();
        weakest.sort_by_key(|pos| pos.to_array());
        weakest.into()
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
                conduit.map_or(0, Conduit::a_second)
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
    pub held_back_at: Arc<[IVec3]>,
}

/// A machine on a layout.
#[derive(Debug, Clone)]
pub struct Placed {
    pub member: Member,
    /// The joints it gives at, and those it takes at.
    pub gives_at: Vec<usize>,
    pub takes_at: Vec<usize>,
}

/// How much work routing does in a network tick at most, for all networks
/// together, each at most half of what those before it left: as many looks
/// along a conduit. A few milliseconds' worth, so that no line, however big
/// or tangled, holds up the game.
pub const WORK: u64 = 400_000;

/// How much work the energy solver may do a network tick: [`WORK`], but in
/// tests of what happens past it.
#[derive(Resource, Debug)]
pub struct Budget(pub u64);

impl Default for Budget {
    fn default() -> Self {
        Self(WORK)
    }
}

/// Shares out a tick's energy among the machines on `layout`, each conduit
/// passing on what `share` makes of its throughput: first what consumers
/// need, whole and the smallest first, from producers and then storage;
/// then topping them up; then charging storage with what producers have
/// left. `None` if that's more than `work`, which is counted down.
pub fn route(
    layout: &Layout,
    machines: &[Placed],
    share: impl Fn(u64) -> u64,
    work: &mut u64,
) -> Option<Routed> {
    let mut pipes = Pipes::of(layout, machines, share, *work)?;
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
    *work = pipes.work;
    if pipes.work == 0 {
        return None;
    }
    let given: Vec<u64> = (0..count).map(|i| pipes.given(i)).collect();
    let sum = |role: Role, of: &[u64]| with(role).map(|i| of[i]).sum::<u64>();
    Some(Routed {
        flow: Flow {
            produced: sum(Role::Producer, &given),
            discharged: sum(Role::Storage, &given),
            consumed: taken.iter().sum(),
            charged: charge.iter().sum(),
            taken: taken.iter().zip(&charge).map(|(a, b)| a + b).collect(),
            given,
        },
        held_back_at: held_back_at.into(),
    })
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

/// What a machine gave, or took: the joints it's on and how much.
pub type Ends = Vec<(Vec<usize>, u64)>;

/// A way for what each machine gave and took to have gone, each conduit
/// passing on no more than `passes` makes of its throughput, as [`route`]
/// has it: along the shortest ways with room, so two that share a load show
/// it. What was given and not taken, or the other way, is left out. One
/// that's too much `work` to route goes as if conduits passed on anything.
pub fn flows(
    layout: &Layout,
    gave: &Ends,
    took: &Ends,
    passes: impl Fn(u64) -> u64,
    work: u64,
) -> Flows {
    flows_by(layout, gave, took, passes, work)
        .or_else(|| flows_by(layout, gave, took, |_| u64::MAX, u64::MAX))
        .unwrap_or_default()
}

fn flows_by(
    layout: &Layout,
    gave: &Ends,
    took: &Ends,
    passes: impl Fn(u64) -> u64,
    work: u64,
) -> Option<Flows> {
    let giver = |(at, amount): &(Vec<usize>, u64)| Placed {
        member: Member {
            role: Role::Producer,
            offer: *amount,
            demand: 0,
            need: 0,
        },
        gives_at: at.clone(),
        takes_at: Vec::new(),
    };
    let taker = |(at, amount): &(Vec<usize>, u64)| Placed {
        member: Member {
            role: Role::Consumer,
            offer: 0,
            demand: *amount,
            need: *amount,
        },
        gives_at: Vec::new(),
        takes_at: at.clone(),
    };
    let machines: Vec<Placed> = (gave.iter().map(giver))
        .chain(took.iter().map(taker))
        .collect();
    let mut pipes = Pipes::of(layout, &machines, passes, work)?;
    let mut amounts = vec![0; machines.len()];
    for (i, &(_, amount)) in gave.iter().enumerate() {
        pipes.supply(i, amount);
    }
    for (i, (_, amount)) in took.iter().enumerate() {
        amounts[gave.len() + i] = pipes.push(gave.len() + i, *amount);
    }
    if pipes.work == 0 {
        return None;
    }
    for (i, amount) in amounts.iter_mut().enumerate().take(gave.len()) {
        *amount = pipes.given(i);
    }
    Some(pipes.flows(layout, &machines, &amounts))
}

/// As much as anything passes on: far more than there is, and adds up
/// without running over.
const NO_LIMIT: u64 = u64::MAX / 8;

/// How far a node nothing gets to is.
const FAR_OFF: u32 = u32::MAX;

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
/// counts against it once. Joints that nothing could fill, and runs between
/// them, are one node together, which most lines mostly are.
struct Pipes {
    pipes: Vec<Pipe>,
    /// Each node's ways out, as indices into `pipes`.
    from: Vec<Vec<usize>>,
    /// The nodes each machine gives at and takes at, if it does.
    gives: Vec<Option<usize>>,
    takes: Vec<Option<usize>>,
    /// What each machine offered, what it may still give, and what it's
    /// kept from giving for now.
    offers: Vec<u64>,
    rooms: Vec<u64>,
    closed: Vec<u64>,
    /// The machines that give at each node, and how many of the first of
    /// them have nothing left.
    givers: Vec<(Vec<usize>, usize)>,
    /// The pipes of each joint and run (one each way), where it has any.
    through: Vec<Option<usize>>,
    runs: Vec<Option<usize>>,
    /// Whether each run is part of a node, for how much it passes on.
    wide: Vec<bool>,
    /// The nodes of each joint, in and out, and the first that's a
    /// machine's own.
    nodes: Vec<usize>,
    machines_from: usize,
    /// How far each node is from the nearest machine with something left,
    /// at least, along pipes with room: [`FAR_OFF`] where there's no way.
    /// What's pushed only takes them further.
    far: Vec<u32>,
    /// Which of its ways in each node looks along next: none before it
    /// leads nearer.
    look: Vec<usize>,
    /// Whether `far` is to be worked out afresh, and how many looks that
    /// have been since it was.
    stale: bool,
    looks: u64,
    /// How much more may be done: 0 once it's too much.
    work: u64,
}

/// Groups of things that are one.
struct Groups(Vec<usize>);

impl Groups {
    fn find(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        self.0[a.max(b)] = a.min(b);
    }
}

impl Pipes {
    fn of(
        layout: &Layout,
        machines: &[Placed],
        share: impl Fn(u64) -> u64,
        work: u64,
    ) -> Option<Self> {
        let size = layout.joints.len() + layout.runs.len() + machines.len();
        let work = work.checked_sub(size as u64).filter(|&left| left > 0)?;
        // No conduit passes on more than all there is to move.
        let sum = |of: fn(&Member) -> u64| {
            (machines.iter()).fold(0u64, |sum, placed| sum.saturating_add(of(&placed.member)))
        };
        let most = sum(|m| m.offer).min(sum(|m| m.demand)).min(NO_LIMIT);
        let passes = |throughput: u64| match throughput {
            u64::MAX => NO_LIMIT,
            throughput => share(throughput).min(NO_LIMIT),
        };
        let joints: Vec<u64> = (layout.joints.iter())
            .map(|joint| passes(joint.throughput))
            .collect();
        let runs: Vec<u64> = (layout.runs.iter())
            .map(|run| passes(run.throughput))
            .collect();
        let wide = |joint: usize| joints[joint] >= most;
        let mut groups = Groups((0..2 * joints.len()).collect());
        for joint in (0..joints.len()).filter(|&joint| wide(joint)) {
            groups.join(2 * joint, 2 * joint + 1);
        }
        let wide_runs: Vec<bool> = (layout.runs.iter().zip(&runs))
            .map(|(run, &passes)| passes >= most && run.ends.into_iter().all(wide))
            .collect();
        for (run, _) in (layout.runs.iter().zip(&wide_runs)).filter(|(_, wide)| **wide) {
            groups.join(2 * run.ends[0], 2 * run.ends[1]);
        }
        let mut numbers: Vec<Option<usize>> = vec![None; 2 * joints.len()];
        let mut nodes = 0;
        let node: Vec<usize> = (0..2 * joints.len())
            .map(|i| {
                *numbers[groups.find(i)].get_or_insert_with(|| {
                    nodes += 1;
                    nodes - 1
                })
            })
            .collect();
        let mut pipes = Self {
            pipes: Vec::new(),
            from: vec![Vec::new(); nodes],
            gives: Vec::new(),
            takes: Vec::new(),
            offers: vec![0; machines.len()],
            rooms: vec![0; machines.len()],
            closed: vec![0; machines.len()],
            givers: Vec::new(),
            through: Vec::new(),
            runs: Vec::new(),
            wide: wide_runs,
            nodes: Vec::new(),
            machines_from: nodes,
            far: Vec::new(),
            look: Vec::new(),
            stale: true,
            looks: 0,
            work,
        };
        for (joint, &passes) in joints.iter().enumerate() {
            let pipe = pipes.add(node[2 * joint], node[2 * joint + 1], passes);
            pipes.through.push(pipe);
        }
        for (run, &passes) in layout.runs.iter().zip(&runs) {
            let [a, b] = run.ends;
            let pipe = pipes.add(node[2 * a + 1], node[2 * b], passes);
            let back = pipes.add(node[2 * b + 1], node[2 * a], passes);
            // (Its ends are one node only if both are as wide as can be, so
            // there's a pipe each way or none.)
            debug_assert_eq!(back, pipe.map(|pipe| pipe + 2));
            pipes.runs.push(pipe);
        }
        for machine in machines {
            let gives = pipes.machine(machine.gives_at.iter().map(|&joint| node[2 * joint]), true);
            let takes = pipes.machine(
                machine.takes_at.iter().map(|&joint| node[2 * joint + 1]),
                false,
            );
            pipes.gives.push(gives);
            pipes.takes.push(takes);
        }
        pipes.nodes = node;
        pipes.givers = vec![(Vec::new(), 0); pipes.from.len()];
        for (i, node) in pipes.gives.iter().enumerate() {
            if let &Some(node) = node {
                pipes.givers[node].0.push(i);
            }
        }
        pipes.far = vec![FAR_OFF; pipes.from.len()];
        pipes.look = vec![0; pipes.from.len()];
        Some(pipes)
    }

    /// The node a machine is at that gives, or takes, at all of `nodes`.
    fn machine(&mut self, nodes: impl Iterator<Item = usize>, gives: bool) -> Option<usize> {
        let mut nodes: Vec<usize> = nodes.collect();
        nodes.sort_unstable();
        nodes.dedup();
        if nodes.len() < 2 {
            return nodes.first().copied();
        }
        let own = self.from.len();
        self.from.push(Vec::new());
        for node in nodes {
            match gives {
                true => self.add(own, node, NO_LIMIT),
                false => self.add(node, own, NO_LIMIT),
            };
        }
        Some(own)
    }

    fn add(&mut self, from: usize, to: usize, room: u64) -> Option<usize> {
        if from == to {
            return None;
        }
        let pipe = self.pipes.len();
        self.pipes.push(Pipe { to, room });
        self.pipes.push(Pipe { to: from, room: 0 });
        self.from[from].push(pipe);
        self.from[to].push(pipe + 1);
        Some(pipe)
    }

    /// Lets machine `i` give `amount`.
    fn supply(&mut self, i: usize, amount: u64) {
        let amount = amount.min(NO_LIMIT);
        self.offers[i] = amount;
        self.closed[i] = amount;
        self.open(i, true);
    }

    /// Lets machine `i` give what it has left, or keeps it back for now.
    fn open(&mut self, i: usize, open: bool) {
        if !open {
            self.closed[i] += std::mem::take(&mut self.rooms[i]);
            return;
        }
        let more = std::mem::take(&mut self.closed[i]);
        if more > 0
            && let Some(node) = self.gives[i]
        {
            self.givers[node].1 = 0;
            self.stale = true;
        }
        self.rooms[i] += more;
    }

    /// What machines that may give have left.
    fn left(&self) -> u64 {
        self.rooms.iter().sum()
    }

    /// What machine `i` has given.
    fn given(&self, i: usize) -> u64 {
        self.offers[i] - self.rooms[i] - self.closed[i]
    }

    /// Brings machine `i` up to `amount` more, and returns how much it got.
    fn push(&mut self, i: usize, amount: u64) -> u64 {
        let Some(to) = self.takes[i] else {
            return 0;
        };
        let mut got = 0;
        // The pipes from where it's wanted back to a machine with some left.
        let mut way: Vec<usize> = Vec::new();
        while got < amount
            && let Some(giver) = self.search(to, &mut way)
        {
            let room = way.iter().map(|&pipe| self.pipes[pipe].room).min();
            let most = (amount - got)
                .min(self.rooms[giver])
                .min(room.unwrap_or(NO_LIMIT));
            for &pipe in &way {
                self.pipes[pipe].room -= most;
                self.pipes[pipe ^ 1].room += most;
            }
            self.rooms[giver] -= most;
            got += most;
        }
        got
    }

    /// Finds the shortest way with room to `to` from a machine that has
    /// something left, and returns which it is, with the pipes on the way,
    /// the last first, in `way`. It goes by how far each node is known to
    /// be, and learns as it goes, so all the searches together take little
    /// more than one look at everything.
    fn search(&mut self, to: usize, way: &mut Vec<usize>) -> Option<usize> {
        way.clear();
        let mut at = to;
        loop {
            if self.work == 0 {
                return None;
            }
            if self.stale || self.looks > 4 * (self.pipes.len() + self.from.len()) as u64 {
                self.find_far();
                way.clear();
                at = to;
            }
            if self.far[to] == FAR_OFF {
                return None;
            }
            if self.far[at] == 0
                && let Some(giver) = self.giver(at)
            {
                return Some(giver);
            }
            // On to one that's nearer.
            let from = &self.from[at];
            let started = self.look[at];
            let next = (started..from.len()).find(|&i| {
                let back = from[i];
                self.pipes[back ^ 1].room > 0
                    && self.far[self.pipes[back].to].checked_add(1) == Some(self.far[at])
            });
            let looked = (next.unwrap_or(from.len()) - started) as u64 + 1;
            if let Some(next) = next {
                self.look[at] = next;
                let back = from[next];
                way.push(back ^ 1);
                at = self.pipes[back].to;
                self.looked(looked);
                continue;
            }
            // None is: it's further than it was thought, so back a step.
            let nearest = (from.iter())
                .filter(|&&back| self.pipes[back ^ 1].room > 0)
                .map(|&back| self.far[self.pipes[back].to].saturating_add(1))
                .min();
            let looked = looked + from.len() as u64;
            self.far[at] = nearest
                .filter(|&far| (far as usize) < self.from.len())
                .unwrap_or(FAR_OFF);
            self.look[at] = 0;
            self.looked(looked);
            if let Some(pipe) = way.pop() {
                at = self.pipes[pipe].to;
            }
        }
    }

    fn looked(&mut self, looks: u64) {
        self.looks += looks;
        self.work = self.work.saturating_sub(looks);
    }

    /// A machine at `node` that has something left.
    fn giver(&mut self, node: usize) -> Option<usize> {
        let (givers, empty) = &mut self.givers[node];
        while givers.get(*empty).is_some_and(|&i| self.rooms[i] == 0) {
            *empty += 1;
        }
        givers.get(*empty).copied()
    }

    /// Works out how far every node is.
    fn find_far(&mut self) {
        self.far.fill(FAR_OFF);
        self.look.fill(0);
        let mut queue: Vec<usize> = Vec::with_capacity(self.from.len());
        for node in 0..self.from.len() {
            if self.giver(node).is_some() {
                self.far[node] = 0;
                queue.push(node);
            }
        }
        let mut next = 0;
        while let Some(&at) = queue.get(next) {
            next += 1;
            for &pipe in &self.from[at] {
                let Pipe { to, room } = self.pipes[pipe];
                if room > 0 && self.far[to] == FAR_OFF {
                    self.far[to] = self.far[at] + 1;
                    queue.push(to);
                }
            }
        }
        self.looked((self.pipes.len() + self.from.len()) as u64);
        self.stale = false;
        self.looks = 0;
    }

    /// The node a machine gives to at `joint`, or takes from.
    fn node(&self, joint: usize, gives: bool) -> usize {
        self.nodes[2 * joint + usize::from(!gives)]
    }

    /// What's gone through a pipe.
    fn went(&self, pipe: usize) -> i64 {
        self.pipes[pipe ^ 1].room as i64
    }

    /// What goes through each joint and run, where `machines` have given or
    /// taken `amounts`. Along runs that are part of a node, it goes by a
    /// tree of them.
    fn flows(&self, layout: &Layout, machines: &[Placed], amounts: &[u64]) -> Flows {
        let count = layout.joints.len();
        // What's come to each joint, less what's gone from it, and what's
        // come to it at all.
        let mut left = vec![0i64; count];
        let mut flows = Flows {
            joints: vec![0; count],
            runs: vec![0; layout.runs.len()],
        };
        for (i, (machine, &amount)) in machines.iter().zip(amounts).enumerate() {
            let gives = machine.member.role == Role::Producer;
            let (at, node) = match gives {
                true => (&machine.gives_at, self.gives[i]),
                false => (&machine.takes_at, self.takes[i]),
            };
            let Some(node) = node else { continue };
            // One at several joints may be a node of its own: what went by
            // each of its pipes is at the first joint on the node it's to.
            let own = self.machines_from <= node;
            let parts: Vec<(usize, u64)> = if own {
                (self.from[node].iter())
                    .filter_map(|&pipe| {
                        let to = self.pipes[pipe].to;
                        let joint = at.iter().find(|&&j| self.node(j, gives) == to)?;
                        let pipe = if gives { pipe } else { pipe ^ 1 };
                        Some((*joint, self.went(pipe) as u64))
                    })
                    .collect()
            } else {
                at.first()
                    .map(|&joint| (joint, amount))
                    .into_iter()
                    .collect()
            };
            for (joint, amount) in parts {
                if gives {
                    left[joint] += amount as i64;
                    flows.joints[joint] += amount;
                } else {
                    left[joint] -= amount as i64;
                }
            }
        }
        let go = |flows: &mut Flows, left: &mut [i64], run: usize, went: i64| {
            let [a, b] = layout.runs[run].ends;
            flows.runs[run] = went;
            left[a] -= went;
            left[b] += went;
            flows.joints[if went > 0 { b } else { a }] += went.unsigned_abs();
        };
        for (run, pipe) in self.runs.iter().enumerate() {
            if let &Some(pipe) = pipe {
                let went = self.went(pipe) - self.went(pipe + 2);
                go(&mut flows, &mut left, run, went);
            }
        }
        // Within each node, from its joints with some left to those short:
        // each run of a tree carries all that's past it.
        let mut from: Vec<Vec<usize>> = vec![Vec::new(); count];
        for (i, run) in layout
            .runs
            .iter()
            .enumerate()
            .filter(|(i, _)| self.wide[*i])
        {
            for end in run.ends {
                from[end].push(i);
            }
        }
        let mut reached = vec![false; count];
        for root in 0..count {
            if std::mem::replace(&mut reached[root], true) {
                continue;
            }
            let mut order: Vec<(usize, Option<usize>)> = vec![(root, None)];
            let mut next = 0;
            while let Some(&(at, _)) = order.get(next) {
                next += 1;
                for &run in &from[at] {
                    let [a, b] = layout.runs[run].ends;
                    let to = if a == at { b } else { a };
                    if !std::mem::replace(&mut reached[to], true) {
                        order.push((to, Some(run)));
                    }
                }
            }
            for &(at, by) in order.iter().rev() {
                if let Some(run) = by {
                    let first = layout.runs[run].ends[0] == at;
                    let went = if first { left[at] } else { -left[at] };
                    go(&mut flows, &mut left, run, went);
                }
            }
        }
        flows
    }

    /// Every node there's a way with room to from `start` (or from which
    /// there's one to there, if `back`).
    fn reached(&self, start: impl Iterator<Item = usize>, back: bool) -> Vec<bool> {
        let mut reached = vec![false; self.from.len()];
        let mut queue: Vec<usize> = start.collect();
        for &node in &queue {
            reached[node] = true;
        }
        while let Some(at) = queue.pop() {
            for &pipe in &self.from[at] {
                let to = self.pipes[pipe].to;
                let way = if back { pipe ^ 1 } else { pipe };
                if self.pipes[way].room > 0 && !reached[to] {
                    reached[to] = true;
                    queue.push(to);
                }
            }
        }
        reached
    }

    /// The full conduits between what's left to give and the machines
    /// `short`: those with what's left right behind them and `short` right
    /// ahead, or, where there are several in a row, the first.
    fn full_before(&self, layout: &Layout, short: &[usize]) -> Vec<IVec3> {
        let givers = (self.gives.iter().zip(&self.rooms))
            .filter(|&(_, &room)| room > 0)
            .filter_map(|(&node, _)| node);
        let behind = self.reached(givers, false);
        let ahead = self.reached(short.iter().filter_map(|&i| self.takes[i]), true);
        let full = |pipe: usize| {
            let Pipe { to, room } = self.pipes[pipe];
            (room == 0 && behind[self.pipes[pipe ^ 1].to] && !behind[to]).then_some(ahead[to])
        };
        let joints = (self.through.iter().zip(&layout.joints))
            .filter_map(|(&pipe, joint)| Some((full(pipe?)?, std::slice::from_ref(&joint.pos))));
        // (A run may be full either way.)
        let runs = (self.runs.iter().zip(&layout.runs)).filter_map(|(&pipe, run)| {
            let right_before = full(pipe?).or_else(|| full(pipe? + 2))?;
            Some((right_before, &run.slowest[..]))
        });
        let full: Vec<(bool, &[IVec3])> = joints.chain(runs).collect();
        let any = full.iter().any(|(right_before, _)| *right_before);
        let mut conduits: Vec<IVec3> = (full.into_iter())
            .filter(|(right_before, _)| *right_before || !any)
            .flat_map(|(_, conduits)| conduits)
            .copied()
            .collect();
        conduits.sort_by_key(|pos| pos.to_array());
        conduits.dedup();
        conduits
    }
}

#[cfg(test)]
mod tests;
