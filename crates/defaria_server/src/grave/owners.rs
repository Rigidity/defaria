//! Whose gravestones are where on the planet, so each player's client can
//! show them the way back to theirs (`ServerMessage::Graves`).
//!
//! - One is remembered as it's put, for the player who died, and until its
//!   block goes, whoever empties it.
//! - They're kept in the planet's `graves.json5` (see
//!   `docs/world-format.md`), as their chunks aren't loaded while nobody's
//!   near. It's saved with the chunks and players, so after a crash one is
//!   marked if and only if it's there. When a chunk loads without a
//!   gravestone the file has in it (the two disagree), it's forgotten.

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use super::GraveItems;
use crate::{
    block_entity::BlockEntity,
    server::Connection,
    streaming::{ChunksSaving, WorldSource},
};
use defaria_core::{
    content::Content,
    identity::PlayerId,
    net::ServerMessage,
    save::WorldFiles,
    world::{Chunk, ChunkCoord, ChunkMap, KeptVoxel},
};

/// The file's name, in the planet's folder.
pub const GRAVES_FILE: &str = "graves.json5";
/// The format of it this build writes.
const FORMAT: u32 = 1;

/// The planet's gravestones that hold what a player carried.
#[derive(Resource, Debug, Default)]
pub struct Graves {
    /// Whose each is, by voxel (`x`, `y`, `z`, in order, so the file and
    /// what's sent don't shuffle).
    owners: BTreeMap<[i32; 3], PlayerId>,
    /// Where they're kept; nowhere for a world in memory.
    file: Option<PathBuf>,
    /// Changed since the file was read or last written.
    unsaved: bool,
}

impl Graves {
    /// `player`'s gravestones.
    pub fn of(&self, player: PlayerId) -> Vec<IVec3> {
        (self.owners.iter())
            .filter(|&(_, &owner)| owner == player)
            .map(|(&at, _)| IVec3::from_array(at))
            .collect()
    }

    /// Whether the gravestone at `pos` is `player`'s.
    pub fn is(&self, pos: IVec3, player: PlayerId) -> bool {
        self.owners.get(&pos.to_array()) == Some(&player)
    }

    /// Remembers the gravestone at `pos` as `player`'s.
    pub fn remember(&mut self, pos: IVec3, player: PlayerId) {
        self.owners.insert(pos.to_array(), player);
        self.unsaved = true;
    }

    fn write(&self, path: &Path, files: &WorldFiles) {
        let file = GravesFile {
            format: FORMAT,
            graves: (self.owners.iter())
                .map(|(&at, owner)| GraveEntry {
                    at,
                    player: owner.to_string(),
                })
                .collect(),
        };
        files.put_json5(
            path.to_path_buf(),
            "Whose gravestones are where; see docs/world-format.md.",
            &file,
        );
    }
}

/// Forgets the gravestone at `pos`, if it's anyone's.
fn forget(graves: &mut ResMut<Graves>, pos: IVec3) {
    if graves.owners.contains_key(&pos.to_array()) {
        graves.owners.remove(&pos.to_array());
        graves.unsaved = true;
    }
}

/// Writes whose gravestones are where with the chunks they're in and the
/// players they're of, when all of those are saved, if it's changed.
pub(super) fn save_graves(
    // Left out in apps with no streaming.
    saving: Option<Res<ChunksSaving>>,
    files: Res<WorldFiles>,
    mut graves: ResMut<Graves>,
) {
    if !graves.unsaved || !saving.is_some_and(|saving| saving.loaded) {
        return;
    }
    // Whose they are is as it was.
    let graves = graves.bypass_change_detection();
    if let Some(path) = &graves.file {
        graves.write(path, &files);
    }
    graves.unsaved = false;
}

/// `graves.json5`.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GravesFile {
    format: u32,
    graves: Vec<GraveEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GraveEntry {
    /// Its voxel.
    at: [i32; 3],
    /// The id of the player who died.
    player: String,
}

fn read(path: &Path, files: &WorldFiles) -> Result<BTreeMap<[i32; 3], PlayerId>, String> {
    let said = |error: &dyn std::fmt::Display| format!("{}: {error}", path.display());
    let text = match files.read(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(said(&error)),
    };
    let file: GravesFile = json5::from_str(&text).map_err(|error| said(&error))?;
    if file.format != FORMAT {
        let format = file.format;
        return Err(said(&format!("its format is {format}, not {FORMAT}")));
    }
    (file.graves.into_iter())
        .map(|entry| match entry.player.parse() {
            Ok(player) => Ok((entry.at, player)),
            Err(_) => Err(said(&format!("\"{}\" isn't a player's id", entry.player))),
        })
        .collect()
}

/// Reads the planet's gravestones as it opens.
pub(super) fn open_graves(
    source: Option<Res<WorldSource>>,
    files: Res<WorldFiles>,
    mut graves: ResMut<Graves>,
) {
    let Some(folder) = source.and_then(|source| source.folder.clone()) else {
        return;
    };
    let path = folder.join(GRAVES_FILE);
    match read(&path, &files) {
        Ok(owners) => graves.owners = owners,
        // Not written over until someone dies.
        Err(error) => error!("{error}; players aren't shown the gravestones they had"),
    }
    graves.file = Some(path);
}

/// A gravestone's block entity went. If its block did too (its voxel is
/// still loaded, and isn't one), it's forgotten; if its chunk unloaded,
/// it isn't.
pub(super) fn forget_emptied(
    remove: On<Remove<GraveItems>>,
    block_entities: Query<&BlockEntity>,
    map: Res<ChunkMap>,
    chunks: Query<&Chunk>,
    content: Res<Content>,
    mut graves: ResMut<Graves>,
) {
    if let Ok(&BlockEntity { pos }) = block_entities.get(remove.entity)
        && let Some(state) = map.state_at(&chunks, pos)
        && !content.is_grave(state)
    {
        forget(&mut graves, pos);
    }
}

/// A chunk loaded: gravestones remembered in it that aren't there are
/// forgotten, but for one no loaded mod defines, which is kept.
pub(super) fn check_remembered(
    add: On<Add<Chunk>>,
    chunks: Query<(&Chunk, &ChunkCoord)>,
    content: Res<Content>,
    mut graves: ResMut<Graves>,
) {
    let Ok((chunk, &coord)) = chunks.get(add.entity) else {
        return;
    };
    let gone: Vec<IVec3> = (graves.owners.keys())
        .map(|&at| IVec3::from_array(at))
        .filter(|&pos| ChunkCoord::split(pos).0 == coord)
        .filter(|&pos| {
            let local = ChunkCoord::split(pos).1;
            let state = chunk.voxels().get(Chunk::index_of(local));
            !content.is_grave(state) && !chunk.kept_at(local).is_some_and(KeptVoxel::has_block)
        })
        .collect();
    for pos in gone {
        warn!("forgot the gravestone at {pos}: it isn't there");
        forget(&mut graves, pos);
    }
}

/// Tells each player where theirs are, as they come to the planet and
/// whenever that changes.
pub(super) fn send_graves(
    graves: Res<Graves>,
    mut players: Query<(Ref<PlayerId>, &mut Connection)>,
) {
    for (id, mut connection) in &mut players {
        if !graves.is_changed() && !id.is_added() {
            continue;
        }
        let theirs = graves.of(*id);
        if connection.graves.as_ref() != Some(&theirs) {
            connection.send(ServerMessage::Graves(theirs.clone()));
            connection.graves = Some(theirs);
        }
    }
}
