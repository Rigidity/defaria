//! Machines catching up on the time their chunk was unloaded (#129).
//!
//! A chunk saved with block entities comes back knowing the world's time
//! it was simulated until ([`SimulatedUntil`]). Its machines that run on
//! what they hold alone make up the network ticks they missed in one go,
//! by the same rules they run by while loaded, a tick at a time: recipe
//! machines run their recipes on their inputs, tanks and own energy
//! buffer, generators fill their buffer (burning their fuel, if they burn
//! it) and machines that use energy pay from it. So a far furnace without a chunk loader has its ingots when
//! the player comes back. What the time made up is capped
//! ([`CatchUpSettings::max_seconds`]), so a chunk loaded after weeks
//! doesn't stall a frame. One whose script changed its speed
//! ([`MachineSpeed`]) makes it up at the speed it was left at.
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
//! [`Ports`]), before anything saves the chunk as run until then (it
//! rewrites the machine's saved parts), and when the game stops first.
//! The missed ticks end at the current network clock. Both power and
//! work use that clock to spread fractional rates across ticks.

use bevy::prelude::*;

use defaria_core::{
    block_entity::{BlockEntityPart, SavedPart},
    content::{Burns, Content},
    day::WorldTime,
    machine::{Burning, EnergyBuffer, MachineSpeed, Slots, Tanks},
    network::TICKS_PER_SECOND,
    recipe::RecipeProgress,
    script::hook::{ON_CATCH_UP, ON_RECIPE_FINISHED, ON_TICK},
    world::{Chunk, ChunkCoord},
};

use crate::{
    block_edit::DropRng,
    block_entity::{BlockEntity, BlockEntityChanged, BlockEntitySystems, SavedParts},
    burner::{burn, demand},
    machine::Ports,
    network::{NetworkSystems, per_tick},
    recipe::{Holdings, run_work},
    script::hooks::ScriptIndex,
    streaming::{BeforeChunkSave, SaveOnExit, SimulatedUntil},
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
            )
            // The game stopping on the frame a chunk loaded behind saves it
            // as run until now: it catches up first.
            .add_systems(
                SaveOnExit,
                catch_up
                    .after(crate::streaming::plan_exit_save)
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
/// chunk's entity and the network ticks it missed (capped).
#[derive(Resource, Debug, Default)]
struct Behind(Vec<(Entity, u64, u64)>);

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
    clock: Res<crate::network::NetworkClock>,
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
        // The world clock says how long it was away, but the network
        // clock sets the phase of a machine's work. It starts at zero
        // after loading a save and doesn't jump when the time is set.
        let cycle = u64::from(ROUND);
        let first = (clock.ticks % cycle + cycle - missed % cycle) % cycle;
        behind.0.push((add.entity, missed, first));
    }
}

/// The parts of a machine catching up changes.
type MachineParts<'a> = (
    &'a BlockEntity,
    Option<&'a mut RecipeProgress>,
    Option<&'a mut Slots>,
    Option<&'a mut Tanks>,
    Option<&'a mut EnergyBuffer>,
    Option<&'a mut Burning>,
    Option<&'a Ports>,
    Option<&'a MachineSpeed>,
    &'a mut SavedParts,
);

/// Catches up the machines of the chunks that loaded behind: on the
/// frame after they spawned (chunks spawn after this runs, and by the
/// next frame the networks and machines' ports have taken them in), or
/// when the game stops first.
fn catch_up(
    mut behind: ResMut<Behind>,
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
    for (chunk_entity, missed, first_tick) in std::mem::take(&mut behind.0) {
        let Ok((chunk, _, children)) = chunks.get(chunk_entity) else {
            continue;
        };
        for &child in children.into_iter().flatten() {
            let Ok((block, progress, slots, tanks, energy, burning, ports, speed, mut saved)) =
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
            let (mut progress, mut slots, mut tanks, mut energy, mut burning) =
                (progress, slots, tanks, energy, burning);
            let burner = machine.burns.as_ref().zip(burning.as_deref_mut());
            run_alone(
                &content,
                missed,
                Alone {
                    progress: progress.as_deref_mut(),
                    slots: slots.as_deref_mut(),
                    tanks: tanks.as_deref_mut(),
                    energy: energy.as_deref_mut(),
                    burner,
                    speed: speed.copied().unwrap_or_default(),
                    first_tick,
                },
                &mut rng.0,
            );
            // After this frame's changes were noted, and maybe just before
            // its chunk is saved: its saved form is written here.
            let saved = &mut saved.0;
            resave(saved, progress.as_deref(), &content);
            resave(saved, slots.as_deref(), &content);
            resave(saved, tanks.as_deref(), &content);
            resave(saved, energy.as_deref(), &content);
            resave(saved, burning.as_deref(), &content);
            changed.write(BlockEntityChanged { pos: block.pos });
        }
    }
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

/// A machine's parts, for [`run_alone`]: each it has.
#[derive(Default)]
pub struct Alone<'a> {
    pub progress: Option<&'a mut RecipeProgress>,
    pub slots: Option<&'a mut Slots>,
    pub tanks: Option<&'a mut Tanks>,
    pub energy: Option<&'a mut EnergyBuffer>,
    /// What it burns, and what's burning, if it burns fuel.
    pub burner: Option<(&'a Burns, &'a mut Burning)>,
    /// How fast it runs its recipes and burns its fuel.
    pub speed: MachineSpeed,
    /// Clock phase at the start of the missed interval.
    pub first_tick: u64,
}

