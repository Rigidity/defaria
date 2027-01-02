//! Recipe machines: machines with `recipes` (see "Recipes" in
//! `docs/modding.md`) run the recipes with their tags on what's in their
//! input slots and tanks, whoever put it there (a player, a tube, a pipe,
//! a script).
//!
//! On each network tick ([`NetworkClock`], after the solvers), a
//! machine that isn't running a recipe tries its tags' recipes in order
//! and starts the first whose inputs it holds, whose outputs fit and whose
//! first tick it can pay for: it takes the inputs then. A running recipe
//! takes its energy from the machine's buffer a tick's share at a time,
//! and a generator's recipe puts its energy in, so it stops (keeping its
//! progress) while the buffer can't pay, or has no room, and goes on when
//! it can. Once every tick has run, the outputs go in, or it waits until
//! they fit, and the next recipe starts on the same tick.
//!
//! The machine is active ([`MachineActive`]) while it holds a recipe,
//! running or waiting for room or fuel, including the last tick of a burn
//! when the next recipe needs a fresh payment. One that takes power (its buffer
//! has a `max_in`) isn't while it waits for that ([`Lit`]).
//!
//! `RecipeProgress` (in `defaria_core::recipe`) is the block entity part
//! that keeps which recipe is running and how far it's got, saved with
//! the chunk.

use bevy::prelude::*;

use defaria_core::recipe::{RecipeProgress, RecipeStatus};

use crate::{
    block_edit::DropRng,
    block_entity::{BlockEntity, RegisterBlockEntityPart},
    machine::lit::Lit,
    network::{
        NetworkTick,
        energy::{EnergyNeed, EnergyReport},
        on_network_tick,
    },
};
use defaria_core::{
    content::{Content, MachineRecipes, Recipe, RecipeInput, RecipeOutput, share},
    inventory::ItemStack,
    machine::{EnergyBuffer, MachineActive, Orders, Slots, Tanks},
};

pub struct RecipePlugin;

impl Plugin for RecipePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<DropRng>().add_systems(
            FixedUpdate,
            ask_for_energy
                .after(run_recipes)
                .in_set(NetworkTick::Machines)
                .in_set(RecipeSystems)
                .run_if(on_network_tick),
        );
        // What a machine asks its network for: only the server's, so it's
        // required here rather than on the core type. It holds only in
        // apps with this plugin, and must be registered before anything
        // with a `RecipeProgress` is spawned (Bevy panics otherwise).
        app.register_required_components::<RecipeProgress, EnergyNeed>()
            .register_block_entity_part::<RecipeProgress>()
            .add_message::<RecipeFinished>()
            .add_systems(
                FixedUpdate,
                run_recipes
                    .in_set(NetworkTick::Machines)
                    .in_set(RecipeSystems)
                    .run_if(on_network_tick),
            );
    }
}

/// Where recipe machines run and say what energy they need next, in
/// `FixedUpdate`: in [`NetworkTick::Machines`], after the solvers, on
/// network ticks.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct RecipeSystems;

/// A recipe machine finished a recipe: its outputs went in. Scripts'
/// `on_recipe_finished` runs from these.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct RecipeFinished {
    /// The machine's voxel.
    pub pos: IVec3,
    /// The recipe's id ([`Recipe::id`]).
    pub recipe: String,
}

/// What a recipe machine holds, for a tick: copies of its parts.
#[derive(Debug, Clone, Default)]
pub struct Holdings {
    /// Heat available from the burner. None for other machines.
    pub heat: Option<u32>,
    /// Highest heat available from queued or still burning fuel.
    pub queued_heat: u32,
    pub slots: Option<Slots>,
    pub tanks: Option<Tanks>,
    pub energy: Option<EnergyBuffer>,
    /// Energy drained and filled this tick, for the [`EnergyReport`].
    pub used: u64,
    pub generated: u64,
    /// The recipes that finished this tick, by id.
    pub finished: Vec<String>,
}

