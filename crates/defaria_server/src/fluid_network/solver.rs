//! The fluid solver: moves fluid between machines' tanks and the network
//! they're on, each network tick, for every running fluid network.
//!
//! A network is one shared tank ([`FluidNet`]) as big as its pipes
//! together. Each tick, in order:
//!
//! 1. `output` ports (a pump) give their tank's fluid to the network, as
//!    much as there's room for;
//! 2. `input` ports (an outlet) take from it, as much as their tanks
//!    hold, in equal shares when there isn't enough for all;
//! 3. if they still want more, `store` ports (a tank) give to the network
//!    and the inputs take again; otherwise the stores take what's left in
//!    the pipes.
//!
//! What goes in and what comes out in a tick are each limited by the
//! network's throughput: its slowest pipe's, in blocks a second. A network
//! takes in only the fluid it holds (any, when empty), and none at all
//! while it holds two (see [`FluidNet`]), and never a fluid hotter than its
//! coolest pipe's `max_temperature`.

use std::ops::AddAssign;

use bevy::{platform::collections::HashMap, prelude::*};

use super::FluidNet;
use crate::{
    machine::{MachinePortRef, MachinePorts},
    network::{NetworkClock, NetworkId, NetworkMap, Networks, Slowest, last_second::LastSecond},
};
use defaria_core::{
    content::{Content, FULL_FLUID, PortRole, Solver},
    machine::Tanks,
};

/// What a fluid network's pipes allow.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Limits {
    /// The slowest pipes, whose throughput is in blocks of fluid a second.
    pub slowest: Slowest,
    /// The coolest pipe's `max_temperature`, if any pipe has one.
    pub max_temperature: Option<f32>,
}

impl Limits {
    /// Whether the pipes take fluid at the `temperature` it has, if it has
    /// one.
    pub fn stands(&self, temperature: Option<f32>) -> bool {
        match (self.max_temperature, temperature) {
            (Some(max), Some(hot)) => hot <= max,
            _ => true,
        }
    }
}

/// Each fluid network's [`Limits`].
#[derive(Resource, Debug, Default)]
pub struct FluidLimits(pub HashMap<NetworkId, Limits>);

/// Works out [`FluidLimits`] again when the networks change: a pipe
/// placed, broken or changed in place (another metal) may change them
/// without changing the network's size.
pub(super) fn find_limits(
    networks: Res<Networks>,
    content: Res<Content>,
    mut limits: ResMut<FluidLimits>,
) {
    if !networks.is_changed() {
        return;
    }
    limits.0.clear();
    for (id, network) in networks.iter() {
        if content.networks[network.kind()].solver != Solver::Fluid {
            continue;
        }
        let max_temperature = (network.conduits().iter())
            .filter_map(|&pos| content.conduit(networks.state(pos)?)?.max_temperature)
            .reduce(f32::min);
        let slowest = Slowest::of(network, &networks, &content);
        limits.0.insert(
            id,
            Limits {
                slowest,
                max_temperature,
            },
        );
    }
}

/// How much fluid each network moved over the last second.
#[derive(Resource, Debug, Default)]
pub struct FluidMoved(pub HashMap<NetworkId, LastSecond<FluidFlow>>);

/// How much fluid went into a network's pipes, and out of them, in units.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FluidFlow {
    pub into: u64,
    pub out: u64,
}

impl AddAssign for FluidFlow {
    fn add_assign(&mut self, more: Self) {
        self.into += more.into;
        self.out += more.out;
    }
}

/// How many whole fluid units a rate of `blocks_per_second` moves on the
/// current network tick: the ticks of each second add up to the rate
/// exactly (see [`NetworkClock::share`]).
pub fn units_this_tick(clock: &NetworkClock, blocks_per_second: f64) -> u64 {
    if blocks_per_second <= 0.0 || !blocks_per_second.is_finite() {
        return 0;
    }
    clock.share((blocks_per_second * FULL_FLUID as f64).floor() as u64)
}

/// The temperature of the fluid block `fluid`, if it has one.
pub fn temperature(content: &Content, fluid: &str) -> Option<f32> {
    content
        .default_state(fluid)
        .and_then(|state| content.state(state).fluid.as_ref()?.temperature)
}

