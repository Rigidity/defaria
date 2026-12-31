//! Saved worlds' contents: how chunks get to their world's folder and
//! back, and the player's file. Where worlds' folders are and their
//! `world.json5` are `defaria_core::save`. The file formats are in
//! `docs/world-format.md`.
//!
//! [`WorldStore`] is shared between the main thread and the tasks that load
//! chunks. It keeps every region it has touched in memory, as the saved
//! blobs of its chunks, plus chunks saved since the last flush as they are
//! (encoding is left to the flush, off the main thread). Loading a chunk
//! always sees the latest save, flushed or not. [`WorldStore::flush`]
//! encodes and writes the regions that changed, each to a temporary file
//! that then replaces the old one, so a crash mid-write leaves the old file
//! whole. A region that can't safely be read (its file is in a newer
//! format, or the disk won't give it up) is played but never written, so
//! what's in its file isn't lost. A chunk that's damaged is copied to a
//! file of its own before it's generated again, and if it can't be, its
//! region isn't written either. A store with no folder keeps everything in
//! memory instead: edits survive their chunks unloading but not the game
//! closing. Headless runs use one, so scenarios always start from the same
//! world.
//!
//! Each saved chunk's surface leaf (where the sky stops in its columns,
//! `light::surface`) is kept beside it, worked out when it's encoded, so
//! the surface tracker reads a saved chunk's ([`WorldStore::leaf`])
//! without decoding it.

pub mod chunk;
pub mod player;
pub mod region;

use std::{
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use bevy::{
    platform::collections::{HashMap, HashSet},
    prelude::*,
};

use chunk::StateNames;
use defaria_core::save::{REGIONS_DIR, SaveFailure, write_atomically};
use defaria_core::{content::Content, light::LightTable, world::Chunk};

use crate::light::surface::Leaf;

/// A chunk as the store holds it.
#[derive(Debug, Clone)]
enum Stored {
    /// Saved since the last flush, with the world's time it was simulated
    /// until; encoded by the next one.
    Chunk(Arc<Chunk>, u64),
    Blob(Arc<[u8]>),
}

#[derive(Debug, Default)]
struct Region {
    /// Whether its file (if any) has been read into `chunks`.
    read: bool,
    chunks: HashMap<u16, Stored>,
    /// The surface leaves of the chunks kept as blobs, but for those with
    /// no stop.
    leaves: HashMap<u16, Leaf>,
    /// Whether it holds saves its file doesn't have yet.
    dirty: bool,
    /// Whether its file mustn't be written: it couldn't be read, or holds
    /// something newer than this build reads, or a damaged chunk that
    /// couldn't be copied. Saves to it stay in memory.
    read_only: bool,
    /// The chunks found damaged since it was read, each copied beside the
    /// region's file.
    damaged: HashSet<u16>,
}

/// A part of the world that couldn't be read, for players to be told
/// (`warnings`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trouble {
    /// The name of its file: the region's, or the copy of a damaged chunk.
    pub file: String,
    pub outcome: Outcome,
}

/// What becomes of a part of the world that couldn't be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The region's file is left as it is, so nothing in it is saved.
    LeftAlone,
    /// The region's file was damaged and moved aside, and the region
    /// starts over.
    RegionStartsOver,
    /// One chunk was damaged and copied to a file of its own, and is
    /// generated again.
    ChunkStartsOver,
}

/// The saved chunks of one world. See the module docs.
#[derive(Debug)]
pub struct WorldStore {
    /// The `regions` folder, or `None` to keep everything in memory.
    regions_dir: Option<PathBuf>,
    pub(crate) names: StateNames,
    /// What the surface leaves are worked out with.
    table: LightTable,
    regions: Mutex<HashMap<IVec3, Arc<Mutex<Region>>>>,
    /// The regions with files: there when the store opened, or written
    /// since.
    on_disk: Mutex<HashSet<IVec3>>,
    /// What couldn't be read since these were last taken.
    troubles: Mutex<Vec<Trouble>>,
    /// What the last flush couldn't write, if there was anything.
    failure: Mutex<Option<SaveFailure>>,
}

impl WorldStore {
    /// A store for the world in `folder`, or in memory for `None`.
    pub fn new(folder: Option<&Path>, content: &Content) -> Self {
        let regions_dir = folder.map(|folder| folder.join(REGIONS_DIR));
        let on_disk = (regions_dir.as_deref())
            .and_then(|dir| std::fs::read_dir(dir).ok())
            .into_iter()
            .flatten()
            .filter_map(|entry| region::parse_file_name(entry.ok()?.file_name().to_str()?))
            .collect();
        Self {
            regions_dir,
            names: StateNames::new(content),
            table: LightTable::new(content),
            regions: default(),
            on_disk: Mutex::new(on_disk),
            troubles: default(),
            failure: default(),
        }
    }

