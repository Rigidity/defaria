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
//! running or waiting for room or fuel. One that takes power (its buffer
//! has a `max_in`) isn't while it waits for that ([`Lit`]).
//!
//! A machine whose script changed its speed ([`MachineSpeed`]) does that
//! many ticks' work on a network tick: none on some while it's slow, more
//! than one while it's fast. A stopped one isn't active, and keeps how far
//! its recipe got.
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
        NetworkClock, NetworkTick,
        energy::{EnergyNeed, EnergyReport, EnergySystems},
        on_network_tick,
    },
};
use defaria_core::{
    content::{Content, MachineRecipes, Recipe, RecipeInput, RecipeOutput, share},
    inventory::ItemStack,
    machine::{EnergyBuffer, MachineActive, MachineSpeed, Slots, Tanks},
};

pub struct RecipePlugin;

impl Plugin for RecipePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<DropRng>().add_systems(
            FixedUpdate,
            ask_for_energy
                .in_set(NetworkTick::Solve)
                .before(EnergySystems)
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

/// Where recipe machines run, in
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
    clock: Res<NetworkClock>,
    mut report: ResMut<EnergyReport>,
    mut finished: MessageWriter<RecipeFinished>,
    mut machines: Query<
        (
            &BlockEntity,
            &mut RecipeProgress,
            Option<&mut Slots>,
            Option<&mut Tanks>,
            Option<&mut EnergyBuffer>,
            Option<&mut defaria_core::machine::Burning>,
            Option<(&mut MachineActive, &mut Lit)>,
            Option<&MachineSpeed>,
        ),
        Without<crate::simulation::Frozen>,
    >,
    mut rng: ResMut<DropRng>,
) {
    for (block, mut progress, slots, tanks, energy, burning, active, speed) in &mut machines {
        let ticks = clock.work(speed);
        if ticks == 0 {
            // Only count actual payments towards the power indicator.
            // Repeating the last result would bias unevenly spaced work.
            if let Some((mut active, lit)) = active {
                // The last payment may have finished a job without
                // leaving enough to start the next. Keep its light
                // until another work tick can judge the supply.
                let powered = energy.is_some_and(|buffer| buffer.max_in > 0);
                let working = if speed.is_some_and(|speed| speed.is_stopped()) {
                    false
                } else if powered
                    && progress.recipe.is_none()
                    && progress.status == RecipeStatus::NoEnergy
                {
                    active.0 && lit.enough()
                } else {
                    progress.recipe.is_some() && (!powered || lit.enough())
                };
                active.set_if_neq(MachineActive(working));
            }
            continue;
        }
        let mut new = progress.clone();
        // An idle machine with nothing in its inputs has nothing to start:
        // every recipe takes something.
        if (burning.is_none() || ticks == 1)
            && new.recipe.is_none()
            && !holds_inputs(&new.spec, slots.as_deref(), tanks.as_deref())
        {
            new.status = RecipeStatus::Idle;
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
            ..default()
        };
        let mut burner = burning.as_deref().and_then(|fire| {
            let burns = content.machine(voxels.get(block.pos)?)?.burns.as_ref()?;
            Some((burns, fire.clone()))
        });
        let done = run_work(
            &content,
            &mut new,
            &mut holdings,
            burner.as_mut().map(|(spec, fire)| (*spec, fire)),
            ticks,
            &mut rng.0,
        );
        if let (Some(mut fire), Some((_, new))) = (burning, burner) {
            fire.set_if_neq(new);
        }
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
                RecipeStatus::Running | RecipeStatus::NoEnergy if powered => {
                    lit.work(done, ticks, speed.copied().unwrap_or_default(), active.0)
                }
                // Waiting for room, so one that was short stays dark.
                RecipeStatus::OutputFull if powered => progress.recipe.is_some() && lit.enough(),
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

/// Run a machine's work in order, as loaded and during catch-up. Its
/// first burn has already run. Between steps, refill even a small buffer
/// and check the next recipe's heat requirement again. Return the number
/// of steps it could pay for, for the power indicator.
pub(crate) fn run_work(
    content: &Content,
    progress: &mut RecipeProgress,
    holdings: &mut Holdings,
    mut burner: Option<(
        &defaria_core::content::Burns,
        &mut defaria_core::machine::Burning,
    )>,
    ticks: u32,
    rng: &mut u64,
) -> u32 {
    let mut done = 0;
    for i in 0..ticks {
        if let (Some((burns, fire)), Some(slots), Some(buffer)) =
            (&mut burner, &mut holdings.slots, &mut holdings.energy)
        {
            if i > 0 {
                holdings.generated += crate::burner::burn(
                    content,
                    burns,
                    fire,
                    slots,
                    buffer,
                    crate::burner::demand(content, Some(progress)),
                );
            }
            holdings.heat = Some(fire.available_heat(buffer.stored));
            holdings.queued_heat = Holdings::available_fuel(content, burns, slots, fire);
        }
        let used = holdings.used;
        let ran = step(content, progress, holdings, rng);
        if ran || holdings.used > used {
            done += 1;
        }
        if !ran && burner.is_none() {
            break;
        }
    }
    // A missed extra payment doesn't mean the machine stalled. Keep
    // showing progress and let the power panel explain the shortfall.
    if ticks > 1
        && done > 0
        && progress.recipe.is_some()
        && progress.status == RecipeStatus::NoEnergy
    {
        progress.status = RecipeStatus::Running;
    }
    done
}

/// One network tick of a recipe machine: starts a recipe if none is
/// running, runs a tick of it, and finishes it once every tick has run.
/// Returns whether it's running.
/// Outputs by chance are rolled from `rng` (a SplitMix64 state) as it
/// finishes.
pub fn step(
    content: &Content,
    progress: &mut RecipeProgress,
    holdings: &mut Holdings,
    rng: &mut u64,
) -> bool {
    if progress.recipe.is_none() && !start(content, progress, holdings) {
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
        if !start(content, progress, holdings) {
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
fn start(content: &Content, progress: &mut RecipeProgress, holdings: &mut Holdings) -> bool {
    if progress.resume(content) {
        return true;
    }
    let mut status = RecipeStatus::Idle;
    let mut cost = 0;
    let mut reachable = false;
    for recipe in content.recipes_of(&progress.spec.tags) {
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
            if status == RecipeStatus::Idle {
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

/// Tells the energy solver what each recipe machine needs on this
/// tick ([`RecipeProgress::energy_need`]).
fn ask_for_energy(
    content: Res<Content>,
    clock: Res<NetworkClock>,
    mut machines: Query<
        (&RecipeProgress, &mut EnergyNeed, Option<&MachineSpeed>),
        Without<crate::simulation::Frozen>,
    >,
) {
    for (progress, mut need, speed) in &mut machines {
        let ticks = clock.work(speed);
        need.set_if_neq(EnergyNeed(progress.energy_need(&content, ticks)));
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
