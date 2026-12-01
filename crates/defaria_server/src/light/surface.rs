//! The surface tracker: where each column's sky stops, for the whole
//! world, loaded or not, so the light knows what's above the loaded
//! chunks (see `sky`).
//!
//! Like CubicChunks2's surface tracker, it's kept per chunk: each chunk a
//! [`Leaf`] holding, for each of its 16×16 columns, how high in it the
//! highest voxel that stops the sky is ([`stops_sky`]: one that doesn't
//! pass full sky light straight down through it). Each chunk column keeps
//! its leaves in a tree by height, with the highest stop in each of its
//! columns over all of them (`Column::top`), so "is anything above this
//! spot that stops the sky?" is a lookup, without loading anything.
//!
//! Leaves come from three places:
//!
//! - **Loaded chunks**, as they spawn and as their voxels change (the
//!   light's `track_surface`).
//! - **The save**: region files keep each saved chunk's leaf beside it
//!   (`save::region`, format 2), so a saved chunk's is read without
//!   decoding it.
//! - **The generator**, for chunks never saved. Above the highest anything
//!   is generated in a chunk column ([`Span::empty_above`]) chunks are air,
//!   and below the lowest ground's rock ([`Span::full_below`]) solid, so
//!   neither is generated; the chunks between are generated (and not
//!   kept) to read their leaves.
//!
//! A chunk column is filled in from the top down, as far as a question
//! needs: from the highest saved or generated chunk down to the chunk
//! above the one asked about, or until every column has a stop above it
//! (then nothing lower can change an answer). The questions come from
//! chunks being lit, on their loading tasks, so by the time a chunk is
//! loaded its chunk column is known above it.
//!
//! Answers change when a chunk's leaf does (an edit above, in another
//! player's loaded chunks). [`SurfaceTracker::set_leaf`] and
//! [`SurfaceTracker::set_column`] say which columns' tops moved, so the
//! light can queue updates for the loaded chunks below them whose top
//! layer takes sky from outside (see `light::track_surface`).

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, RwLock},
};

use bevy::{platform::collections::HashMap, prelude::*};

use defaria_core::{
    content::BlockState,
    light::{DOWN, LightTable, Lit, MAX_LIGHT, SKY, opposite},
    world::{CHUNK_SIZE, Chunk, ChunkCoord},
};

use super::sky::OutsideSky;
use crate::{
    save::{WorldStore, region},
    worldgen::{Span, Terrain},
};

const SIZE: i32 = CHUNK_SIZE as i32;
/// Columns in a chunk.
const COLUMNS: usize = CHUNK_SIZE * CHUNK_SIZE;
/// [`Column::top`] where nothing known stops the sky.
const NOTHING: i32 = i32::MIN;

/// Whether full sky light coming down into `voxel` from above doesn't
/// leave it just as full straight down: a side it covers stops it, or its
/// block or fluid dims it.
pub fn stops_sky(table: &LightTable, voxel: Lit) -> bool {
    let entered = table.entering(voxel, MAX_LIGHT);
    table.closed(voxel, opposite(DOWN))
        || table.closed(voxel, DOWN)
        || entered < MAX_LIGHT
        || table.offered(voxel, entered, SKY, DOWN) < MAX_LIGHT
}

/// A chunk's record of where the sky stops in each of its columns: 0 where
/// nothing in the column stops it, or 1 + the height in the chunk of the
/// highest voxel that does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leaf {
    /// The same in every column: most chunks are all air or all rock.
    Uniform(u8),
    /// By column, `x` fastest.
    Heights(Box<[u8; COLUMNS]>),
}

impl Leaf {
    /// Nothing stops the sky.
    pub const EMPTY: Self = Self::Uniform(0);

    /// The leaf of `chunk`.
    pub fn of(chunk: &Chunk, table: &LightTable) -> Self {
        if let (Some(block), Some((fluid, amount))) =
            (chunk.voxels().uniform(), chunk.fluid_layer().uniform())
        {
            let stops = stops_sky(
                table,
                Lit {
                    block,
                    fluid,
                    amount,
                },
            );
            return Self::Uniform(if stops { SIZE as u8 } else { 0 });
        }
        let mut leaf = Self::EMPTY;
        for z in 0..SIZE {
            for x in 0..SIZE {
                leaf.set(x, z, Self::column(chunk, x, z, table));
            }
        }
        leaf
    }

