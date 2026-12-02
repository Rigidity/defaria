//! The chunks players have changed blocks in: where distant land is made
//! from the world's chunks rather than the generator (see `far`), so a
//! saved world's distant land reads only those, not every chunk anyone
//! has been near. Kept in the world's `built.json5` (see
//! `docs/world-format.md`), written with the autosaves and as the game
//! stops, when it's changed.

use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

use bevy::{platform::collections::HashSet, prelude::*};
use serde::{Deserialize, Serialize};

use crate::streaming::{ChunksSaving, WorldSource};
use defaria_core::{
    save::write_atomically,
    world::{ChunkCoord, VoxelChanged},
};

/// The file's name, in the world's folder.
pub const BUILT_FILE: &str = "built.json5";
/// Its format.
pub const BUILT_FORMAT: u32 = 1;

/// The chunks a block has changed in, ever.
#[derive(Resource, Debug, Default)]
pub struct BuiltChunks {
    /// Shared with the tasks making distant land, and copied when it
    /// changes while one holds it.
    chunks: Arc<HashSet<IVec3>>,
    /// Where `built.json5` goes; none for a world in memory.
    folder: Option<PathBuf>,
    /// Changed since it was last written.
    dirty: bool,
}

impl BuiltChunks {
    /// The chunks, as they are now.
    pub fn chunks(&self) -> Arc<HashSet<IVec3>> {
        self.chunks.clone()
    }

    /// Notes a block changed in chunk `coord`.
    pub fn insert(&mut self, coord: IVec3) {
        if !self.chunks.contains(&coord) {
            Arc::make_mut(&mut self.chunks).insert(coord);
            self.dirty = true;
        }
    }
}

/// Reads the world's file as the world opens.
pub(super) fn open_built(source: Option<Res<WorldSource>>, mut built: ResMut<BuiltChunks>) {
    let folder = source.and_then(|source| source.folder.clone());
    built.folder = folder.clone();
    let Some(folder) = folder else {
        return;
    };
    match read(&folder) {
        Ok(chunks) => built.chunks = Arc::new(chunks),
        // Written over at the next save, with what's built from now on:
        // what was built before shows from afar as generated.
        Err(error) => error!("{error}; distant land shows what was built before as generated"),
    }
}

/// Notes the chunks blocks changed in.
pub(super) fn note_built(mut changes: MessageReader<VoxelChanged>, mut built: ResMut<BuiltChunks>) {
    for change in changes.read() {
        if change.before != change.after {
            built.insert(ChunkCoord::split(change.pos).0.0);
        }
    }
}

/// Writes the file with the loaded chunks' saves (autosaves, and as the
/// game stops), if it's changed.
pub(super) fn save_built(saving: Res<ChunksSaving>, mut built: ResMut<BuiltChunks>) {
    if !saving.loaded || !built.dirty {
        return;
    }
    let Some(folder) = &built.folder else {
        return;
    };
    match write(folder, &built.chunks) {
        Ok(()) => built.dirty = false,
        Err(error) => error!("{error}"),
    }
}

/// `built.json5`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BuiltFile {
    format: u32,
    /// Chunk coordinates.
    chunks: Vec<[i32; 3]>,
}

/// The chunks the world in `folder` has had blocks changed in: none if
/// there's no file. A file that can't be read, or is newer than this
/// build, is an error.
pub fn read(folder: &Path) -> Result<HashSet<IVec3>, String> {
    let path = folder.join(BUILT_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HashSet::new()),
        Err(error) => return Err(format!("can't read {}: {error}", path.display())),
    };
    let file: BuiltFile =
        json5::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    if file.format > BUILT_FORMAT {
        return Err(format!(
            "{} is format {}, newer than this build's {BUILT_FORMAT}",
            path.display(),
            file.format
        ));
    }
    Ok(file.chunks.into_iter().map(IVec3::from_array).collect())
}

/// Writes `chunks` as those the world in `folder` has had blocks changed
/// in.
pub fn write(folder: &Path, chunks: &HashSet<IVec3>) -> Result<(), String> {
    let path = folder.join(BUILT_FILE);
    let mut chunks: Vec<[i32; 3]> = chunks.iter().map(|coord| coord.to_array()).collect();
    chunks.sort();
    let file = BuiltFile {
        format: BUILT_FORMAT,
        chunks,
    };
    let text = json5::to_string(&file).map_err(|error| format!("{}: {error}", path.display()))?;
    let text = format!(
        "// The chunks the world's blocks have changed in, for its distant land; see\n// docs/world-format.md.\n{text}\n"
    );
    std::fs::create_dir_all(folder)
        .and_then(|()| write_atomically(&path, text.as_bytes()))
        .map_err(|error| format!("can't write {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What's written is read back; no file is none; a newer format is an
    /// error.
    #[test]
    fn built_chunks_round_trip() {
        let folder = defaria_core::testing::temp_folder("built-chunks");
        assert!(read(&folder).unwrap().is_empty());
        let chunks: HashSet<IVec3> = [IVec3::new(1, -2, 3), IVec3::new(-40, 5, 0)].into();
        write(&folder, &chunks).unwrap();
        assert_eq!(read(&folder).unwrap(), chunks);
        std::fs::write(folder.join(BUILT_FILE), "{ format: 99, chunks: [] }").unwrap();
        assert!(read(&folder).unwrap_err().contains("newer"));
    }

    /// A block changed notes its chunk; a fluid moving in a voxel doesn't.
    #[test]
    fn changed_blocks_note_their_chunks() {
        use defaria_core::content::{BlockState, block, fixture};
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .init_resource::<BuiltChunks>()
            .add_message::<VoxelChanged>()
            .add_systems(Update, note_built);
        let change = |pos: IVec3, after: BlockState| VoxelChanged {
            pos,
            before: BlockState::AIR,
            after,
            fluid_before: None,
            fluid_after: None,
        };
        app.world_mut()
            .write_message(change(IVec3::new(17, -1, 3), block("stone")));
        app.world_mut()
            .write_message(change(IVec3::new(100, 0, 0), BlockState::AIR));
        app.update();
        let built = app.world().resource::<BuiltChunks>();
        assert_eq!(*built.chunks(), [IVec3::new(1, -1, 0)].into());
        assert!(built.dirty);
    }
}
