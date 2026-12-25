//! The map of the planet the player's on: its tiles, those near the player
//! or on screen in memory, loaded from their files as they're wanted and
//! written back in the background.
//!
//! Tiles are the client's own, in a folder per planet ([`maps_folder`]),
//! or kept only in memory where there's no folder to keep them in.

use std::{
    io,
    path::{Path, PathBuf},
};

use bevy::{
    platform::collections::{HashMap, HashSet},
    prelude::*,
    tasks::{IoTaskPool, Task, block_on, futures::check_ready},
};
use defaria_core::save::write_replacing;

use super::tile::{MapTile, TILE_SIZE, TileError, Top};

/// Tiles in memory past which those not wanted lately are dropped (each
/// takes about 80 KB).
const MOST_TILES: usize = 256;
/// How long a tile not wanted stays in memory at least, in seconds.
const KEPT_SECONDS: f32 = 10.0;
/// How often what's changed is written, in seconds.
const SAVE_SECONDS: f32 = 30.0;

/// The map of the planet the player's on. What's changed of it is written
/// when it's dropped, if it hasn't been.
#[derive(Resource, Default)]
pub struct WorldMap {
    /// Where its tiles are kept, if they are.
    folder: Option<PathBuf>,
    tiles: HashMap<IVec2, Kept>,
    /// Tiles being read, which were wanted.
    loading: HashMap<IVec2, Task<Loaded>>,
    /// The last map being written, and then this one's folder being looked
    /// through, which may be the same: until that's done, any tile may be
    /// in it.
    opening: Option<Task<HashSet<IVec2>>>,
    /// The tiles with a file.
    on_disk: HashSet<IVec2>,
    /// Tiles whose files this build must leave alone (a newer build's).
    left_alone: HashSet<IVec2>,
    /// The tiles being written, by the version written.
    saving: Option<Task<Vec<Saved>>>,
    /// Whether saving has failed since it last worked, which is said once.
    failing: bool,
    /// The last version given to a tile.
    versions: u32,
    clock: f32,
    since_save: f32,
}

/// A tile in memory.
struct Kept {
    tile: MapTile,
    /// A number it's given as it's read and each time it changes, never
    /// given twice, for whatever is drawn from it.
    version: u32,
    /// The version its file has.
    saved: u32,
    /// When it was last wanted, by [`WorldMap::clock`].
    wanted: f32,
}

type Loaded = Result<MapTile, LoadError>;

enum LoadError {
    Io(io::Error),
    Tile(TileError),
}

struct Saved {
    coord: IVec2,
    version: u32,
    result: io::Result<()>,
}

/// The name of tile `coord`'s file.
pub fn file_name(coord: IVec2) -> String {
    format!("t.{}.{}.dfm", coord.x, coord.y)
}

/// The tile a file named by [`file_name`] holds.
pub fn parse_file_name(name: &str) -> Option<IVec2> {
    let (x, z) = (name.strip_prefix("t.")?.strip_suffix(".dfm")?).split_once('.')?;
    Some(IVec2::new(x.parse().ok()?, z.parse().ok()?))
}

fn read(path: &Path) -> Loaded {
    let bytes = std::fs::read(path).map_err(LoadError::Io)?;
    MapTile::decode(&bytes).map_err(LoadError::Tile)
}

fn write(folder: &Path, tiles: Vec<(IVec2, u32, MapTile)>) -> Vec<Saved> {
    let made = std::fs::create_dir_all(folder);
    (tiles.into_iter())
        .map(|(coord, version, tile)| Saved {
            coord,
            version,
            result: match &made {
                Ok(()) => write_replacing(&folder.join(file_name(coord)), &tile.encode()),
                Err(error) => Err(io::Error::new(error.kind(), error.to_string())),
            },
        })
        .collect()
}

/// The tiles with a file in `folder`: none if it isn't there yet.
fn listed(folder: Option<&Path>) -> HashSet<IVec2> {
    folder
        .and_then(|folder| std::fs::read_dir(folder).ok())
        .into_iter()
        .flatten()
        .filter_map(|entry| parse_file_name(entry.ok()?.file_name().to_str()?))
        .collect()
}