    /// What `chunk`'s leaf holds for the column at `(x, z)`.
    pub fn column(chunk: &Chunk, x: i32, z: i32, table: &LightTable) -> u8 {
        (0..SIZE)
            .rev()
            .find(|&y| stops_sky(table, Lit::at(chunk, Chunk::index_of(IVec3::new(x, y, z)))))
            .map_or(0, |y| y as u8 + 1)
    }

    /// Whether nothing in the chunk stops the sky.
    pub fn is_empty(&self) -> bool {
        *self == Self::EMPTY
    }

    /// 0, or 1 + the height in the chunk of the highest voxel in column
    /// `(x, z)` that stops the sky.
    pub fn get(&self, x: i32, z: i32) -> u8 {
        match self {
            Self::Uniform(height) => *height,
            Self::Heights(heights) => heights[index(x, z)],
        }
    }

    pub fn set(&mut self, x: i32, z: i32, height: u8) {
        match self {
            Self::Uniform(uniform) if *uniform == height => {}
            Self::Uniform(uniform) => {
                let mut heights = Box::new([*uniform; COLUMNS]);
                heights[index(x, z)] = height;
                *self = Self::Heights(heights);
            }
            Self::Heights(heights) => {
                heights[index(x, z)] = height;
                if heights.iter().all(|&h| h == height) {
                    *self = Self::Uniform(height);
                }
            }
        }
    }

    /// Appends the leaf, as region files keep it: a byte 0 and the height
    /// for a uniform leaf, or a byte 1 and the 256 heights.
    pub fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Self::Uniform(height) => out.extend_from_slice(&[0, *height]),
            Self::Heights(heights) => {
                out.push(1);
                out.extend_from_slice(&heights[..]);
            }
        }
    }

    /// Reads a leaf [`Leaf::encode`] wrote.
    pub fn decode(reader: &mut crate::save::chunk::Reader) -> Result<Self, String> {
        let check = |height: u8| match height as i32 <= SIZE {
            true => Ok(height),
            false => Err(format!(
                "a column's sky stops at {height}, outside its chunk"
            )),
        };
        match reader.bytes(1)?[0] {
            0 => Ok(Self::Uniform(check(reader.bytes(1)?[0])?)),
            1 => {
                let mut heights = Box::new([0; COLUMNS]);
                for (to, &from) in heights.iter_mut().zip(reader.bytes(COLUMNS)?) {
                    *to = check(from)?;
                }
                Ok(Self::Heights(heights))
            }
            kind => Err(format!("unknown kind of surface leaf {kind}")),
        }
    }
}

/// A column's index in a leaf.
fn index(x: i32, z: i32) -> usize {
    (z * SIZE + x) as usize
}

/// The world height of the highest voxel in a column of the leaf of chunk
/// `y` that stops the sky, if any does.
fn world_top(y: i32, height: u8) -> Option<i32> {
    (height > 0).then(|| y * SIZE + height as i32 - 1)
}

/// A column whose highest stop moved: chunk column `column`, column
/// `(x, z)` in it, from `before` to `after` (world heights,
/// [`i32::MIN`] for none known).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TopMoved {
    pub column: IVec2,
    pub x: i32,
    pub z: i32,
    pub before: i32,
    pub after: i32,
}

/// What the tracker knows of one chunk column.
#[derive(Debug)]
struct Column {
    /// Where the generator fills it from.
    span: Span,
    /// The leaves it knows, by chunk height: the ones in use, and the ones
    /// read from the save or the generator that aren't empty.
    leaves: BTreeMap<i32, Leaf>,
    /// Every chunk from this one up is known: a leaf here, or empty.
    known_from: i32,
    /// For each column, the world height of the highest voxel that stops
    /// the sky in any leaf, or [`NOTHING`].
    top: Box<[i32; COLUMNS]>,
}

impl Column {
    /// Works the top of column `i` out again from the leaves.
    fn retop(&mut self, i: usize) {
        let (x, z) = ((i % CHUNK_SIZE) as i32, (i / CHUNK_SIZE) as i32);
        self.top[i] = (self.leaves.iter().rev())
            .find_map(|(&y, leaf)| world_top(y, leaf.get(x, z)))
            .unwrap_or(NOTHING);
    }

