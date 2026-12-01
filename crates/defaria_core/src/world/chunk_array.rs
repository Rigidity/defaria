//! A value per voxel of a chunk, kept as small as its values allow: what
//! [`Chunk`]s keep their block states in and [`ChunkLight`] its light.
//!
//! Most loaded chunks are one value throughout: open sky is all air in
//! full sky light, deep rock all stone in the dark. Measured at the
//! default radius (#71), 94% of the chunks' blocks and light were in such
//! chunks, 315 of 336 MiB. A uniform array holds no voxels at all. Most of
//! the rest hold a handful of values (a surface chunk: air, grass, dirt,
//! stone, a tuft or two), which a palette keeps as a table of the values
//! and 1, 2, 4 or 8 bits a voxel indexing it; only an array of more than
//! 256 values is dense, a whole value a voxel.
//!
//! The first voxel set to something else makes a uniform array a palette
//! of two; a value that doesn't fit widens it to the next width, or makes
//! it dense past 8 bits. [`compact`] goes the other way, once a frame for
//! the chunks that changed: to uniform if one value is left, or to the
//! narrowest palette that holds the values still used, so a chunk that's
//! dug out to air or relit evenly gives its memory back.

use std::ops::Index;

use bevy::prelude::*;

use super::{CHUNK_VOLUME, Chunk};
use crate::light::ChunkLight;

/// [`CHUNK_VOLUME`] values in [`Chunk::index_of`] order.
#[derive(Reflect, Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum ChunkArray<T> {
    /// Every voxel has this value; nothing else is kept.
    Uniform(T),
    /// A few values, and each voxel's index into them. It may hold values
    /// no voxel uses any more until [`ChunkArray::compact`] notices.
    Palette(Palette<T>),
    /// A value per voxel. It may still be few values until
    /// [`ChunkArray::compact`] notices.
    Dense(Vec<T>),
}

/// The most values a [`Palette`] holds, at 8 bits a voxel.
const MOST_VALUES: usize = 256;

/// Up to 256 values, and an index into them per voxel, packed `bits` (1,
/// 2, 4 or 8) to a voxel in words, so none straddles two.
#[derive(Reflect, Debug, Clone, PartialEq, serde::Serialize)]
pub struct Palette<T> {
    values: Vec<T>,
    bits: u8,
    words: Vec<u64>,
}

impl<T> Palette<T> {
    /// The words a palette of `bits` a voxel needs.
    fn word_count(bits: u8) -> usize {
        CHUNK_VOLUME * bits as usize / 64
    }

    /// The index at a voxel.
    #[inline]
    fn entry(&self, index: usize) -> usize {
        let bits = self.bits as usize;
        let bit = index * bits;
        let word = self.words[bit / 64];
        ((word >> (bit % 64)) & ((1 << bits) - 1)) as usize
    }

    /// Sets the index at a voxel.
    #[inline]
    fn set_entry(&mut self, index: usize, entry: usize) {
        let bits = self.bits as usize;
        let bit = index * bits;
        let mask = ((1u64 << bits) - 1) << (bit % 64);
        let word = &mut self.words[bit / 64];
        *word = (*word & !mask) | ((entry as u64) << (bit % 64)) & mask;
    }

    /// The narrowest width that indexes `count` values.
    fn bits_for(count: usize) -> u8 {
        match count {
            0..=2 => 1,
            3..=4 => 2,
            5..=16 => 4,
            _ => 8,
        }
    }

    /// The values `entries` index (one per voxel), at the narrowest width.
    fn from_entries(values: Vec<T>, entries: impl Iterator<Item = usize>) -> Self {
        let bits = Self::bits_for(values.len());
        let mut palette = Self {
            values,
            bits,
            words: vec![0; Self::word_count(bits)],
        };
        for (index, entry) in entries.enumerate() {
            palette.set_entry(index, entry);
        }
        palette
    }
}

impl<T: Copy + PartialEq> Palette<T> {
    /// The value at a voxel.
    #[inline]
    fn get(&self, index: usize) -> T {
        self.values[self.entry(index)]
    }

