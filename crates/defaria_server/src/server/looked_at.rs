//! Tells each player what the block they look at is doing, as far as only
//! the server knows ([`LookedAt`]): what a machine holds and how it's
//! getting on, the power line it or a wire is on, and what the network of
//! a pipe or a tube carries and what stops it. At once when they
//! look at another block, and as it changes no more than every
//! [`BETWEEN`] seconds. Other blocks have nothing to tell; their client
//! names them itself.

use std::cmp::Reverse;

use bevy::{ecs::system::SystemParam, prelude::*};

use super::{Connection, SendSystems, line_view::Lines};
use crate::{
    block_entity::BlockEntities,
    fluid_network::{FluidMoved, FluidNet, capacity, temperature},
    machine::{MachinePortRef, MachinePorts, Ports},
    network::{
        Carried, ItemRouting, ItemsSent, Network, NetworkClock, NetworkId, NetworkLimits,
        NetworkMap, Networks, Unsent,
        energy::{EnergyMoved, EnergyReport, watts},
        item_rate, spans,
    },
    simulation::Frozen,
};
use defaria_core::{
    block_edit::crosshair_target,
    content::{Content, FULL_FLUID, ItemState, Machine, PortRole, Solver},
    fluid::FluidAmount,
    looked_at::{
        Chosen, Doing, FluidLine, FluidState, ItemLine, ItemLineState, Keeps, LineState, LookedAt,
        MOST_KINDS, MachineDoing, MachinePower, PowerLine, Supply, has_more, power_role,
    },
    machine::{Burning, EnergyBuffer, MachineStatus, Orders, Slots, Tank, Tanks},
    net::ServerMessage,
    player::Eyes,
    recipe::RecipeProgress,
    world::Voxels,
};

/// The least time between what a player's told of one block, in seconds.
const BETWEEN: f32 = 0.25;

pub struct LookedAtPlugin;

impl Plugin for LookedAtPlugin {
    fn build(&self, app: &mut App) {
        app.register_required_components::<Connection, Told>()
            .add_systems(Last, tell_players.in_set(SendSystems));
    }
}

/// What a player was last told of what they look at.
#[derive(Component, Debug, Default)]
struct Told {
    /// The block they looked at then.
    pos: Option<IVec3>,
    said: Option<LookedAt>,
    /// How long until they may be told more of it, in seconds.
    wait: f32,
}

fn tell_players(
    time: Res<Time>,
    known: Known,
    mut players: Query<(Eyes, &mut Connection, &mut Told)>,
) {
    for (eyes, mut connection, mut told) in &mut players {
        let hit = crosshair_target(&eyes.transform(), &known.content, &known.voxels);
        let pos = hit.map(|hit| {
            defaria_core::looked_at::soil_at(&known.content, &known.voxels, hit.block)
                .unwrap_or(hit.block)
        });
        told.wait -= time.delta_secs();
        if pos == told.pos && told.wait > 0.0 {
            continue;
        }
        told.pos = pos;
        told.wait = BETWEEN;
        let says = pos.and_then(|pos| known.of(pos));
        if says != told.said {
            told.said = says.clone();
            connection.send(ServerMessage::LookedAt(says));
        }
    }
}

/// What the server knows of blocks.
#[derive(SystemParam)]
struct Known<'w, 's> {
    content: Res<'w, Content>,
    voxels: Voxels<'w, 's>,
    entities: Res<'w, BlockEntities>,
    clock: Res<'w, NetworkClock>,
    networks: Res<'w, Networks>,
    limits: Res<'w, NetworkLimits>,
    energy_report: Res<'w, EnergyReport>,
    lines: Lines<'w, 's>,
    fluid_moved: Res<'w, FluidMoved>,
    fluid_nets: Res<'w, NetworkMap<FluidNet>>,
    items_sent: Res<'w, ItemsSent>,
    item_nets: Res<'w, NetworkMap<ItemRouting>>,
    frozen: Query<'w, 's, (), With<Frozen>>,
    ports: Res<'w, MachinePorts>,
    carried: Query<'w, 's, &'static Carried>,
    machines: Query<
        'w,
        's,
        (
            Option<&'static Slots>,
            Option<&'static Tanks>,
            Option<&'static EnergyBuffer>,
            Option<&'static RecipeProgress>,
            Option<&'static Burning>,
            Option<&'static MachineStatus>,
            Option<&'static Ports>,
            Option<&'static EnergyMoved>,
            Option<&'static Orders>,
        ),
    >,
}

impl Known<'_, '_> {
    /// Whether a machine on `network` waits, as no player's near enough for
    /// it to run or its chunk isn't loaded.
    fn reaches_too_far(&self, network: &Network) -> bool {
        (network.ports().iter()).any(|port| self.is_too_far(port.pos))
    }