    /// Puts in a leaf for chunk `y`, keeping the tops, and returns the
    /// columns whose top moved, as `(index, before)`.
    fn insert(&mut self, y: i32, leaf: Leaf) -> Vec<(usize, i32)> {
        let old = self.leaves.insert(y, leaf.clone()).unwrap_or(Leaf::EMPTY);
        let mut moved = Vec::new();
        if old == leaf {
            return moved;
        }
        for i in 0..COLUMNS {
            let (x, z) = ((i % CHUNK_SIZE) as i32, (i / CHUNK_SIZE) as i32);
            let (was, now) = (old.get(x, z), leaf.get(x, z));
            if was == now {
                continue;
            }
            let before = self.top[i];
            match world_top(y, now) {
                Some(top) if top >= before => self.top[i] = top,
                // Lower or gone, where it was the top: look again.
                _ if world_top(y, was) == Some(before) => self.retop(i),
                _ => {}
            }
            if self.top[i] != before {
                moved.push((i, before));
            }
        }
        moved
    }
}

/// The surface tracker, the world's [`OutsideSky`]: see the module docs.
/// Shared with the loading tasks.
pub struct SurfaceTracker {
    store: Arc<WorldStore>,
    terrain: Option<Arc<Terrain>>,
    table: Arc<LightTable>,
    columns: RwLock<HashMap<IVec2, Arc<Mutex<Column>>>>,
    /// Held by whoever is filling a chunk column in, so tasks asking about
    /// one column take turns rather than generate the same chunks at once.
    /// The column's own lock is only held briefly, so the main thread never
    /// waits on the generator.
    filling: Mutex<HashMap<IVec2, Arc<Mutex<()>>>>,
}

impl SurfaceTracker {
    /// A tracker of the world saved in `store` and generated by `terrain`
    /// (all air without one).
    pub fn new(
        store: Arc<WorldStore>,
        terrain: Option<Arc<Terrain>>,
        table: Arc<LightTable>,
    ) -> Self {
        Self {
            store,
            terrain,
            table,
            columns: default(),
            filling: default(),
        }
    }

    /// The chunk column at `column`, started the first time it's asked
    /// for.
    fn column(&self, column: IVec2) -> Arc<Mutex<Column>> {
        if let Some(found) = self.columns.read().unwrap().get(&column) {
            return found.clone();
        }
        // Started outside the map's lock: it reads the save and asks the
        // generator. Whoever started it first wins.
        let started = Arc::new(Mutex::new(self.start(column)));
        (self.columns.write().unwrap())
            .entry(column)
            .or_insert(started)
            .clone()
    }

    /// What's known of a chunk column before any of it is filled in: the
    /// generator's span, and the saved chunks above everything it
    /// generates (things built high), down to there.
    fn start(&self, column: IVec2) -> Column {
        let span = match &self.terrain {
            Some(terrain) => terrain.span(column),
            None => Span {
                full_below: i32::MIN,
                surface_below: i32::MIN,
                empty_above: i32::MIN,
                rock: BlockState::AIR,
            },
        };
        // The highest chunk the generator puts anything in.
        let generated = span.empty_above.div_euclid(SIZE);
        let mut start = Column {
            span,
            leaves: BTreeMap::new(),
            known_from: generated.saturating_add(1),
            top: Box::new([NOTHING; COLUMNS]),
        };
        let size = region::REGION_SIZE;
        let region_column = column.div_euclid(IVec2::splat(size));
        for region in self.store.saved_regions_in(region_column) {
            for y in (region * size..(region + 1) * size).filter(|&y| y > generated) {
                let coord = IVec3::new(column.x, y, column.y);
                if let Some(leaf) = self.store.leaf(coord).filter(|leaf| !leaf.is_empty()) {
                    start.insert(y, leaf);
                }
            }
        }
        start
    }

