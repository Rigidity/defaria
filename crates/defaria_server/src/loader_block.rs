//! Chunk loader blocks: blocks with `loads_chunks`, which keep a patch of
//! chunks around them loaded and running with nobody near (see
//! [`ChunkLoader::patch`]), and which the world remembers.
//!
//! - **Loading:** a loader block's block entity has a [`LoadsChunks`]
//!   part. When it's added (the block placed, or its chunk loaded), the
//!   block gets a [`ChunkLoader`] at its voxel, on an entity of its own
//!   ([`LoaderBlock`]). Its patch includes its own chunk, so it stays
//!   loaded once the player leaves.
//! - **Remembered:** the world keeps where its loaders are in
//!   `loaders.json5` (see `docs/world-format.md`), written when one is
//!   placed or broken and read as the world opens, so their patches load
//!   with the player's area. A remembered loader whose block is gone when
//!   its chunk loads (the file and the chunk disagree) is forgotten.
//! - **The cap:** a world has at most [`LoaderBlockSettings::max`]
//!   loaders, as each patch is simulated in full every tick. One placed
//!   past it is placed, but doesn't load (the log says so), until one
//!   that does is broken and its chunk loads again.
//! - **Breaking:** the block's loader goes with it, and its patch unloads
//!   once nothing else reaches it.

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

use bevy::{platform::collections::HashMap, prelude::*};
use serde::{Deserialize, Serialize};

use defaria_core::{
    block_entity::{BlockEntityPart, Value},
    content::{BlockState, Content},
    save::write_atomically,
    streaming::{MAX_LOADER_RADIUS, Reach},
    world::{Chunk, ChunkCoord, ChunkMap},
};

use crate::{
    block_entity::{BlockEntity, RegisterBlockEntityPart},
    streaming::{ChunkLoader, WorldSource},
};

/// The loader file's name, in the world's folder.
pub const LOADERS_FILE: &str = "loaders.json5";
/// The loader file format this build writes.
pub const LOADERS_FORMAT: u32 = 1;

pub struct LoaderBlockPlugin;

impl Plugin for LoaderBlockPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LoaderBlockSettings>()
            .init_resource::<LoaderBlocks>()
            .register_type::<LoaderBlock>()
            .register_block_entity_part::<LoadsChunks>()
            .add_observer(start_loading)
            .add_observer(stop_loading)
            .add_observer(check_remembered)
            // After the world has opened (its folder is known), before
            // the first plan of what to load.
            .add_systems(PostStartup, open_loaders);
    }
}

/// How many loader blocks a world may have loading.
#[derive(Resource, Reflect, Debug, Clone, Copy)]
#[reflect(Resource)]
pub struct LoaderBlockSettings {
    pub max: usize,
}

impl Default for LoaderBlockSettings {
    fn default() -> Self {
        Self { max: 16 }
    }
}

/// The world's loader blocks that load, by voxel: what they reach and
/// their [`LoaderBlock`] entity.
#[derive(Resource, Debug, Default)]
pub struct LoaderBlocks {
    loaders: HashMap<IVec3, (Reach, Entity)>,
    /// Where the world's `loaders.json5` goes; none for a world in
    /// memory.
    folder: Option<PathBuf>,
}

impl LoaderBlocks {
    /// How many there are.
    pub fn len(&self) -> usize {
        self.loaders.len()
    }

    pub fn is_empty(&self) -> bool {
        self.loaders.is_empty()
    }

    /// Whether a loader block at `pos` is loading.
    pub fn contains(&self, pos: IVec3) -> bool {
        self.loaders.contains_key(&pos)
    }

    /// Their voxels.
    pub fn positions(&self) -> impl Iterator<Item = IVec3> + '_ {
        self.loaders.keys().copied()
    }

    /// Writes them to the world's folder, if it has one, saying so in the
    /// log if it can't.
    fn write(&self) {
        let Some(folder) = &self.folder else {
            return;
        };
        let mut loaders = (self.loaders.iter())
            .map(|(pos, (reach, _))| (*pos, *reach))
            .collect::<Vec<_>>();
        loaders.sort_by_key(|(pos, _)| pos.to_array());
        if let Err(error) = write(folder, &loaders) {
            error!("{error}");
        }
    }
}

