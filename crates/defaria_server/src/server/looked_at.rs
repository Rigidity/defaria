//! Tells each player what the block they look at is doing, as far as only
//! the server knows ([`LookedAt`]): what a machine holds and how it's
//! getting on, and the power line it or a wire is on. At once when they
//! look at another block, and as it changes no more than every
//! [`BETWEEN`] seconds. Other blocks have nothing to tell; their client
//! names them itself.

use bevy::{ecs::system::SystemParam, prelude::*};

use super::{Connection, SendSystems};
use crate::{
    block_entity::BlockEntities,
    machine::Ports,
    network::{
        NetworkClock, NetworkId, Networks,
        energy::{EnergyLimits, EnergyMoved, EnergyReport},
    },
};
use defaria_core::{
    block_edit::crosshair_target,
    content::{Content, ItemState, Solver},
    looked_at::{LookedAt, MOST_KINDS, MachinePower, PowerLine, PowerRole},
    machine::{Burning, EnergyBuffer, MachineActive, MachineStatus, Slots, Tanks},
    net::{MachineContents, ServerMessage},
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
    machines: Query<
        'w,
        's,
        (
            (
                Option<&'static Slots>,
                Option<&'static Tanks>,
                Option<&'static EnergyBuffer>,
                Option<&'static RecipeProgress>,
                Option<&'static MachineActive>,
                Option<&'static Burning>,
                Option<&'static MachineStatus>,
            ),
            Option<&'static Ports>,
            Option<&'static EnergyMoved>,
        ),
    >,
}

impl Known<'_, '_> {
    /// What there is to tell of the block at `pos`, if anything.
    fn of(&self, pos: IVec3) -> Option<LookedAt> {
        let state = self.voxels.get(pos)?;
        if self.content.machine(state).is_some() {
            return self.machine(pos);
        }
        self.content.conduit(state)?;
        Some(LookedAt {
            pos,
            machine: default(),
            items: Vec::new(),
            more_kinds: 0,
            energy: None,
            line: Some(self.line(self.networks.at(pos)?, pos)?),
        })
    }

    fn machine(&self, pos: IVec3) -> Option<LookedAt> {
        let (parts, ports, moved) = self.machines.get(self.entities.get(pos)?).ok()?;
        let (slots, tanks, energy, progress, active, burning, status) = parts;
        let (items, more_kinds) = slots.map(kinds).unwrap_or_default();
        let (does, joined) = ports.map_or((None, None), |ports| self.power_ports(ports));
        let moved = moved.map(|moved| moved.last_second(self.clock.ticks));
        Some(LookedAt {
            pos,
            machine: MachineContents {
                slots: None,
                tanks: tanks.cloned(),
                energy: energy.copied(),
                progress: progress.cloned(),
                active: active.copied(),
                burning: burning.cloned(),
                status: status.cloned(),
            },
            items,
            more_kinds,
            energy: does.map(|does| {
                let moved = moved.unwrap_or_default();
                MachinePower {
                    does,
                    given: moved.given,
                    got: moved.got,
                    needed: moved.needed,
                    short: moved.is_short(),
                }
            }),
            line: joined.and_then(|id| self.line(id, pos)),
        })
    }

    /// What a machine does on power lines, if it has a port for one, and
    /// the first it's joined to.
    fn power_ports(&self, ports: &Ports) -> (Option<PowerRole>, Option<NetworkId>) {
        let (mut gives, mut takes, mut joined) = (false, false, None);
        for port in &ports.0 {
            let kind = (self.content.networks.iter()).find(|kind| kind.id == port.kind);
            if kind.is_none_or(|kind| kind.solver != Solver::Energy) {
                continue;
            }
            gives |= port.role.gives();
            takes |= port.role.takes();
            joined = joined.or(port.network);
        }
        let does = match (gives, takes) {
            (true, true) => Some(PowerRole::Stores),
            (true, false) => Some(PowerRole::Makes),
            (false, true) => Some(PowerRole::Uses),
            (false, false) => None,
        };
        (does, joined)
    }

    /// How the power line `id` is doing, as seen from `pos`; `None` for a
    /// network that isn't one.
    fn line(&self, id: NetworkId, pos: IVec3) -> Option<PowerLine> {
        let network = self.networks.get(id)?;
        if self.content.networks[network.kind()].solver != Solver::Energy {
            return None;
        }
        let limit = self.limits.0.get(&id)?;
        let weakest = (limit.weakest.iter())
            .min_by_key(|at| (at.distance_squared(pos), at.to_array()))
            .and_then(|&at| Some((at, self.networks.state(at)?)));
        // One the solver hasn't run yet has moved nothing.
        let did = self.report.networks.get(&id).cloned().unwrap_or_default();
        Some(PowerLine {
            carried: did.carried(),
            limit: limit.watts,
            made: did.produced(),
            needed: did.needed(),
            stored: did.stored,
            capacity: did.capacity,
            short: did.is_short(),
            frozen: network.is_frozen(),
            weakest,
        })
    }
}

/// The first [`MOST_KINDS`] kinds of item in `slots`, how many of each,
/// and how many kinds more there are.
fn kinds(slots: &Slots) -> (Vec<(ItemState, u32)>, u32) {
    let mut kinds: Vec<(ItemState, u32)> = Vec::new();
    for stack in slots
        .0
        .iter()
        .flat_map(|group| group.slots.iter().flatten())
    {
        match kinds.iter_mut().find(|(item, _)| *item == stack.item) {
            Some((_, count)) => *count += stack.count,
            None => kinds.push((stack.item, stack.count)),
        }
    }
    let more = kinds.len().saturating_sub(MOST_KINDS);
    kinds.truncate(MOST_KINDS);
    (kinds, more as u32)
}

#[cfg(test)]
mod tests;
