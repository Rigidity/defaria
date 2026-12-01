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
//! A palette is the form an array rests in, not one it's written in: the
//! first voxel set to another value makes a uniform array dense, as does
//! writing to a palette, so the systems that write a lot (light spreading
//! through a chunk, a big edit) write a value a voxel at full speed.
//! Searching a palette for each value written cost them a quarter more
//! time, measured on the big `fill`s of `scenarios/chunk-storage.txt`.
//! [`compact`] goes the other way: to uniform if one value is left, or
//! to the narrowest palette of the values still used. It runs on a chunk
//! once it has been left alone for [`QUIET_FRAMES`]
//! ([`compact_quiet_chunks`]), so a chunk being edited frame after frame
//! stays dense, and one that's dug out to air, relit evenly or left alone
//! gives its memory back.
//!
//! [`compact`]: ChunkArray::compact

use std::ops::Index;

use bevy::{ecs::entity::EntityHashMap, prelude::*};

use super::{CHUNK_VOLUME, Chunk};
use crate::light::ChunkLight;

/// [`CHUNK_VOLUME`] values in [`Chunk::index_of`] order.
#[derive(Reflect, Debug, Clone, serde::Serialize)]
pub enum ChunkArray<T> {
    /// Every voxel has this value; nothing else is kept.
    Uniform(T),
    /// A few values, and each voxel's index into them. Made only by
    /// [`ChunkArray::compact`], with no values unused.
    Palette(Palette<T>),
    /// A value per voxel. It may still be few values until
    /// [`ChunkArray::compact`] notices.
    Dense(Vec<T>),
}

/// The most values a [`Palette`] holds, at 8 bits a voxel.
const MOST_VALUES: usize = 256;

/// Up to 256 values, and an index into them per voxel, packed `bits` (1,
/// 2, 4 or 8) to a voxel in words, so none straddles two.
#[derive(Reflect, Debug, Clone, PartialEq)]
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
    fn from_entries(mut values: Vec<T>, entries: impl Iterator<Item = usize>) -> Self {
        values.shrink_to_fit();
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

    /// The narrowest palette of the values voxels still use, if that
    /// leaves out values; or the one value, if they all use it.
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

/// A palette as it's sent: its words as bytes, little-endian, so each
/// takes the bytes it's kept in (postcard would write a `u64` as up to
/// ten).
#[derive(serde::Deserialize)]
struct RawPalette<T> {
    values: Vec<T>,
    bits: u8,
    #[serde(deserialize_with = "serde_bytes_vec::deserialize")]
    words: Vec<u8>,
}

/// A `Vec<u8>` as one run of bytes rather than a sequence of them.
mod serde_bytes_vec {
    pub struct Bytes<'a>(pub &'a [u8]);

    impl serde::Serialize for Bytes<'_> {
        fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            s.serialize_bytes(self.0)
        }
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = Vec<u8>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("bytes")
            }
            fn visit_bytes<E: serde::de::Error>(self, v: &[u8]) -> Result<Vec<u8>, E> {
                Ok(v.to_vec())
            }
            fn visit_byte_buf<E: serde::de::Error>(self, v: Vec<u8>) -> Result<Vec<u8>, E> {
                Ok(v)
            }
        }
        d.deserialize_bytes(Visitor)
    }
}

impl<T: serde::Serialize> serde::Serialize for Palette<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let words: Vec<u8> = self.words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let mut raw = serializer.serialize_struct("RawPalette", 3)?;
        raw.serialize_field("values", &self.values)?;
        raw.serialize_field("bits", &self.bits)?;
        raw.serialize_field("words", &serde_bytes_vec::Bytes(&words))?;
        raw.end()
    }
}

/// Checked as it's read, since a chunk sent over the network is: a width
/// that isn't 1, 2, 4 or 8, too few or too many words, too many values or
/// an index past them would panic reading it.
impl<'de, T: serde::Deserialize<'de>> serde::Deserialize<'de> for Palette<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let RawPalette {
            values,
            bits,
            words,
        } = RawPalette::deserialize(deserializer)?;
        if ![1, 2, 4, 8].contains(&bits) {
            return Err(D::Error::custom(format!(
                "a palette of {bits} bits a voxel"
            )));
        }
        if words.len() != Self::word_count(bits) * 8 {
            return Err(D::Error::custom("a palette with the wrong number of words"));
        }
        if values.is_empty() || values.len() > 1 << bits {
            return Err(D::Error::custom(format!(
                "a palette of {} values at {bits} bits",
                values.len()
            )));
        }
        let words = (words.as_chunks::<8>().0.iter())
            .map(|&bytes| u64::from_le_bytes(bytes))
            .collect();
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