    fn is_too_far(&self, pos: IVec3) -> bool {
        (self.entities.get(pos)).is_none_or(|machine| self.frozen.contains(machine))
    }

    /// The tank a port's joined to.
    fn tank(&self, port: &MachinePortRef) -> Option<&Tank> {
        let (_, tanks, ..) = self.machines.get(port.entity?).ok()?;
        tanks?.0.get(port.tank?)
    }

    /// Whether pipes of network `id` that nothing flows in, and that hold
    /// `held`, wait for a machine that's too far away to run: one that would
    /// take what they hold, or give or take what others on them want or have.
    fn waits_for_far_tanks(&self, id: NetworkId, network: &Network, held: &[FluidAmount]) -> bool {
        // Of all their machines, since two that are too far away may wait
        // for each other.
        let any = |role: PortRole, is: &dyn Fn(&MachinePortRef, &Tank) -> bool| {
            (self.ports.on(id).iter())
                .filter(|port| port.role == role)
                .any(|port| self.tank(port).is_some_and(|tank| is(port, tank)))
        };
        // Whether a machine has room. One that uses fluid up would make some
        // if it ran.
        let room = |port: &MachinePortRef, tank: &Tank| {
            tank.room() > 0 || port.role == PortRole::Input && self.is_too_far(port.pos)
        };
        let takes =
            |port: &MachinePortRef, tank: &Tank, fluid: &str| room(port, tank) && tank.takes(fluid);
        let held: Vec<&str> = (held.iter())
            .filter(|held| held.amount > 0)
            .map(|held| held.fluid.as_str())
            .collect();
        let takes_held =
            |port: &MachinePortRef, tank: &Tank| held.iter().any(|fluid| takes(port, tank, fluid));
        let holds = |tank: &Tank| tank.fluid.clone().filter(|_| tank.amount > 0);
        let far = |port: &MachinePortRef| {
            // It can't be asked.
            let Some(tank) = self.tank(port) else {
                return true;
            };
            match port.role {
                // It may have nothing yet, as a pump that isn't running, so
                // it's taken to give what they hold, or anything.
                PortRole::Output => {
                    let gives = holds(tank).or_else(|| held.first().map(|&held| held.into()));
                    let wants = |taker: &MachinePortRef, to: &Tank| match &gives {
                        Some(fluid) => takes(taker, to, fluid),
                        None => room(taker, to),
                    };
                    any(PortRole::Input, &wants) || any(PortRole::Store, &wants)
                }
                // It gives only to inputs.
                PortRole::Store => {
                    takes_held(port, tank)
                        || holds(tank).is_some_and(|fluid| {
                            any(PortRole::Input, &|input, to| takes(input, to, &fluid))
                        })
                }
                PortRole::Input => {
                    takes_held(port, tank)
                        || any(PortRole::Store, &|_, store| {
                            holds(store).is_some_and(|fluid| takes(port, tank, &fluid))
                        })
                }
                PortRole::Produce | PortRole::Consume => false,
            }
        };
        // Nor can one in land that isn't loaded be asked.
        (network.ports().iter()).any(|&port| self.ports.role(id, port).is_none())
            || (self.ports.on(id).iter()).any(|port| self.is_too_far(port.pos) && far(port))
    }

    /// What there is to tell of the block at `pos`, if anything.
    fn of(&self, pos: IVec3) -> Option<LookedAt> {
        let state = self
            .voxels
            .get(pos)
            .filter(|&state| has_more(&self.content, state))?;
        let doing = match self.content.machine(state) {
            Some(machine) => Doing::Machine(Box::new(self.machine(pos, machine)?)),
            None => self.conduit(self.networks.at(pos)?, pos)?,
        };
        Some(LookedAt { pos, doing })
    }