    /// The parts of the world found since this was last called that
    /// couldn't be read.
    pub fn take_troubles(&self) -> Vec<Trouble> {
        std::mem::take(&mut self.troubles.lock().unwrap())
    }

    fn trouble(&self, file: String, outcome: Outcome) {
        let mut troubles = self.troubles.lock().unwrap();
        troubles.push(Trouble { file, outcome });
    }

    /// Copies the chunk at `coord`, whose saved form `blob` can't be read,
    /// to a file of its own beside its region's, before the chunk that's
    /// generated in its place is saved over it: once, unless a copy of it
    /// is there from before. If it can't be, its region isn't saved, so it
    /// isn't lost.
    fn keep_damaged(&self, coord: IVec3, blob: &[u8], error: &str) {
        let Some(dir) = &self.regions_dir else {
            return;
        };
        let (region_coord, index) = region::split(coord);
        let region = self.region(region_coord);
        // Held while it's written, as two threads may load it at once.
        let mut region = region.lock().unwrap();
        if !region.damaged.insert(index) {
            return;
        }
        let file = format!("c.{}.{}.{}", coord.x, coord.y, coord.z);
        let path = dir.join(&file);
        let same = |copy: &Path| std::fs::read(copy).is_ok_and(|copy| copy == blob);
        let copy = broken_names(&path)
            .find(|copy| !copy.exists() || same(copy))
            .expect("there are names without end");
        let kept = copy.exists() || {
            let written = write_atomically(&copy, blob);
            if let Err(error) = &written {
                error!("can't write {}: {error}", copy.display());
            }
            written.is_ok()
        };
        if kept {
            error!(
                "chunk {coord} is damaged ({error}); kept a copy as {}, and it will be \
                 generated again",
                copy.display()
            );
            let name = copy.file_name().unwrap_or_default().to_string_lossy();
            self.trouble(name.into_owned(), Outcome::ChunkStartsOver);
        } else {
            error!(
                "chunk {coord} is damaged ({error}) and can't be copied, so its part of the \
                 world won't be saved"
            );
            region.read_only = true;
            self.trouble(region::file_name(region_coord), Outcome::LeftAlone);
        }
    }

    /// The heights (region coordinates) of the regions saved in the
    /// column of regions at `column` (`x` and `z`), on disk or since the
    /// store opened, highest first.
    pub fn saved_regions_in(&self, column: IVec2) -> Vec<i32> {
        let held = self.regions.lock().unwrap();
        let on_disk = self.on_disk.lock().unwrap();
        let mut ys: Vec<i32> = (on_disk.iter())
            .chain(held.keys())
            .filter(|region| region.xz() == column)
            .map(|region| region.y)
            .collect();
        ys.sort_unstable_by_key(|&y| std::cmp::Reverse(y));
        ys.dedup();
        ys
    }

    /// The surface leaf of the saved chunk at `coord`, or `None` if it's
    /// never been saved (or its region can't be read).
    pub fn leaf(&self, coord: IVec3) -> Option<Leaf> {
        let (region, index) = region::split(coord);
        if !self.on_disk.lock().unwrap().contains(&region)
            && !self.regions.lock().unwrap().contains_key(&region)
        {
            // Nothing saved there: don't hold an empty region for it.
            return None;
        }
        let region = self.region(region);
        let region = region.lock().unwrap();
        match region.chunks.get(&index)? {
            Stored::Chunk(chunk, _) => Some(Leaf::of(chunk, &self.table)),
            Stored::Blob(_) => Some(region.leaves.get(&index).cloned().unwrap_or(Leaf::EMPTY)),
        }
    }

    /// A loaded region can be playable but impossible to save, for example
    /// when it was written by a newer version of the game.
    pub(crate) fn read_only(&self, coord: IVec3) -> bool {
        self.region(coord).lock().unwrap().read_only
    }

    /// The region with the given coordinate, read from disk the first time.
    fn region(&self, coord: IVec3) -> Arc<Mutex<Region>> {
        let region = self
            .regions
            .lock()
            .unwrap()
            .entry(coord)
            .or_default()
            .clone();
        {
            let mut guard = region.lock().unwrap();
            if !guard.read {
                guard.read = true;
                (guard.chunks, guard.leaves, guard.read_only) = self.read_region(coord);
            }
        }
        region
    }