    /// The leaf of the chunk at `coord` as the save or the generator (its
    /// chunk column's `span`) has it.
    fn unloaded_leaf(&self, span: Span, coord: IVec3) -> Leaf {
        if let Some(leaf) = self.store.leaf(coord) {
            return leaf;
        }
        let origin = coord.y * SIZE;
        if origin > span.empty_above {
            return Leaf::EMPTY;
        }
        if origin + SIZE <= span.full_below {
            let rock = Lit {
                block: span.rock,
                fluid: BlockState::AIR,
                amount: 0,
            };
            let stops = stops_sky(&self.table, rock);
            return Leaf::Uniform(if stops { SIZE as u8 } else { 0 });
        }
        match &self.terrain {
            Some(terrain) => Leaf::of(&terrain.chunk(ChunkCoord(coord)), &self.table),
            None => Leaf::EMPTY,
        }
    }

    /// Whether anything above `chunk`, in its column `(x, z)`, stops the
    /// sky, filling the chunk column in down to it as far as that needs.
    fn stopped_above(&self, chunk: IVec3, x: i32, z: i32) -> bool {
        let column = self.column(chunk.xz());
        let above = (chunk.y + 1).saturating_mul(SIZE);
        let answer = |column: &Column| {
            if column.top[index(x, z)] >= above {
                Some(true)
            } else {
                (column.known_from <= chunk.y + 1).then_some(false)
            }
        };
        if let Some(stopped) = answer(&column.lock().unwrap()) {
            return stopped;
        }
        // Take a turn filling it in: whoever filled it before may have
        // answered this too.
        let turn = (self.filling.lock().unwrap())
            .entry(chunk.xz())
            .or_default()
            .clone();
        let _turn = turn.lock().unwrap();
        loop {
            let (y, span, known) = {
                let column = column.lock().unwrap();
                if let Some(stopped) = answer(&column) {
                    return stopped;
                }
                let y = column.known_from - 1;
                (y, column.span, column.leaves.contains_key(&y))
            };
            // Read or generated without the column's lock, so the main
            // thread doesn't wait on the generator.
            let leaf = (!known).then(|| self.unloaded_leaf(span, IVec3::new(chunk.x, y, chunk.z)));
            let mut column = column.lock().unwrap();
            if let Some(leaf) = leaf.filter(|leaf| !leaf.is_empty())
                && !column.leaves.contains_key(&y)
            {
                column.insert(y, leaf);
            }
            column.known_from = y;
        }
    }

    /// Where the land is in the chunk column at `column`, as world heights
    /// from the lowest of its columns' surfaces (the highest voxel that
    /// stops the sky in each) to just over the top of what's on it, for
    /// loading what can be seen (`streaming`): the generator's span, which
    /// takes in the bottom of the sea and what stands on the ground, and
    /// what the tracker knows of the save and the loaded chunks. `None`
    /// where nothing is known to be (no terrain and nothing built).
    pub fn band(&self, column: IVec2) -> Option<(i32, i32)> {
        let found = self.column(column);
        let found = found.lock().unwrap();
        let known = found.top.iter().copied().filter(|&top| top != NOTHING);
        let tops = known.fold(None, |band: Option<(i32, i32)>, top| {
            Some(band.map_or((top, top + 1), |(low, high)| {
                (low.min(top), high.max(top + 1))
            }))
        });
        let generated = self
            .terrain
            .is_some()
            .then_some((found.span.surface_below, found.span.empty_above + 1));
        match (tops, generated) {
            (Some((low, high)), Some((g_low, g_high))) => Some((low.min(g_low), high.max(g_high))),
            (band, None) | (None, band) => band,
        }
    }

    /// Records the leaf of a loaded chunk (spawned, or changed all over),
    /// and returns the columns whose top moved.
    pub fn set_leaf(&self, coord: IVec3, leaf: Leaf) -> Vec<TopMoved> {
        let column = self.column(coord.xz());
        let moved = column.lock().unwrap().insert(coord.y, leaf);
        Self::report(coord.xz(), &column, moved)
    }

    /// Records the leaf of a loaded chunk changing in column `(x, z)`
    /// only, to `height` (see [`Leaf::get`]), and returns whether its top
    /// moved.
    pub fn set_column(&self, coord: IVec3, x: i32, z: i32, height: u8) -> Option<TopMoved> {
        let column = self.column(coord.xz());
        let moved = {
            let mut column = column.lock().unwrap();
            let mut leaf = column.leaves.get(&coord.y).cloned().unwrap_or(Leaf::EMPTY);
            if !column.leaves.contains_key(&coord.y) || leaf.get(x, z) != height {
                leaf.set(x, z, height);
                column.insert(coord.y, leaf)
            } else {
                Vec::new()
            }
        };
        Self::report(coord.xz(), &column, moved).pop()
    }

