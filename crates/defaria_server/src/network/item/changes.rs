//! What's changed on item networks, so what's stuck looks for somewhere
//! to go again only when it might find it: an item in a tube with
//! nowhere to go, or a network with nothing it can send. What can change
//! that is counted here ([`Changes`]), and whoever looked and found
//! nothing keeps the counts it looked at ([`Stamp`]).

use bevy::{ecs::system::SystemParam, platform::collections::HashMap, prelude::*};

use crate::{
    block_entity::BlockEntities,
    machine::{MachinePorts, Ports},
    network::{NetworkId, Networks},
    simulation::FrozenChunks,
};
use defaria_core::{
    machine::{Orders, Slots},
    world::ChunkMap,
};

/// Counts of the changes to item networks. They only go up, but for
/// `slots`, which starts again when `ways` goes up.
#[derive(Resource, Debug, Default)]
pub struct Changes {
    /// Changes to the networks, the machines' ports on them or what the
    /// machines are told: what ways there are, and what's at the end of
    /// each.
    ways: u64,
    /// Changes to which chunks are loaded, and which are frozen: which
    /// tubes and machines take items.
    reach: u64,
    /// Changes to the slots of each network's machines, or to what's on
    /// its way to them.
    slots: HashMap<NetworkId, u64>,
}

/// The counts on a network when something looked at it. The default is
/// from before anything was counted, so matches nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stamp {
    pub ways: u64,
    reach: u64,
    slots: u64,
}

impl Changes {
    /// The counts on network `id` now.
    pub fn on(&self, id: NetworkId) -> Stamp {
        Stamp {
            ways: self.ways,
            reach: self.reach,
            slots: self.slots.get(&id).copied().unwrap_or(0),
        }
    }

    /// Counts a change to the slots of the machine with `ports`, on each
    /// network it's on.
    fn slots_of(&mut self, ports: &Ports) {
        for link in &ports.0 {
            if link.slots.is_some()
                && let Some(network) = link.network
            {
                *self.slots.entry(network).or_default() += 1;
            }
        }
    }

    /// Counts a change to everything, as if nothing had been looked at.
    #[cfg(test)]
    pub fn all(&mut self) {
        self.ways += 1;
    }
}

/// Counts what's changed since the last network tick. (The first time,
/// everything has: so a counted [`Stamp`] is never the default.)
pub(super) fn count_changes(
    mut changes: ResMut<Changes>,
    networks: Res<Networks>,
    ports: Res<MachinePorts>,
    map: Res<ChunkMap>,
    frozen: Option<Res<FrozenChunks>>,
    touched: Query<&Ports, Changed<Slots>>,
    told: Query<(), Changed<Orders>>,
) {
    if networks.is_changed() || ports.is_changed() || !told.is_empty() {
        changes.ways += 1;
        changes.slots.clear();
    }
    if map.is_changed() || frozen.is_some_and(|frozen| frozen.is_changed()) {
        changes.reach += 1;
    }
    for ports in &touched {
        changes.slots_of(ports);
    }
}

/// [`Changes`], for the systems here that move items: they count what they
/// change as they do, so a network another shares a machine with sees it
/// on the same tick.
#[derive(SystemParam)]
pub(super) struct CountChanges<'w, 's> {
    pub changes: ResMut<'w, Changes>,
    pub index: Res<'w, BlockEntities>,
    ports: Query<'w, 's, &'static Ports>,
}

impl CountChanges<'_, '_> {
    /// Counts a change to the slots of the machine `entity`.
    pub fn slots_of(&mut self, entity: Entity) {
        if let Ok(ports) = self.ports.get(entity) {
            self.changes.slots_of(ports);
        }
    }

    /// Counts an item no longer being on its way to the machine at `pos`:
    /// it went in, or won't, which leaves room for another.
    pub fn no_longer_bound_for(&mut self, pos: IVec3) {
        if let Some(entity) = self.index.get(pos) {
            self.slots_of(entity);
        }
    }
}
