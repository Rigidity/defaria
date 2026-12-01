//! Region files: a cube of [`REGION_SIZE`]³ chunks' saved blobs in one
//! file, so a world is a few hundred files rather than a file per chunk.
//! See `docs/world-format.md`.
//!
//! A region file is a small header, a table with one entry per chunk that's
//! been saved, and the chunks' blobs (from `chunk`) one after another.
//! Chunks are stored as they are, already compressed, so the table can be
//! read and a chunk found without touching the others. After the blobs
//! come the chunks' surface leaves (where the sky stops in each of their
//! columns, see `light::surface`), so the surface tracker reads a saved
//! chunk's without decoding it.

use bevy::{platform::collections::HashMap, prelude::*};

use super::chunk::Reader;
use crate::light::surface::Leaf;

/// Chunks along each side of a region.
pub const REGION_SIZE: i32 = 16;
/// The first bytes of every region file.
const MAGIC: &[u8; 4] = b"DFRG";
/// The region file format this build writes.
pub const REGION_FORMAT: u16 = 2;

/// The region holding a chunk, and the chunk's index within it.
pub fn split(chunk: IVec3) -> (IVec3, u16) {
    let region = chunk.div_euclid(IVec3::splat(REGION_SIZE));
    let local = chunk.rem_euclid(IVec3::splat(REGION_SIZE));
    let index = (local.y * REGION_SIZE + local.z) * REGION_SIZE + local.x;
    (region, index as u16)
}

/// The chunk at `index` in `region`: the inverse of [`split`].
#[cfg(any(test, feature = "test-support"))]
pub fn join(region: IVec3, index: u16) -> IVec3 {
    let (index, size) = (index as i32, REGION_SIZE);
    region * size + IVec3::new(index % size, index / (size * size), index / size % size)
}

/// The region's file name in the world's `regions` folder.
pub fn file_name(region: IVec3) -> String {
    format!("r.{}.{}.{}.dfr", region.x, region.y, region.z)
}

/// The region a file in the `regions` folder named by [`file_name`] holds.
pub fn parse_file_name(name: &str) -> Option<IVec3> {
    let mut parts = name.strip_prefix("r.")?.strip_suffix(".dfr")?.split('.');
    let mut next = || parts.next()?.parse().ok();
    let region = IVec3::new(next()?, next()?, next()?);
    parts.next().is_none().then_some(region)
}

/// Writes a region file holding `chunks` (their blobs) and their surface
/// leaves (none for one with no stop), by index.
pub fn encode(chunks: &HashMap<u16, impl AsRef<[u8]>>, leaves: &HashMap<u16, Leaf>) -> Vec<u8> {
    let mut indices: Vec<u16> = chunks.keys().copied().collect();
    indices.sort_unstable();
    let header = 4 + 2 + 2 + 4;
    let table = indices.len() * 10;
    let total = header + table + chunks.values().map(|b| b.as_ref().len()).sum::<usize>();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&REGION_FORMAT.to_le_bytes());
    out.extend_from_slice(&(REGION_SIZE as u16).to_le_bytes());
    out.extend_from_slice(&(indices.len() as u32).to_le_bytes());
    let mut offset = (header + table) as u32;
    for &index in &indices {
        let len = chunks[&index].as_ref().len() as u32;
        out.extend_from_slice(&index.to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        offset += len;
    }
    for &index in &indices {
        out.extend_from_slice(chunks[&index].as_ref());
    }
    let mut stops: Vec<(&u16, &Leaf)> = leaves
        .iter()
        .filter(|&(index, leaf)| chunks.contains_key(index) && !leaf.is_empty())
        .collect();
    stops.sort_unstable_by_key(|(index, _)| **index);
    out.extend_from_slice(&(stops.len() as u32).to_le_bytes());
    for (index, leaf) in stops {
        out.extend_from_slice(&index.to_le_bytes());
        leaf.encode(&mut out);
    }
    out
}

/// Whether `data` is a region file in a newer format than this build
/// reads: not damaged, but not this build's to read (or overwrite).
pub fn is_newer(data: &[u8]) -> bool {
    data.len() >= 6 && &data[..4] == MAGIC && u16::from_le_bytes([data[4], data[5]]) > REGION_FORMAT
}

/// A region file's contents: each saved chunk's blob and surface leaf (none
/// for one with no stop), by index.
pub type Decoded = (HashMap<u16, Vec<u8>>, HashMap<u16, Leaf>);