    fn report(at: IVec2, column: &Mutex<Column>, moved: Vec<(usize, i32)>) -> Vec<TopMoved> {
        let column = column.lock().unwrap();
        moved
            .into_iter()
            .map(|(i, before)| TopMoved {
                column: at,
                x: (i % CHUNK_SIZE) as i32,
                z: (i / CHUNK_SIZE) as i32,
                before,
                after: column.top[i],
            })
            .collect()
    }

    /// The leaf the tracker has for `coord`, if any: for tests.
    #[cfg(test)]
    fn leaf_of(&self, coord: IVec3) -> Option<Leaf> {
        let column = self.column(coord.xz());
        let column = column.lock().unwrap();
        column.leaves.get(&coord.y).cloned()
    }
}

impl OutsideSky for SurfaceTracker {
    fn shines_into(&self, chunk: IVec3, x: i32, z: i32) -> bool {
        !self.stopped_above(chunk, x, z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::{
        content::{block, fixture},
        testing::temp_folder,
    };

    fn table() -> Arc<LightTable> {
        Arc::new(LightTable::new(fixture()))
    }

    /// A tracker of a world of air, saved in memory.
    fn tracker() -> SurfaceTracker {
        let store = Arc::new(WorldStore::new(None, fixture()));
        SurfaceTracker::new(store, None, table())
    }

    fn stone() -> BlockState {
        block("stone")
    }

    /// A chunk of air with stone at these chunk-local positions.
    fn chunk_with(stones: &[IVec3]) -> Chunk {
        let mut chunk = Chunk::default();
        for &pos in stones {
            chunk.set_at(pos, stone());
        }
        chunk
    }

    /// Leaves hold the highest voxel that stops the sky in each column,
    /// and only opaque blocks or dimming ones count; glass lets the sky
    /// through, water dims it.
    #[test]
    fn leaves_hold_each_columns_highest_stop() {
        let table = table();
        let chunk = chunk_with(&[
            IVec3::new(1, 3, 2),
            IVec3::new(1, 9, 2),
            IVec3::new(5, 0, 5),
        ]);
        let leaf = Leaf::of(&chunk, &table);
        assert_eq!(leaf.get(1, 2), 10);
        assert_eq!(leaf.get(5, 5), 1);
        assert_eq!(leaf.get(0, 0), 0);
        assert_eq!(Leaf::of(&Chunk::default(), &table), Leaf::EMPTY);
        assert_eq!(Leaf::of(&Chunk::filled(stone()), &table), Leaf::Uniform(16));
        assert_eq!(
            Leaf::of(&Chunk::filled(block("glass")), &table),
            Leaf::EMPTY
        );
        let mut water = Chunk::default();
        water.fill_fluid_at(IVec3::new(4, 7, 4), block("water"));
        assert_eq!(Leaf::of(&water, &table).get(4, 4), 8);
    }

    /// Leaves round-trip through the region format, and setting a column
    /// back to the rest's value makes a leaf uniform again.
    #[test]
    fn leaves_round_trip_and_stay_compact() {
        let mut leaf = Leaf::Uniform(16);
        leaf.set(3, 4, 7);
        assert!(matches!(leaf, Leaf::Heights(_)));
        for leaf in [leaf.clone(), Leaf::EMPTY, Leaf::Uniform(16)] {
            let mut bytes = Vec::new();
            leaf.encode(&mut bytes);
            let mut reader = crate::save::chunk::Reader::new(&bytes);
            assert_eq!(Leaf::decode(&mut reader).unwrap(), leaf);
            assert!(reader.is_done());
        }
        leaf.set(3, 4, 16);
        assert_eq!(leaf, Leaf::Uniform(16));
        let mut reader = crate::save::chunk::Reader::new(&[0, 17]);
        assert!(Leaf::decode(&mut reader).is_err());
    }

    /// The sky shines into a chunk unless something above it, however
    /// far, stops it, and the tops move as leaves change: the highest
    /// going brings back the one below it.
    #[test]
    fn the_sky_stops_at_the_highest_leaf_above() {
        let tracker = tracker();
        let (x, z) = (3, 4);
        let at = |y| IVec3::new(0, y, 0);
        assert!(tracker.shines_into(at(0), x, z));
        let high = Leaf::of(&chunk_with(&[IVec3::new(x, 5, z)]), &tracker.table);
        let moved = tracker.set_leaf(at(40), high);
        assert_eq!(moved.len(), 1);
        assert_eq!((moved[0].before, moved[0].after), (NOTHING, 40 * 16 + 5));
        assert!(!tracker.shines_into(at(0), x, z));
        assert!(!tracker.shines_into(at(39), x, z));
        assert!(tracker.shines_into(at(40), x, z), "it's in that chunk");
        assert!(tracker.shines_into(at(0), x + 1, z), "another column");
        tracker.set_leaf(at(10), Leaf::Uniform(16));
        let moved = tracker.set_column(at(40), x, z, 0).unwrap();
        assert_eq!((moved.before, moved.after), (40 * 16 + 5, 10 * 16 + 15));
        assert!(!tracker.shines_into(at(0), x, z));
        assert!(tracker.shines_into(at(10), x, z));
        assert_eq!(tracker.set_column(at(40), x, z, 0), None, "no change");
    }

    /// Chunks never loaded are read from the save, and from the
    /// generator, only as far down as a question needs: a column with a
    /// stop above every voxel isn't filled in below it.
    #[test]
    fn unloaded_chunks_come_from_the_save_and_the_generator() {
        let folder = temp_folder("surface-tracker");
        let content = fixture();
        let planet = content.planets.first().expect("the fixture has a planet");
        let terrain = Arc::new(Terrain::new(1, planet));
        let span = terrain.span(IVec2::ZERO);
        let store = Arc::new(WorldStore::new(Some(&folder), content));
        // A platform high above everything generated, saved and written.
        let high = span.empty_above.div_euclid(SIZE) + 30;
        store.save(
            IVec3::new(0, high, 0),
            chunk_with(&[IVec3::new(2, 0, 2)]),
            0,
        );
        store.flush();
        let store = Arc::new(WorldStore::new(Some(&folder), content));
        let tracker = SurfaceTracker::new(store, Some(terrain.clone()), table());
        assert!(!tracker.shines_into(IVec3::new(0, high - 1, 0), 2, 2));
        assert!(tracker.shines_into(IVec3::new(0, high - 1, 0), 3, 2));
        // Deep underground, the ground stops it everywhere, and nothing
        // much under the surface was generated to find that out.
        let deep = span.full_below.div_euclid(SIZE) - 20;
        for (x, z) in [(0, 0), (15, 15), (7, 9)] {
            assert!(!tracker.shines_into(IVec3::new(0, deep, 0), x, z));
        }
        let column = tracker.column(IVec2::ZERO);
        let known_from = column.lock().unwrap().known_from;
        assert!(known_from > deep + 1, "filled in down to {known_from}");
        // Above the ground but under the platform, the generated surface
        // is what's below; the sky shines into the chunk just over it.
        let surface = span.empty_above.div_euclid(SIZE);
        assert!(tracker.shines_into(IVec3::new(0, surface, 0), 3, 3));
        // In the lowest column, under its ground's top, it's stopped by
        // the leaf of the generated chunk that top is in.
        let (x, z) = (0..SIZE)
            .flat_map(|x| (0..SIZE).map(move |z| (x, z)))
            .min_by_key(|&(x, z)| terrain.height(x, z))
            .unwrap();
        let top = terrain.height(x, z) - 1;
        let chunk = top.div_euclid(SIZE);
        assert!(!tracker.shines_into(IVec3::new(0, chunk - 1, 0), x, z));
        let generated = Leaf::of(
            &terrain.chunk(ChunkCoord(IVec3::new(0, chunk, 0))),
            &tracker.table,
        );
        assert_eq!(tracker.leaf_of(IVec3::new(0, chunk, 0)), Some(generated));
        // The land's band takes in the generated ground and the platform
        // above it.
        let band = tracker.band(IVec2::ZERO).unwrap();
        assert_eq!(band, (span.surface_below, high * SIZE + 1));
        // A world of air with nothing built has no land anywhere.
        assert_eq!(super::tests::tracker().band(IVec2::ONE), None);
        assert_eq!(
            tracker.leaf_of(IVec3::new(0, high, 0)).unwrap().get(2, 2),
            1
        );
    }
}