/// Says which tiles couldn't be written, of a map that's been left.
fn warn_of_unsaved(saved: Vec<Saved>) {
    for Saved { coord, result, .. } in saved {
        if let Err(error) = result {
            warn!("can't save part of the map, tile {coord}: {error}");
        }
    }
}

impl WorldMap {
    /// The map kept in `folder`, or only in memory.
    pub fn open(folder: Option<PathBuf>) -> Self {
        let mut map = Self::default();
        map.on_disk = listed(folder.as_deref());
        map.folder = folder;
        map
    }

    /// Goes on to the map kept in `folder`, writing what's changed of this
    /// one in the background first.
    pub fn go_to(&mut self, folder: Option<PathBuf>) {
        let mut last = std::mem::take(self);
        let unsaved = last.unsaved();
        let (opening, saving) = (last.opening.take(), last.saving.take());
        // It's written below, not as it's dropped here.
        last.tiles.clear();
        if opening.is_none() && saving.is_none() && unsaved.is_none() {
            *self = Self::open(folder);
            return;
        }
        self.folder.clone_from(&folder);
        self.opening = Some(IoTaskPool::get().spawn(async move {
            if let Some(opening) = opening {
                opening.await;
            }
            if let Some(saving) = saving {
                warn_of_unsaved(saving.await);
            }
            if let Some((folder, tiles)) = unsaved {
                warn_of_unsaved(write(&folder, tiles));
            }
            listed(folder.as_deref())
        }));
    }

    /// The tile at `coord` if it's in memory, and its version, which
    /// changes as it does.
    pub fn get(&self, coord: IVec2) -> Option<(&MapTile, u32)> {
        let kept = self.tiles.get(&coord)?;
        Some((&kept.tile, kept.version))
    }

    /// The top of the land at `column` (`x` and `z`), if it's been explored
    /// and its tile is in memory.
    pub fn top(&self, column: IVec2) -> Option<Top> {
        let size = IVec2::splat(TILE_SIZE);
        let place = column.rem_euclid(size);
        let (tile, _) = self.get(column.div_euclid(size))?;
        tile.top(place.x, place.y)
    }

    /// Whether a tile may still come: it's being read, or has a file that
    /// hasn't been.
    pub fn is_coming(&self, coord: IVec2) -> bool {
        self.loading.contains_key(&coord)
            || ((self.opening.is_some() || self.on_disk.contains(&coord))
                && !self.tiles.contains_key(&coord))
    }

    /// Says the tile at `coord` is needed now: it stays in memory, and is
    /// read if it's only on disk.
    pub fn want(&mut self, coord: IVec2) {
        if let Some(kept) = self.tiles.get_mut(&coord) {
            kept.wanted = self.clock;
        } else if self.on_disk.contains(&coord)
            && !self.loading.contains_key(&coord)
            && let Some(folder) = &self.folder
        {
            let path = folder.join(file_name(coord));
            let task = IoTaskPool::get().spawn(async move { read(&path) });
            self.loading.insert(coord, task);
        }
    }

    /// Changes the tile at `coord` (a new one, if nothing's known there):
    /// `change` says whether it did. `None`, changing nothing, while it's
    /// still being read.
    pub fn change(
        &mut self,
        coord: IVec2,
        change: impl FnOnce(&mut MapTile) -> bool,
    ) -> Option<bool> {
        self.want(coord);
        if self.is_coming(coord) {
            return None;
        }
        let kept = self.tiles.entry(coord).or_insert_with(|| Kept {
            tile: MapTile::default(),
            version: 0,
            saved: 0,
            wanted: self.clock,
        });
        let changed = change(&mut kept.tile);
        if changed {
            self.versions += 1;
            kept.version = self.versions;
        }
        Some(changed)
    }

