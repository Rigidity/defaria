//! Where the land is in each chunk column around the players, for loading
//! what can be seen rather than a box: each column's band, from the
//! surface tracker (`light::surface`), asked on tasks, since working one
//! out may mean laying out the terrain of its chunk column.

use std::sync::Arc;

use bevy::{
    platform::collections::HashMap,
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};

use crate::light::surface::SurfaceTracker;
use defaria_core::world::CHUNK_SIZE;

/// How many chunk columns' bands are worked out at once.
const BAND_TASKS: usize = 32;

/// A column's band: the world heights from its lowest surface to just over
/// the top of what's on it (see [`SurfaceTracker::band`]), or `None` with
/// nothing there.
type Band = Option<(i32, i32)>;

/// The bands known around the players, and those being worked out.
#[derive(Default)]
pub(super) struct Bands {
    known: HashMap<IVec2, Band>,
    tasks: HashMap<IVec2, Task<Band>>,
}

impl Bands {
    /// The chunk levels to load in chunk column `column`, both included:
    /// from the chunk under the lowest surface of it and the columns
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
                let (low, high) = (low.div_euclid(size) - 1, high.div_euclid(size) + 1);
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
        for column in columns {
            if self.tasks.len() >= BAND_TASKS {
                return;
            }
            if self.known.contains_key(&column) || self.tasks.contains_key(&column) {
                continue;
            }
            let surface = surface.clone();
            let task = pool.spawn(async move { surface.band(column) });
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
        for column in columns {
            if !self.known.contains_key(&column) {
                continue;
            }
            let surface = surface.clone();
            let task = pool.spawn(async move { surface.band(column) });
            self.tasks.insert(column, task);
        }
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
        for (column, band) in done {
            // A band worked out again that came out the same changes
            // nothing.
            any |= self.known.insert(column, band) != Some(band);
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
        assert_eq!(bands.levels(IVec2::ZERO), Some(Some((1, 4))));
        bands.known.insert(IVec2::new(1, 1), Some((-3, 100)));
        assert_eq!(bands.levels(IVec2::ZERO), Some(Some((-2, 7))));
        bands.known.insert(IVec2::new(-1, 0), None);
        assert_eq!(bands.levels(IVec2::ZERO), Some(Some((-2, 7))));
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
