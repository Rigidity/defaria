//! The `energy` solver: moves energy between the machines on each network
//! whose kind's solver is `energy` (the test mods' electric network).
//!
//! Energy is counted in whole joules (J), rates in watts (J/s); see
//! `docs/decisions.md`. It lives only in machines' [`EnergyBuffer`]s:
//! wires hold none, so a network merging or splitting moves no energy.
//!
//! Each network tick ([`NetworkClock`], [`TICKS_PER_SECOND`] a second,
//! counted in `FixedUpdate`):
//!
//! 1. Machines that `generate` fill their buffers by that much.
//! 2. Each running network balances its machines' ports ([`balance`]):
//!    producers offer (up to their `max_out` and what they hold), consumers
//!    ask (up to their `max_in` and their room), storage does both.
//!    Consumers are served from producers first, then storage; what
//!    producers have left over charges storage. What consumers need to
//!    run this tick (their `use`, and any [`EnergyNeed`]), less what
//!    their buffers hold, is served before their buffers are topped up; in a shortage those needs are
//!    served whole, the smallest first ([`serve_smallest_first`]), so
//!    some run and the rest wait. Each conduit passes on no more than its
//!    own throughput: when more would move in all than the weakest carries,
//!    it goes by ways that have room ([`routing`](super::routing)), so a
//!    weak wire holds back only what has to go through it. A frozen network
//!    is skipped, so its machines keep what they hold.
//! 3. Machines that `use` energy pay for the tick from their buffer, and
//!    are active ([`MachineActive`]) while they can; with power for only
//!    some ticks, as [`Lit`] has it.
//!
//! So energy enters the world only at generators and leaves only at
//! machines that use it. [`EnergyReport`] keeps what each network stored,
//! produced, consumed and needed, for the `network` command and what
//! players see of the wire they look at (`server::looked_at`), and
//! [`EnergyMoved`] what each machine gave, got and needed.

use std::ops::AddAssign;

use bevy::{platform::collections::HashMap, prelude::*};

use super::{
    Limits, NetworkId, NetworkLimits, Networks,
    last_second::LastSecond,
    routing::{self, Layout, Layouts, Placed, Routed},
    tick::{NetworkClock, NetworkTick, on_network_tick},
};
use crate::machine::{MachinePorts, lit::Lit};
use defaria_core::{
    content::{Content, PortRole, Solver},
    machine::{EnergyBuffer, MachineActive},
    network::TICKS_PER_SECOND,
};

/// Charge only from the energy actually delivered or already in storage.
fn charge_cells(
    content: Res<defaria_core::content::Content>,
    clock: Res<NetworkClock>,
    voxels: defaria_core::world::Voxels,
    mut report: ResMut<EnergyReport>,
    mut machines: Query<
        (
            &crate::block_entity::BlockEntity,
            &mut EnergyBuffer,
            &mut defaria_core::machine::Slots,
        ),
        Without<crate::simulation::Frozen>,
    >,
) {
    for (block, mut buffer, mut slots) in &mut machines {
        if buffer.stored == 0 {
            continue;
        }
        let Some(group) = voxels
            .get(block.pos)
            .and_then(|s| content.machine(s)?.charges)
        else {
            continue;
        };
        let budget = clock.share(buffer.max_in).min(buffer.stored);
        let mut left = budget;
        let Some(group) = slots.bypass_change_detection().0.get_mut(group) else {
            continue;
        };
        for stack in group.slots.iter_mut().flatten() {
            left -= defaria_core::portable::charge(&content, stack, left);
            if left == 0 {
                break;
            }
        }
        if left < budget {
            slots.set_changed();
            report.used += buffer.drain(budget - left);
        }
    }
}

pub struct EnergyPlugin;

impl Plugin for EnergyPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            FixedUpdate,
            charge_cells
                .in_set(NetworkTick::Machines)
                .run_if(on_network_tick),
        );
        app.init_resource::<EnergyReport>()
            .init_resource::<Layouts>()
            .init_resource::<routing::Budget>()
            .register_type::<EnergyMoved>()
            .register_required_components::<EnergyBuffer, EnergyMoved>()
            .add_systems(
                FixedUpdate,
                (generate, solve, use_energy)
                    .chain()
                    .run_if(on_network_tick)
                    .in_set(NetworkTick::Solve)
                    .in_set(EnergySystems),
            );
    }
}