    /// Takes in the tiles that have been read and what's been written, and
    /// every so often writes what's changed and drops what's not wanted.
    pub fn update(&mut self, delta: f32) {
        self.clock += delta;
        self.since_save += delta;
        if let Some(on_disk) = self.opening.as_mut().and_then(check_ready) {
            self.on_disk = on_disk;
            self.opening = None;
        }
        let read: Vec<(IVec2, Loaded)> = (self.loading.iter_mut())
            .filter_map(|(&coord, task)| Some((coord, check_ready(task)?)))
            .collect();
        for (coord, loaded) in read {
            self.loading.remove(&coord);
            self.take(coord, loaded);
        }
        if let Some(saved) = self.saving.as_mut().and_then(check_ready) {
            self.saving = None;
            self.note(saved);
        }
        if self.since_save >= SAVE_SECONDS && self.saving.is_none() {
            self.since_save = 0.0;
            if let Some((folder, tiles)) = self.unsaved() {
                let task = IoTaskPool::get().spawn(async move { write(&folder, tiles) });
                self.saving = Some(task);
            }
            self.drop_unwanted();
        }
    }

    /// Writes everything that's changed, and waits for it.
    pub fn save_now(&mut self) {
        if let Some(opening) = self.opening.take() {
            self.on_disk = block_on(opening);
        }
        if let Some(saving) = self.saving.take() {
            let saved = block_on(saving);
            self.note(saved);
        }
        if let Some((folder, tiles)) = self.unsaved() {
            let saved = write(&folder, tiles);
            self.note(saved);
        }
    }

    fn take(&mut self, coord: IVec2, loaded: Loaded) {
        let folder = self.folder.clone().unwrap_or_default();
        let path = folder.join(file_name(coord));
        let tile = match loaded {
            Ok(tile) => tile,
            Err(LoadError::Tile(TileError::Newer(format))) => {
                warn!(
                    "{} is map format {format}, newer than this build's: left alone, and that \
                     part of the map starts empty",
                    path.display()
                );
                self.left_alone.insert(coord);
                MapTile::default()
            }
            Err(LoadError::Tile(TileError::Damaged(why))) => {
                warn!(
                    "{}: {why}; that part of the map starts empty",
                    path.display()
                );
                MapTile::default()
            }
            Err(LoadError::Io(error)) => {
                warn!("can't read {}: {error}", path.display());
                // It may be fine: what's explored now isn't written over it.
                self.left_alone.insert(coord);
                MapTile::default()
            }
        };
        self.versions += 1;
        let kept = Kept {
            tile,
            version: self.versions,
            saved: self.versions,
            wanted: self.clock,
        };
        self.tiles.insert(coord, kept);
    }

    /// The tiles whose files are behind, and where they go.
    fn unsaved(&self) -> Option<(PathBuf, Vec<(IVec2, u32, MapTile)>)> {
        let folder = self.folder.clone()?;
        let tiles: Vec<_> = (self.tiles.iter())
            .filter(|(coord, kept)| kept.version != kept.saved && !self.left_alone.contains(*coord))
            .map(|(&coord, kept)| (coord, kept.version, kept.tile.clone()))
            .collect();
        (!tiles.is_empty()).then_some((folder, tiles))
    }

    fn note(&mut self, saved: Vec<Saved>) {
        let mut failed = None;
        for Saved {
            coord,
            version,
            result,
        } in saved
        {
            match result {
                Ok(()) => {
                    self.on_disk.insert(coord);
                    if let Some(kept) = self.tiles.get_mut(&coord) {
                        kept.saved = version;
                    }
                }
                Err(error) => failed = Some(error),
            }
        }
        if let Some(error) = &failed
            && !self.failing
        {
            warn!("can't save the map: {error}; it's tried again");
        }
        self.failing = failed.is_some();
    }

    /// Drops the tiles not wanted lately whose files are up to date, the
    /// longest unwanted first, while there are more than [`MOST_TILES`].
    fn drop_unwanted(&mut self) {
        let extra = self.tiles.len().saturating_sub(MOST_TILES);
        if extra == 0 || self.folder.is_none() {
            return;
        }
        let before = self.clock - KEPT_SECONDS;
        let mut old: Vec<(f32, IVec2)> = (self.tiles.iter())
            .filter(|(coord, kept)| {
                kept.wanted < before
                    && kept.version == kept.saved
                    && self.on_disk.contains(*coord)
                    && !self.left_alone.contains(*coord)
            })
            .map(|(&coord, kept)| (kept.wanted, coord))
            .collect();
        old.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, coord) in old.into_iter().take(extra) {
            self.tiles.remove(&coord);
        }
    }
}

