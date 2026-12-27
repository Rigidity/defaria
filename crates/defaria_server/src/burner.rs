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
    machine::{Burning, EnergyBuffer, MachineActive, MachineSpeed, PausedFire, Slots},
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
        // Between a slow machine's ticks of work it stays as it was, lit
        // or not; a stopped one goes out below, making nothing.
        if ticks == 0 && !speed.is_some_and(|speed| speed.is_stopped()) {
            continue;
        }
        let Some(burns) = voxels
            .get(block.pos)
            .and_then(|state| content.machine(state))
            .and_then(|machine| machine.burns.as_ref())
        else {
            continue;
        };
        let wants = demand(&content, progress);
        let (mut new_burning, mut new_slots, mut new_energy) =
            (burning.clone(), slots.clone(), *energy);
        // A recipe machine interleaves any further burns with its
        // recipe, so even a one-payment buffer can keep up.
        let burns_now = if progress.is_some() {
            ticks.min(1)
        } else {
            ticks
        };
        let made: u64 = (0..burns_now)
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
            active.set_if_neq(MachineActive(made > 0));
        }
    }
}

/// Required heat and the next recipe payment. Generators burn as long
/// as they have room. Idle recipe machines never light new fuel.
#[derive(Clone, Copy, Default)]
pub(crate) struct Demand {
    heat: u32,
    payment: u64,
}

pub(crate) fn demand(content: &Content, progress: Option<&RecipeProgress>) -> Option<Demand> {
    let Some(progress) = progress else {
        return Some(Demand::default());
    };
    let payment = progress.energy_need(content, 1);
    let heat = match progress.status {
        defaria_core::recipe::RecipeStatus::NeedsHeat(heat) => heat,
        _ if payment == 0 => return None,
        _ => progress
            .recipe
            .as_deref()
            .and_then(|id| content.recipe(id))
            .map_or(0, |recipe| recipe.min_heat),
    };
    Some(Demand { heat, payment })
}

/// What the next tick of the fuel burning makes: its share of `power`.
pub fn next_share(burns: &Burns, burning: &Burning) -> u64 {
    per_tick(burns.power, u64::from(burning.total - burning.left))
}

/// One network tick of a machine burning fuel by `burns`: lights the next
/// fuel in its fuel slots if none is burning and it needs energy and
/// has room for it, then burns a tick of what's burning, if the buffer
/// has room for the tick's share. Returns the energy it made.
pub(crate) fn burn(
    content: &Content,
    burns: &Burns,
    burning: &mut Burning,
    slots: &mut Slots,
    energy: &mut EnergyBuffer,
    demand: Option<Demand>,
) -> u64 {
    let required = demand.unwrap_or_default().heat;
    if burning.pending > 0 {
        let credited = energy.fill(burning.pending);
        burning.pending -= credited;
        if credited > 0
            && demand.is_none_or(|d| d.heat <= burning.heat && d.payment <= energy.stored)
        {
            return 0;
        }
    }
    if demand.is_some_and(|d| d.payment > energy.capacity) {
        return 0;
    }
    if burning.heat < required || !burning.is_lit() {
        let Some(demand) = demand else { return 0 };
        // Spend a sufficient buffer before lighting a new item. When a
        // hotter fire ends with less than one payment, combine that
        // remainder with the next eligible cooler fire at its lower grade.
        while !burning.is_lit() && burning.heat >= required {
            if demand.payment > 0 && energy.stored >= demand.payment {
                return 0;
            }
            let Some(fire) = burning.paused.last_mut().filter(|f| f.heat >= required) else {
                break;
            };
            burning.heat = fire.heat;
            fire.stored -= energy.fill(fire.stored);
            if fire.stored > 0 {
                return 0;
            }
            let fire = burning.paused.pop().unwrap();
            burning.left = fire.left;
            burning.total = fire.total;
        }
    }
    let needs_partial = demand.is_some_and(|d| d.payment > energy.stored);
    if burning.heat < required || !burning.is_lit() {
        let Some(group) = slots.0.get_mut(burns.slots) else {
            return 0;
        };
        let Some((index, seconds, heat)) =
            group.slots.iter().enumerate().find_map(|(index, stack)| {
                let stack = stack.as_ref().filter(|stack| !stack.is_loaded())?;
                let item = stack.item;
                let seconds = content.burn_seconds(&burns.stat, item)?;
                let heat = burns.heat(content, item);
                (heat >= required).then_some((index, seconds, heat))
            })
        else {
            return 0;
        };
        if heat > burning.heat && (burning.is_lit() || energy.stored > 0 || burning.pending > 0) {
            // A hotter replacement cannot upgrade even a fraction of
            // a payment left over from ordinary fuel.
            burning.paused.push(PausedFire {
                left: burning.left,
                total: burning.total,
                heat: burning.heat,
                stored: energy.stored + std::mem::take(&mut burning.pending),
            });
            energy.stored = 0;
        } else if energy.room() < per_tick(burns.power, 0) && !needs_partial {
            return 0;
        }
        group.take(index, 1);
        let total = (seconds * TICKS_PER_SECOND as f32).round().max(1.0) as u32;
        burning.left = total;
        burning.total = total;
        burning.heat = heat;
    }
    let gain = next_share(burns, burning);
    // An outstanding payment may need less than a full tick to
    // complete it. Keep the change until there is room again.
    if energy.room() < gain && !needs_partial {
        return 0;
    }
    burning.pending += gain - energy.fill(gain);
    burning.left -= 1;
    gain
}

#[cfg(test)]
mod tests;
