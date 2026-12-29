//! The simulation distance: the world runs only near the players and in
//! the chunk loader blocks' patches. Further out, chunks are loaded and
//! drawn, but [`Frozen`]: fluid doesn't flow in or out of them, their
//! machines and their networks' share of them don't run, and their blocks
//! get no random or scheduled ticks, as if they were unloaded.
//!
//! A player simulates the chunk columns within
//! [`StreamingSettings::simulation`] of its loader's, at every height; a
//! chunk loader block's patch is simulated in full, wherever it is.
//!
//! A chunk freezes when it loads out of reach of all of them, or when they
//! move away, and remembers the world's time it froze at. Frozen, it's
//! saved as simulated until then. When it thaws, it's treated as a chunk
//! just loaded from the save: its machines catch up on the time it was
//! frozen ([`SimulatedUntil`], see `catch_up`), its fluid is woken where it
//! might move, and so on ([`ChunkThawed`]). So freezing and thawing a
//! chunk does what unloading and loading it again would, without the
//! loading.

use bevy::{platform::collections::HashSet, prelude::*};

use defaria_core::{
    day::WorldTime,
    streaming::{Reach, StreamingSettings},
    world::{Chunk, ChunkCoord},
};

use crate::{
    block_entity::BlockEntity,
    streaming::{ChunkLoader, SimulatedUntil, loader_chunk},
};

pub struct SimulationPlugin;

impl Plugin for SimulationPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Frozen>()
            .init_resource::<FrozenChunks>()
            .add_message::<ChunkThawed>()
            .add_message::<crate::streaming::ChunkUnloaded>()
            .init_resource::<SimulatedAreas>()
            .add_observer(freeze_new_chunks)
            .add_observer(freeze_new_block_entities)
            .add_systems(
                Update,
                (forget_unloaded, freeze_and_thaw)
                    .chain()
                    .in_set(SimulationSystems)
                    .before(crate::block_entity::BlockEntitySystems),
            );
    }
}

/// Where chunks freeze and thaw, in `Update`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct SimulationSystems;

/// A chunk out of reach of the simulation, or a block entity in one: it
/// stopped at the world's time `since` (ticks).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct Frozen {
    pub since: u64,
}

/// The frozen chunks, for looking them up by position (fluid flow reads
/// a frozen chunk as unloaded).
#[derive(Resource, Debug, Default)]
pub struct FrozenChunks(HashSet<IVec3>);

impl FrozenChunks {
    /// These chunks frozen, for tests.
    #[cfg(test)]
    pub(crate) fn of(chunks: impl IntoIterator<Item = IVec3>) -> Self {
        Self(chunks.into_iter().collect())
    }