/// Where the energy solver runs, in `FixedUpdate`: in
/// [`NetworkTick::Solve`], before the fluid and item solvers.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct EnergySystems;

/// What a machine does on a network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Gives energy: a generator.
    Producer,
    /// Takes energy: a lamp.
    Consumer,
    /// Takes the network's surplus and covers its shortage: a battery.
    Storage,
}

/// One machine on a network, for a tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member {
    pub role: Role,
    /// The most it can give this tick (0 for a consumer).
    pub offer: u64,
    /// The most it can take this tick (0 for a producer).
    pub demand: u64,
    /// Of a consumer's demand, what it needs this tick to keep running
    /// and doesn't hold already: served before any consumer's buffer is
    /// topped up.
    pub need: u64,
}

/// What a network tick moved: each member's `given` and `taken`, in order,
/// and the totals.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Flow {
    pub given: Vec<u64>,
    pub taken: Vec<u64>,
    /// Given by producers.
    pub produced: u64,
    /// Taken by consumers.
    pub consumed: u64,
    /// Taken by storage.
    pub charged: u64,
    /// Given by storage.
    pub discharged: u64,
}

/// Balances one network for a tick, moving at most `limit` in all.
/// Everything given is taken: `produced + discharged == consumed +
/// charged`.
pub fn balance(members: &[Member], limit: u64) -> Flow {
    let of = |role: Role, field: fn(&Member) -> u64| -> Vec<u64> {
        members
            .iter()
            .map(|m| if m.role == role { field(m) } else { 0 })
            .collect()
    };
    let producer_offers = of(Role::Producer, |m| m.offer);
    let consumer_demands = of(Role::Consumer, |m| m.demand);
    let consumer_needs = of(Role::Consumer, |m| m.need.min(m.demand));
    let storage_offers = of(Role::Storage, |m| m.offer);
    let storage_demands = of(Role::Storage, |m| m.demand);
    let supply: u64 = producer_offers.iter().sum();
    let demand: u64 = consumer_demands.iter().sum();
    let reserve: u64 = storage_offers.iter().sum();
    let room: u64 = storage_demands.iter().sum();

    let consumed = demand.min(supply.saturating_add(reserve)).min(limit);
    let from_producers = supply.min(consumed);
    let discharged = consumed - from_producers;
    let charged = (supply - from_producers).min(room).min(limit - consumed);
    let produced = from_producers + charged;

    let mut given = share_out(produced, &producer_offers);
    // Needs first, whole and the smallest first; then what's left tops
    // buffers up, in proportion to the room each has left.
    let needed: u64 = consumer_needs.iter().sum();
    let mut taken = serve_smallest_first(consumed.min(needed), &consumer_needs);
    let top_ups: Vec<u64> = consumer_demands
        .iter()
        .zip(&taken)
        .map(|(demand, served)| demand - served)
        .collect();
    for (t, s) in taken
        .iter_mut()
        .zip(share_out(consumed - consumed.min(needed), &top_ups))
    {
        *t += s;
    }
    for (g, s) in given.iter_mut().zip(share_out(discharged, &storage_offers)) {
        *g += s;
    }
    for (t, s) in taken.iter_mut().zip(share_out(charged, &storage_demands)) {
        *t += s;
    }
    Flow {
        given,
        taken,
        produced,
        consumed,
        charged,
        discharged,
    }
}

/// Serves `total` out to `demands` whole, the smallest first (the first of
/// equal ones first), until it runs out: the one it runs out on gets what's
/// left. `total` must be at most the demands' sum. A shortage leaves some
/// consumers running and the rest waiting, rather than every one short and
/// none able to pay for its tick.
pub fn serve_smallest_first(total: u64, demands: &[u64]) -> Vec<u64> {
    let mut order: Vec<usize> = (0..demands.len()).collect();
    order.sort_by_key(|&i| (demands[i], i));
    let mut out = vec![0; demands.len()];
    let mut left = total;
    for i in order {
        let served = demands[i].min(left);
        out[i] = served;
        left -= served;
    }
    debug_assert_eq!(left, 0, "serving {total} over demands of {demands:?}");
    out
}

