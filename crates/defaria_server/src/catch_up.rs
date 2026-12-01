//! Machines catching up on the time their chunk was unloaded (#129).
//!
//! A chunk saved with block entities comes back knowing the world's time
//! it was simulated until ([`SimulatedUntil`]). Its machines that run on
//! what they hold alone make up the network ticks they missed in one go,
//! by the same rules they run by while loaded, a tick at a time: recipe
//! machines run their recipes on their inputs, tanks and own energy
//! buffer, generators fill their buffer and machines that use energy pay
//! from it. So a far furnace without a chunk loader has its ingots when
//! the player comes back. What the time made up is capped
//! ([`CatchUpSettings::max_seconds`]), so a chunk loaded after weeks
//! doesn't stall a frame.
//!
//! What doesn't catch up (see `docs/decisions.md`):
//!
//! - machines on a network: what they'd have been given or taken depends
//!   on other chunks, which may not have run either;
//! - scripted machines whose script acts over time (defines `on_tick`,
//!   `on_recipe_finished` or `on_catch_up`), as the engine can't know what
//!   it would have done: the script decides. One defining
//!   `on_catch_up(m, seconds)` is handed the seconds missed, under the
//!   usual budgets (`script::machine`); one that doesn't resumes where it
//!   was. A script with only block hooks (`on_use`, say) doesn't stop its
//!   machine catching up;
//! - machines that act on the world (pumps, outlets) or make items from
//!   nothing (item sources), and the world itself: fluid flow, random
//!   ticks, scheduled ticks.
//!
//! It happens the frame after the chunk spawns, once the networks have
//! taken in its conduits, so a machine's networks are known (its
//! [`Ports`]), or at once if the chunk is unloading again first. Rates
//! that aren't a multiple of [`TICKS_PER_SECOND`] are shared out over a
//! second's ticks from its first, not from where the clock is, so a
//! part second of them can differ from a loaded run by a joule.

use bevy::prelude::*;

use defaria_core::{
    block_entity::{BlockEntityPart, SavedPart},
    content::Content,
    day::WorldTime,
    machine::{EnergyBuffer, Slots, Tanks},
    network::TICKS_PER_SECOND,
    recipe::{RecipeProgress, RecipeStatus},
    script::hook::{ON_CATCH_UP, ON_RECIPE_FINISHED, ON_TICK},
    world::{Chunk, ChunkCoord},
};

use crate::{
    block_edit::DropRng,
    block_entity::{BlockEntity, BlockEntityChanged, BlockEntitySystems, SavedParts},
    machine::Ports,
    network::{NetworkSystems, per_tick},
    recipe::{Holdings, step},
    script::hooks::ScriptIndex,
    streaming::{BeforeChunkSave, ChunksSaving, SimulatedUntil},
};

pub struct CatchUpPlugin;

impl Plugin for CatchUpPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CatchUpSettings>()
            .init_resource::<Behind>()
            .init_resource::<CatchUpHooks>()
            .add_observer(note_behind)
            .add_systems(
                Update,
                catch_up
                    .in_set(CatchUpSystems)
                    .after(NetworkSystems)
                    .after(BlockEntitySystems)
                    .after(crate::machine::ports::index_ports)
                    .after(crate::streaming::plan_saves)
                    .before(BeforeChunkSave),
            );
    }
}

/// Where machines catch up, in `Update`, after the networks.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct CatchUpSystems;

/// How much time machines make up at most.
#[derive(Resource, Reflect, Debug, Clone, Copy)]
#[reflect(Resource)]
pub struct CatchUpSettings {
    /// In seconds of the world's time: an hour.
    pub max_seconds: u64,
}

impl Default for CatchUpSettings {
    fn default() -> Self {
        Self { max_seconds: 3600 }
    }
}

/// Chunks loaded behind the world's time, waiting to catch up: each
/// chunk's entity, the network ticks it missed (capped), and whether a
/// frame has passed since it spawned.
#[derive(Resource, Debug, Default)]
struct Behind(Vec<(Entity, u64, bool)>);