    fn machine(&self, pos: IVec3, machine: &Machine) -> Option<MachineDoing> {
        let (slots, tanks, energy, progress, burning, status, ports, moved, orders) =
            self.machines.get(self.entities.get(pos)?).ok()?;
        let stacks = slots.into_iter().flat_map(|slots| &slots.0);
        let stacks = stacks.flat_map(|group| group.slots.iter().flatten());
        let (items, more_kinds) = kinds(stacks.map(|stack| (stack.item, stack.count)));
        let power = power_role(&self.content, machine).map(|_| {
            let moved = moved.map(|moved| moved.0.total(self.clock.ticks));
            let moved = moved.unwrap_or_default();
            MachinePower {
                given: moved.given,
                got: moved.got,
                needed: moved.needed,
                supply: if moved.is_too_slow() {
                    Supply::TooSlow
                } else if moved.is_short() {
                    Supply::Short
                } else {
                    Supply::Enough
                },
            }
        });
        // Of several, the first that has the most to do with what it goes
        // without: one that's stopped only if they all are.
        let line = (ports.iter().flat_map(|ports| &ports.0))
            .filter_map(|port| self.power_line(port.network?, pos))
            .min_by_key(|line| Reverse(line.state));
        let makes = orders.zip(slots).and_then(|(orders, slots)| {
            let item =
                (orders.recipes(&self.content, machine)).find_map(|recipe| recipe.makes())?;
            let lacks = orders.lacks(&self.content, machine, slots);
            Some(Chosen {
                item,
                lacks: lacks.first().copied(),
                more_lacks: lacks.len().saturating_sub(1) as u32,
            })
        });
        let keeps = orders.and_then(|orders| {
            let keep = (0..machine.slots.len()).find_map(|group| orders.kept(machine, group))?;
            let only = keep.only.as_ref().map(|only| {
                let named = only.iter().copied().take(MOST_KINDS).collect::<Vec<_>>();
                let more = only.len() - named.len() + keep.missing.len();
                (named, more as u32)
            });
            let most = keep.most;
            Some(Keeps { only, most })
        });
        Some(MachineDoing {
            makes,
            keeps,
            items,
            more_kinds,
            tanks: tanks.cloned(),
            energy: energy.copied(),
            progress: progress.cloned(),
            burning: burning.cloned(),
            status: status.cloned(),
            power,
            line,
        })
    }

    /// How the power line `id` is doing, as seen from `pos`; `None` for a
    /// network that isn't one.
    fn power_line(&self, id: NetworkId, pos: IVec3) -> Option<PowerLine> {
        let network = self.networks.get(id)?;
        if self.content.networks[network.kind()].solver != Solver::Energy {
            return None;
        }
        let limits = self.limits.0.get(&id)?;
        // One the solver hasn't run yet has moved nothing.
        let still = default();
        let did = self.energy_report.networks.get(&id).unwrap_or(&still);
        let wire = (self.networks.state(pos)).and_then(|state| self.content.conduit(state));
        let (carried, limit) = match wire {
            Some(wire) => (self.lines.through(id, pos).unwrap_or(0), wire.a_second()),
            None => (did.carried(), watts(limits)),
        };
        Some(PowerLine {
            carried: carried.min(limit),
            limit,
            made: did.produced(),
            needed: did.needed(),
            stored: did.stored,
            capacity: did.capacity,
            state: if network.is_frozen() {
                LineState::Stopped
            } else if did.is_held_back() {
                LineState::HeldBack
            } else if did.is_short() {
                if self.reaches_too_far(network) {
                    LineState::TooFar
                } else {
                    LineState::Short
                }
            } else {
                LineState::Fine
            },
            weakest: (did.held_back_at().iter())
                .min_by_key(|at| (at.distance_squared(pos), at.to_array()))
                .and_then(|&at| Some((at, self.networks.state(at)?))),
            no_cables: spans::reach_without_cables(&self.networks, &self.content, pos),
        })
    }

    /// How the network `id` of the conduit at `pos` is doing.
    fn conduit(&self, id: NetworkId, pos: IVec3) -> Option<Doing> {
        let kind = self.networks.get(id)?.kind();
        Some(match self.content.networks[kind].solver {
            Solver::Energy => Doing::Wire(self.power_line(id, pos)?),
            Solver::Fluid => Doing::Pipe(self.fluid_line(id, pos)?),
            Solver::Item => Doing::Tube(self.item_line(id, pos)?),
        })
    }

