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
//!   made and lost.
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
    machine::{Burning, EnergyBuffer, MachineActive, PausedFire, Slots},
    network::TICKS_PER_SECOND,
    recipe::RecipeProgress,
    world::Voxels,
};

use crate::{
    block_entity::{BlockEntity, RegisterBlockEntityPart},
    network::{NetworkTick, energy::EnergyReport, on_network_tick, per_tick},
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
        ),
        Without<crate::simulation::Frozen>,
    >,
) {
    for (block, mut burning, mut slots, mut energy, progress, active) in &mut machines {
        let Some(burns) = voxels
            .get(block.pos)
            .and_then(|state| content.machine(state))
            .and_then(|machine| machine.burns.as_ref())
        else {
            continue;
        };
        let wants = wants_energy(&content, progress);
        let (mut new_burning, mut new_slots, mut new_energy) =
            (burning.clone(), slots.clone(), *energy);
        let made = burn(
            &content,
            burns,
            &mut new_burning,
            &mut new_slots,
            &mut new_energy,
            wants,
            required_heat(&content, progress),
        );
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
            active.set_if_neq(MachineActive(made > 0));
        }
    }
}

/// Whether a machine has a use for energy now, so lights more fuel: one
/// without recipes always (it gives what it makes away), a recipe
/// machine while its recipe needs some.
pub fn wants_energy(content: &Content, progress: Option<&RecipeProgress>) -> bool {
    progress.is_none_or(|progress| {
        progress.energy_need(content) > 0
            || matches!(
                progress.status,
                defaria_core::recipe::RecipeStatus::NeedsHeat(_)
            )
    })
}

/// Until a recipe starts it advertises its heat via the waiting status.
pub(crate) fn required_heat(content: &Content, progress: Option<&RecipeProgress>) -> u32 {
    let Some(progress) = progress else { return 0 };
    if let defaria_core::recipe::RecipeStatus::NeedsHeat(level) = progress.status {
        return level;
    }
    progress
        .recipe
        .as_deref()
        .and_then(|id| content.recipe(id))
        .map_or(0, |recipe| recipe.min_heat)
}

/// What the next tick of the fuel burning makes: its share of `power`.
pub fn next_share(burns: &Burns, burning: &Burning) -> u64 {
    per_tick(burns.power, u64::from(burning.total - burning.left))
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
    required: u32,
) -> u64 {
    // An interrupted fire owns its stored heat too. Never upgrade wood's
    // buffer by lighting a hotter fuel over it.
    if !burning.is_lit()
        && wants
        && energy.stored == 0
        && burning.paused.last().is_some_and(|f| f.heat >= required)
    {
        let fire = burning.paused.pop().unwrap();
        burning.left = fire.left;
        burning.total = fire.total;
        burning.heat = fire.heat;
        energy.stored = fire.stored;
        if energy.stored > 0 {
            return 0;
        }
    }
    let too_cool = burning.heat < required;
    if too_cool || !burning.is_lit() {
        if !wants || (!too_cool && energy.room() < per_tick(burns.power, 0)) {
            return 0;
        }
        let Some(group) = slots.0.get_mut(burns.slots) else {
            return 0;
        };
        let Some((index, seconds, heat)) =
            group.slots.iter().enumerate().find_map(|(index, stack)| {
                let item = stack.as_ref()?.item;
                let seconds = content.burn_seconds(&burns.stat, item)?;
                let heat = burns.heat(content, item);
                (heat >= required).then_some((index, seconds, heat))
            })
        else {
            return 0;
        };
        if too_cool && (burning.is_lit() || energy.stored > 0) {
            burning.paused.push(PausedFire {
                left: burning.left,
                total: burning.total,
                heat: burning.heat,
                stored: energy.stored,
            });
            energy.stored = 0;
        }
        group.take(index, 1);
        let total = (seconds * TICKS_PER_SECOND as f32).round().max(1.0) as u32;
        burning.left = total;
        burning.total = total;
        burning.heat = heat;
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