/// Shares `total` out in proportion to `caps`, in whole units, none more
/// than its cap, adding up to `total` exactly (which must be at most the
/// caps' sum): each rounded down, then one more to those with the largest
/// remainders.
pub fn share_out(total: u64, caps: &[u64]) -> Vec<u64> {
    let sum: u128 = caps.iter().map(|&c| c as u128).sum();
    if total == 0 || sum == 0 {
        return vec![0; caps.len()];
    }
    assert!(total as u128 <= sum, "sharing {total} over caps of {sum}");
    let total = total as u128;
    let mut out: Vec<u64> = caps
        .iter()
        .map(|&c| (total * c as u128 / sum) as u64)
        .collect();
    let mut left = total as u64 - out.iter().sum::<u64>();
    let mut order: Vec<(u128, usize)> = caps
        .iter()
        .enumerate()
        .map(|(i, &c)| (total * c as u128 % sum, i))
        .filter(|&(remainder, _)| remainder > 0)
        .collect();
    order.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for (_, i) in order {
        if left == 0 {
            break;
        }
        out[i] += 1;
        left -= 1;
    }
    debug_assert_eq!(left, 0);
    out
}

/// What the energy networks did: each one's last second, and the world's
/// totals.
#[derive(Resource, Debug, Default)]
pub struct EnergyReport {
    pub networks: HashMap<NetworkId, NetworkEnergy>,
    /// All the energy generators have made.
    pub generated: u64,
    /// All the energy machines have used up.
    pub used: u64,
}

/// One energy network's report.
#[derive(Debug, Clone, Default)]
pub struct NetworkEnergy {
    /// What its storage holds, and could.
    pub stored: u64,
    pub capacity: u64,
    /// What its weakest conduit carries, in watts: as much as any of them
    /// does for sure, whichever way it goes.
    pub limit: u64,
    pub frozen: bool,
    /// The full conduits that last held it back, sorted.
    held_back_at: Vec<IVec3>,
    moved: LastSecond<LineEnergy>,
    /// What each machine gave it and got from it, by where it is.
    machines: HashMap<IVec3, LastSecond<Exchanged>>,
}

/// What a machine gave a network and got from it, in joules.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Exchanged {
    pub given: u64,
    pub got: u64,
}

impl AddAssign for Exchanged {
    fn add_assign(&mut self, more: Self) {
        self.given += more.given;
        self.got += more.got;
    }
}

/// What a network moved, in joules.
#[derive(Debug, Clone, Copy, Default)]
struct LineEnergy {
    produced: u64,
    consumed: u64,
    carried: u64,
    needed: u64,
    /// How much of what its consumers needed, and could have taken, it
    /// didn't bring them.
    unmet: u64,
    /// How much of that was for want of a way there with room.
    held_back: u64,
}

impl AddAssign for LineEnergy {
    fn add_assign(&mut self, more: Self) {
        self.produced += more.produced;
        self.consumed += more.consumed;
        self.carried += more.carried;
        self.needed += more.needed;
        self.unmet += more.unmet;
        self.held_back += more.held_back;
    }
}

impl NetworkEnergy {
    /// What producers gave in the last second.
    pub fn produced(&self) -> u64 {
        self.moved.total_then().produced
    }

    /// What consumers took in the last second.
    pub fn consumed(&self) -> u64 {
        self.moved.total_then().consumed
    }

    /// All that moved along it in the last second, to and from storage
    /// too.
    pub fn carried(&self) -> u64 {
        self.moved.total_then().carried
    }

    /// What its consumers needed to keep running in the last second.
    pub fn needed(&self) -> u64 {
        self.moved.total_then().needed
    }

    /// What each machine gave it and got from it in the last second, now
    /// that tick `now` has run, in order of where they are.
    pub fn machines(&self, now: u64) -> Vec<(IVec3, Exchanged)> {
        let mut machines: Vec<(IVec3, Exchanged)> = (self.machines.iter())
            .map(|(&pos, moved)| (pos, moved.total(now)))
            .filter(|(_, moved)| *moved != Exchanged::default())
            .collect();
        machines.sort_by_key(|(pos, _)| pos.to_array());
        machines
    }

