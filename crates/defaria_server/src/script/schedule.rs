//! Scheduled ticks: a block's script asks, with `block:schedule(ticks)`,
//! for its `on_scheduled` to run that many world ticks later (20 a
//! second, [`WorldTime`]), so a door can close after a while or a crop
//! grow in fixed stages without being a machine ticking all the time.
//!
//! Each voxel has at most one: a later call replaces it. It belongs to
//! the block that was there when it was asked for, and is dropped when
//! the voxel becomes another block. Each loaded chunk keeps its voxels'
//! in a [`ScheduledTicks`] on its entity, and they're saved with the
//! chunk (in [`Chunk`] while it isn't spawned; see
//! `docs/world-format.md`). [`ScheduleQueue`] orders them by when
//! they're due, across the loaded chunks.
//!
//! `block:schedule` puts a tick in its chunk's [`ScheduledTicks`] at
//! once, for the block in the voxel then (`ScriptWorld`). Each tick's
//! [`HookSystems::Collect`] first drops the ticks of voxels that became
//! other blocks since, then queues the hooks of those that are due, which
//! run with the other block hooks, within their budget; a tick stays in
//! its chunk, saved with it, until its hook runs and takes it
//! (`ScriptWorld::take_scheduled`), so none is lost to a chunk unloading
//! or the game saving while it waits. A tick that came due while its chunk was
//! unloaded runs once the chunk loads, with no catch-up of the time it
//! missed (see "Scheduled ticks" in `docs/decisions.md`).

use std::collections::BTreeSet;

use bevy::{platform::collections::HashMap, prelude::*};

use super::hooks::{Hook, HookSystems, PendingHooks};
use crate::streaming::ChunkEdited;
use defaria_core::{
    content::Content,
    day::WorldTime,
    world::{Chunk, ChunkCoord, ChunkMap, VoxelChanged},
};

/// The furthest ahead a tick can be scheduled, in world ticks: about
/// 3.4 years of play at 20 a second, so a script's number can't overflow
/// the world's time.
pub const MAX_TICKS: u64 = 1 << 31;

pub(super) fn plugin(app: &mut App) {
    app.register_type::<ScheduledTicks>()
        .init_resource::<ScheduleQueue>()
        .add_message::<ChunkEdited>()
        .add_observer(load_scheduled)
        .add_message::<crate::simulation::ChunkThawed>()
        .add_systems(
            FixedUpdate,
            (drop_replaced, queue_thawed, queue_due)
                .chain()
                // After the edits, uses and random ticks, so the queue's
                // order is fixed.
                .after(super::random_tick::pick_random_ticks)
                .in_set(HookSystems::Collect),
        );
}

/// One voxel's scheduled tick.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scheduled {
    /// The world tick it's due at.
    pub due: u64,
    /// The block it's for, by index into [`Content::blocks`]: the voxel's
    /// when it was asked for.
    pub block: usize,
}

/// A loaded chunk's scheduled ticks, by voxel index.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
#[reflect(Component)]
pub struct ScheduledTicks(pub HashMap<u16, Scheduled>);

/// The scheduled ticks of the loaded chunks, by when they're due (then
/// by position, so ticks due together run in the same order every run). An
/// entry whose voxel's tick has since changed (or gone, or whose chunk
/// unloaded) is stale, and skipped when it comes up.
#[derive(Resource, Debug, Default)]
pub struct ScheduleQueue(BTreeSet<(u64, [i32; 3])>);

impl ScheduledTicks {
    /// Puts `tick` in the voxel at `pos` (`local` in this chunk),
    /// replacing its last, and queues it.
    pub fn put(&mut self, queue: &mut ScheduleQueue, pos: IVec3, local: IVec3, tick: Scheduled) {
        self.0.insert(Chunk::index_of(local) as u16, tick);
        queue.0.insert((tick.due, pos.to_array()));
    }

    /// Takes the voxel's tick at `local` if it's the one due at `due`.
    pub fn take(&mut self, local: IVec3, due: u64) -> bool {
        let index = Chunk::index_of(local) as u16;
        let taken = self.0.get(&index).is_some_and(|tick| tick.due == due);
        if taken {
            self.0.remove(&index);
        }
        taken
    }
}