impl Holdings {
    pub(crate) fn available_fuel(
        content: &Content,
        burns: &defaria_core::content::Burns,
        slots: &Slots,
        fire: &defaria_core::machine::Burning,
    ) -> u32 {
        slots.0[burns.slots]
            .slots
            .iter()
            .flatten()
            .filter(|stack| !stack.is_loaded())
            .filter(|stack| content.burn_seconds(&burns.stat, stack.item).is_some())
            .map(|stack| burns.heat(content, stack.item))
            .chain(fire.is_lit().then_some(fire.heat))
            .chain(fire.paused.iter().map(|f| f.heat))
            .max()
            .unwrap_or_default()
    }

    fn stored(&self) -> u64 {
        self.energy.map_or(0, |energy| energy.stored)
    }

    /// A fuel recipe needs both sufficient heat and its energy share.
    /// Keep the heat requirement visible while awaiting the next fuel.
    fn waiting_for(&self, recipe: &Recipe, cost: u64) -> Option<RecipeStatus> {
        let short = self.stored() < cost;
        if recipe.min_heat > 0
            && self.heat.is_some_and(|level| {
                level < recipe.min_heat || short || (cost == 0 && self.stored() == 0)
            })
        {
            return Some(RecipeStatus::NeedsHeat(recipe.min_heat));
        }
        short.then_some(RecipeStatus::NoEnergy)
    }

    fn room(&self) -> u64 {
        self.energy.map_or(0, |energy| energy.room())
    }
}

/// Runs every recipe machine for a network tick.
pub fn run_recipes(
    voxels: defaria_core::world::Voxels,
    content: Res<Content>,
    mut report: ResMut<EnergyReport>,
    mut finished: MessageWriter<RecipeFinished>,
    mut machines: Query<
        (
            &BlockEntity,
            &mut RecipeProgress,
            Option<&mut Slots>,
            Option<&mut Tanks>,
            Option<&mut EnergyBuffer>,
            Option<&defaria_core::machine::Burning>,
            Option<&Orders>,
            Option<(&mut MachineActive, &mut Lit)>,
        ),
        Without<crate::simulation::Frozen>,
    >,
    mut rng: ResMut<DropRng>,
) {
    for (block, mut progress, slots, tanks, energy, burning, orders, active) in &mut machines {
        let mut new = progress.clone();
        let make = orders.map_or(&[][..], |orders| &orders.make);
        // An idle machine with nothing in its inputs has nothing to start:
        // every recipe takes something.
        if new.recipe.is_none() && !holds_inputs(&new.spec, slots.as_deref(), tanks.as_deref()) {
            new.status = idle(&content, &new.spec, make);
            new.start_cost = 0;
            progress.set_if_neq(new);
            if let Some((mut active, _)) = active {
                active.set_if_neq(MachineActive(false));
            }
            continue;
        }
        let mut holdings = Holdings {
            slots: slots.as_deref().cloned(),
            tanks: tanks.as_deref().cloned(),
            energy: energy.as_deref().copied(),
            heat: burning
                .map(|fire| fire.available_heat(energy.as_deref().map_or(0, |b| b.stored))),
            queued_heat: burning
                .zip(slots.as_deref())
                .and_then(|(fire, slots)| {
                    let burns = content.machine(voxels.get(block.pos)?)?.burns.as_ref()?;
                    Some(Holdings::available_fuel(&content, burns, slots, fire))
                })
                .unwrap_or_default(),
            ..default()
        };
        step(&content, &mut new, &mut holdings, make, &mut rng.0);
        progress.set_if_neq(new);
        if let (Some(mut slots), Some(new)) = (slots, holdings.slots) {
            slots.set_if_neq(new);
        }
        if let (Some(mut tanks), Some(new)) = (tanks, holdings.tanks) {
            tanks.set_if_neq(new);
        }
        if let (Some(mut energy), Some(new)) = (energy, holdings.energy) {
            energy.set_if_neq(new);
        }
        if let Some((mut active, mut lit)) = active {
            let powered = holdings.energy.is_some_and(|energy| energy.max_in > 0);
            let working = match progress.status {
                RecipeStatus::Running if powered => lit.tick(true, active.0),
                // With or without a recipe: one it can't pay to start is
                // work too. It ran if it paid for the end of the last.
                RecipeStatus::NoEnergy if powered => lit.tick(holdings.used > 0, active.0),
                // Waiting for room, so one that was short stays dark.
                RecipeStatus::OutputFull if powered => progress.recipe.is_some() && lit.enough(),
                // The burner pays before recipes run. The last payment can
                // finish one job without leaving enough to start the next.
                // Stay lit for that tick, then let the next burn decide.
                RecipeStatus::NoEnergy | RecipeStatus::NeedsHeat(_) if burning.is_some() => {
                    progress.recipe.is_some() || !holdings.finished.is_empty()
                }
                _ => progress.recipe.is_some(),
            };
            active.set_if_neq(MachineActive(working));
        }
        report.used += holdings.used;
        report.generated += holdings.generated;
        finished.write_batch(holdings.finished.into_iter().map(|recipe| RecipeFinished {
            pos: block.pos,
            recipe,
        }));
    }
}