    /// Whether some of its consumers went without in the last second: they
    /// got less than they needed, and what they held didn't make it up. One
    /// that can't take what it needs any faster isn't its doing.
    pub fn is_short(&self) -> bool {
        let moved = self.moved.total_then();
        moved.unmet > 0 && moved.consumed < moved.needed
    }

    /// Whether it's short because its conduits carry no more that way,
    /// rather than for want of energy.
    pub fn is_held_back(&self) -> bool {
        let moved = self.moved.total_then();
        self.is_short() && moved.held_back * 2 > moved.unmet
    }

    /// The full conduits that hold it back, if [some](Self::is_held_back)
    /// do.
    pub fn held_back_at(&self) -> &[IVec3] {
        if self.is_held_back() {
            &self.held_back_at
        } else {
            &[]
        }
    }
}

/// What a machine gave its energy networks, got from them and needed, over
/// the last second: every machine with an [`EnergyBuffer`] has one.
#[derive(Component, Reflect, Debug, Clone, Default)]
#[reflect(Component)]
pub struct EnergyMoved(pub LastSecond<MachineEnergy>);

/// What a machine gave, got and needed, in joules.
#[derive(Reflect, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MachineEnergy {
    pub given: u64,
    pub got: u64,
    /// What it needed to keep running (0 but for a consumer).
    pub needed: u64,
    /// How much of that it neither held nor got.
    pub unmet: u64,
    /// How much of that it couldn't have taken, by its own `max_in`,
    /// however much there was.
    pub too_fast: u64,
}

impl AddAssign for MachineEnergy {
    fn add_assign(&mut self, more: Self) {
        self.given += more.given;
        self.got += more.got;
        self.needed += more.needed;
        self.unmet += more.unmet;
        self.too_fast += more.too_fast;
    }
}

impl MachineEnergy {
    /// Whether it went without: it got less than it needed, and what it
    /// held didn't make it up.
    pub fn is_short(&self) -> bool {
        self.unmet > 0 && self.got < self.needed
    }

    /// Whether it's short because it takes energy too slowly, rather than
    /// for want of it.
    pub fn is_too_slow(&self) -> bool {
        self.is_short() && self.too_fast * 2 > self.unmet
    }
}

/// Energy a machine needs on the next network tick to keep running, on
/// top of its `use`: a running recipe's share, say. Set by whatever runs
/// the machine; the solver serves it before topping buffers up, so a
/// machine filling its buffer doesn't starve one that's working.
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[reflect(Component)]
pub struct EnergyNeed(pub u64);

/// Fills machines that generate.
fn generate(
    clock: Res<NetworkClock>,
    mut buffers: Query<&mut EnergyBuffer, Without<crate::simulation::Frozen>>,
    mut report: ResMut<EnergyReport>,
) {
    for mut buffer in &mut buffers {
        if buffer.generate == 0 || buffer.room() == 0 {
            continue;
        }
        let due = clock.share(buffer.generate);
        let made = buffer.fill(due);
        report.generated += made;
    }
}

/// How many watts an energy network with these `limits` carries.
pub fn watts(limits: &Limits) -> u64 {
    limits.a_second(1)
}