    pub fn contains(&self, coord: IVec3) -> bool {
        self.0.contains(&coord)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// A frozen chunk thawed: what wakes as a chunk loads wakes in it again.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkThawed(pub ChunkCoord);

/// Where the world was last worked out to be simulated, for chunks that
/// load in between.
#[derive(Resource, Debug, Default)]
struct SimulatedAreas(Option<Areas>);

/// Where the world is simulated: around each player's loader out to the
/// settings' simulation distance, and each chunk loader block's patch.
#[derive(Debug, Clone, PartialEq, Default)]
struct Areas {
    players: Vec<IVec3>,
    patches: Vec<(IVec3, Reach)>,
    simulation: i32,
}

impl Areas {
    fn simulates(&self, chunk: IVec3) -> bool {
        let settings = StreamingSettings {
            simulation: self.simulation,
            ..default()
        };
        self.players
            .iter()
            .any(|&center| settings.simulates(chunk - center))
            || (self.patches)
                .iter()
                .any(|&(center, reach)| reach.reaches(chunk - center, 0))
    }
}

/// Freezes the chunks out of reach of the simulation and thaws those back
/// in it: every chunk when the players or patches move, else only the
/// chunks just loaded.
fn freeze_and_thaw(
    mut commands: Commands,
    settings: Res<StreamingSettings>,
    time: Option<Res<WorldTime>>,
    loaders: Query<(&ChunkLoader, &GlobalTransform)>,
    chunks: Query<(Entity, &ChunkCoord, Option<&Frozen>, Option<&Children>), With<Chunk>>,
    added: Query<Entity, Added<Chunk>>,
    block_entities: Query<(), With<BlockEntity>>,
    mut frozen: ResMut<FrozenChunks>,
    mut thawed: MessageWriter<ChunkThawed>,
    mut last: ResMut<SimulatedAreas>,
) {
    let mut areas = Areas {
        simulation: settings.simulation,
        ..default()
    };
    for (loader, transform) in &loaders {
        let center = loader_chunk(transform, loader);
        match (loader.drawn, loader.reach) {
            (false, Some(reach)) => areas.patches.push((center, reach)),
            _ => areas.players.push(center),
        }
    }
    // In order, so the same loaders in another order aren't a change.
    areas.players.sort_by_key(|c| c.to_array());
    areas
        .patches
        .sort_by_key(|(c, r)| (c.to_array(), [r.radius, r.above, r.below, r.surface]));
    let changed = last.0.as_ref() != Some(&areas);
    let now = time.map_or(0, |time| time.ticks);
    let mut visit = |(entity, coord, was, children): (
        Entity,
        &ChunkCoord,
        Option<&Frozen>,
        Option<&Children>,
    )| {
        let in_reach = areas.simulates(coord.0);
        let parts = children
            .into_iter()
            .flatten()
            .copied()
            .filter(|&child| block_entities.contains(child));
        match (was, in_reach) {
            (None, false) => {
                let ice = Frozen { since: now };
                commands.entity(entity).insert(ice);
                for part in parts {
                    commands.entity(part).insert(ice);
                }
                frozen.0.insert(coord.0);
            }
            (Some(&Frozen { since }), true) => {
                commands
                    .entity(entity)
                    .remove::<(Frozen, SimulatedUntil)>()
                    .insert(SimulatedUntil(since));
                for part in parts {
                    commands.entity(part).remove::<Frozen>();
                }
                frozen.0.remove(&coord.0);
                thawed.write(ChunkThawed(*coord));
            }
            _ => {}
        }
    };
    if changed {
        chunks.iter().for_each(&mut visit);
        last.0 = Some(areas);
    } else {
        for entity in &added {
            if let Ok(chunk) = chunks.get(entity) {
                visit(chunk);
            }
        }
    }
}

/// A chunk that loads out of reach is frozen as it spawns, so it doesn't
/// run for the frame before [`freeze_and_thaw`] sees it.
fn freeze_new_chunks(
    add: On<Add<Chunk>>,
    coords: Query<&ChunkCoord>,
    areas: Res<SimulatedAreas>,
    time: Option<Res<WorldTime>>,
    mut frozen: ResMut<FrozenChunks>,
    mut commands: Commands,
) {
    let (Some(areas), Ok(coord)) = (&areas.0, coords.get(add.entity)) else {
        return;
    };
    if !areas.simulates(coord.0) {
        let since = time.map_or(0, |time| time.ticks);
        commands.entity(add.entity).insert(Frozen { since });
        frozen.0.insert(coord.0);
    }
}

/// A block entity made in a frozen chunk (it loaded with it, or was
/// placed there) is frozen with it.
fn freeze_new_block_entities(
    add: On<Add<BlockEntity>>,
    parents: Query<&ChildOf>,
    frozen: Query<&Frozen>,
    mut commands: Commands,
) {
    if let Ok(parent) = parents.get(add.entity)
        && let Ok(&ice) = frozen.get(parent.parent())
    {
        commands.entity(add.entity).insert(ice);
    }
}

/// Forgets the frozen chunks that unload.
pub(crate) fn forget_unloaded(
    mut unloaded: MessageReader<crate::streaming::ChunkUnloaded>,
    mut frozen: ResMut<FrozenChunks>,
) {
    for unloaded in unloaded.read() {
        frozen.0.remove(&unloaded.0.0);
    }
}

#[cfg(test)]
mod tests;
