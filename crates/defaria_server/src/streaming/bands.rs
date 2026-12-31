//! Where the land is in each chunk column around the players, for loading
//! what can be seen rather than a box: each column's band, from the
//! surface tracker (`light::surface`), asked on tasks, since working one
//! out may mean laying out the terrain of its chunk column.

use std::sync::Arc;

use bevy::{
    platform::collections::{HashMap, HashSet},
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};

use crate::light::surface::SurfaceTracker;
use defaria_core::{
    profile::{self, Area},
    world::CHUNK_SIZE,
};

/// Keep the former maximum cave depth behind surface openings even
/// when the player is far overhead. The player cylinder overlaps it
/// near the ground, so shared chunks are loaded only once.
pub(super) const CAVE_DEPTH: i32 = 4;

/// How many chunk columns' bands are worked out at once.
const BAND_TASKS: usize = 32;

/// A column's band: the world heights from its lowest surface to just over
/// the top of what's on it (see [`SurfaceTracker::band`]), or `None` with
/// nothing there.
type Band = Option<(i32, i32)>;

/// The bands known around the players, and those being worked out.
#[derive(Default)]
pub(super) struct Bands {
    /// Old and new highest underground levels in columns affected by edits.
    pub(super) changes: HashMap<IVec2, (i32, i32)>,
    known: HashMap<IVec2, Band>,
    tasks: HashMap<IVec2, Task<Band>>,
    /// Known columns whose land moved again while their band was being
    /// worked out again: asked once more when that's done.
    dirty: HashSet<IVec2>,
}

impl Bands {
    /// Highest chunk below the drawable surface. The extra cave layers
    /// don't count towards the surface tracked by the map.
    pub(super) fn underground_limit(&self, column: IVec2) -> Option<i32> {
        let mut highest_low = None;
        for dx in -1..=1 {
            for dz in -1..=1 {
                if let Some((low, _)) = self.levels(column + IVec2::new(dx, dz))? {
                    highest_low = highest_low.max(Some(low + CAVE_DEPTH));
                }
            }
        }
        Some(highest_low.unwrap_or(i32::MIN))
    }

    /// The chunk levels to load in chunk column `column`, both included:
    /// from the cave layers under the lowest surface of it and the columns
    /// around it, to the chunk over the top of what's on any of them. So
    /// each chunk holding land has every chunk around it loaded, which it
    /// needs to be drawn. `None` until all their bands are known, and
    /// `Some(None)` with nothing in any.
    pub fn levels(&self, column: IVec2) -> Option<Option<(i32, i32)>> {
        let size = CHUNK_SIZE as i32;
        let mut levels: Option<(i32, i32)> = None;
        for dx in -1..=1 {
            for dz in -1..=1 {
                let Some((low, high)) = *self.known.get(&(column + IVec2::new(dx, dz)))? else {
                    continue;
                };
                let (low, high) = (
                    low.div_euclid(size) - 1 - CAVE_DEPTH,
                    high.div_euclid(size) + 1,
                );
                levels = Some(levels.map_or((low, high), |(l, h)| (l.min(low), h.max(high))));
            }
        }
        Some(levels)
    }

    /// Whether `column` and those around it have their bands known.
    pub fn known(&self, column: IVec2) -> bool {
        self.levels(column).is_some()
    }

    /// Starts working out the bands of `columns` that aren't known or on
    /// their way, in order, as many as there's room for.
    pub fn request(
        &mut self,
        columns: impl IntoIterator<Item = IVec2>,
        surface: &Arc<SurfaceTracker>,
    ) {
        let pool = AsyncComputeTaskPool::get();
        // Bands asked again don't hold up new ones.
        let mut unknown = self.unknown_tasks();
        for column in columns {
            if self.known.contains_key(&column) || self.tasks.contains_key(&column) {
                continue;
            }
            if unknown >= BAND_TASKS {
                return;
            }
            unknown += 1;
            let surface = surface.clone();
            let task = pool.spawn(async move {
                let _time = profile::task("finding the land in a column", Area::Chunks);
                surface.band(column)
            });
            self.tasks.insert(column, task);
        }
    }

    /// Works the bands of `columns` that are known out again (where the
    /// land in them may have changed), keeping what's known until the new
    /// ones come, so nothing they load goes meanwhile.
    pub fn refresh(
        &mut self,
        columns: impl IntoIterator<Item = IVec2>,
        surface: &Arc<SurfaceTracker>,
    ) {
        let pool = AsyncComputeTaskPool::get();
        let dirty: Vec<IVec2> = self.dirty.drain().collect();
        for column in columns.into_iter().chain(dirty) {
            // One at a time: a column whose land moves every frame (water
            // flowing over it), or while its first answer's being worked
            // out, is asked again once its last answer's in.
            if self.tasks.contains_key(&column) {
                self.dirty.insert(column);
                continue;
            }
            if !self.known.contains_key(&column) {
                continue;
            }
            let surface = surface.clone();
            let task = pool.spawn(async move {
                let _time = profile::task("finding the land in a column", Area::Chunks);
                surface.band(column)
            });
            self.tasks.insert(column, task);
        }
    }

    /// How many bands not known yet are being worked out.
    fn unknown_tasks(&self) -> usize {
        (self.tasks.keys())
            .filter(|column| !self.known.contains_key(*column))
            .count()
    }