    /// Reads a region's file: its chunks and their leaves, and whether the
    /// file mustn't be written.
    fn read_region(&self, coord: IVec3) -> (HashMap<u16, Stored>, HashMap<u16, Leaf>, bool) {
        let Some(dir) = &self.regions_dir else {
            return default();
        };
        let path = dir.join(region::file_name(coord));
        let data = match std::fs::read(&path) {
            Ok(data) => data,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return default(),
            Err(error) => {
                // The game may just not be allowed to read it now: leave it
                // alone, and don't write over it.
                error!(
                    "can't read {} ({error}); this part of the world won't be saved",
                    path.display()
                );
                self.trouble(region::file_name(coord), Outcome::LeftAlone);
                return (default(), default(), true);
            }
        };
        if region::is_newer(&data) {
            error!(
                "{} was saved by a newer version of the game; this part of the world \
                 won't be saved, so it isn't lost",
                path.display()
            );
            self.trouble(region::file_name(coord), Outcome::LeftAlone);
            return (default(), default(), true);
        }
        match region::decode(&data) {
            Ok((chunks, leaves)) => {
                // Checked here, not as each chunk loads, so it holds every
                // time the region is read.
                let newer = chunks.values().any(|blob| chunk::is_newer(blob));
                if newer {
                    error!(
                        "{} holds chunks saved by a newer version of the game; this part \
                         of the world won't be saved, so they aren't lost",
                        path.display()
                    );
                    self.trouble(region::file_name(coord), Outcome::LeftAlone);
                }
                let chunks = chunks
                    .into_iter()
                    .map(|(index, blob)| (index, Stored::Blob(blob.into())))
                    .collect();
                (chunks, leaves, newer)
            }
            Err(error) => {
                // Keep the broken file for whoever wants to rescue it,
                // without replacing one kept before.
                let backup = broken_names(&path)
                    .find(|name| !name.exists())
                    .expect("there are names without end");
                error!(
                    "{} is damaged ({error}); moved it to {} and starting the region over",
                    path.display(),
                    backup.display()
                );
                if let Err(error) = std::fs::rename(&path, &backup) {
                    error!("can't move it, so this part of the world won't be saved: {error}");
                    self.trouble(region::file_name(coord), Outcome::LeftAlone);
                    return (default(), default(), true);
                }
                self.trouble(region::file_name(coord), Outcome::RegionStartsOver);
                default()
            }
        }
    }

    /// The saved chunk and the world's time it was simulated until (when
    /// it was saved), or `None` if it's never been saved (or its save
    /// can't be read, which is logged).
    pub fn load(&self, coord: IVec3) -> Option<(Chunk, u64)> {
        let (region, index) = region::split(coord);
        let region = self.region(region);
        let stored = region.lock().unwrap().chunks.get(&index)?.clone();
        match stored {
            Stored::Chunk(chunk, ticks) => Some(((*chunk).clone(), ticks)),
            Stored::Blob(blob) => match chunk::decode(&blob, &self.names) {
                Ok(chunk) => Some(chunk),
                // Its region is read-only (see `read_region`).
                Err(_) if chunk::is_newer(&blob) => None,
                Err(error) => {
                    self.keep_damaged(coord, &blob, &error);
                    None
                }
            },
        }
    }

    /// [`Self::load`]'s chunk, without reading or holding a region
    /// nothing's been saved in: for looking over far more of the world
    /// than is ever loaded (distant land), most of it never saved.
    pub fn load_if_saved(&self, coord: IVec3) -> Option<Chunk> {
        let (region, _) = region::split(coord);
        if !self.on_disk.lock().unwrap().contains(&region)
            && !self.regions.lock().unwrap().contains_key(&region)
        {
            return None;
        }
        self.load(coord).map(|(chunk, _)| chunk)
    }

    /// Saves a chunk, simulated until `ticks` of the world's time (now).
    /// It's written out by the next [`WorldStore::flush`].
    pub fn save(&self, coord: IVec3, chunk: Chunk, ticks: u64) {
        let (region, index) = region::split(coord);
        let region = self.region(region);
        let mut region = region.lock().unwrap();
        region
            .chunks
            .insert(index, Stored::Chunk(Arc::new(chunk), ticks));
        region.leaves.remove(&index);
        region.dirty = true;
    }

    /// Encodes every chunk saved since the last flush and writes each
    /// region that changed. Returns how many regions it wrote. A region
    /// that can't be written is logged and tried again next time.
    pub fn flush(&self) -> usize {
        let regions: Vec<(IVec3, Arc<Mutex<Region>>)> = self
            .regions
            .lock()
            .unwrap()
            .iter()
            .map(|(coord, region)| (*coord, region.clone()))
            .collect();
        let mut written = 0;
        let mut failure = None;
        for (coord, region) in regions {
            match self.flush_region(coord, &region, || {}) {
                Ok(wrote) => written += usize::from(wrote),
                Err((path, error)) => SaveFailure::add(&mut failure, &path, &error),
            }
        }
        *self.failure.lock().unwrap() = failure;
        written
    }

    /// What the last [`Self::flush`] couldn't write, if there was anything:
    /// it's kept for the next.
    pub fn failure(&self) -> Option<SaveFailure> {
        self.failure.lock().unwrap().clone()
    }