/// The entity loading a loader block's patch: its [`ChunkLoader`], at
/// the middle of its voxel.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct LoaderBlock {
    pub pos: IVec3,
}

/// The part of a loader block's block entity that says it loads: worked
/// out from the block, never saved.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadsChunks(pub Reach);

impl BlockEntityPart for LoadsChunks {
    const KEY: &'static str = "loads_chunks";
    const SAVED: bool = false;

    fn new(state: BlockState, content: &Content) -> Option<Self> {
        content.loads_chunks(state).map(Self)
    }

    fn save(&self, _: &Content) -> Value {
        Value::Table(BTreeMap::new())
    }

    fn load(_: &Value, _: u32, state: BlockState, content: &Content) -> Option<Self> {
        Self::new(state, content)
    }
}

/// Spawns the loader of a loader block at `pos`.
fn spawn_loader(commands: &mut Commands, pos: IVec3, reach: Reach) -> Entity {
    let at = pos.as_vec3() + Vec3::splat(0.5);
    commands
        .spawn((
            Name::new(format!("Loader block at ({}, {}, {})", pos.x, pos.y, pos.z)),
            LoaderBlock { pos },
            ChunkLoader::patch(reach),
            Transform::from_translation(at),
            // Or it plans around the origin for a frame.
            GlobalTransform::from_translation(at),
        ))
        .id()
}

/// A loader block's block entity appeared (placed, or its chunk loaded):
/// it loads, unless the world has as many as it may, or it already does
/// (remembered, and loading since the world opened).
fn start_loading(
    add: On<Add<LoadsChunks>>,
    parts: Query<(&LoadsChunks, &BlockEntity)>,
    settings: Res<LoaderBlockSettings>,
    mut loaders: ResMut<LoaderBlocks>,
    mut commands: Commands,
) {
    let Ok((&LoadsChunks(reach), &BlockEntity { pos })) = parts.get(add.entity) else {
        return;
    };
    if let Some((known, entity)) = loaders.loaders.get_mut(&pos) {
        // Remembered: its block may reach otherwise now (its mod changed).
        if *known != reach {
            *known = reach;
            commands.entity(*entity).insert(ChunkLoader::patch(reach));
            loaders.write();
        }
        return;
    }
    if loaders.len() >= settings.max {
        warn!(
            "the chunk loader at {pos} doesn't load: the world has {} already, as many as it may",
            settings.max
        );
        return;
    }
    let entity = spawn_loader(&mut commands, pos, reach);
    loaders.loaders.insert(pos, (reach, entity));
    loaders.write();
}

/// A loader block's block entity went: if its block was broken (its
/// voxel, still loaded, isn't a loader any more), its loader goes and the
/// world forgets it. If its chunk unloaded, it's still remembered.
fn stop_loading(
    remove: On<Remove<LoadsChunks>>,
    block_entities: Query<&BlockEntity>,
    map: Res<ChunkMap>,
    chunks: Query<&Chunk>,
    content: Res<Content>,
    mut loaders: ResMut<LoaderBlocks>,
    mut commands: Commands,
) {
    let Ok(&BlockEntity { pos }) = block_entities.get(remove.entity) else {
        return;
    };
    let Some(state) = state_at(&map, &chunks, pos) else {
        return;
    };
    if content.loads_chunks(state).is_none() {
        forget(&mut loaders, &mut commands, pos);
    }
}

/// A chunk loaded: a remembered loader in it whose block isn't there any
/// more is forgotten.
fn check_remembered(
    add: On<Add<Chunk>>,
    chunks: Query<(&Chunk, &ChunkCoord)>,
    content: Res<Content>,
    mut loaders: ResMut<LoaderBlocks>,
    mut commands: Commands,
) {
    let Ok((chunk, &coord)) = chunks.get(add.entity) else {
        return;
    };
    let gone = (loaders.loaders.keys())
        .copied()
        .filter(|pos| ChunkCoord::split(*pos).0 == coord)
        .filter(|pos| {
            let local = ChunkCoord::split(*pos).1;
            let state = chunk.voxels().get(Chunk::index_of(local));
            content.loads_chunks(state).is_none()
        })
        .collect::<Vec<_>>();
    for pos in gone {
        warn!("forgot the chunk loader at {pos}: its block isn't there");
        forget(&mut loaders, &mut commands, pos);
    }
}