    /// Takes in the bands worked out since, and says whether any is new
    /// or changed.
    pub fn collect(&mut self) -> bool {
        let mut done = Vec::new();
        self.tasks.retain(|&column, task| match check_ready(task) {
            Some(band) => {
                done.push((column, band));
                false
            }
            None => true,
        });
        let mut any = false;
        // What's loaded goes by whole chunks: a band worked out again that
        // spans the same ones changes nothing.
        let chunks = |band: Band| {
            let size = CHUNK_SIZE as i32;
            band.map(|(low, high)| (low.div_euclid(size), high.div_euclid(size)))
        };
        // A changed floor affects levels one column away, and those
        // affect the underground limit one more away. Compare the whole
        // batch so simultaneous edits send a single final change.
        self.changes.clear();
        let mut previous = HashMap::new();
        for &(column, band) in &done {
            let Some(&old) = self.known.get(&column) else {
                continue;
            };
            if chunks(old).map(|b| b.0) == chunks(band).map(|b| b.0) {
                continue;
            }
            for dx in -2..=2 {
                for dz in -2..=2 {
                    let at = column + IVec2::new(dx, dz);
                    previous
                        .entry(at)
                        .or_insert_with(|| self.underground_limit(at));
                }
            }
        }
        for (column, band) in done {
            let before = self.known.insert(column, band);
            if before.map(chunks) != Some(chunks(band)) {
                any = true;
            }
        }
        for (at, old) in previous {
            if let (Some(old), Some(new)) = (old, self.underground_limit(at))
                && old != new
            {
                self.changes.insert(at, (old, new));
            }
        }
        any
    }

    /// Whether bands not known yet are being worked out (not those asked
    /// again, which are known meanwhile).
    pub fn requesting(&self) -> bool {
        self.tasks
            .keys()
            .any(|column| !self.known.contains_key(column))
    }

    /// Forgets the bands (and drops the work) of the columns `keep` says
    /// no; they're asked for again if they're wanted again, as they may
    /// have changed.
    pub fn forget(&mut self, keep: impl Fn(IVec2) -> bool) {
        self.known.retain(|&column, _| keep(column));
        self.tasks.retain(|&column, _| keep(column));
        self.dirty.retain(|&column| keep(column));
    }

    /// Blocks until the bands being worked out are done: for tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn finish(&self) {
        while !self.tasks.values().all(Task::is_finished) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Columns asked again while their last ask is out wait for it, and
    /// never hold up columns not known yet; a band that comes back
    /// spanning the same chunks changes nothing.
    #[test]
    fn asking_again_waits_its_turn_and_never_holds_up_new_bands() {
        bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
        let store = Arc::new(crate::save::WorldStore::new(
            None,
            defaria_core::content::fixture(),
        ));
        let table = Arc::new(defaria_core::light::LightTable::new(
            defaria_core::content::fixture(),
        ));
        let surface = Arc::new(SurfaceTracker::new(store, None, table));
        let mut bands = Bands::default();
        let moving: Vec<IVec2> = (0..40).map(|x| IVec2::new(x, 0)).collect();
        for &column in &moving {
            bands.known.insert(column, Some((40, 50)));
        }
        bands.refresh(moving.clone(), &surface);
        bands.refresh(moving.clone(), &surface);
        assert_eq!(bands.tasks.len(), 40, "one each");
        assert_eq!(bands.dirty.len(), 40);
        let new: Vec<IVec2> = (0..40).map(|x| IVec2::new(x, 9)).collect();
        bands.request(new, &surface);
        assert_eq!(bands.unknown_tasks(), BAND_TASKS);
        assert!(bands.requesting());
        bands.finish();
        // The refreshed ones came back with nothing (no terrain): changed.
        assert!(bands.collect());
        bands.refresh([], &surface);
        assert_eq!(bands.tasks.len(), 40, "the dirty ones asked again");
        bands.finish();
        // Nothing again: the same.
        assert!(!bands.collect());
        bands.known.insert(IVec2::new(0, 0), Some((40, 41)));
        bands.refresh([IVec2::new(0, 0)], &surface);
        bands.finish();
        assert!(bands.collect(), "40..41 to nothing");
    }

    /// A column's levels take in the bands around it, a chunk beyond each
    /// way, and wait until they're all known.
    #[test]
    fn levels_take_in_the_columns_around() {
        let mut bands = Bands::default();
        for dx in -1..=1 {
            for dz in -1..=1 {
                bands.known.insert(IVec2::new(dx, dz), Some((40, 50)));
            }
        }
        assert_eq!(bands.levels(IVec2::ZERO), Some(Some((-3, 4))));
        bands.known.insert(IVec2::new(1, 1), Some((-3, 100)));
        assert_eq!(bands.levels(IVec2::ZERO), Some(Some((-6, 7))));
        bands.known.insert(IVec2::new(-1, 0), None);
        assert_eq!(bands.levels(IVec2::ZERO), Some(Some((-6, 7))));
        assert_eq!(bands.levels(IVec2::new(2, 0)), None, "not all known");
        let mut air = Bands::default();
        for dx in -1..=1 {
            for dz in -1..=1 {
                air.known.insert(IVec2::new(dx, dz), None);
            }
        }
        assert_eq!(air.levels(IVec2::ZERO), Some(None));
    }
}
