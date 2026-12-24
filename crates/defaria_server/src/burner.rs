//! Machines that burn fuel (a `burns` machine, see "Burning fuel" in
//! `docs/modding.md`): energy without a network. Items with the stat its
//! `burns` names (the seconds one burns) are taken from the machine's fuel slot group
//! one at a time, and each, as it burns, puts the machine's `burns.power`
//! into its energy buffer a network tick's share at a time, where a
//! recipe (a furnace's smelting) or a port onto a network (a generator)
//! takes it.
//!
//! On each network tick, before the recipe machines run:
//!
//! - a machine with no fuel burning lights the next only when it has a
//!   use for the energy and room for a tick's share of it: a generator (no recipes) while
//!   its buffer isn't full, a recipe machine while its recipe needs
//!   energy ([`RecipeProgress::energy_need`]), so a furnace with nothing
//!   to smelt keeps its fuel;
//! - fuel burning goes on until it's burnt, but waits (keeping what's
//!   left) while the buffer hasn't room for a tick's share, so nothing is
//!   made and lost;
//! - a machine whose script changed its speed ([`MachineSpeed`]) burns
//!   that many ticks of fuel: slower, it makes less power for longer, the
//!   same energy from each item.
//!
//! [`Burning`] (in `defaria_core::machine`) is the block entity part that
//! keeps what's left of the fuel burning, saved with the chunk. A machine
//! without recipes is active ([`MachineActive`]) on the ticks it burns
//! (not while its fuel waits on a full buffer); a recipe machine's
//! recipes say when it is, and one that uses energy up (`energy.use`)
//! is active while it can pay.

use bevy::prelude::*;

use defaria_core::{
    content::{Burns, Content},
    machine::{Burning, EnergyBuffer, MachineActive, MachineSpeed, Slots},
    network::TICKS_PER_SECOND,
    recipe::RecipeProgress,
    world::Voxels,
};

use crate::{
    block_entity::{BlockEntity, RegisterBlockEntityPart},
    network::{NetworkClock, NetworkTick, energy::EnergyReport, on_network_tick, per_tick},
    recipe::RecipeSystems,
};

pub struct BurnerPlugin;

impl Plugin for BurnerPlugin {
    fn build(&self, app: &mut App) {
        app.register_block_entity_part::<Burning>().add_systems(
            FixedUpdate,
            burn_fuel
                .in_set(NetworkTick::Machines)
                .before(RecipeSystems)
                .run_if(on_network_tick),
        );
    }
}

/// Burns each burning machine's fuel for a network tick.
fn burn_fuel(
    content: Res<Content>,
    clock: Res<NetworkClock>,
    voxels: Voxels,
    mut report: ResMut<EnergyReport>,
    mut machines: Query<
        (
            &BlockEntity,
            &mut Burning,
            &mut Slots,
            &mut EnergyBuffer,
            Option<&RecipeProgress>,
            Option<&mut MachineActive>,
            Option<&MachineSpeed>,
        ),
        Without<crate::simulation::Frozen>,
    >,
) {
    for (block, mut burning, mut slots, mut energy, progress, active, speed) in &mut machines {
        let ticks = clock.work(speed);
        let Some(burns) = voxels
            .get(block.pos)
            .and_then(|state| content.machine(state))
            .and_then(|machine| machine.burns.as_ref())
        else {
            continue;
        };
        let wants = wants_energy(&content, progress);
        // Between a slow machine's ticks of work it's lit if it'll burn on
        // the next; a stopped one is out.
        let waiting = ticks == 0
            && !speed.is_some_and(|speed| speed.is_stopped())
            && would_burn(&content, burns, &burning, &slots, &energy, wants);
        let (mut new_burning, mut new_slots, mut new_energy) = (*burning, slots.clone(), *energy);
        let made: u64 = (0..ticks)
            .map(|_| {
                burn(
                    &content,
                    burns,
                    &mut new_burning,
                    &mut new_slots,
                    &mut new_energy,
                    wants,
                )
            })
            .sum();
        report.generated += made;
        burning.set_if_neq(new_burning);
        slots.set_if_neq(new_slots);
        energy.set_if_neq(new_energy);
        // Active on the ticks it burns, unless something else says when
        // it is: its recipes, or what it uses up.
        if progress.is_none()
            && energy.uses == 0
            && let Some(mut active) = active
        {
            active.set_if_neq(MachineActive(made > 0 || waiting));
        }
    }
}

/// Whether a machine has a use for energy now, so lights more fuel: one
/// without recipes always (it gives what it makes away), a recipe
/// machine while its recipe needs some.
pub fn wants_energy(content: &Content, progress: Option<&RecipeProgress>) -> bool {
    progress.is_none_or(|progress| progress.energy_need(content, 1) > 0)
}

/// What the next tick of the fuel burning makes: its share of `power`.
pub fn next_share(burns: &Burns, burning: &Burning) -> u64 {
    per_tick(burns.power, u64::from(burning.total - burning.left))
}

/// Whether a machine burning by `burns` would burn on the next tick:
/// fuel is burning, or there's fuel to light (if it `wants` energy), and
/// the buffer has room for the tick's share.
pub fn would_burn(
    content: &Content,
    burns: &Burns,
    burning: &Burning,
    slots: &Slots,
    energy: &EnergyBuffer,
    wants: bool,
) -> bool {
    if burning.is_lit() {
        return energy.room() >= next_share(burns, burning);
    }
    wants
        && energy.room() >= per_tick(burns.power, 0)
        && slots.0.get(burns.slots).is_some_and(|group| {
            (group.slots.iter().flatten())
                .any(|stack| content.burn_seconds(&burns.stat, stack.item).is_some())
        })
}

/// One network tick of a machine burning fuel by `burns`: lights the next
/// fuel in its fuel slots if none is burning and it `wants` energy and
/// has room for it, then burns a tick of what's burning, if the buffer
/// has room for the tick's share. Returns the energy it made.
pub fn burn(
    content: &Content,
    burns: &Burns,
    burning: &mut Burning,
    slots: &mut Slots,
    energy: &mut EnergyBuffer,
    wants: bool,
) -> u64 {
    if !burning.is_lit() {
        // Room for the first tick's share.
        if !wants || energy.room() < per_tick(burns.power, 0) {
            return 0;
        }
        let Some(group) = slots.0.get_mut(burns.slots) else {
            return 0;
        };
        let Some((index, seconds)) = group.slots.iter().enumerate().find_map(|(index, stack)| {
            let seconds = content.burn_seconds(&burns.stat, stack.as_ref()?.item)?;
            Some((index, seconds))
        }) else {
            return 0;
        };
        group.take(index, 1);
        let total = (seconds * TICKS_PER_SECOND as f32).round().max(1.0) as u32;
        *burning = Burning { left: total, total };
    }
    let gain = next_share(burns, burning);
    if energy.room() < gain {
        return 0;
    }
    energy.fill(gain);
    burning.left -= 1;
    gain
}

#[cfg(test)]
mod tests;