/// Reads a region file written by [`encode`].
pub fn decode(data: &[u8]) -> Result<Decoded, String> {
    let mut reader = Reader::new(data);
    if reader.bytes(4)? != MAGIC {
        return Err("not a region file".into());
    }
    let format = u16_at(&mut reader)?;
    if format != REGION_FORMAT {
        return Err(format!(
            "region format {format} isn't one this build reads (it reads {REGION_FORMAT})"
        ));
    }
    let size = u16_at(&mut reader)?;
    if size as i32 != REGION_SIZE {
        return Err(format!("region is {size} chunks wide, not {REGION_SIZE}"));
    }
    let count = u32_at(&mut reader)? as usize;
    let capacity = REGION_SIZE.pow(3) as usize;
    if count > capacity {
        return Err(format!("region lists {count} chunks"));
    }
    let mut chunks = HashMap::with_capacity(count);
    let mut end = 4 + 2 + 2 + 4 + count * 10;
    for _ in 0..count {
        let index = u16_at(&mut reader)?;
        let offset = u32_at(&mut reader)? as usize;
        let len = u32_at(&mut reader)? as usize;
        if index as usize >= capacity {
            return Err(format!("chunk index {index} is outside the region"));
        }
        let blob = offset
            .checked_add(len)
            .and_then(|end| data.get(offset..end))
            .ok_or("a chunk runs past the end of the file")?;
        end = end.max(offset + len);
        chunks.insert(index, blob.to_vec());
    }
    let mut reader = Reader::new(data.get(end..).ok_or("the leaves are missing")?);
    let stops = u32_at(&mut reader)? as usize;
    let mut leaves = HashMap::with_capacity(stops.min(capacity));
    for _ in 0..stops {
        let index = u16_at(&mut reader)?;
        if !chunks.contains_key(&index) {
            return Err(format!("a leaf for chunk {index}, which isn't saved"));
        }
        leaves.insert(index, Leaf::decode(&mut reader)?);
    }
    if !reader.is_done() {
        return Err("bytes after the leaves".into());
    }
    Ok((chunks, leaves))
}

fn u16_at(reader: &mut Reader) -> Result<u16, String> {
    Ok(u16::from_le_bytes(reader.bytes(2)?.try_into().unwrap()))
}

fn u32_at(reader: &mut Reader) -> Result<u32, String> {
    Ok(u32::from_le_bytes(reader.bytes(4)?.try_into().unwrap()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_split_into_regions() {
        assert_eq!(split(IVec3::ZERO), (IVec3::ZERO, 0));
        assert_eq!(split(IVec3::new(15, 0, 1)), (IVec3::ZERO, 31));
        assert_eq!(split(IVec3::new(0, 1, 0)), (IVec3::ZERO, 256));
        assert_eq!(
            split(IVec3::new(16, -1, -17)),
            (IVec3::new(1, -1, -2), 15 * 256 + 15 * 16)
        );
        for chunk in [IVec3::new(-40, 7, 70), IVec3::new(5, -500, -5), IVec3::ZERO] {
            let (region, index) = split(chunk);
            assert!((index as i32) < REGION_SIZE.pow(3));
            assert_eq!(join(region, index), chunk);
        }
        assert_eq!(file_name(IVec3::new(-1, 3, 0)), "r.-1.3.0.dfr");
        assert_eq!(parse_file_name("r.-1.3.0.dfr"), Some(IVec3::new(-1, 3, 0)));
        for name in [
            "r.1.2.dfr",
            "r.1.2.3.4.dfr",
            "r.1.2.3.dfr.tmp",
            "r.a.2.3.dfr",
        ] {
            assert_eq!(parse_file_name(name), None, "{name}");
        }
    }

    #[test]
    fn regions_round_trip() {
        let chunks: HashMap<u16, Vec<u8>> =
            [(0, vec![1, 2, 3]), (4095, vec![9; 300]), (77, vec![])]
                .into_iter()
                .collect();
        let mut leaf = Leaf::Uniform(16);
        leaf.set(2, 3, 4);
        let leaves: HashMap<u16, Leaf> = [(0, Leaf::Uniform(16)), (77, leaf), (4095, Leaf::EMPTY)]
            .into_iter()
            .collect();
        let file = encode(&chunks, &leaves);
        let (read, read_leaves) = decode(&file).unwrap();
        assert_eq!(read, chunks);
        // Empty leaves aren't kept.
        assert_eq!(read_leaves.len(), 2);
        assert_eq!(read_leaves[&77], leaves[&77]);
        let empty: HashMap<u16, Vec<u8>> = HashMap::new();
        assert_eq!(decode(&encode(&empty, &HashMap::new())).unwrap().0, empty);
    }

    #[test]
    fn bad_regions_are_errors_not_panics() {
        let chunks: HashMap<u16, Vec<u8>> = [(5, vec![1, 2, 3])].into_iter().collect();
        let leaves: HashMap<u16, Leaf> = [(5, Leaf::Uniform(3))].into_iter().collect();
        let file = encode(&chunks, &leaves);
        assert!(decode(&file[..file.len() - 1]).is_err(), "truncated leaf");
        let mut extra = file.clone();
        extra.push(0);
        assert!(decode(&extra).is_err(), "bytes after the leaves");
        assert!(decode(b"").is_err());
        assert!(decode(b"NOPE\x01\x00\x10\x00\x00\x00\x00\x00").is_err());
        let blobs_only = file.len() - 4 - 2 - 2;
        assert!(decode(&file[..blobs_only - 1]).is_err(), "truncated blob");
        assert!(decode(&file[..14]).is_err(), "truncated table");
        assert!(!is_newer(&file));
        let mut newer = file.clone();
        newer[4] = 3;
        assert!(decode(&newer).unwrap_err().contains("format 3"));
        assert!(is_newer(&newer));
        assert!(!is_newer(b"garbage"));
    }
}