/// Balances every running energy network.
fn solve(
    clock: Res<NetworkClock>,
    networks: Res<Networks>,
    content: Res<Content>,
    ports: Res<MachinePorts>,
    limits: Res<NetworkLimits>,
    layouts: Res<Layouts>,
    budget: Res<routing::Budget>,
    mut buffers: Query<
        (&mut EnergyBuffer, &mut EnergyMoved, Option<&EnergyNeed>),
        Without<crate::simulation::Frozen>,
    >,
    mut report: ResMut<EnergyReport>,
) {
    let mut ids: Vec<NetworkId> = networks
        .iter()
        .filter(|(_, n)| content.networks[n.kind()].solver == Solver::Energy)
        .map(|(id, _)| id)
        .collect();
    ids.sort();
    report.networks.retain(|id, _| networks.get(*id).is_some());
    let mut work = budget.0;
    for id in ids {
        let network = networks.get(id).unwrap();
        let limit = limits.0.get(&id).map(watts);
        // Each machine once, with every role its ports here have.
        let mut machines: Vec<(Entity, bool, bool)> = Vec::new();
        let mut places: HashMap<Entity, IVec3> = HashMap::new();
        let mut known: HashMap<Entity, usize> = HashMap::new();
        for port in ports.on(id) {
            let Some(entity) = port.entity else { continue };
            places.insert(entity, port.pos);
            let at = *known.entry(entity).or_insert_with(|| {
                machines.push((entity, false, false));
                machines.len() - 1
            });
            machines[at].1 |= port.role.gives();
            machines[at].2 |= port.role.takes();
        }
        machines.retain(|m| buffers.contains(m.0));
        let entry = report.networks.entry(id).or_default();
        entry.frozen = network.is_frozen();
        // What it did under another limit says nothing of how it does now.
        let now = limit.unwrap_or(0);
        if entry.limit != now {
            entry.limit = now;
            entry.moved = default();
        }
        // Nothing yet this tick.
        entry.moved.on(clock.ticks);
        let Some(limit) = limit else { continue };
        if !network.is_frozen() {
            // Each, and what it needs to run this tick, whatever it holds.
            let (members, running): (Vec<Member>, Vec<u64>) = machines
                .iter()
                .map(|&(entity, gives, takes)| {
                    let (buffer, mut moved, need) = buffers.get_mut(entity).unwrap();
                    // What it's given and taken this tick on the networks
                    // before this one: its rates hold across them all.
                    let MachineEnergy { given, got, .. } = *moved.0.on(clock.ticks);
                    let role = match (gives, takes) {
                        (true, true) => Role::Storage,
                        (true, false) => Role::Producer,
                        _ => Role::Consumer,
                    };
                    let running = match role {
                        Role::Consumer => clock.share(buffer.uses) + need.map_or(0, |need| need.0),
                        Role::Producer | Role::Storage => 0,
                    };
                    // What it can't pay for this tick from what it
                    // holds, so a machine that can't run on its own is
                    // served before one that can.
                    let need = running.saturating_sub(buffer.stored);
                    let member = Member {
                        role,
                        need,
                        offer: if gives {
                            clock
                                .share(buffer.max_out)
                                .saturating_sub(given)
                                .min(buffer.stored)
                        } else {
                            0
                        },
                        demand: if takes {
                            clock
                                .share(buffer.max_in)
                                .saturating_sub(got)
                                .min(buffer.room())
                        } else {
                            0
                        },
                    };
                    (member, running)
                })
                .unzip();
            // No conduit passes on more than all that moves. Only if that's
            // more than the weakest carries does it matter which way it
            // goes.
            let flow = balance(&members, u64::MAX);
            let Routed { flow, held_back_at } =
                if flow.consumed + flow.charged <= clock.share(limit) {
                    Routed { flow, ..default() }
                } else {
                    let Some(layout) = layouts.get(&networks, &content, id) else {
                        continue;
                    };
                    let on = |which: fn(PortRole) -> bool| {
                        layout.joints_of(ports.on(id).iter().filter(|port| which(port.role)))
                    };
                    let (gives_at, takes_at) = (on(PortRole::gives), on(PortRole::takes));
                    let joints = |of: &HashMap<IVec3, Vec<usize>>, entity: Entity| {
                        of.get(&places[&entity]).cloned().unwrap_or_default()
                    };
                    let placed: Vec<Placed> = (machines.iter().zip(&members))
                        .map(|(&(entity, ..), &member)| Placed {
                            member,
                            gives_at: joints(&gives_at, entity),
                            takes_at: joints(&takes_at, entity),
                        })
                        .collect();
                    // Half of what's left at most, so one that's too much
                    // leaves the rest enough to be routed.
                    let most = work.div_ceil(2);
                    let mut left = most;
                    let routed =
                        routing::route(&layout, &placed, |watts| clock.share(watts), &mut left);
                    work -= most - left;
                    routed.unwrap_or_else(|| as_one(&members, clock.share(limit), &layout))
                };
            let carried = flow.consumed + flow.charged;
            let mut unmet = 0;
            for (i, &(entity, _, _)) in machines.iter().enumerate() {
                let (give, take) = (flow.given[i], flow.taken[i]);
                let Member { need, demand, .. } = members[i];
                unmet += need.min(demand).saturating_sub(take);
                let (mut buffer, mut moved, _) = buffers.get_mut(entity).unwrap();
                let tick = moved.0.on(clock.ticks);
                tick.given += give;
                tick.got += take;
                if running[i] > 0 {
                    // On several networks it needs it once, and the last to
                    // serve it says what it went without.
                    tick.needed = running[i];
                    tick.unmet = need.saturating_sub(take);
                    tick.too_fast = need.saturating_sub(demand.max(take));
                }
                if give == 0 && take == 0 {
                    continue;
                }
                let exchanged = entry.machines.entry(places[&entity]).or_default();
                *exchanged.on(clock.ticks) = Exchanged {
                    given: give,
                    got: take,
                };
                let drained = buffer.drain(give);
                let filled = buffer.fill(take);
                debug_assert_eq!((drained, filled), (give, take));
            }
            *entry.moved.on(clock.ticks) = LineEnergy {
                produced: flow.produced,
                consumed: flow.consumed,
                carried,
                needed: running.iter().sum(),
                unmet,
                held_back: if held_back_at.is_empty() { 0 } else { unmet },
            };
            if !held_back_at.is_empty() {
                entry.held_back_at = held_back_at;
            }
        }
        // Those that are off it, or have been idle for a while, are
        // forgotten.
        if clock.ticks.is_multiple_of(TICKS_PER_SECOND.into()) {
            (entry.machines).retain(|_, moved| moved.total(clock.ticks) != Exchanged::default());
        }
        entry.stored = 0;
        entry.capacity = 0;
        for &(entity, gives, takes) in &machines {
            if gives && takes {
                let (buffer, ..) = buffers.get(entity).unwrap();
                entry.stored += buffer.stored;
                entry.capacity += buffer.capacity;
            }
        }
    }
}