    /// The palette of `values` (one per voxel), if they're few enough.
    fn of(values: impl Iterator<Item = T> + Clone) -> Option<Self> {
        let mut found: Vec<T> = Vec::new();
        let mut last = 0;
        let mut entries = Vec::with_capacity(CHUNK_VOLUME);
        for value in values {
            // Runs of one value are the usual: try the last one first.
            if found.get(last) != Some(&value) {
                last = match found.iter().position(|v| *v == value) {
                    Some(entry) => entry,
                    None if found.len() == MOST_VALUES => return None,
                    None => {
                        found.push(value);
                        found.len() - 1
                    }
                };
            }
            entries.push(last);
        }
        Some(Self::from_entries(found, entries.into_iter()))
    }

    /// Sets the value at a voxel. Returns false, changing nothing, if it's
    /// a new value and the palette is full at 8 bits.
    #[inline]
    fn set(&mut self, index: usize, value: T) -> bool {
        let entry = match self.values.iter().position(|v| *v == value) {
            Some(entry) => entry,
            None => {
                if self.values.len() == 1 << self.bits {
                    if self.bits == 8 {
                        return false;
                    }
                    self.widen();
                }
                self.values.push(value);
                self.values.len() - 1
            }
        };
        self.set_entry(index, entry);
        true
    }

    /// Doubles the bits a voxel, keeping every voxel's value.
    fn widen(&mut self) {
        let mut wider = Self {
            values: std::mem::take(&mut self.values),
            bits: self.bits * 2,
            words: vec![0; Self::word_count(self.bits * 2)],
        };
        for index in 0..CHUNK_VOLUME {
            wider.set_entry(index, self.entry(index));
        }
        *self = wider;
    }

    /// The narrowest palette of the values voxels still use, if that's
    /// narrower than this one, or leaves out values; or the one value, if
    /// they all use it.
    fn compacted(&self) -> Option<ChunkArray<T>> {
        let mut used = [0u32; MOST_VALUES];
        for index in 0..CHUNK_VOLUME {
            used[self.entry(index)] += 1;
        }
        let kept: Vec<usize> = (0..self.values.len()).filter(|&e| used[e] > 0).collect();
        if let [only] = kept[..] {
            return Some(ChunkArray::Uniform(self.values[only]));
        }
        if kept.len() == self.values.len() {
            return None;
        }
        let mut renumbered = [0usize; MOST_VALUES];
        for (new, &old) in kept.iter().enumerate() {
            renumbered[old] = new;
        }
        let values = kept.iter().map(|&old| self.values[old]).collect();
        let entries = (0..CHUNK_VOLUME).map(|index| renumbered[self.entry(index)]);
        Some(ChunkArray::Palette(Self::from_entries(values, entries)))
    }

    fn heap_bytes(&self) -> usize {
        self.values.capacity() * size_of::<T>() + self.words.capacity() * size_of::<u64>()
    }
}

/// Checked as it's read, since a chunk sent over the network is: a width
/// that isn't 1, 2, 4 or 8, too few or too many words, too many values or
/// an index past them would panic reading it.
impl<'de, T: serde::Deserialize<'de>> serde::Deserialize<'de> for Palette<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        #[derive(serde::Deserialize)]
        struct Raw<T> {
            values: Vec<T>,
            bits: u8,
            words: Vec<u64>,
        }
        let Raw {
            values,
            bits,
            words,
        } = Raw::deserialize(deserializer)?;
        if ![1, 2, 4, 8].contains(&bits) {
            return Err(D::Error::custom(format!(
                "a palette of {bits} bits a voxel"
            )));
        }
        if words.len() != Self::word_count(bits) {
            return Err(D::Error::custom("a palette with the wrong number of words"));
        }
        if values.is_empty() || values.len() > 1 << bits {
            return Err(D::Error::custom(format!(
                "a palette of {} values at {bits} bits",
                values.len()
            )));
        }
        let palette = Self {
            values,
            bits,
            words,
        };
        if (0..CHUNK_VOLUME).any(|index| palette.entry(index) >= palette.values.len()) {
            return Err(D::Error::custom("a palette index past its values"));
        }
        Ok(palette)
    }
}