/// How many network ticks it takes for all a machine does by the clock to
/// come round again, so that one that's done nothing for as long won't do
/// anything: a whole number of times each thing's own round. Rates are
/// shared out over a second's ticks ([`per_tick`]), 20. It's 1,000 because
/// a machine working at some thousandths of its usual speed (#578) spreads
/// its work over that many: at the slowest, it works on one tick of them.
const ROUND: u32 = 1000;
const _: () = assert!(ROUND.is_multiple_of(TICKS_PER_SECOND));

/// Runs a machine alone for `ticks` network ticks, as it would have run
/// loaded: each tick, a generator fills its buffer, a machine that uses
/// energy pays for the tick, a machine that burns fuel burns it ([`burn`]),
/// and a recipe machine runs its recipe ([`run_work`]). A recipe that
/// can't go on is tried again only once its energy has changed, the one
/// thing that could let it, and a machine that hasn't changed for a
/// [`ROUND`] is done: so one that's run out of anything costs little
/// however long it missed.
pub fn run_alone(content: &Content, ticks: u64, parts: Alone, rng: &mut u64) {
    run(content, ticks, parts, rng, true);
}

/// [`run_alone`], leaving out what can't matter only if `stops`: without
/// it, every tick is run in full, as loaded. Returns how many it ran.
fn run(content: &Content, ticks: u64, parts: Alone, rng: &mut u64, stops: bool) -> u64 {
    let Alone {
        progress,
        slots,
        tanks,
        energy,
        burner,
        speed,
        first_tick,
    } = parts;
    let mut holdings = Holdings {
        slots: slots.as_deref().cloned(),
        tanks: tanks.as_deref().cloned(),
        energy: energy.as_deref().copied(),
        ..default()
    };
    let mut recipe = progress.as_deref().cloned();
    let (burns, mut burning) = match burner {
        Some((burns, burning)) => (Some(burns), Some(burning)),
        None => (None, None),
    };
    // The energy a stuck recipe was last tried with.
    let mut stuck = None;
    // How it was a tick ago, whether its recipe or its fuel went on in that
    // tick (its slots and tanks change only with those, and both can end up
    // as they began, one done and none started), and for how many ticks
    // nothing has.
    let mut last = (holdings.energy, burning.as_deref().cloned());
    let mut worked = true;
    let mut still = 0;
    let mut ran = 0;
    for tick in 0..ticks {
        let now = (holdings.energy, burning.as_deref().cloned());
        if worked || now != last {
            still = 0;
        } else {
            still += 1;
        }
        if stops && still >= ROUND {
            break;
        }
        (last, worked) = (now, false);
        ran += 1;
        let tick = first_tick.wrapping_add(tick);
        let work = speed.ticks(tick);
        // The energy solver runs before machines. A payment arriving
        // on this tick can spare a machine from lighting its next fuel.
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
        if let (Some(burns), Some(burning), Some(slots), Some(buffer)) = (
            burns,
            burning.as_deref_mut(),
            &mut holdings.slots,
            &mut holdings.energy,
        ) {
            let burns_now = if recipe.is_some() { work.min(1) } else { work };
            for _ in 0..burns_now {
                worked |= burn(
                    content,
                    burns,
                    burning,
                    slots,
                    buffer,
                    demand(content, recipe.as_ref()),
                ) > 0;
            }
        }
        let stored = (
            holdings.energy.map_or(0, |buffer| buffer.stored),
            holdings.heat,
        );
        if let Some(progress) = &mut recipe
            && (stuck != Some(stored) || !stops || (burns.is_some() && work > 1))
        {
            if work == 0 {
                continue;
            }
            let before = progress.clone();
            let running = run_work(
                content,
                progress,
                &mut holdings,
                burns.zip(burning.as_deref_mut()),
                work,
                rng,
            ) > 0;
            let went_on = running || !holdings.finished.is_empty() || *progress != before;
            // Only `run_recipes` reports what finished; kept, it'd grow
            // and be copied with every recipe.
            holdings.finished.clear();
            worked |= went_on;
            stuck = (!went_on).then_some(stored);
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
    ran
}

#[cfg(test)]
mod tests;