/// One step of one network: the ports are its machine ports, with each
/// one's tank.
pub struct Step<'a> {
    pub net: &'a mut FluidNet,
    /// Which of its inputs (its place among them) is next to get a unit
    /// more than the others, where what they share doesn't divide evenly.
    /// It goes round, so over time they get the same, even at a rate of a
    /// unit a tick.
    pub turn: &'a mut usize,
    /// How much it holds at most, in fluid units.
    pub capacity: u64,
    /// The most that goes in, and the most that comes out, this step.
    pub budget_in: u64,
    pub budget_out: u64,
    /// Whether it may take a fluid in, by its block id.
    pub carries: &'a dyn Fn(&str) -> bool,
}

impl Step<'_> {
    fn room(&self) -> u64 {
        self.capacity.saturating_sub(self.net.total())
    }

    /// Takes what it can from `tank` into the network.
    fn take_from(&mut self, tank: &mut defaria_core::machine::Tank) {
        let Some(fluid) = tank.fluid.clone() else {
            return;
        };
        if !self.net.takes(&fluid) || !(self.carries)(&fluid) {
            return;
        }
        let amount = tank.amount.min(self.room()).min(self.budget_in);
        let moved = tank.drain(amount);
        self.net.add(&fluid, moved);
        self.budget_in -= moved;
    }

    /// Gives what it can from the network into `tank`.
    fn give_to(&mut self, tank: &mut defaria_core::machine::Tank) {
        let held: Vec<String> = self.net.held.iter().map(|h| h.fluid.clone()).collect();
        for fluid in held {
            if self.budget_out == 0 {
                return;
            }
            if !tank.takes(&fluid) {
                continue;
            }
            let amount = self.net.amount(&fluid).min(self.budget_out);
            self.give(&fluid, amount, tank);
        }
    }

    /// Gives what it can from the network into the tanks `inputs`, in
    /// equal shares: a tank with room for less than its share is filled,
    /// and the others share the rest.
    fn share_out(&mut self, inputs: &[usize], tanks: &mut [&mut defaria_core::machine::Tank]) {
        // One holding two fluids, as when two networks join, serves its
        // inputs in order: a last drop of one shared out would leave every
        // tank with some of it, and none could take the other.
        if self.net.held.len() > 1 {
            for &i in inputs {
                self.give_to(tanks[i]);
            }
            return;
        }
        let Some(fluid) = self.net.held.first().map(|held| held.fluid.clone()) else {
            return;
        };
        // (By their places in `inputs`, as `turn` is, since which of them
        // take any changes from tick to tick.)
        let mut takers: Vec<usize> = (0..inputs.len())
            .filter(|&at| tanks[inputs[at]].takes(&fluid) && tanks[inputs[at]].room() > 0)
            .collect();
        // Those a share fills, least room first: each leaves more for the
        // rest.
        let mut rest = self.net.amount(&fluid).min(self.budget_out);
        let mut smallest: Vec<usize> = takers.iter().map(|&at| inputs[at]).collect();
        smallest.sort_by_key(|&i| tanks[i].room());
        for (n, &i) in smallest.iter().enumerate() {
            let room = tanks[i].room();
            if room > rest / (smallest.len() - n) as u64 {
                break;
            }
            self.give(&fluid, room, tanks[i]);
            rest -= room;
        }
        // The others get the same, and the units left over go one each to
        // the next in turn. (Each has room for one more than its share, or
        // that would have filled it.)
        takers.retain(|&at| tanks[inputs[at]].room() > 0);
        if takers.is_empty() {
            return;
        }
        let n = takers.len() as u64;
        let (each, over) = (rest / n, (rest % n) as usize);
        let next = takers.partition_point(|&at| at < *self.turn);
        takers.rotate_left(next);
        for (n, &at) in takers.iter().enumerate() {
            self.give(&fluid, each + u64::from(n < over), tanks[inputs[at]]);
        }
        if over > 0 {
            *self.turn = takers[over - 1] + 1;
        }
    }

    /// Gives up to `amount` of `fluid` from the network into `tank`.
    fn give(&mut self, fluid: &str, amount: u64, tank: &mut defaria_core::machine::Tank) {
        let moved = tank.fill(fluid, amount);
        self.net.take(fluid, moved);
        self.budget_out -= moved;
    }

    /// Moves fluid between the network and `ports`, by role, as the module
    /// docs say. `tank` gives each port's tank.
    pub fn run(
        &mut self,
        ports: &[(PortRole, usize)],
        tanks: &mut [&mut defaria_core::machine::Tank],
    ) {
        for &(role, i) in ports {
            if role == PortRole::Output {
                self.take_from(tanks[i]);
            }
        }
        let inputs: Vec<usize> = ports
            .iter()
            .filter(|(role, _)| *role == PortRole::Input)
            .map(|&(_, i)| i)
            .collect();
        let stores: Vec<usize> = ports
            .iter()
            .filter(|(role, _)| *role == PortRole::Store)
            .map(|&(_, i)| i)
            .collect();
        self.share_out(&inputs, tanks);
        let hungry = self.budget_out > 0
            && inputs
                .iter()
                .any(|&i| tanks[i].room() > 0 && self.net.total() == 0);
        if hungry {
            for &i in &stores {
                self.take_from(tanks[i]);
            }
            self.share_out(&inputs, tanks);
        } else {
            for &i in &stores {
                self.give_to(tanks[i]);
            }
        }
    }
}