/// One network tick of a recipe machine: starts a recipe if none is
/// running, runs a tick of it, and finishes it once every tick has run.
/// Returns whether it's running. One whose recipes are chosen starts those
/// in `make` ([`Orders::make`]), by id, and no others.
/// Outputs by chance are rolled from `rng` (a SplitMix64 state) as it
/// finishes.
pub fn step(
    content: &Content,
    progress: &mut RecipeProgress,
    holdings: &mut Holdings,
    make: &[String],
    rng: &mut u64,
) -> bool {
    if progress.recipe.is_none() && !start(content, progress, holdings, make) {
        return false;
    }
    let Some(recipe) = progress.recipe.as_ref().and_then(|id| content.recipe(id)) else {
        // Content changed under it; nothing to finish.
        progress.clear();
        return false;
    };
    let ticks = progress.spec.ticks(recipe);
    if progress.ticks < ticks {
        let cost = share(progress.spec.uses(recipe), progress.ticks, ticks);
        let gain = share(recipe.generates(), progress.ticks, ticks);
        if let Some(status) = holdings.waiting_for(recipe, cost) {
            progress.status = status;
            return false;
        }
        if holdings.room() < gain {
            progress.status = RecipeStatus::OutputFull;
            return false;
        }
        if let Some(energy) = &mut holdings.energy {
            holdings.used += energy.drain(cost);
            holdings.generated += energy.fill(gain);
        }
        progress.ticks += 1;
        progress.status = RecipeStatus::Running;
    }
    if progress.ticks >= ticks {
        let mut done = holdings.clone();
        if !put_outputs(content, recipe, &progress.spec, &mut done, Some(rng)) {
            progress.status = RecipeStatus::OutputFull;
            return false;
        }
        holdings.slots = done.slots;
        holdings.tanks = done.tanks;
        holdings.finished.push(recipe.id.clone());
        progress.clear();
        if !start(content, progress, holdings, make) {
            return false;
        }
    }
    true
}