/// Scripted machines that missed time and whose script decides what to
/// make of it: each machine's voxel and the seconds it missed. The
/// script module calls their `on_catch_up`.
#[derive(Resource, Debug, Default)]
pub struct CatchUpHooks(pub Vec<(IVec3, f64)>);

/// A chunk loaded with the time it was simulated until: notes how far
/// behind it is.
fn note_behind(
    add: On<Add<SimulatedUntil>>,
    chunks: Query<&SimulatedUntil>,
    time: Option<Res<WorldTime>>,
    settings: Res<CatchUpSettings>,
    mut behind: ResMut<Behind>,
) {
    let (Ok(&SimulatedUntil(until)), Some(time)) = (chunks.get(add.entity), time) else {
        return;
    };
    let max = settings
        .max_seconds
        .saturating_mul(u64::from(TICKS_PER_SECOND));
    let missed = time.ticks.saturating_sub(until).min(max);
    if missed > 0 {
        behind.0.push((add.entity, missed, false));
    }
}

/// The parts of a machine catching up changes.
type MachineParts<'a> = (
    &'a BlockEntity,
    Option<&'a mut RecipeProgress>,
    Option<&'a mut Slots>,
    Option<&'a mut Tanks>,
    Option<&'a mut EnergyBuffer>,
    Option<&'a Ports>,
    &'a mut SavedParts,
);

/// Catches up the machines of the chunks that loaded behind, a frame
/// after they spawned, or at once if they're unloading again first (so
/// the time isn't lost: their save says they've run until now).
fn catch_up(
    mut behind: ResMut<Behind>,
    saving: Option<Res<ChunksSaving>>,
    chunks: Query<(&Chunk, &ChunkCoord, Option<&Children>)>,
    mut machines: Query<MachineParts>,
    content: Res<Content>,
    scripts: Option<Res<ScriptIndex>>,
    mut hooks: ResMut<CatchUpHooks>,
    mut rng: ResMut<DropRng>,
    mut changed: MessageWriter<BlockEntityChanged>,
) {
    if behind.0.is_empty() {
        return;
    }
    let unloading = |coord: &ChunkCoord| {
        saving
            .as_ref()
            .is_some_and(|saving| saving.unloading.contains(&coord.0))
    };
    let mut waiting = Vec::new();
    for (chunk_entity, missed, waited) in std::mem::take(&mut behind.0) {
        let Ok((chunk, coord, children)) = chunks.get(chunk_entity) else {
            continue;
        };
        if !waited && !unloading(coord) {
            waiting.push((chunk_entity, missed, true));
            continue;
        }
        for &child in children.into_iter().flatten() {
            let Ok((block, progress, slots, tanks, energy, ports, mut saved)) =
                machines.get_mut(child)
            else {
                continue;
            };
            let state = chunk
                .voxels()
                .get(Chunk::index_of(ChunkCoord::split(block.pos).1));
            let Some(machine) = content.machine(state) else {
                continue;
            };
            // On a network: what it would have been given or taken
            // depends on other chunks.
            if ports.is_some_and(|ports| ports.0.iter().any(|link| link.network.is_some())) {
                continue;
            }
            // A script that acts over time decides.
            if let Some(scripts) = &scripts
                && [ON_TICK, ON_RECIPE_FINISHED, ON_CATCH_UP]
                    .iter()
                    .any(|hook| scripts.block_hook(&content, state, hook).is_some())
            {
                if scripts.block_hook(&content, state, ON_CATCH_UP).is_some() {
                    let seconds = missed as f64 / f64::from(TICKS_PER_SECOND);
                    hooks.0.push((block.pos, seconds));
                }
                continue;
            }
            // Pumps and outlets act on the world; item sources make items.
            if machine.pump.is_some() || machine.outlet.is_some() || machine.emits.is_some() {
                continue;
            }
            let (mut progress, mut slots, mut tanks, mut energy) = (progress, slots, tanks, energy);
            run_alone(
                &content,
                missed,
                progress.as_deref_mut(),
                slots.as_deref_mut(),
                tanks.as_deref_mut(),
                energy.as_deref_mut(),
                &mut rng.0,
            );
            // After this frame's changes were noted, and maybe just before
            // its chunk is saved: its saved form is written here.
            let saved = &mut saved.0;
            resave(saved, progress.as_deref(), &content);
            resave(saved, slots.as_deref(), &content);
            resave(saved, tanks.as_deref(), &content);
            resave(saved, energy.as_deref(), &content);
            changed.write(BlockEntityChanged { pos: block.pos });
        }
    }
    behind.0 = waiting;
}