/// Checked as it's read, as [`Palette`] is: a dense array of other than
/// [`CHUNK_VOLUME`] values would panic reading it.
impl<'de, T: serde::Deserialize<'de>> serde::Deserialize<'de> for ChunkArray<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        /// [`ChunkArray`] as it's sent.
        #[derive(serde::Deserialize)]
        #[serde(rename = "ChunkArray")]
        enum Raw<T> {
            Uniform(T),
            Palette(Palette<T>),
            Dense(Vec<T>),
        }
        Ok(match Raw::deserialize(deserializer)? {
            Raw::Uniform(value) => Self::Uniform(value),
            Raw::Palette(palette) => Self::Palette(palette),
            Raw::Dense(values) if values.len() == CHUNK_VOLUME => Self::Dense(values),
            Raw::Dense(values) => {
                return Err(serde::de::Error::custom(format!(
                    "a chunk of {} values",
                    values.len()
                )));
            }
        })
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

    /// Sets the value at an index, making the array dense if it was
    /// uniform or a palette, with a value other than the one there (see
    /// the module docs).
    #[inline]
    pub fn set(&mut self, index: usize, value: T) {
        match self {
            Self::Uniform(current) => {
                assert!(index < CHUNK_VOLUME, "voxel {index} is outside the chunk");
                if *current != value {
                    let mut values = vec![*current; CHUNK_VOLUME];
                    values[index] = value;
                    *self = Self::Dense(values);
                }
            }
            Self::Palette(palette) => {
                if palette.get(index) != value {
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

    /// Makes the array as small as its values allow: uniform if they're
    /// all one value, else the narrowest palette of the values voxels use,
    /// if there are 256 or fewer. Returns whether it shrank.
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

/// How many frames a chunk's blocks or light are left alone before they're
/// compacted: a second at 60 frames a second, so a chunk edited or relit
/// frame after frame isn't packed between frames, only to be unpacked
/// again.
pub const QUIET_FRAMES: u32 = 60;

/// The chunks whose blocks or light changed, and the frame each last did,
/// waiting to be compacted.
#[derive(Default)]
pub(super) struct Unsettled {
    frame: u32,
    blocks: EntityHashMap<u32>,
    light: EntityHashMap<u32>,
}

/// Compacts the blocks and light of the chunks that have been left alone
/// for [`QUIET_FRAMES`] since they changed (or spawned). Without change
/// detection, so nothing remeshes for it.
pub(super) fn compact_quiet_chunks(
    mut unsettled: Local<Unsettled>,
    mut blocks: Query<(Entity, Mut<Chunk>)>,
    mut light: Query<(Entity, Mut<ChunkLight>)>,
) {
    let unsettled = &mut *unsettled;
    unsettled.frame = unsettled.frame.wrapping_add(1);
    let frame = unsettled.frame;
    settle(&mut unsettled.blocks, frame, &mut blocks, Chunk::compact);
    settle(&mut unsettled.light, frame, &mut light, ChunkLight::compact);
}

/// Notes which of `query`'s components changed this frame, and compacts
/// those left alone long enough.
fn settle<C: Component<Mutability = bevy::ecs::component::Mutable>>(
    changed: &mut EntityHashMap<u32>,
    frame: u32,
    query: &mut Query<(Entity, Mut<C>)>,
    compact: fn(&mut C) -> bool,
) {
    // Through `Mut` only to ask whether it changed: that doesn't change it.
    for (entity, component) in query.iter_mut() {
        if component.is_changed() {
            changed.insert(entity, frame);
        }
    }
    changed.retain(|&entity, &mut last| {
        if frame.wrapping_sub(last) < QUIET_FRAMES {
            return true;
        }
        if let Ok((_, mut component)) = query.get_mut(entity) {
            compact(component.bypass_change_detection());
        }
        false
    });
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
        assert!(matches!(array, ChunkArray::Dense(_)), "written dense");
        assert_eq!(array.get(7), BlockState(3));
        assert_eq!(array[6], BlockState::AIR);
        assert_eq!(array.get(CHUNK_VOLUME - 1), BlockState::AIR);
        assert_eq!(array.heap_bytes(), CHUNK_VOLUME * 2);
        assert_eq!(array.uniform(), None);
        // At rest, a bit a voxel and the two values.
        assert!(array.compact());
        assert!(matches!(&array, ChunkArray::Palette(p) if p.bits == 1));
        assert_eq!(array.heap_bytes(), CHUNK_VOLUME / 8 + 2 * 2);
        assert_eq!(array.get(7), BlockState(3));
        assert_eq!(array.uniform(), None);
        assert!(!array.compact(), "already as small as it gets");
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

    /// Compacting picks the narrowest width that holds the values used:
    /// a palette grows a width as values are added and shrinks as they go,
    /// each time it's compacted, and past 256 values the array stays dense.
    /// Writing a new value to a palette makes it dense, keeping every
    /// voxel's value; writing the value already there changes nothing.
    #[test]
    fn palettes_grow_and_shrink_between_widths() {
        let mut array = ChunkArray::Uniform(BlockState(0));
        let mut expected = vec![BlockState(0); CHUNK_VOLUME];
        // Voxels spread through the chunk, each to be a new value.
        let spot = |n: usize| (n * 97 + 13) % CHUNK_VOLUME;
        let mut set = |array: &mut ChunkArray<BlockState>, n: usize, value: u16| {
            array.set(spot(n), BlockState(value));
            expected[spot(n)] = BlockState(value);
            assert!(array.iter().copied().eq(expected.iter().copied()));
        };
        let widths = [(2, 1), (3, 2), (4, 2), (5, 4), (16, 4), (17, 8), (256, 8)];
        let mut values = 1;
        for (count, width) in widths {
            while values < count {
                set(&mut array, values, values as u16);
                values += 1;
            }
            assert!(array.compact(), "{count} values");
            assert_eq!(bits(&array), Some(width), "{count} values");
            set(&mut array, 1, 1);
            assert_eq!(bits(&array), Some(width), "the same value written");
        }
        set(&mut array, 256, 256);
        assert!(matches!(array, ChunkArray::Dense(_)));
        assert!(!array.compact(), "257 values stay dense");
        // Narrower again as values go.
        set(&mut array, 256, 0);
        let shrinking = [(256, 8), (16, 4), (5, 4), (4, 2), (2, 1)];
        for (count, width) in shrinking {
            while values > count {
                values -= 1;
                set(&mut array, values, 0);
            }
            assert!(array.compact(), "{count} values");
            assert_eq!(bits(&array), Some(width), "{count} values");
        }
        set(&mut array, 1, 0);
        assert!(array.compact());
        assert!(matches!(array, ChunkArray::Uniform(BlockState(0))));
    }

    /// A palette round-trips through serde, and one whose parts don't fit
    /// together is refused rather than panicking when read.
    #[test]
    fn palettes_are_checked_when_decoded() {
        let mut array = ChunkArray::Uniform(BlockState(0));
        for n in 1..10u16 {
            array.set(n as usize * 31, BlockState(n));
        }
        array.compact();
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
        // Dense arrays need a chunk's worth.
        let short = ChunkArray::Dense(vec![BlockState(1); 10]);
        let decoded = crate::net::decode::<ChunkArray<BlockState>>(&crate::net::encode(&short));
        assert!(decoded.is_err());
        let full = ChunkArray::Dense(vec![BlockState(1); CHUNK_VOLUME]);
        let decoded = crate::net::decode::<ChunkArray<BlockState>>(&crate::net::encode(&full));
        assert_eq!(decoded, Ok(full));
        // A palette is sent in about the bytes it's kept in.
        assert!(bytes.len() <= array.heap_bytes() + 16, "{}", bytes.len());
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

    /// Chunks are compacted once left alone for [`QUIET_FRAMES`] since
    /// they last changed, without marking them changed again, so nothing
    /// remeshes or relights for it; one changed every frame stays dense.
    #[test]
    fn compacts_quiet_chunks() {
        let mut app = App::new();
        app.init_resource::<SeenChanged>()
            .add_systems(Update, record_changes)
            .add_systems(Last, compact_quiet_chunks);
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
        let dense = |app: &App| {
            let world = app.world();
            (
                matches!(
                    world.get::<Chunk>(entity).unwrap().voxels(),
                    ChunkArray::Dense(_)
                ),
                matches!(
                    world.get::<ChunkLight>(entity).unwrap().levels(),
                    ChunkArray::Dense(_)
                ),
            )
        };
        assert_eq!(dense(&app), (true, true));
        // The light is written again every frame for a while.
        for frame in 0..QUIET_FRAMES * 2 {
            if frame < QUIET_FRAMES {
                let mut light = app.world_mut().get_mut::<ChunkLight>(entity).unwrap();
                light.set_at(IVec3::ZERO, crate::light::Light::DARK);
            }
            app.update();
            let blocks_quiet = frame >= QUIET_FRAMES;
            let light_quiet = frame >= QUIET_FRAMES * 2 - 1;
            assert_eq!(dense(&app), (!blocks_quiet, !light_quiet), "frame {frame}");
        }
        let world = app.world();
        assert!(matches!(
            world.get::<Chunk>(entity).unwrap().voxels(),
            ChunkArray::Uniform(BlockState::AIR)
        ));
        assert!(matches!(
            world.get::<ChunkLight>(entity).unwrap().levels(),
            ChunkArray::Uniform(_)
        ));

        // Nothing marked it changed but the edits.
        app.update();
        let seen = &app.world().resource::<SeenChanged>().0;
        assert_eq!(seen[..3], [(true, true), (false, false), (true, true)]);
        assert!(seen[3..].iter().all(|&(blocks, _)| !blocks), "{seen:?}");
        let light_changes = seen.iter().filter(|&&(_, light)| light).count();
        assert_eq!(light_changes as u32, 2 + QUIET_FRAMES - 1, "{seen:?}");
    }
}