/// Starts the first recipe with one of the machine's tags whose inputs it holds,
/// whose outputs would fit, and whose first tick it can pay for, taking
/// its inputs. Says why it can't in the status otherwise: waiting for
/// energy if any recipe it holds the inputs for and has room for could
/// start with more (noting what that first one takes), so it asks for
/// it, or else waiting for room. One it had started, whose mod is back,
/// goes on first.
fn start(
    content: &Content,
    progress: &mut RecipeProgress,
    holdings: &mut Holdings,
    make: &[String],
) -> bool {
    if progress.resume(content) {
        return true;
    }
    let mut status = idle(content, &progress.spec, make);
    let idle = status;
    let mut cost = 0;
    let mut reachable = false;
    let told: Vec<&Recipe> = told(content, &progress.spec, make).collect();
    let any = (!progress.spec.choose).then(|| content.recipes_of(&progress.spec.tags));
    for recipe in told.into_iter().chain(any.into_iter().flatten()) {
        if !could_take(recipe, &progress.spec, holdings) {
            continue;
        }
        let mut taken = holdings.clone();
        if !take_inputs(recipe, &progress.spec, &mut taken) {
            continue;
        }
        let ticks = progress.spec.ticks(recipe);
        // A mod can offer a recipe that only a larger machine runs.
        // Don't commit its ingredients or request fuel for it here.
        if holdings.energy.is_some_and(|buffer| {
            progress.spec.uses(recipe).div_ceil(u64::from(ticks)) > buffer.capacity
        }) {
            continue;
        }
        // Room for the most it could give.
        let mut done = taken.clone();
        if !put_outputs(content, recipe, &progress.spec, &mut done, None)
            || holdings.room() < share(recipe.generates(), 0, ticks)
        {
            if status == idle {
                status = RecipeStatus::OutputFull;
            }
            continue;
        }
        let first = share(progress.spec.uses(recipe), 0, ticks);
        if let Some(wait) = holdings.waiting_for(recipe, first) {
            // A hot job lacking fuel must not prevent a second input
            // from starting an ordinary job with the fuel available.
            let can_heat = holdings.heat.is_none() || recipe.min_heat <= holdings.queued_heat;
            if !matches!(status, RecipeStatus::NoEnergy | RecipeStatus::NeedsHeat(_))
                || (!reachable && can_heat)
            {
                reachable = can_heat;
                status = wait;
                cost = first;
            }
            continue;
        }
        holdings.slots = taken.slots;
        holdings.tanks = taken.tanks;
        progress.recipe = Some(recipe.id.clone());
        progress.ticks = 0;
        progress.total = ticks;
        progress.status = RecipeStatus::Running;
        progress.start_cost = 0;
        return true;
    }
    progress.status = status;
    progress.start_cost = cost;
    false
}

/// The recipes a machine that's told what to make is to, of those there
/// are: one's mod may be gone for now.
fn told<'a>(
    content: &'a Content,
    spec: &'a MachineRecipes,
    make: &'a [String],
) -> impl Iterator<Item = &'a Recipe> {
    (make.iter().filter(|_| spec.choose))
        .filter_map(|id| content.recipe(id))
        .filter(|recipe| recipe.runs_on(&spec.tags))
}

/// What a machine that has nothing to do waits for: something to do it
/// with, or to be told what.
fn idle(content: &Content, spec: &MachineRecipes, make: &[String]) -> RecipeStatus {
    if spec.choose && told(content, spec, make).next().is_none() {
        RecipeStatus::NothingChosen
    } else {
        RecipeStatus::Idle
    }
}

/// Tells the energy solver what each recipe machine needs on the next
/// tick ([`RecipeProgress::energy_need`]).
fn ask_for_energy(
    content: Res<Content>,
    mut machines: Query<(&RecipeProgress, &mut EnergyNeed), Without<crate::simulation::Frozen>>,
) {
    for (progress, mut need) in &mut machines {
        need.set_if_neq(EnergyNeed(progress.energy_need(&content)));
    }
}

/// Whether anything is in the machine's input slots or tanks.
fn holds_inputs(spec: &MachineRecipes, slots: Option<&Slots>, tanks: Option<&Tanks>) -> bool {
    let items = slots.is_some_and(|slots| spec.input_slots.iter().any(|&g| slots.0[g].total() > 0));
    let fluids = tanks.is_some_and(|tanks| spec.input_tanks.iter().any(|&t| tanks.0[t].amount > 0));
    items || fluids
}

