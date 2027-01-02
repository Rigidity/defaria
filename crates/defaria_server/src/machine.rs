//! Machines: blocks with a `machine` field (see "Machines" in
//! `docs/modding.md`), which take part in networks through their ports and
//! keep energy, fluid and items in their block entity.
//!
//! This module gives machines' block entities their parts, each from the
//! block's definition baked for the voxel's state ([`Content::machine`]):
//!
//! - [`Ports`]: the faces conduits join, each with its network kind, role
//!   and the network it's on now;
//! - [`EnergyBuffer`]: stored energy, capacity and rates;
//! - [`Tanks`]: named tanks of one fluid each;
//! - [`Slots`]: named groups of item slots;
//! - [`MachineActive`]: whether it's working, which puts the voxel in its
//!   block's `active_state`. One that takes power is dark while it waits
//!   for it (`machine/lit.rs`).
//!
//! `defaria_core::machine` has the parts, and `exchange`, which moves
//! items between a machine and the player (the screen using a machine
//! opens is `machine_screen`).
//!
//! A machine broken (or replaced by another block) spills what its slots
//! held as dropped items where it was ([`spill_broken_machines`]).
//!
//! It also keeps [`MachinePorts`]: for each network, its machine ports and
//! their roles, which the solvers (energy, fluid, items) iterate. Nothing
//! moves here; the solvers fill and drain the parts.

pub(crate) mod lit;
pub(crate) mod ports;

use bevy::prelude::*;
use defaria_core::machine::{
    EnergyBuffer, MachineActive, MachineStatus, Orders, Slots, Tanks, sides::Sides,
};

pub use ports::{MachinePortRef, MachinePorts, PortLink, Ports};

use crate::{
    block_entity::{BlockEntities, BlockEntity, BlockEntitySystems, RegisterBlockEntityPart},
    connections::ConnectionSystems,
    network::NetworkSystems,
};
use defaria_core::{
    content::Content,
    world::{PropertiesUpdated, VoxelChanged, Voxels},
};

pub struct MachinePlugin;

impl Plugin for MachinePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MachinePorts>()
            .register_required_components::<MachineActive, lit::Lit>();
        app.register_block_entity_part::<Ports>()
            .register_block_entity_part::<Sides>()
            .register_block_entity_part::<MachineActive>()
            .register_block_entity_part::<MachineStatus>()
            .register_block_entity_part::<EnergyBuffer>()
            .register_block_entity_part::<Tanks>()
            .register_block_entity_part::<Slots>()
            .register_block_entity_part::<Orders>()
            .add_systems(
                Update,
                (
                    apply_active.before(ConnectionSystems),
                    follow_states.in_set(BlockEntitySystems),
                    // While the broken machine's block entity is there.
                    spill_broken_machines
                        .in_set(BlockEntitySystems)
                        .before(crate::block_entity::follow_block_changes),
                    ports::index_ports
                        .after(NetworkSystems)
                        .after(BlockEntitySystems),
                ),
            );
    }
}

/// Puts each machine whose [`MachineActive`] changed in its active or idle
/// state. An update of the block's own properties, not an edit, as the
/// engine's connection properties are.
fn apply_active(
    machines: Query<(&BlockEntity, &MachineActive), Changed<MachineActive>>,
    content: Res<Content>,
    mut voxels: Voxels,
) {
    for (entity, active) in &machines {
        let Some(state) = voxels.get(entity.pos) else {
            continue;
        };
        if let Some(machine) = content.machine(state) {
            voxels.update(entity.pos, machine.state(active.0));
        }
    }
}

/// Brings a machine's parts up to date when its voxel changes to another
/// state of the same block: its ports turn with it, and its sizes may
/// change with its materials. What it holds is kept.
fn follow_states(
    mut edits: MessageReader<VoxelChanged>,
    mut updates: MessageReader<PropertiesUpdated>,
    content: Res<Content>,
    index: Res<BlockEntities>,
    mut machines: Query<(
        Option<&mut Ports>,
        Option<&Sides>,
        Option<&mut EnergyBuffer>,
        Option<&mut Tanks>,
    )>,
) {
    let changes = edits
        .read()
        .map(|edit| (edit.pos, edit.before, edit.after))
        .chain(
            updates
                .read()
                .map(|update| (update.pos, update.before, update.after)),
        );
    for (pos, before, after) in changes {
        if content.state(before).block != content.state(after).block {
            continue;
        }
        let (Some(machine), Some(entity)) = (content.machine(after), index.get(pos)) else {
            continue;
        };
        let Ok((ports, sides, energy, tanks)) = machines.get_mut(entity) else {
            continue;
        };
        if let Some(mut ports) = ports {
            let mut new = ports.clone();
            new.follow(machine, &content, sides);
            ports.set_if_neq(new);
        }
        if let (Some(mut energy), Some(spec)) = (energy, &machine.energy) {
            let mut new = *energy;
            new.follow(spec);
            energy.set_if_neq(new);
        }
        if let Some(mut tanks) = tanks {
            let mut new = tanks.clone();
            new.follow(&machine.tanks);
            tanks.set_if_neq(new);
        }
    }
}

#[cfg(test)]
mod tests;

/// Drops what the slots of each machine replaced by another block held,
/// as dropped items in its voxel, so breaking a furnace doesn't lose its
/// logs.
pub fn spill_broken_machines(
    mut changes: MessageReader<VoxelChanged>,
    content: Res<Content>,
    index: Res<BlockEntities>,
    machines: Query<&Slots>,
    mut commands: Commands,
) {
    // A voxel changed twice in a frame spills once: its block entity is
    // gone after the first.
    let mut spilled = bevy::platform::collections::HashSet::new();
    // A ship's machines arrive with their slots already full. Moving
    // them doesn't break them or give their contents a second time.
    for change in changes.read().filter(|change| !change.moved) {
        if content.state(change.before).block == content.state(change.after).block
            || !spilled.insert(change.pos)
        {
            continue;
        }
        let Some(slots) = index
            .get(change.pos)
            .and_then(|entity| machines.get(entity).ok())
        else {
            continue;
        };
        let at = change.pos.as_dvec3() + bevy::math::DVec3::new(0.5, 0.25, 0.5);
        for stack in slots
            .0
            .iter()
            .flat_map(|group| group.slots.iter().flatten())
        {
            crate::dropped_item::drop_item(
                &mut commands,
                stack.clone(),
                at,
                bevy::math::DVec3::ZERO,
            );
        }
    }
}