/// Runs every fluid network that isn't frozen and has machine ports.
pub(super) fn run_networks(
    clock: Res<NetworkClock>,
    networks: Res<Networks>,
    ports: Res<MachinePorts>,
    content: Res<Content>,
    mut nets: ResMut<NetworkMap<FluidNet>>,
    limits: Res<FluidLimits>,
    mut moved: ResMut<FluidMoved>,
    mut turns: Local<HashMap<NetworkId, usize>>,
    mut machines: Query<&mut Tanks, Without<crate::simulation::Frozen>>,
) {
    if networks.is_changed() {
        turns.retain(|&id, _| networks.get(id).is_some());
        moved.0.retain(|&id, _| networks.get(id).is_some());
    }
    let mut ids: Vec<(NetworkId, &[MachinePortRef])> = ports.iter().collect();
    ids.sort_by_key(|(id, _)| *id);
    for (id, on) in ids {
        let Some(network) = networks.get(id) else {
            continue;
        };
        if network.is_frozen() || content.networks[network.kind()].solver != Solver::Fluid {
            continue;
        }
        let Some(limit) = limits.0.get(&id) else {
            continue;
        };
        let budget = units_this_tick(&clock, limit.slowest.throughput as f64);
        if budget == 0 {
            continue;
        }
        // Each machine's tank once, however many of its faces are joined.
        let mut seen: Vec<(Entity, usize, PortRole)> = Vec::new();
        for port in on {
            let (Some(entity), Some(tank)) = (port.entity, port.tank) else {
                continue;
            };
            if !seen.iter().any(|&(e, t, _)| e == entity && t == tank) {
                seen.push((entity, tank, port.role));
            }
        }
        let mut taken: Vec<(Entity, usize, defaria_core::machine::Tank)> = Vec::new();
        for &(entity, tank, _) in &seen {
            if let Ok(tanks) = machines.get(entity)
                && let Some(tank_now) = tanks.0.get(tank)
            {
                taken.push((entity, tank, tank_now.clone()));
            }
        }
        if taken.is_empty() {
            continue;
        }
        let roles: Vec<(PortRole, usize)> = seen
            .iter()
            .filter_map(|&(entity, tank, role)| {
                let i = taken
                    .iter()
                    .position(|&(e, t, _)| e == entity && t == tank)?;
                Some((role, i))
            })
            .collect();
        let carries = |fluid: &str| limit.stands(temperature(&content, fluid));
        let net = nets.get_mut(id);
        let mut step = Step {
            net,
            turn: turns.entry(id).or_default(),
            capacity: (network.capacity() * FULL_FLUID as f64).floor() as u64,
            budget_in: budget,
            budget_out: budget,
            carries: &carries,
        };
        let mut tanks: Vec<&mut defaria_core::machine::Tank> =
            taken.iter_mut().map(|(_, _, tank)| tank).collect();
        step.run(&roles, &mut tanks);
        *moved.0.entry(id).or_default().on(clock.ticks) = FluidFlow {
            into: budget - step.budget_in,
            out: budget - step.budget_out,
        };
        for (entity, index, tank) in taken {
            if let Ok(mut tanks) = machines.get_mut(entity)
                && tanks.0[index] != tank
            {
                tanks.0[index] = tank;
            }
        }
    }
}