    /// Flushes one region; whether it wrote it, or the file it couldn't
    /// write and why. `while_encoding` runs while
    /// the region's chunks are being encoded, with its lock free (for
    /// tests, which save into it then).
    fn flush_region(
        &self,
        coord: IVec3,
        region: &Mutex<Region>,
        while_encoding: impl FnOnce(),
    ) -> Result<bool, (PathBuf, io::Error)> {
        let unencoded: Vec<(u16, Arc<Chunk>, u64)> = {
            let mut region = region.lock().unwrap();
            if !region.dirty || region.read_only {
                return Ok(false);
            }
            region.dirty = false;
            region
                .chunks
                .iter()
                .filter_map(|(&index, stored)| match stored {
                    Stored::Chunk(chunk, ticks) => Some((index, chunk.clone(), *ticks)),
                    Stored::Blob(_) => None,
                })
                .collect()
        };
        // Encode without the lock, so saving and loading chunks in this
        // region (on the main thread, and loading tasks) don't wait.
        let encoded: Vec<(u16, Arc<Chunk>, Arc<[u8]>, Leaf)> = unencoded
            .into_iter()
            .map(|(index, chunk, ticks)| {
                let blob = chunk::encode(&chunk, ticks, &self.names).into();
                let leaf = Leaf::of(&chunk, &self.table);
                (index, chunk, blob, leaf)
            })
            .collect();
        while_encoding();
        let (path, blobs, leaves) = {
            let mut region = region.lock().unwrap();
            let region = &mut *region;
            if region.read_only {
                // Since this began, by a damaged chunk that can't be copied.
                region.dirty = true;
                return Ok(false);
            }
            for (index, chunk, blob, leaf) in encoded {
                // Unless it was saved again while this was encoding.
                if let Some(Stored::Chunk(current, _)) = region.chunks.get(&index)
                    && Arc::ptr_eq(current, &chunk)
                {
                    region.chunks.insert(index, Stored::Blob(blob));
                    region.leaves.insert(index, leaf);
                }
            }
            // What was saved meanwhile (rarely anything) is encoded here;
            // the region is dirty again, so it's written again too.
            for (&index, stored) in region.chunks.iter_mut() {
                if let Stored::Chunk(chunk, ticks) = stored {
                    region.leaves.insert(index, Leaf::of(chunk, &self.table));
                    *stored = Stored::Blob(chunk::encode(chunk, *ticks, &self.names).into());
                }
            }
            region.leaves.retain(|_, leaf| !leaf.is_empty());
            let Some(dir) = &self.regions_dir else {
                return Ok(false);
            };
            let blobs: HashMap<u16, Arc<[u8]>> = region
                .chunks
                .iter()
                .map(|(&index, stored)| match stored {
                    Stored::Blob(blob) => (index, blob.clone()),
                    Stored::Chunk(..) => unreachable!("encoded above"),
                })
                .collect();
            (
                dir.join(region::file_name(coord)),
                blobs,
                region.leaves.clone(),
            )
        };
        // Write without holding the lock, so loads from this region don't
        // wait on the disk.
        let result = std::fs::create_dir_all(path.parent().unwrap())
            .and_then(|()| write_atomically(&path, &region::encode(&blobs, &leaves)));
        match result {
            Ok(()) => {
                self.on_disk.lock().unwrap().insert(coord);
                Ok(true)
            }
            Err(error) => {
                region.lock().unwrap().dirty = true;
                Err((path, error))
            }
        }
    }

    /// Forgets the regions `in_use` says nothing needs and that have no
    /// unwritten saves; they're read from disk again when they're next
    /// needed. A store kept in memory forgets nothing.
    pub fn evict(&self, in_use: impl Fn(IVec3) -> bool) {
        if self.regions_dir.is_none() {
            return;
        }
        self.regions.lock().unwrap().retain(|&coord, region| {
            in_use(coord) || region.try_lock().map_or(true, |region| region.dirty)
        });
    }

    /// How many regions are held in memory.
    #[cfg(any(test, feature = "test-support"))]
    pub fn regions_held(&self) -> usize {
        self.regions.lock().unwrap().len()
    }
}