impl<T: Copy + PartialEq> ChunkArray<T> {
    /// The values in `values`, which must have [`CHUNK_VOLUME`] of them,
    /// kept as small as they allow.
    pub fn from_vec(values: Vec<T>) -> Self {
        assert_eq!(values.len(), CHUNK_VOLUME, "a chunk's worth of values");
        let mut array = Self::Dense(values);
        array.compact();
        array
    }

    /// The value at an index from [`Chunk::index_of`].
    #[inline]
    pub fn get(&self, index: usize) -> T {
        match self {
            Self::Uniform(value) => {
                assert!(index < CHUNK_VOLUME, "voxel {index} is outside the chunk");
                *value
            }
            Self::Palette(palette) => palette.get(index),
            Self::Dense(values) => values[index],
        }
    }

    /// Sets the value at an index, making the array a palette if it was
    /// uniform with another value, widening its palette if the value is
    /// new and doesn't fit, or dense if the palette is full.
    #[inline]
    pub fn set(&mut self, index: usize, value: T) {
        match self {
            Self::Uniform(current) => {
                assert!(index < CHUNK_VOLUME, "voxel {index} is outside the chunk");
                if *current != value {
                    let mut palette = Palette {
                        values: vec![*current, value],
                        bits: 1,
                        words: vec![0; Palette::<T>::word_count(1)],
                    };
                    palette.set_entry(index, 1);
                    *self = Self::Palette(palette);
                }
            }
            Self::Palette(palette) => {
                if !palette.set(index, value) {
                    let mut values: Vec<T> = (0..CHUNK_VOLUME).map(|i| palette.get(i)).collect();
                    values[index] = value;
                    *self = Self::Dense(values);
                }
            }
            Self::Dense(values) => values[index] = value,
        }
    }

    /// The one value every voxel has, if they all have the same.
    pub fn uniform(&self) -> Option<T> {
        match self {
            Self::Uniform(value) => Some(*value),
            Self::Palette(palette) => {
                let first = palette.entry(0);
                (1..CHUNK_VOLUME)
                    .all(|index| palette.entry(index) == first)
                    .then(|| palette.values[first])
            }
            Self::Dense(values) => values[1..]
                .iter()
                .all(|value| *value == values[0])
                .then_some(values[0]),
        }
    }

    /// Keeps the array as small as its values allow: uniform if they're
    /// all one value, else the narrowest palette of the values voxels use,
    /// if there are few enough. Returns whether it shrank.
    pub fn compact(&mut self) -> bool {
        let smaller = match self {
            Self::Uniform(_) => None,
            Self::Palette(palette) => palette.compacted(),
            Self::Dense(values) => match Palette::of(values.iter().copied()) {
                Some(palette) => match palette.values[..] {
                    [only] => Some(Self::Uniform(only)),
                    _ => Some(Self::Palette(palette)),
                },
                None => None,
            },
        };
        let shrank = smaller.is_some();
        if let Some(smaller) = smaller {
            *self = smaller;
        }
        shrank
    }

    /// Bytes held beside the array itself: none while it's uniform.
    pub fn heap_bytes(&self) -> usize {
        match self {
            Self::Uniform(_) => 0,
            Self::Palette(palette) => palette.heap_bytes(),
            Self::Dense(values) => values.capacity() * size_of::<T>(),
        }
    }
}

impl<T> ChunkArray<T> {
    /// Every value, in [`Chunk::index_of`] order.
    pub fn iter(&self) -> Iter<'_, T> {
        match self {
            Self::Uniform(value) => Iter::Uniform(std::iter::repeat_n(value, CHUNK_VOLUME)),
            Self::Palette(palette) => Iter::Palette(palette, 0..CHUNK_VOLUME),
            Self::Dense(values) => Iter::Dense(values.iter()),
        }
    }

    /// Always [`CHUNK_VOLUME`].
    pub fn len(&self) -> usize {
        CHUNK_VOLUME
    }

    pub fn is_empty(&self) -> bool {
        false
    }
}

impl<T: Copy + PartialEq> Index<usize> for ChunkArray<T> {
    type Output = T;

