//! Tells each player what the block they look at is doing, as far as only
//! the server knows ([`LookedAt`]): what a machine holds and how it's
//! getting on, the power line it or a wire is on, and what the network of
//! a pipe or a tube carries and what stops it. At once when they
//! look at another block, and as it changes no more than every
//! [`BETWEEN`] seconds. Other blocks have nothing to tell; their client
//! names them itself.

use std::cmp::Reverse;

use bevy::{ecs::system::SystemParam, prelude::*};

use super::{Connection, SendSystems};
use crate::{
    block_entity::BlockEntities,
    fluid_network::{FluidLimits, FluidMoved, FluidNet, temperature},
    machine::{MachinePortRef, MachinePorts, Ports},
    network::{
        Carried, ItemRates, ItemsSent, NetworkClock, NetworkId, NetworkMap, Networks,
        energy::{EnergyLimits, EnergyMoved, EnergyReport},
    },
    simulation::Frozen,
};
use defaria_core::{
    block_edit::crosshair_target,
    content::{Content, FULL_FLUID, ItemState, Machine, Solver},
    looked_at::{
        Doing, FluidLine, FluidState, ItemLine, ItemLineState, LineState, LookedAt, MOST_KINDS,
        MachineDoing, MachinePower, PowerLine, Supply, has_more, power_role,
    },
    machine::{Burning, EnergyBuffer, MachineStatus, Slots, Tanks},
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
        let pos = hit.map(|hit| hit.block);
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
    limits: Res<'w, EnergyLimits>,
    report: Res<'w, EnergyReport>,
    frozen: Query<'w, 's, (), With<Frozen>>,
    ports: Res<'w, MachinePorts>,
    pipes: (
        Res<'w, FluidLimits>,
        Res<'w, FluidMoved>,
        Res<'w, NetworkMap<FluidNet>>,
    ),
    tubes: (Res<'w, ItemRates>, Res<'w, ItemsSent>),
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
        ),
    >,
}