/// Stops the loader at `pos`, and forgets it.
fn forget(loaders: &mut LoaderBlocks, commands: &mut Commands, pos: IVec3) {
    if let Some((_, entity)) = loaders.loaders.remove(&pos) {
        commands.entity(entity).try_despawn();
        loaders.write();
    }
}

/// The state at `pos`, if its chunk is loaded.
fn state_at(map: &ChunkMap, chunks: &Query<&Chunk>, pos: IVec3) -> Option<BlockState> {
    let (coord, local) = ChunkCoord::split(pos);
    let chunk = chunks.get(map.get(coord)?).ok()?;
    Some(chunk.voxels().get(Chunk::index_of(local)))
}

/// Reads the world's remembered loaders and starts them, so their patches
/// load from the start, as many as the world may have.
fn open_loaders(
    source: Option<Res<WorldSource>>,
    settings: Res<LoaderBlockSettings>,
    mut loaders: ResMut<LoaderBlocks>,
    mut commands: Commands,
) {
    let folder = source.and_then(|source| source.folder.clone());
    loaders.folder = folder.clone();
    let Some(folder) = folder else {
        return;
    };
    let remembered = match read(&folder) {
        Ok(remembered) => remembered,
        Err(error) => {
            // Not written over until a loader's placed or broken.
            error!("{error}; no chunk loaders load until one is placed");
            return;
        }
    };
    if remembered.len() > settings.max {
        warn!(
            "the world remembers {} chunk loaders, and may have {}: the rest don't load",
            remembered.len(),
            settings.max
        );
    }
    for (pos, reach) in remembered.into_iter().take(settings.max) {
        let entity = spawn_loader(&mut commands, pos, reach);
        loaders.loaders.insert(pos, (reach, entity));
    }
}

/// `loaders.json5`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LoadersFile {
    format: u32,
    loaders: Vec<LoaderEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LoaderEntry {
    /// Its voxel.
    at: [i32; 3],
    /// What its block reached when it was placed: `radius` chunks
    /// sideways, up and down.
    radius: i32,
}

/// Reads the loaders remembered by the world in `folder`: none if there's
/// no file. A file that can't be read, or is newer than this build, is an
/// error.
pub fn read(folder: &Path) -> Result<Vec<(IVec3, Reach)>, String> {
    let path = folder.join(LOADERS_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("can't read {}: {error}", path.display())),
    };
    let file: LoadersFile =
        json5::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    if file.format > LOADERS_FORMAT {
        return Err(format!(
            "{} is format {}, newer than this build's {LOADERS_FORMAT}",
            path.display(),
            file.format
        ));
    }
    (file.loaders.iter())
        .map(|entry| {
            if !(0..=MAX_LOADER_RADIUS).contains(&entry.radius) {
                return Err(format!(
                    "{}: the loader at {:?} has radius {}, not 0 to {MAX_LOADER_RADIUS}",
                    path.display(),
                    entry.at,
                    entry.radius
                ));
            }
            Ok((IVec3::from_array(entry.at), Reach::round(entry.radius)))
        })
        .collect()
}

/// Writes `loaders` as the loaders the world in `folder` remembers.
pub fn write(folder: &Path, loaders: &[(IVec3, Reach)]) -> Result<(), String> {
    let path = folder.join(LOADERS_FILE);
    let file = LoadersFile {
        format: LOADERS_FORMAT,
        loaders: (loaders.iter())
            .map(|(pos, reach)| LoaderEntry {
                at: pos.to_array(),
                radius: reach.radius,
            })
            .collect(),
    };
    let text = json5::to_string(&file).map_err(|error| format!("{}: {error}", path.display()))?;
    let text = format!(
        "// Where the world's chunk loader blocks are; see docs/world-format.md.\n{text}\n"
    );
    std::fs::create_dir_all(folder)
        .and_then(|()| write_atomically(&path, text.as_bytes()))
        .map_err(|error| format!("can't write {}: {error}", path.display()))
}

#[cfg(test)]
mod tests;