    fn index(&self, index: usize) -> &T {
        match self {
            Self::Uniform(value) => {
                assert!(index < CHUNK_VOLUME, "voxel {index} is outside the chunk");
                value
            }
            Self::Palette(palette) => &palette.values[palette.entry(index)],
            Self::Dense(values) => &values[index],
        }
    }
}

/// Equal when every voxel is, however each is kept.
impl<T: Copy + PartialEq> PartialEq for ChunkArray<T> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Uniform(a), Self::Uniform(b)) => a == b,
            (Self::Dense(a), Self::Dense(b)) => a == b,
            _ => self.iter().eq(other.iter()),
        }
    }
}

impl<T: Copy + Eq> Eq for ChunkArray<T> {}

impl<'a, T> IntoIterator for &'a ChunkArray<T> {
    type Item = &'a T;
    type IntoIter = Iter<'a, T>;

    fn into_iter(self) -> Iter<'a, T> {
        self.iter()
    }
}

/// The values of a [`ChunkArray`], in order.
#[derive(Debug, Clone)]
pub enum Iter<'a, T> {
    Uniform(std::iter::RepeatN<&'a T>),
    Palette(&'a Palette<T>, std::ops::Range<usize>),
    Dense(std::slice::Iter<'a, T>),
}

impl<'a, T> Iterator for Iter<'a, T> {
    type Item = &'a T;

    #[inline]
    fn next(&mut self) -> Option<&'a T> {
        match self {
            Self::Uniform(values) => values.next(),
            Self::Palette(palette, indices) => {
                let index = indices.next()?;
                Some(&palette.values[palette.entry(index)])
            }
            Self::Dense(values) => values.next(),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Self::Uniform(values) => values.size_hint(),
            Self::Palette(_, indices) => indices.size_hint(),
            Self::Dense(values) => values.size_hint(),
        }
    }
}

impl<T> ExactSizeIterator for Iter<'_, T> {}

/// Compacts the blocks and light of the chunks that changed this frame
/// (or spawned), which may have become one value throughout. Without
/// change detection, so nothing remeshes for it.
pub(super) fn compact_changed_chunks(
    mut blocks: Query<&mut Chunk, Changed<Chunk>>,
    mut light: Query<&mut ChunkLight, Changed<ChunkLight>>,
) {
    for mut chunk in &mut blocks {
        chunk.bypass_change_detection().compact();
    }
    for mut light in &mut light {
        light.bypass_change_detection().compact();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::BlockState;

    #[test]
    fn uniform_until_a_voxel_differs() {
        let mut array = ChunkArray::Uniform(BlockState::AIR);
        assert_eq!(array.heap_bytes(), 0);
        array.set(7, BlockState::AIR);
        assert!(matches!(array, ChunkArray::Uniform(_)), "same value");
        array.set(7, BlockState(3));
        assert!(matches!(&array, ChunkArray::Palette(p) if p.bits == 1));
        assert_eq!(array.get(7), BlockState(3));
        assert_eq!(array[6], BlockState::AIR);
        assert_eq!(array.get(CHUNK_VOLUME - 1), BlockState::AIR);
        // A bit a voxel, and the two values.
        assert_eq!(array.heap_bytes(), CHUNK_VOLUME / 8 + 2 * 2);
        assert_eq!(array.uniform(), None);
        assert!(!array.compact());
    }

    #[test]
    fn compacts_when_every_voxel_matches_again() {
        let mut array = ChunkArray::Uniform(BlockState::AIR);
        array.set(100, BlockState(3));
        array.set(100, BlockState::AIR);
        assert_eq!(array.uniform(), Some(BlockState::AIR));
        assert!(array.compact());
        assert!(matches!(array, ChunkArray::Uniform(BlockState::AIR)));
        assert_eq!(array.heap_bytes(), 0);
    }

    #[test]
    fn from_vec_keeps_one_value_uniform() {
        let same = ChunkArray::from_vec(vec![BlockState(2); CHUNK_VOLUME]);
        assert!(matches!(same, ChunkArray::Uniform(BlockState(2))));
        let mut values = vec![BlockState(2); CHUNK_VOLUME];
        values[0] = BlockState(1);
        let mixed = ChunkArray::from_vec(values.clone());
        assert!(matches!(&mixed, ChunkArray::Palette(p) if p.bits == 1));
        assert_eq!(mixed.iter().copied().collect::<Vec<_>>(), values);
        // Too many values for a palette stay dense.
        let many: Vec<BlockState> = (0..CHUNK_VOLUME).map(|i| BlockState(i as u16)).collect();
        let dense = ChunkArray::from_vec(many.clone());
        assert!(matches!(dense, ChunkArray::Dense(_)));
        assert_eq!(dense.iter().copied().collect::<Vec<_>>(), many);
    }

    /// The bits a voxel of a palette array, or `None` if it isn't one.
    fn bits(array: &ChunkArray<BlockState>) -> Option<u8> {
        match array {
            ChunkArray::Palette(palette) => Some(palette.bits),
            _ => None,
        }
    }

    /// Each new value that doesn't fit widens the palette to the next
    /// width, keeping every voxel's value, and past 256 values the array
    /// is dense; compacting goes back down to the narrowest width that
    /// holds the values still used, or to one value.
    #[test]
    fn palettes_grow_and_shrink_between_widths() {
        let mut array = ChunkArray::Uniform(BlockState(0));
        let mut expected = vec![BlockState(0); CHUNK_VOLUME];
        fn set(
            array: &mut ChunkArray<BlockState>,
            expected: &mut [BlockState],
            index: usize,
            value: u16,
        ) {
            array.set(index, BlockState(value));
            expected[index] = BlockState(value);
            assert!(array.iter().copied().eq(expected.iter().copied()));
        }
        // Voxels spread through the chunk, each a new value.
        let spot = |n: usize| (n * 97 + 13) % CHUNK_VOLUME;
        let widths = [(2, 1), (3, 2), (4, 2), (5, 4), (16, 4), (17, 8), (256, 8)];
        let mut values = 1;
        for (count, width) in widths {
            while values < count {
                set(&mut array, &mut expected, spot(values), values as u16);
                values += 1;
            }
            assert_eq!(bits(&array), Some(width), "{count} values");
        }
        assert_eq!(values, 256);
        set(&mut array, &mut expected, spot(256), 256);
        assert!(matches!(array, ChunkArray::Dense(_)));
        // Back to a palette, then narrower, as values go.
        set(&mut array, &mut expected, spot(256), 0);
        assert!(array.compact());
        assert_eq!(bits(&array), Some(8));
        assert!(!array.compact(), "nothing left to drop");
        for n in 5..256 {
            set(&mut array, &mut expected, spot(n), 0);
        }
        assert!(array.compact());
        assert_eq!(bits(&array), Some(4));
        for n in 2..5 {
            set(&mut array, &mut expected, spot(n), 0);
        }
        assert!(array.compact());
        assert_eq!(bits(&array), Some(1));
        assert_eq!(array.iter().copied().collect::<Vec<_>>(), expected);
        set(&mut array, &mut expected, spot(1), 0);
        assert!(array.compact());
        assert!(matches!(array, ChunkArray::Uniform(BlockState(0))));
    }

    /// A value no voxel uses any more is dropped from the palette when it
    /// compacts, even when the width stays.
    #[test]
    fn compacting_drops_unused_values() {
        let mut array = ChunkArray::Uniform(BlockState(0));
        array.set(1, BlockState(1));
        array.set(2, BlockState(2));
        array.set(2, BlockState(0));
        assert!(array.compact());
        let ChunkArray::Palette(palette) = &array else {
            panic!("{array:?}");
        };
        assert_eq!(palette.values, [BlockState(0), BlockState(1)]);
        assert_eq!(array.get(1), BlockState(1));
        assert_eq!(array.get(2), BlockState(0));
    }

    /// A palette round-trips through serde, and one whose parts don't fit
    /// together is refused rather than panicking when read.
    #[test]
    fn palettes_are_checked_when_decoded() {
        let mut array = ChunkArray::Uniform(BlockState(0));
        for n in 1..10u16 {
            array.set(n as usize * 31, BlockState(n));
        }
        let bytes = crate::net::encode(&array);
        let decoded: ChunkArray<BlockState> = crate::net::decode(&bytes).unwrap();
        assert_eq!(decoded, array);
        let ChunkArray::Palette(palette) = &array else {
            panic!("{array:?}");
        };
        let broken = |change: &dyn Fn(&mut Palette<BlockState>)| {
            let mut palette = palette.clone();
            change(&mut palette);
            let bytes = crate::net::encode(&ChunkArray::Palette(palette));
            crate::net::decode::<ChunkArray<BlockState>>(&bytes).is_err()
        };
        assert!(broken(&|p| p.bits = 3));
        assert!(broken(&|p| p.words.pop().map(drop).unwrap_or(())));
        assert!(broken(&|p| p.values.truncate(5)));
        assert!(broken(&|p| p.values.clear()));
        assert!(broken(&|p| p.values.extend([BlockState(99); 7])));
    }

    #[test]
    fn iterates_and_compares_by_value_however_kept() {
        let uniform = ChunkArray::Uniform(BlockState(5));
        let dense = ChunkArray::Dense(vec![BlockState(5); CHUNK_VOLUME]);
        assert_eq!(uniform, dense);
        assert_eq!(dense, uniform);
        assert_eq!(uniform.iter().len(), CHUNK_VOLUME);
        assert!(uniform.iter().all(|&state| state == BlockState(5)));
        let mut other = dense.clone();
        other.set(9, BlockState(1));
        assert_ne!(uniform, other);
        assert_ne!(other, uniform);
        assert_eq!(other.iter().nth(9), Some(&BlockState(1)));
    }

    #[test]
    #[should_panic(expected = "outside the chunk")]
    fn a_uniform_array_still_checks_its_bounds() {
        ChunkArray::Uniform(BlockState::AIR).get(CHUNK_VOLUME);
    }

    /// What the chunk's change detection said, frame by frame, to a
    /// system that runs before compaction (as meshing and lighting do).
    #[derive(Resource, Default)]
    struct SeenChanged(Vec<(bool, bool)>);

    fn record_changes(chunk: Single<(Ref<Chunk>, Ref<ChunkLight>)>, mut seen: ResMut<SeenChanged>) {
        let (chunk, light) = chunk.into_inner();
        seen.0.push((chunk.is_changed(), light.is_changed()));
    }

    /// Chunks that changed this frame are compacted, without marking them
    /// changed again, so nothing remeshes or relights for it next frame.
    #[test]
    fn compacts_changed_chunks() {
        let mut app = App::new();
        app.init_resource::<SeenChanged>()
            .add_systems(Update, record_changes)
            .add_systems(Last, compact_changed_chunks);
        let entity = app
            .world_mut()
            .spawn((Chunk::filled(BlockState::AIR), ChunkLight::default()))
            .id();
        // Clears the spawn's change.
        app.update();
        app.update();

        // An edit that ends where it began, through change detection.
        let mut chunk = app.world_mut().get_mut::<Chunk>(entity).unwrap();
        chunk.set(0, 0, 0, BlockState(2));
        chunk.set(0, 0, 0, BlockState::AIR);
        let mut light = app.world_mut().get_mut::<ChunkLight>(entity).unwrap();
        light.set_at(IVec3::ZERO, crate::light::Light(15));
        light.set_at(IVec3::ZERO, crate::light::Light::DARK);
        assert!(matches!(
            app.world().get::<Chunk>(entity).unwrap().voxels(),
            ChunkArray::Palette(_)
        ));
        app.update();
        let world = app.world();
        assert!(matches!(
            world.get::<Chunk>(entity).unwrap().voxels(),
            ChunkArray::Uniform(BlockState::AIR)
        ));
        assert!(matches!(
            world.get::<ChunkLight>(entity).unwrap().levels(),
            ChunkArray::Uniform(_)
        ));

        // Nothing touched it since.
        app.update();
        assert_eq!(
            app.world().resource::<SeenChanged>().0,
            [(true, true), (false, false), (true, true), (false, false)]
        );
    }
}