/// The names a damaged file at `path` is kept under, in the order they're
/// tried: `.broken` after its own, then `.broken.1` and on.
fn broken_names(path: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    (0..).map(move |n| {
        let mut name = path.as_os_str().to_owned();
        name.push(".broken");
        if n > 0 {
            name.push(format!(".{n}"));
        }
        name.into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::{block, fixture, sand};
    use defaria_core::testing::temp_folder;

    fn chunk_with(state: defaria_core::content::BlockState) -> Chunk {
        let mut chunk = Chunk::default();
        chunk.set(1, 2, 3, state);
        chunk
    }

    /// Looking for a chunk where nothing was ever saved holds no region
    /// for it; a saved one is found, flushed to disk or not.
    #[test]
    fn load_if_saved_holds_no_region_for_nothing() {
        let folder = temp_folder("load-if-saved");
        let store = WorldStore::new(Some(&folder), fixture());
        assert!(store.load_if_saved(IVec3::new(40, 0, -40)).is_none());
        assert_eq!(store.regions_held(), 0);
        let coord = IVec3::new(1, 2, 3);
        store.save(coord, chunk_with(block("stone")), 0);
        assert_eq!(store.load_if_saved(coord), Some(chunk_with(block("stone"))));
        store.flush();
        let reopened = WorldStore::new(Some(&folder), fixture());
        assert_eq!(
            reopened.load_if_saved(coord),
            Some(chunk_with(block("stone")))
        );
        assert!(
            reopened
                .load_if_saved(coord + IVec3::new(64, 0, 0))
                .is_none()
        );
        assert_eq!(reopened.regions_held(), 1);
    }

    #[test]
    fn saves_survive_a_flush_and_a_new_store() {
        let folder = temp_folder("survive");
        let store = WorldStore::new(Some(&folder), fixture());
        let (a, b) = (IVec3::new(3, 2, -4), IVec3::new(40, -9, 7));
        assert_eq!(store.load(a).map(|(chunk, _)| chunk), None);
        store.save(a, chunk_with(block("lamp")), 0);
        store.save(b, chunk_with(sand()), 0);
        // Unflushed saves are already visible to loads.
        assert_eq!(
            store.load(a).map(|(chunk, _)| chunk),
            Some(chunk_with(block("lamp")))
        );
        assert_eq!(store.flush(), 2);
        assert_eq!(store.flush(), 0, "nothing new to write");
        assert!(folder.join("regions/r.0.0.-1.dfr").exists());
        assert!(folder.join("regions/r.2.-1.0.dfr").exists());

        let reopened = WorldStore::new(Some(&folder), fixture());
        assert_eq!(
            reopened.load(a).map(|(chunk, _)| chunk),
            Some(chunk_with(block("lamp")))
        );
        assert_eq!(
            reopened.load(b).map(|(chunk, _)| chunk),
            Some(chunk_with(sand()))
        );
        assert_eq!(
            reopened.load(IVec3::new(3, 3, -4)).map(|(chunk, _)| chunk),
            None
        );

        // Saving into a region on disk keeps its other chunks.
        reopened.save(IVec3::new(4, 2, -4), chunk_with(block("soil")), 0);
        reopened.flush();
        let third = WorldStore::new(Some(&folder), fixture());
        assert_eq!(
            third.load(a).map(|(chunk, _)| chunk),
            Some(chunk_with(block("lamp")))
        );
        assert_eq!(
            third.load(IVec3::new(4, 2, -4)).map(|(chunk, _)| chunk),
            Some(chunk_with(block("soil")))
        );
    }

    /// A chunk keeps the world's time it was saved at, in memory and on
    /// disk.
    #[test]
    fn chunks_keep_the_time_they_were_saved_at() {
        let folder = temp_folder("chunk-ticks");
        let store = WorldStore::new(Some(&folder), fixture());
        let a = IVec3::new(1, -2, 3);
        store.save(a, chunk_with(sand()), 1_234_567);
        assert_eq!(store.load(a).map(|(_, ticks)| ticks), Some(1_234_567));
        store.flush();
        let reopened = WorldStore::new(Some(&folder), fixture());
        assert_eq!(reopened.load(a), Some((chunk_with(sand()), 1_234_567)));
    }

    #[test]
    fn regions_nothing_needs_are_forgotten_once_written() {
        let folder = temp_folder("evict");
        let store = WorldStore::new(Some(&folder), fixture());
        store.save(IVec3::ZERO, chunk_with(block("lamp")), 0);
        store.evict(|_| false);
        assert_eq!(store.regions_held(), 1, "not written yet");
        store.flush();
        store.evict(|region| region == IVec3::ZERO);
        assert_eq!(store.regions_held(), 1, "still in use");
        store.evict(|_| false);
        assert_eq!(store.regions_held(), 0);
        assert_eq!(
            store.load(IVec3::ZERO).map(|(chunk, _)| chunk),
            Some(chunk_with(block("lamp")))
        );
    }

    #[test]
    fn a_store_in_memory_keeps_its_saves() {
        let store = WorldStore::new(None, fixture());
        store.save(IVec3::ONE, chunk_with(block("lamp")), 0);
        store.flush();
        store.evict(|_| false);
        assert_eq!(
            store.load(IVec3::ONE).map(|(chunk, _)| chunk),
            Some(chunk_with(block("lamp")))
        );
    }

    #[test]
    fn a_damaged_region_is_set_aside() {
        let folder = temp_folder("damaged");
        std::fs::create_dir_all(folder.join("regions")).unwrap();
        let path = folder.join("regions/r.0.0.0.dfr");
        std::fs::write(&path, b"garbage").unwrap();
        let store = WorldStore::new(Some(&folder), fixture());
        assert_eq!(store.load(IVec3::ZERO).map(|(chunk, _)| chunk), None);
        assert!(folder.join("regions/r.0.0.0.dfr.broken").exists());
        let trouble = Trouble {
            file: "r.0.0.0.dfr".into(),
            outcome: Outcome::RegionStartsOver,
        };
        assert_eq!(store.take_troubles(), [trouble]);
        assert_eq!(store.take_troubles(), [], "told once");
        // Damaged again: the first backup is kept.
        std::fs::write(&path, b"more garbage").unwrap();
        let store = WorldStore::new(Some(&folder), fixture());
        assert_eq!(store.load(IVec3::ZERO).map(|(chunk, _)| chunk), None);
        let first = std::fs::read(folder.join("regions/r.0.0.0.dfr.broken")).unwrap();
        let second = std::fs::read(folder.join("regions/r.0.0.0.dfr.broken.1")).unwrap();
        assert_eq!(
            (first.as_slice(), second.as_slice()),
            (&b"garbage"[..], &b"more garbage"[..])
        );
    }

    /// The world in `folder` with a chunk at `coord` whose saved form can't
    /// be read (`blob`), beside one that can.
    fn with_a_damaged_chunk(folder: &Path, coord: IVec3, blob: &[u8]) {
        let store = WorldStore::new(Some(folder), fixture());
        store.save(coord, chunk_with(sand()), 0);
        store.save(coord + IVec3::X, chunk_with(block("lamp")), 0);
        store.flush();
        let (region, index) = region::split(coord);
        let path = folder.join(REGIONS_DIR).join(region::file_name(region));
        let (chunks, leaves) = region::decode(&std::fs::read(&path).unwrap()).unwrap();
        let mut chunks: HashMap<u16, Arc<[u8]>> = (chunks.into_iter())
            .map(|(index, chunk)| (index, chunk.into()))
            .collect();
        chunks.insert(index, blob.into());
        std::fs::write(&path, region::encode(&chunks, &leaves)).unwrap();
    }

    /// A chunk that can't be read is copied to a file of its own, once,
    /// before what's generated in its place is saved over it.
    #[test]
    fn a_damaged_chunk_is_copied_before_its_replaced() {
        let folder = temp_folder("damaged-chunk");
        let coord = IVec3::new(-3, 2, 5);
        let copy = |name: &str| std::fs::read(folder.join(REGIONS_DIR).join(name));
        let damaged = [chunk::CHUNK_FORMAT, 1, 2, 3];
        with_a_damaged_chunk(&folder, coord, &damaged);
        // Read again by another session, before anything's saved there.
        for _ in 0..2 {
            let store = WorldStore::new(Some(&folder), fixture());
            assert!(store.load(coord).is_none());
            assert!(store.load_if_saved(coord).is_none());
            let trouble = Trouble {
                file: "c.-3.2.5.broken".into(),
                outcome: Outcome::ChunkStartsOver,
            };
            assert_eq!(store.take_troubles(), [trouble], "told once");
            assert_eq!(copy("c.-3.2.5.broken").unwrap(), damaged);
            assert!(copy("c.-3.2.5.broken.1").is_err());
        }
        let store = WorldStore::new(Some(&folder), fixture());
        store.load(coord);
        store.save(coord, chunk_with(block("stone")), 0);
        assert_eq!(store.flush(), 1);
        let load = |coord| {
            let store = WorldStore::new(Some(&folder), fixture());
            store.load(coord).map(|(chunk, _)| chunk)
        };
        assert_eq!(load(coord), Some(chunk_with(block("stone"))));
        assert_eq!(load(coord + IVec3::X), Some(chunk_with(block("lamp"))));
        assert_eq!(copy("c.-3.2.5.broken").unwrap(), damaged);
        // Damaged otherwise later: the first copy stays.
        with_a_damaged_chunk(&folder, coord, &[chunk::CHUNK_FORMAT, 9]);
        assert_eq!(load(coord), None);
        assert_eq!(copy("c.-3.2.5.broken").unwrap(), damaged);
        assert_eq!(copy("c.-3.2.5.broken.1").unwrap(), [chunk::CHUNK_FORMAT, 9]);
    }

    /// With no way to copy it, its region isn't saved.
    #[test]
    fn a_damaged_chunk_that_cant_be_copied_is_left() {
        let folder = temp_folder("damaged-chunk-left");
        let coord = IVec3::new(1, 2, 3);
        let damaged = [chunk::CHUNK_FORMAT, 1, 2, 3];
        with_a_damaged_chunk(&folder, coord, &damaged);
        // A folder where the copy is written first.
        std::fs::create_dir(folder.join(REGIONS_DIR).join("c.1.2.3.broken.tmp")).unwrap();
        let store = WorldStore::new(Some(&folder), fixture());
        assert!(store.load(coord).is_none());
        let troubles = store.take_troubles();
        assert_eq!(troubles.len(), 1);
        assert_eq!(troubles[0].outcome, Outcome::LeftAlone);
        let path = folder.join(REGIONS_DIR).join("r.0.0.0.dfr");
        let before = std::fs::read(&path).unwrap();
        store.save(coord, chunk_with(block("stone")), 0);
        assert_eq!(store.flush(), 0);
        assert_eq!(std::fs::read(&path).unwrap(), before);

        // Found while the region is being written.
        let store = WorldStore::new(Some(&folder), fixture());
        store.save(coord + IVec3::Y, chunk_with(sand()), 0);
        let region = store.region(IVec3::ZERO);
        let flushed = store.flush_region(IVec3::ZERO, &region, || {
            assert!(store.load(coord).is_none());
        });
        assert!(!flushed.unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        store.evict(|_| false);
        let kept = store.load(coord + IVec3::Y).map(|(chunk, _)| chunk);
        assert_eq!(kept, Some(chunk_with(sand())), "in memory");
    }

    /// A region that can't be written keeps its saves, says why, and is
    /// written by the next flush that can.
    #[test]
    fn a_region_that_cant_be_written_is_tried_again() {
        let folder = temp_folder("region-unwritten");
        // A folder where it's written first.
        let blocked = folder.join(REGIONS_DIR).join("r.0.0.0.dfr.tmp");
        std::fs::create_dir_all(&blocked).unwrap();
        let store = WorldStore::new(Some(&folder), fixture());
        store.save(IVec3::ONE, chunk_with(sand()), 0);
        assert_eq!(store.flush(), 0);
        assert_eq!(store.failure().unwrap().file, "r.0.0.0.dfr");
        store.evict(|_| false);
        std::fs::remove_dir(&blocked).unwrap();
        assert_eq!(store.flush(), 1);
        assert_eq!(store.failure(), None);
        let reopened = WorldStore::new(Some(&folder), fixture());
        let chunk = reopened.load(IVec3::ONE).map(|(chunk, _)| chunk);
        assert_eq!(chunk, Some(chunk_with(sand())));
    }

    /// A chunk saved again while a flush is encoding keeps its newer copy,
    /// in memory and on disk.
    #[test]
    fn saving_during_a_flush_keeps_the_newer_save() {
        let folder = temp_folder("during-flush");
        let store = WorldStore::new(Some(&folder), fixture());
        let coord = IVec3::new(1, 2, 3);
        store.save(coord, chunk_with(sand()), 0);
        let (region_coord, _) = region::split(coord);
        let region = store.region(region_coord);
        let flushed = store.flush_region(region_coord, &region, || {
            store.save(coord, chunk_with(block("lamp")), 0);
        });
        assert!(flushed.unwrap());
        assert_eq!(
            store.load(coord).map(|(chunk, _)| chunk),
            Some(chunk_with(block("lamp")))
        );
        store.flush();
        let reopened = WorldStore::new(Some(&folder), fixture());
        assert_eq!(
            reopened.load(coord).map(|(chunk, _)| chunk),
            Some(chunk_with(block("lamp")))
        );
    }

    /// A saved chunk's surface leaf is there before it's written, after
    /// (from the region file, in a store opened again), and after its
    /// region is forgotten; a chunk never saved has none, and asking holds
    /// no region for it. Regions written count as saved in their column.
    #[test]
    fn saved_chunks_leaves_are_read_without_decoding() {
        let folder = temp_folder("leaves");
        let store = WorldStore::new(Some(&folder), fixture());
        let (a, b) = (IVec3::new(0, 1, 0), IVec3::new(0, 40, 0));
        let leaf = Leaf::of(&chunk_with(block("stone")), &store.table);
        assert_eq!(leaf.get(1, 3), 3);
        store.save(a, chunk_with(block("stone")), 0);
        store.save(b, Chunk::filled(block("glass")), 0);
        assert_eq!(store.leaf(a), Some(leaf.clone()));
        assert_eq!(store.leaf(IVec3::new(5, 5, 5)), None);
        store.flush();
        store.evict(|_| false);
        assert_eq!(store.leaf(a), Some(leaf.clone()));
        assert_eq!(store.leaf(b), Some(Leaf::EMPTY));
        assert_eq!(store.saved_regions_in(IVec2::ZERO), [2, 0]);
        let store = WorldStore::new(Some(&folder), fixture());
        assert_eq!(store.saved_regions_in(IVec2::ZERO), [2, 0]);
        assert_eq!(store.leaf(a), Some(leaf));
        assert_eq!(store.leaf(IVec3::new(0, 100, 0)), None);
        assert_eq!(store.regions_held(), 1);
        assert!(store.saved_regions_in(IVec2::ONE).is_empty());
    }

    /// A region saved by a newer version of the game is left alone: it's
    /// played without its saves and never written over.
    #[test]
    fn regions_from_a_newer_version_are_never_written() {
        let folder = temp_folder("newer");
        let store = WorldStore::new(Some(&folder), fixture());
        store.save(IVec3::ZERO, chunk_with(block("lamp")), 0);
        store.flush();
        let path = folder.join("regions/r.0.0.0.dfr");
        let mut newer = std::fs::read(&path).unwrap();
        newer[4] = region::REGION_FORMAT as u8 + 1;
        std::fs::write(&path, &newer).unwrap();

        let store = WorldStore::new(Some(&folder), fixture());
        assert_eq!(store.load(IVec3::ZERO).map(|(chunk, _)| chunk), None);
        store.save(IVec3::ZERO, chunk_with(sand()), 0);
        assert_eq!(
            store.load(IVec3::ZERO).map(|(chunk, _)| chunk),
            Some(chunk_with(sand()))
        );
        assert_eq!(store.flush(), 0);
        assert!(
            matches!(&store.take_troubles()[..], [region] if region.outcome == Outcome::LeftAlone)
        );
        assert_eq!(std::fs::read(&path).unwrap(), newer);
        assert!(!folder.join("regions/r.0.0.0.dfr.broken").exists());
        // Saves to it stay in memory: it isn't forgotten while they're there.
        store.evict(|_| false);
        assert_eq!(store.regions_held(), 1);
        assert_eq!(
            store.load(IVec3::ZERO).map(|(chunk, _)| chunk),
            Some(chunk_with(sand()))
        );
    }

    /// A region file the game isn't allowed to read is left alone too.
    #[cfg(unix)]
    #[test]
    fn unreadable_regions_are_never_written() {
        use std::os::unix::fs::PermissionsExt;
        let folder = temp_folder("unreadable");
        let store = WorldStore::new(Some(&folder), fixture());
        store.save(IVec3::ZERO, chunk_with(block("lamp")), 0);
        store.flush();
        let path = folder.join("regions/r.0.0.0.dfr");
        let before = std::fs::read(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o200)).unwrap();
        if std::fs::read(&path).is_ok() {
            return; // Running as root: nothing is unreadable.
        }

        let store = WorldStore::new(Some(&folder), fixture());
        assert_eq!(store.load(IVec3::ZERO).map(|(chunk, _)| chunk), None);
        assert!(
            matches!(&store.take_troubles()[..], [region] if region.outcome == Outcome::LeftAlone)
        );
        store.save(IVec3::ZERO, chunk_with(sand()), 0);
        assert_eq!(store.flush(), 0);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    /// The same for a single chunk saved in a newer format.
    #[test]
    fn chunks_from_a_newer_version_keep_their_region_from_being_written() {
        let folder = temp_folder("newer-chunk");
        let store = WorldStore::new(Some(&folder), fixture());
        let (a, b) = (IVec3::ZERO, IVec3::X);
        store.save(a, chunk_with(block("lamp")), 0);
        store.save(b, chunk_with(block("lamp")), 0);
        store.flush();
        let path = folder.join("regions/r.0.0.0.dfr");
        let (mut chunks, leaves) = region::decode(&std::fs::read(&path).unwrap()).unwrap();
        chunks.get_mut(&0).unwrap()[0] = chunk::CHUNK_FORMAT + 1;
        let newer = region::encode(&chunks, &leaves);
        std::fs::write(&path, &newer).unwrap();

        let store = WorldStore::new(Some(&folder), fixture());
        assert_eq!(
            store.load(b).map(|(chunk, _)| chunk),
            Some(chunk_with(block("lamp")))
        );
        assert_eq!(store.load(a).map(|(chunk, _)| chunk), None);
        assert!(
            matches!(&store.take_troubles()[..], [region] if region.outcome == Outcome::LeftAlone)
        );
        store.save(a, chunk_with(sand()), 0);
        assert_eq!(store.flush(), 0);
        assert_eq!(std::fs::read(&path).unwrap(), newer);

        // Forgotten before anything's saved to it, and read again: still
        // read-only.
        let store = WorldStore::new(Some(&folder), fixture());
        assert_eq!(store.load(a).map(|(chunk, _)| chunk), None);
        store.evict(|_| false);
        assert_eq!(store.regions_held(), 0);
        store.save(a, chunk_with(sand()), 0);
        assert_eq!(store.flush(), 0);
        assert_eq!(std::fs::read(&path).unwrap(), newer);
    }
}