/// Writes `part`'s saved form into a block entity's saved parts.
fn resave<P: BlockEntityPart>(
    saved: &mut std::collections::BTreeMap<String, SavedPart>,
    part: Option<&P>,
    content: &Content,
) {
    if let Some(part) = part
        && P::SAVED
    {
        let value = part.save(content);
        saved.insert(
            P::KEY.to_string(),
            SavedPart {
                version: P::VERSION,
                value,
            },
        );
    }
}

/// Runs a machine alone for `ticks` network ticks, as it would have run
/// loaded: each tick, a generator fills its buffer, a machine that uses
/// energy pays for the tick, and a recipe machine runs its recipe
/// ([`step`]). A recipe that can't go on is tried again only once its
/// energy has changed, the one thing that could let it, so a machine
/// that's run out of inputs costs little however long it missed.
pub fn run_alone(
    content: &Content,
    ticks: u64,
    progress: Option<&mut RecipeProgress>,
    slots: Option<&mut Slots>,
    tanks: Option<&mut Tanks>,
    energy: Option<&mut EnergyBuffer>,
    rng: &mut u64,
) {
    let mut holdings = Holdings {
        slots: slots.as_deref().cloned(),
        tanks: tanks.as_deref().cloned(),
        energy: energy.as_deref().copied(),
        ..default()
    };
    let mut recipe = progress.as_deref().cloned();
    // The energy a stuck recipe was last tried with.
    let mut stuck: Option<u64> = None;
    for tick in 0..ticks {
        if let Some(buffer) = &mut holdings.energy {
            if buffer.generate > 0 && buffer.room() > 0 {
                buffer.fill(per_tick(buffer.generate, tick));
            }
            if buffer.uses > 0 {
                let due = per_tick(buffer.uses, tick);
                if due > 0 && buffer.stored >= due {
                    buffer.drain(due);
                }
            }
        }
        let stored = holdings.energy.map_or(0, |buffer| buffer.stored);
        if let Some(progress) = &mut recipe
            && stuck != Some(stored)
        {
            let before = progress.clone();
            let running = step(content, progress, &mut holdings, rng);
            // Only `run_recipes` reports what finished; kept, it'd grow
            // and be copied with every recipe.
            holdings.finished.clear();
            let stopped = !running && *progress == before;
            stuck = stopped.then_some(stored);
            if stopped && progress.status == RecipeStatus::Idle && progress.recipe.is_none() {
                // Nothing to start, and nothing will be given it.
                let generating = holdings
                    .energy
                    .is_some_and(|b| b.generate > 0 && b.room() > 0);
                let using = holdings.energy.is_some_and(|b| b.uses > 0);
                if !generating && !using {
                    break;
                }
            }
        } else if recipe.is_none() {
            let busy = holdings
                .energy
                .is_some_and(|b| (b.generate > 0 && b.room() > 0) || (b.uses > 0 && b.stored > 0));
            if !busy {
                break;
            }
        }
    }
    if let (Some(progress), Some(new)) = (progress, recipe) {
        *progress = new;
    }
    if let (Some(slots), Some(new)) = (slots, holdings.slots) {
        *slots = new;
    }
    if let (Some(tanks), Some(new)) = (tanks, holdings.tanks) {
        *tanks = new;
    }
    if let (Some(energy), Some(new)) = (energy, holdings.energy) {
        *energy = new;
    }
}

#[cfg(test)]
mod tests;
