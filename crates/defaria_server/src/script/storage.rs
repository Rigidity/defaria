//! What scripts keep beyond blocks' `data`: each mod's `storage`, a
//! table saved with the world (in its `storage.json5`), and each
//! player's `player.data`, a table per mod saved in the player's file
//! (`inventory::player`). A hook reaches them through [`ScriptWorld`]
//! (`super::api`), which hands out a copy for the call and saves it back
//! when the hook succeeds, under the rules of a block's `data`.
//!
//! [`ScriptWorld`]: super::ScriptWorld

use std::{collections::BTreeMap, path::Path};

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::streaming::{BeforeChunkSave, ChunksSaving, SaveOnExit};
use defaria_core::{
    block_entity::Value,
    save::{WorldFolder, write_atomically},
};

/// A table of plain values, as `data` keeps them.
pub type Table = BTreeMap<String, Value>;

/// The file each mod's `storage` is saved in, in the world's folder.
pub const STORAGE_FILE: &str = "storage.json5";
/// The format of [`STORAGE_FILE`] this build writes.
pub const STORAGE_FORMAT: u32 = 1;

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<ScriptStorage>()
        .init_resource::<LastSaved>()
        .register_type::<PlayerScriptData>()
        .add_systems(Startup, load_storage)
        .add_systems(Update, save_storage.after(BeforeChunkSave))
        .add_systems(SaveOnExit, save_storage.after(BeforeChunkSave));
}

/// Each mod's `storage`, by mod id. A mod with nothing kept has no entry.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct ScriptStorage(pub BTreeMap<String, Table>);

/// A player's `player.data`, by mod id, saved in their file.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
#[reflect(Component)]
pub struct PlayerScriptData(pub BTreeMap<String, Table>);

/// `storage.json5`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StorageFile {
    pub format: u32,
    /// Each mod's `storage`, by mod id.
    #[serde(default)]
    pub mods: BTreeMap<String, Table>,
}

/// Reads the `storage` of the world in `folder`: none if it has no file.
pub fn read(folder: &Path) -> Result<BTreeMap<String, Table>, String> {
    let path = folder.join(STORAGE_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(default()),
        Err(error) => return Err(format!("can't read {}: {error}", path.display())),
    };
    let file: StorageFile =
        json5::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    if file.format > STORAGE_FORMAT {
        return Err(format!(
            "{} is storage format {}, newer than this build's {STORAGE_FORMAT}",
            path.display(),
            file.format
        ));
    }
    Ok(file.mods)
}

/// Writes the `storage` of the world in `folder`, replacing the old file
/// whole.
pub fn write(folder: &Path, mods: &BTreeMap<String, Table>) -> Result<(), String> {
    let path = folder.join(STORAGE_FILE);
    let file = StorageFile {
        format: STORAGE_FORMAT,
        mods: mods.clone(),
    };
    let text = json5::to_string(&file).map_err(|error| format!("{}: {error}", path.display()))?;
    let text = format!("// Mods' scripts' storage; see docs/world-format.md.\n{text}\n");
    write_atomically(&path, text.as_bytes())
        .map_err(|error| format!("can't write {}: {error}", path.display()))
}

/// What the storage file holds: what was read or last written (empty
/// with no file), so it's written only when the storage differs.
#[derive(Resource, Debug, Clone, Default)]
struct LastSaved(BTreeMap<String, Table>);

/// Whether the storage couldn't be read, so it isn't saved over (it may
/// be from a newer build, and still hold what the mods kept).
#[derive(Resource, Debug, Clone, Copy)]
struct KeepSavedStorage;

fn load_storage(
    folder: Option<Res<WorldFolder>>,
    mut storage: ResMut<ScriptStorage>,
    mut last: ResMut<LastSaved>,
    mut commands: Commands,
) {
    let Some(folder) = folder else {
        return;
    };
    match read(&folder.0) {
        Ok(mods) => {
            last.0 = mods.clone();
            storage.0 = mods;
        }
        Err(error) => {
            error!("{error}; the mods' storage starts empty, and isn't saved over it");
            commands.insert_resource(KeepSavedStorage);
        }
    }
}

/// Saves the storage with the chunks, when they're all saved (an
/// autosave, or the game stopping), if it changed since it was read or
/// last written.
fn save_storage(
    // Left out in apps with no streaming, such as the hooks' tests.
    saving: Option<Res<ChunksSaving>>,
    folder: Option<Res<WorldFolder>>,
    storage: Res<ScriptStorage>,
    keep: Option<Res<KeepSavedStorage>>,
    mut last: ResMut<LastSaved>,
) {
    if !saving.is_some_and(|saving| saving.loaded) || keep.is_some() {
        return;
    }
    let Some(folder) = folder else {
        return;
    };
    if last.0 == storage.0 {
        return;
    }
    match write(&folder.0, &storage.0) {
        Ok(()) => last.0 = storage.0.clone(),
        Err(error) => error!("{error}"),
    }
}

#[cfg(test)]
mod tests;