impl Drop for WorldMap {
    /// Gone without being saved: Cmd+Q on macOS stops the game without
    /// another frame or an `AppExit`, only clearing the world.
    fn drop(&mut self) {
        self.save_now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::tile::Top;
    use bevy::tasks::TaskPool;
    use defaria_core::testing::temp_folder;

    fn top(height: i16) -> Top {
        Top {
            color: [10, 20, 30],
            height,
        }
    }

    fn put(map: &mut WorldMap, coord: IVec2, height: i16) -> Option<bool> {
        map.change(coord, |tile| tile.set(1, 2, top(height)))
    }

    /// Steps `map` until the tile at `coord` has come.
    fn wait_for(map: &mut WorldMap, coord: IVec2) {
        let started = std::time::Instant::now();
        while {
            // Every time, as what shows the map does.
            map.want(coord);
            map.is_coming(coord)
        } {
            assert!(started.elapsed().as_secs() < 30, "it never came");
            map.update(0.0);
            std::thread::yield_now();
        }
    }

    fn height(map: &WorldMap, coord: IVec2) -> Option<i16> {
        Some(map.get(coord)?.0.top(1, 2)?.height)
    }

    /// What's changed is kept in its folder, comes back when it's wanted
    /// again, and isn't written over before it has been read.
    #[test]
    fn a_map_is_kept_in_its_folder() {
        IoTaskPool::get_or_init(TaskPool::new);
        let folder = temp_folder("map").join("home");
        let (here, there) = (IVec2::new(-1, 3), IVec2::new(2, 2));
        let mut map = WorldMap::open(Some(folder.clone()));
        assert_eq!(put(&mut map, here, 5), Some(true));
        assert_eq!(put(&mut map, here, 5), Some(false));
        let version = map.get(here).unwrap().1;
        assert_eq!(put(&mut map, there, 1), Some(true));
        assert_ne!(map.get(there).unwrap().1, version);
        map.save_now();

        let mut map = WorldMap::open(Some(folder.clone()));
        assert!(map.is_coming(here) && !map.is_coming(IVec2::ZERO));
        assert_eq!(put(&mut map, here, 9), None, "still being read");
        wait_for(&mut map, here);
        assert_eq!(height(&map, here), Some(5));
        wait_for(&mut map, there);
        assert_eq!(put(&mut map, there, 7), Some(true));

        // Every so often it's written without being asked.
        map.update(SAVE_SECONDS);
        let started = std::time::Instant::now();
        while map.saving.is_some() {
            assert!(started.elapsed().as_secs() < 30, "it never saved");
            map.update(0.0);
        }
        let mut map = WorldMap::open(Some(folder));
        wait_for(&mut map, there);
        assert_eq!(height(&map, there), Some(7));
    }

    /// Going on to another map writes the last in the background, and going
    /// straight back to it waits for that rather than reading old files.
    #[test]
    fn going_there_and_back_loses_nothing() {
        IoTaskPool::get_or_init(TaskPool::new);
        let folder = temp_folder("map-there");
        let (home, moon) = (folder.join("home"), folder.join("moon"));
        let here = IVec2::new(4, -4);
        let mut map = WorldMap::open(Some(home.clone()));
        for height_now in [5, 6] {
            wait_for(&mut map, here);
            assert_eq!(put(&mut map, here, height_now), Some(true));
            map.go_to(Some(moon.clone()));
            assert_eq!(height(&map, here), None);
            map.go_to(Some(home.clone()));
            assert_eq!(put(&mut map, here, 9), None, "not looked through yet");
            wait_for(&mut map, here);
            assert_eq!(height(&map, here), Some(height_now));
        }
        // Stopping at once waits for it too.
        assert_eq!(put(&mut map, here, 7), Some(true));
        map.go_to(Some(moon));
        map.save_now();
        let mut map = WorldMap::open(Some(home));
        wait_for(&mut map, here);
        assert_eq!(height(&map, here), Some(7));
    }

    /// The game can stop with its world only cleared (Cmd+Q on macOS):
    /// what's changed is written then, the last planet's map too.
    #[test]
    fn a_map_is_saved_as_its_world_is_cleared() {
        IoTaskPool::get_or_init(TaskPool::new);
        let folder = temp_folder("map-cleared");
        let (home, moon) = (folder.join("home"), folder.join("moon"));
        let here = IVec2::new(1, -2);
        let mut map = WorldMap::open(Some(home.clone()));
        assert_eq!(put(&mut map, here, 5), Some(true));
        map.go_to(Some(moon.clone()));
        let started = std::time::Instant::now();
        while put(&mut map, here, 6).is_none() {
            assert!(started.elapsed().as_secs() < 30, "it never opened");
            map.update(0.0);
            std::thread::yield_now();
        }
        let mut world = World::new();
        world.insert_resource(map);
        world.clear_all();
        for (folder, saved) in [(home, 5), (moon, 6)] {
            let mut map = WorldMap::open(Some(folder));
            wait_for(&mut map, here);
            assert_eq!(height(&map, here), Some(saved));
        }
    }

    /// With no folder it's only in memory, and nothing is dropped.
    #[test]
    fn a_map_with_no_folder_stays_in_memory() {
        let mut map = WorldMap::open(None);
        for x in 0..MOST_TILES as i32 + 5 {
            put(&mut map, IVec2::new(x, 0), 1);
        }
        map.update(SAVE_SECONDS * 2.0);
        map.save_now();
        assert_eq!(map.tiles.len(), MOST_TILES + 5);
    }

    /// Past the most tiles, those not wanted for the longest go, once
    /// they're saved, and come back when they're wanted.
    #[test]
    fn tiles_not_wanted_are_dropped_once_saved() {
        IoTaskPool::get_or_init(TaskPool::new);
        let mut map = WorldMap::open(Some(temp_folder("map-drop")));
        for x in 0..MOST_TILES as i32 + 5 {
            put(&mut map, IVec2::new(x, 0), 3);
        }
        map.save_now();
        map.update(KEPT_SECONDS + 1.0);
        for x in 5..MOST_TILES as i32 + 5 {
            map.want(IVec2::new(x, 0));
        }
        map.drop_unwanted();
        assert_eq!(map.tiles.len(), MOST_TILES);
        assert!((0..5).all(|x| map.is_coming(IVec2::new(x, 0))));
        wait_for(&mut map, IVec2::ZERO);
        assert_eq!(height(&map, IVec2::ZERO), Some(3));
    }

    /// A damaged tile starts empty and is written over; a newer build's
    /// starts empty and its file is left alone.
    #[test]
    fn damaged_tiles_start_afresh_and_newer_ones_are_left_alone() {
        IoTaskPool::get_or_init(TaskPool::new);
        let folder = temp_folder("map-damaged");
        let (damaged, newer) = (IVec2::ZERO, IVec2::ONE);
        std::fs::write(folder.join(file_name(damaged)), b"DFMT").unwrap();
        let mut file = MapTile::default().encode();
        file[4] = 200;
        std::fs::write(folder.join(file_name(newer)), &file).unwrap();
        std::fs::write(folder.join("notes.txt"), "mine").unwrap();
        let mut map = WorldMap::open(Some(folder.clone()));
        for coord in [damaged, newer] {
            wait_for(&mut map, coord);
            assert_eq!(height(&map, coord), None);
            assert_eq!(put(&mut map, coord, 4), Some(true));
        }
        map.save_now();
        assert_eq!(std::fs::read(folder.join(file_name(newer))).unwrap(), file);
        let mut map = WorldMap::open(Some(folder));
        wait_for(&mut map, damaged);
        assert_eq!(height(&map, damaged), Some(4));
    }

    #[test]
    fn files_are_named_by_their_tile() {
        for coord in [IVec2::ZERO, IVec2::new(-12, 7)] {
            assert_eq!(parse_file_name(&file_name(coord)), Some(coord));
        }
        for name in ["t.1.dfm", "t.1.2.dfm.tmp", "r.1.2.dfm", "t.1.2.3.dfm"] {
            assert_eq!(parse_file_name(name), None, "{name}");
        }
    }
}