impl Known<'_, '_> {
    /// Whether the machine at `pos` waits, as no player's near enough for
    /// it to run or its chunk isn't loaded.
    fn is_too_far(&self, pos: IVec3) -> bool {
        (self.entities.get(pos)).is_none_or(|machine| self.frozen.contains(machine))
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
        let (slots, tanks, energy, progress, burning, status, ports, moved) =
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
        Some(MachineDoing {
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
        let limit = self.limits.0.get(&id)?;
        // One the solver hasn't run yet has moved nothing.
        let did = self.report.networks.get(&id).cloned().unwrap_or_default();
        Some(PowerLine {
            carried: did.carried(),
            limit: limit.throughput.floor() as u64,
            made: did.produced(),
            needed: did.needed(),
            stored: did.stored,
            capacity: did.capacity,
            state: if network.is_frozen() {
                LineState::Stopped
            } else if did.is_held_back() {
                LineState::HeldBack
            } else if did.is_short() {
                if network.ports().iter().any(|port| self.is_too_far(port.pos)) {
                    LineState::TooFar
                } else {
                    LineState::Short
                }
            } else {
                LineState::Fine
            },
            weakest: limit.nearest(&self.networks, pos),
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

    /// The machine ports on network `id` that give what's in the machine.
    fn giving(&self, id: NetworkId) -> impl Iterator<Item = &MachinePortRef> {
        (self.ports.on(id).iter()).filter(|port| port.role.gives())
    }

    /// How the pipes of network `id` are doing, as seen from `pos`.
    fn fluid_line(&self, id: NetworkId, pos: IVec3) -> Option<FluidLine> {
        let network = self.networks.get(id)?;
        let (limits, moved, nets) = &self.pipes;
        let limit = limits.0.get(&id)?;
        // One the solver hasn't run has moved nothing.
        let moved = (moved.0.get(&id)).map(|moved| moved.total(self.clock.ticks));
        let moved = moved.unwrap_or_default();
        let empty = FluidNet::default();
        let net = nets.get(id).unwrap_or(&empty);
        let capacity = (network.capacity() * FULL_FLUID as f64).floor() as u64;
        // The first fluid a machine on them holds that they won't take.
        let refused = || {
            self.giving(id).find_map(|port| {
                let (_, tanks, ..) = self.machines.get(port.entity?).ok()?;
                let tank = tanks?.0.get(port.tank?)?;
                let fluid = tank.fluid.as_ref().filter(|_| tank.amount > 0)?;
                if !limit.stands(temperature(&self.content, fluid)) {
                    Some(FluidState::TooHot(fluid.clone()))
                } else if !net.takes(fluid) {
                    Some(FluidState::Refuses(fluid.clone()))
                } else {
                    None
                }
            })
        };
        let state = if network.is_frozen() {
            FluidState::Stopped
        } else if net.is_mixed() {
            FluidState::Mixed
        } else if let Some(refused) = refused() {
            refused
        } else if net.total() > 0 && net.total() >= capacity && moved == default() {
            FluidState::Full
        } else {
            FluidState::Fine
        };
        let most = (limit.slowest.throughput as f64 * FULL_FLUID as f64).floor() as u64;
        Some(FluidLine {
            state,
            held: net.held.clone(),
            capacity,
            // (It may have moved more, before a slower pipe joined it.)
            moved: moved.into.max(moved.out).min(most),
            limit: most,
            slowest: limit.slowest.nearest(&self.networks, pos),
        })
    }

    /// How the tubes of network `id` are doing, as seen from `pos`.
    fn item_line(&self, id: NetworkId, pos: IVec3) -> Option<ItemLine> {
        let network = self.networks.get(id)?;
        let (rates, sent) = &self.tubes;
        let slowest = rates.0.get(&id)?;
        let sent = (sent.0.get(&id)).map_or(0, |sent| sent.total(self.clock.ticks));
        let on_the_way = || (self.carried.iter()).filter(|i| self.networks.at(i.tube) == Some(id));
        let stuck = || {
            on_the_way()
                .filter(|item| item.to.is_none())
                .min_by_key(|item| (item.tube.distance_squared(pos), item.tube.to_array()))
                .map(|item| ItemLineState::Stuck(item.stack.item, item.tube))
        };
        // The first item a machine on them has to send.
        let unsent = || {
            self.giving(id).find_map(|port| {
                let (slots, ..) = self.machines.get(port.entity?).ok()?;
                let group = slots?.0.get(port.slots?)?;
                let filter = (self.content.machine(port.state))
                    .zip(port.filter)
                    .and_then(|(machine, filter)| machine.filters.get(filter));
                (group.slots.iter().flatten())
                    .find(|stack| filter.is_none_or(|filter| filter.passes(stack.item)))
                    .map(|stack| ItemLineState::Unwanted(stack.item))
            })
        };
        let idle = sent == 0 && on_the_way().next().is_none();
        let state = if network.is_frozen() {
            ItemLineState::Stopped
        } else {
            stuck()
                .or_else(|| unsent().filter(|_| idle))
                .unwrap_or_default()
        };
        // In an order that stays the same as they come and go.
        let mut items: Vec<(ItemState, u32)> = on_the_way()
            .map(|item| (item.stack.item, item.stack.count))
            .collect();
        items.sort_by_key(|(item, _)| item.0);
        let (items, more_kinds) = kinds(items.into_iter());
        Some(ItemLine {
            state,
            items,
            more_kinds,
            sent,
            limit: slowest.throughput,
            slowest: slowest.nearest(&self.networks, pos),
        })
    }
}

/// The first [`MOST_KINDS`] kinds of item in `stacks`, how many of each,
/// and how many kinds more there are.
fn kinds(stacks: impl Iterator<Item = (ItemState, u32)>) -> (Vec<(ItemState, u32)>, u32) {
    let mut kinds: Vec<(ItemState, u32)> = Vec::new();
    for (item, more) in stacks {
        match kinds.iter_mut().find(|(kind, _)| *kind == item) {
            Some((_, count)) => *count += more,
            None => kinds.push((item, more)),
        }
    }
    let more = kinds.len().saturating_sub(MOST_KINDS);
    kinds.truncate(MOST_KINDS);
    (kinds, more as u32)
}

#[cfg(test)]
mod tests;