/// Shares energy out on a line that's too much to route, as if all of it
/// went through its weakest conduits, which carry `limit` this tick.
fn as_one(members: &[Member], limit: u64, layout: &Layout) -> Routed {
    let flow = balance(members, limit);
    let unmet = (members.iter().zip(&flow.taken)).any(|(m, &taken)| taken < m.need.min(m.demand));
    let full = flow.consumed + flow.charged >= limit;
    Routed {
        held_back_at: if unmet && full {
            layout.weakest()
        } else {
            Vec::new()
        },
        flow,
    }
}

/// Machines that use energy pay for the tick, and work while they can.
fn use_energy(
    clock: Res<NetworkClock>,
    mut machines: Query<
        (&mut EnergyBuffer, Option<(&mut MachineActive, &mut Lit)>),
        Without<crate::simulation::Frozen>,
    >,
    mut report: ResMut<EnergyReport>,
) {
    for (mut buffer, active) in &mut machines {
        if buffer.uses == 0 {
            continue;
        }
        let due = clock.share(buffer.uses);
        if due == 0 {
            // Nothing owed on this tick: it stays as it was.
            continue;
        }
        let paid = buffer.stored >= due;
        if paid {
            buffer.drain(due);
            report.used += due;
        }
        if let Some((mut active, mut lit)) = active {
            // One that burns fuel for it, with no power coming in, is lit
            // exactly while it pays.
            let working = if buffer.max_in > 0 {
                lit.tick(paid, active.0)
            } else {
                paid
            };
            active.set_if_neq(MachineActive(working));
        }
    }
}

/// The energy part of the headless `network` line, for an energy network.
/// One the solver hasn't run yet (just split off, or placed this tick)
/// reads as nothing moved.
pub fn describe(report: &EnergyReport, id: NetworkId) -> String {
    let fresh = NetworkEnergy::default();
    let energy = report.networks.get(&id).unwrap_or(&fresh);
    let mut line = format!(
        "energy: stored {} of {} J, produced {} J and consumed {} J in the last second, throughput {} W",
        energy.stored,
        energy.capacity,
        energy.produced(),
        energy.consumed(),
        energy.limit,
    );
    if energy.frozen {
        line += ", frozen";
    }
    line
}

#[cfg(test)]
mod tests;