/// Whether each of a recipe's inputs is there on its own, without taking
/// anything: a quick check before [`take_inputs`] on a copy, which also
/// catches two inputs wanting the same items.
fn could_take(recipe: &Recipe, spec: &MachineRecipes, holdings: &Holdings) -> bool {
    recipe.inputs.iter().all(|input| match input {
        RecipeInput::Item { count, .. } => holdings.slots.as_ref().is_some_and(|slots| {
            let held: u64 = spec
                .input_slots
                .iter()
                .flat_map(|&group| slots.0[group].slots.iter().flatten())
                .filter(|stack| input.takes(stack.item) && !stack.is_loaded())
                .map(|stack| stack.count as u64)
                .sum();
            held >= *count as u64
        }),
        RecipeInput::Energy(_) => true,
        RecipeInput::Fluid { fluid, amount } => holdings.tanks.as_ref().is_some_and(|tanks| {
            let held: u64 = spec
                .input_tanks
                .iter()
                .map(|&tank| &tanks.0[tank])
                .filter(|tank| tank.fluid.as_deref() == Some(fluid.as_str()))
                .map(|tank| tank.amount)
                .sum();
            held >= *amount
        }),
    })
}

/// Takes a recipe's inputs out of the machine's input slots and tanks, in
/// order, but those it keeps, which are only looked for (and put back, so
/// another input can't count the same ones). False if they aren't all
/// there (and `holdings` is then partly taken from: call it on a copy).
fn take_inputs(recipe: &Recipe, spec: &MachineRecipes, holdings: &mut Holdings) -> bool {
    let mut kept = Vec::new();
    for input in &recipe.inputs {
        match input {
            RecipeInput::Item { count, keep, .. } => {
                let Some(slots) = &mut holdings.slots else {
                    return false;
                };
                let mut need = *count;
                for &group_index in &spec.input_slots {
                    let group = &mut slots.0[group_index];
                    for index in 0..group.slots.len() {
                        let matches = group.slots[index]
                            .as_ref()
                            .is_some_and(|stack| input.takes(stack.item) && !stack.is_loaded());
                        if need > 0
                            && matches
                            && let Some(taken) = group.take(index, need)
                        {
                            need -= taken.count;
                            if *keep {
                                kept.push((group_index, index, taken));
                            }
                        }
                    }
                }
                if need > 0 {
                    return false;
                }
            }
            RecipeInput::Fluid { fluid, amount } => {
                let Some(tanks) = &mut holdings.tanks else {
                    return false;
                };
                let mut need = *amount;
                for &tank in &spec.input_tanks {
                    let tank = &mut tanks.0[tank];
                    if need > 0 && tank.fluid.as_deref() == Some(fluid.as_str()) {
                        need -= tank.drain(need);
                    }
                }
                if need > 0 {
                    return false;
                }
            }
            // Drawn a tick at a time as it runs.
            RecipeInput::Energy(_) => {}
        }
    }
    // A kept ingredient never moved. Restore it in place, including
    // in an old stack above the current limit. No insertions have
    // happened since we took it out.
    if let Some(slots) = &mut holdings.slots {
        for (group, index, stack) in kept {
            slots.0[group].put_back(index, stack);
        }
    }
    true
}

/// Puts a recipe's item and fluid outputs in the machine's output slots and
/// tanks, in order. False if they don't all fit (and `holdings` is then
/// partly filled: call it on a copy).
fn put_outputs(
    content: &Content,
    recipe: &Recipe,
    spec: &MachineRecipes,
    holdings: &mut Holdings,
    mut rng: Option<&mut u64>,
) -> bool {
    for output in &recipe.outputs {
        match output {
            RecipeOutput::Item(output) => {
                let Some(slots) = &mut holdings.slots else {
                    return false;
                };
                // Rolled as it finishes; the most it could give otherwise.
                let count = match rng.as_deref_mut() {
                    Some(rng) => output.roll(rng),
                    None => output.max,
                };
                if count == 0 {
                    continue;
                }
                if slots
                    .insert_into(
                        content,
                        &spec.output_slots,
                        ItemStack::new(output.item, count),
                    )
                    .is_some()
                {
                    return false;
                }
            }
            RecipeOutput::Fluid { fluid, amount } => {
                let Some(tanks) = &mut holdings.tanks else {
                    return false;
                };
                let mut left = *amount;
                for &tank in &spec.output_tanks {
                    left -= tanks.0[tank].fill(fluid, left);
                }
                if left > 0 {
                    return false;
                }
            }
            RecipeOutput::Energy(_) => {}
        }
    }
    true
}

#[cfg(test)]
mod tests;
