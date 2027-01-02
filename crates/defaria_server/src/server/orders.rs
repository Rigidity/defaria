//! What a player tells the machine whose screen they have open to do with
//! items ([`Orders`]): what to make, and what its storage keeps.

use super::*;
use defaria_core::{
    machine::{Order, Orders, exchange::out_of_machine},
    recipe_knowledge::KnownRecipes,
};

/// Takes the orders each player gives the machine they have open. One
/// told to make something else hands them what it took in for the last,
/// as much as they can carry: it would only be in the way.
pub(super) fn apply(
    content: Res<Content>,
    index: Res<BlockEntities>,
    voxels: Voxels,
    mut players: Query<(
        &Connection,
        &mut Inventory,
        Option<&GameMode>,
        Option<&KnownRecipes>,
    )>,
    mut machines: Query<(&mut Orders, Option<&mut Slots>)>,
) {
    for (connection, mut inventory, mode, known) in &mut players {
        for message in &connection.inbox {
            let ClientMessage::Order { pos, order } = message else {
                continue;
            };
            // Not one for the last machine they had open.
            if connection.machine.as_ref().map(|(pos, _)| pos) != Some(pos) {
                continue;
            }
            let Some(machine) = voxels.get(*pos).and_then(|state| content.machine(state)) else {
                continue;
            };
            let Some(Ok((mut orders, mut slots))) =
                index.get(*pos).map(|entity| machines.get_mut(entity))
            else {
                continue;
            };
            // A survival player has machines make only what they know.
            if let Order::Make(make) = order
                && mode.is_none_or(|mode| !mode.is_creative())
                && known.is_none_or(|known| !make.iter().all(|id| known.0.contains(id)))
            {
                continue;
            }
            let mut told = orders.clone();
            if !told.take(order, &content, machine, slots.as_deref()) || *orders == told {
                continue;
            }
            *orders = told;
            if let (Order::Make(_), Some(slots), Some(spec)) = (order, &mut slots, &machine.recipes)
            {
                hand_back(&content, machine, &orders, spec, slots, &mut inventory);
            }
        }
    }
}

/// Moves what `machine` has no use for now out of its recipes' input slots
/// into `inventory`.
fn hand_back(
    content: &Content,
    machine: &Machine,
    orders: &Orders,
    spec: &defaria_core::content::MachineRecipes,
    slots: &mut Slots,
    inventory: &mut Inventory,
) {
    for &group in &spec.input_slots {
        let count = slots.0.get(group).map_or(0, |group| group.slots.len());
        for slot in 0..count {
            let Some(there) = &slots.0[group].slots[slot] else {
                continue;
            };
            if !content.group_takes(machine, group, there.item, Some(orders)) {
                out_of_machine(content, inventory, slots, group, slot, u32::MAX);
            }
        }
    }
}