/// Takes the scheduled ticks a chunk was loaded with into its
/// [`ScheduledTicks`], for the block in each voxel, and queues them.
fn load_scheduled(
    add: On<Add<Chunk>>,
    mut chunks: Query<(&mut Chunk, &ChunkCoord)>,
    content: Res<Content>,
    mut queue: ResMut<ScheduleQueue>,
    mut commands: Commands,
) {
    let Ok((mut chunk, coord)) = chunks.get_mut(add.entity) else {
        return;
    };
    let chunk = chunk.bypass_change_detection();
    let saved = chunk.take_scheduled();
    let mut ticks = ScheduledTicks::default();
    for (index, due) in saved {
        let local = Chunk::position_of(index as usize);
        let block = content.state(chunk.at(local)).block;
        ticks.0.insert(index, Scheduled { due, block });
        queue.0.insert((due, (coord.origin() + local).to_array()));
    }
    commands.entity(add.entity).insert(ticks);
}

/// The scheduled tick of the voxel at `pos`, if its chunk is loaded.
fn entry<'a>(
    map: &ChunkMap,
    chunks: &'a mut Query<&mut ScheduledTicks>,
    pos: IVec3,
) -> Option<(Mut<'a, ScheduledTicks>, u16)> {
    let (coord, local) = ChunkCoord::split(pos);
    let ticks = chunks.get_mut(map.get(coord)?).ok()?;
    Some((ticks, Chunk::index_of(local) as u16))
}

/// Drops the scheduled ticks of voxels that became another block.
fn drop_replaced(
    mut changes: MessageReader<VoxelChanged>,
    content: Res<Content>,
    map: Res<ChunkMap>,
    mut chunks: Query<&mut ScheduledTicks>,
    mut edited: MessageWriter<ChunkEdited>,
) {
    for change in changes.read() {
        let Some((mut ticks, index)) = entry(&map, &mut chunks, change.pos) else {
            continue;
        };
        let after = content.state(change.after).block;
        if ticks.0.get(&index).is_some_and(|tick| tick.block != after) {
            ticks.0.remove(&index);
            edited.write(ChunkEdited { pos: change.pos });
        }
    }
}

/// Queues the hooks of the ticks that are due, earliest first. Each
/// stays in its chunk (and is saved with it) until its hook runs, which
/// takes it: a block that wants another asks again.
fn queue_due(
    time: Res<WorldTime>,
    map: Res<ChunkMap>,
    chunks: Query<(&ScheduledTicks, Has<crate::simulation::Frozen>)>,
    mut queue: ResMut<ScheduleQueue>,
    mut pending: ResMut<PendingHooks>,
) {
    while let Some(&(due, pos)) = queue.0.first() {
        if due > time.ticks {
            break;
        }
        queue.0.pop_first();
        let at = IVec3::from_array(pos);
        let (coord, local) = ChunkCoord::split(at);
        let Some((ticks, frozen)) = map.get(coord).and_then(|chunk| chunks.get(chunk).ok()) else {
            // Unloaded: queued again if it loads.
            continue;
        };
        // Out of the simulation's reach: queued again when it thaws.
        if frozen {
            continue;
        }
        let pos = at;
        let index = Chunk::index_of(local) as u16;
        if ticks.0.get(&index).is_none_or(|tick| tick.due != due) {
            continue;
        }
        pending.push(Hook::Scheduled { pos, due });
    }
}

/// Queues again the scheduled ticks of chunks that thawed (see
/// `simulation`), as those of chunks that load are.
fn queue_thawed(
    mut thawed: MessageReader<crate::simulation::ChunkThawed>,
    map: Res<ChunkMap>,
    chunks: Query<&ScheduledTicks>,
    mut queue: ResMut<ScheduleQueue>,
) {
    for thawed in thawed.read() {
        let Some(ticks) = map.get(thawed.0).and_then(|chunk| chunks.get(chunk).ok()) else {
            continue;
        };
        let origin = thawed.0.origin();
        for (&index, tick) in &ticks.0 {
            let pos = origin + Chunk::position_of(index as usize);
            queue.0.insert((tick.due, pos.to_array()));
        }
    }
}

#[cfg(test)]
mod tests;