    /// How the pipes of network `id` are doing, as seen from `pos`.
    fn fluid_line(&self, id: NetworkId, pos: IVec3) -> Option<FluidLine> {
        let network = self.networks.get(id)?;
        let limits = self.limits.0.get(&id)?;
        let moved = self.fluid_moved.total(id, limits, self.clock.ticks);
        let empty = FluidNet::default();
        let net = self.fluid_nets.get(id).unwrap_or(&empty);
        let capacity = capacity(network);
        let flowed = moved.moved();
        let through = moved.fluid.map(|fluid| &self.content.block_of(fluid).id);
        // What they hold, or if something takes it all as it comes, what
        // went through them.
        let mut held = net.held.clone();
        if held.is_empty()
            && let Some(fluid) = through
        {
            held.push(FluidAmount {
                fluid: fluid.clone(),
                amount: 0,
            });
        }
        // The first fluid a machine on them holds that they won't take.
        let refused = || {
            let mut giving = (self.ports.on(id).iter()).filter(|port| port.role.gives());
            giving.find_map(|port| {
                let tank = self.tank(port)?;
                let fluid = tank.fluid.as_ref().filter(|_| tank.amount > 0)?;
                if !limits.stands(temperature(&self.content, fluid)) {
                    Some(FluidState::TooHot(fluid.clone()))
                } else {
                    let holds = held.first().filter(|held| held.fluid != *fluid)?;
                    Some(FluidState::Refuses {
                        fluid: fluid.clone(),
                        holds: holds.fluid.clone(),
                    })
                }
            })
        };
        let full = net.total() > 0 && net.total() >= capacity;
        // Whether anything takes what they hold, though it may be full.
        let wanted = || {
            (self.ports.on(id).iter())
                .filter(|port| port.role.takes())
                .filter_map(|port| self.tank(port))
                .any(|tank| held.iter().any(|held| tank.takes(&held.fluid)))
        };
        let state = if network.is_frozen() {
            FluidState::Stopped
        } else if net.is_mixed() {
            FluidState::Mixed
        } else if let Some(refused) = refused() {
            refused
        } else if flowed == 0 && self.waits_for_far_tanks(id, network, &net.held) {
            FluidState::TooFar
        } else if full && flowed == 0 && !wanted() {
            FluidState::Full
        } else {
            FluidState::Fine
        };
        Some(FluidLine {
            state,
            held,
            capacity,
            moved: flowed,
            limit: limits.a_second(FULL_FLUID.into()),
            slowest: limits.nearest_slowest(&self.networks, pos),
        })
    }

    /// How the tubes of network `id` are doing, as seen from `pos`.
    fn item_line(&self, id: NetworkId, pos: IVec3) -> Option<ItemLine> {
        let network = self.networks.get(id)?;
        let limits = self.limits.0.get(&id)?;
        let limit = item_rate(limits);
        let count = self.items_sent.total(id, limits, self.clock.ticks);
        let routing = self.item_nets.get(id);
        // (One it saved up for while it waited may make it one more.)
        let sent = routing
            .filter(|_| !network.is_frozen())
            .map_or(0.0, |routing| routing.pace.rate(count, self.clock.ticks))
            .min(limit.ceil());
        let on_the_way: Vec<&Carried> = (self.carried.iter())
            .filter(|item| self.networks.at(item.tube) == Some(id))
            .collect();
        let stuck = (on_the_way.iter())
            .filter(|item| item.to.is_none())
            .min_by_key(|item| (item.tube.distance_squared(pos), item.tube.to_array()));
        // What the solver last found no place for, while it has machines to
        // look at.
        let unsent = routing
            .filter(|_| !self.ports.on(id).is_empty())
            .and_then(|routing| routing.unsent)
            .filter(|_| sent == 0.0 && on_the_way.is_empty());
        let state = if network.is_frozen() {
            ItemLineState::Stopped
        } else if sent == 0.0 && self.reaches_too_far(network) {
            ItemLineState::TooFar
        } else if let Some(item) = stuck {
            ItemLineState::Stuck(item.stack.item, item.tube)
        } else if let Some(Unsent { item, wanted }) = unsent {
            match wanted {
                true => ItemLineState::NoRoom(item),
                false => ItemLineState::Unwanted(item),
            }
        } else {
            ItemLineState::Fine
        };
        // In an order that stays the same as they come and go.
        let mut items: Vec<(ItemState, u32)> = (on_the_way.iter())
            .map(|item| (item.stack.item, item.stack.count))
            .collect();
        items.sort_by_key(|(item, _)| item.0);
        // What a slow line carries, between one and the next.
        if items.is_empty() && sent > 0.0 {
            items.extend((routing.and_then(|routing| routing.last_sent)).map(|item| (item, 0)));
        }
        let (items, more_kinds) = kinds(items.into_iter());
        Some(ItemLine {
            state,
            items,
            more_kinds,
            sent,
            limit,
            slowest: limits.nearest_slowest(&self.networks, pos),
        })
    }
}

/// The first [`MOST_KINDS`] kinds of item in `stacks`, how many of each,
/// and how many kinds more there are.
fn kinds(stacks: impl Iterator<Item = (ItemState, u32)>) -> (Vec<(ItemState, u32)>, u32) {
    let mut kinds: Vec<(ItemState, u32)> = Vec::new();
    for (item, more) in stacks {
        match kinds.iter_mut().find(|(kind, _)| *kind == item) {
            Some((_, count)) => *count = count.saturating_add(more),
            None => kinds.push((item, more)),
        }
    }
    let more = kinds.len().saturating_sub(MOST_KINDS);
    kinds.truncate(MOST_KINDS);
    (kinds, more as u32)
}

#[cfg(test)]
pub(super) mod tests;
