//! A square of the map: the colour and height of the top of the land in
//! each of its columns, and which of them are known, as it's kept in
//! memory and in its file (`docs/world-format.md`, "The map").

use bevy::prelude::*;
use defaria_core::world::CHUNK_SIZE;

/// Columns along each side of a tile.
pub const TILE_SIZE: i32 = 128;
/// Chunk columns along each side of a tile.
pub const TILE_CHUNKS: i32 = TILE_SIZE / CHUNK_SIZE as i32;
const COLUMNS: usize = (TILE_SIZE * TILE_SIZE) as usize;

/// The first bytes of every tile's file.
const MAGIC: &[u8; 4] = b"DFMT";
/// The tile format this build writes.
pub const TILE_FORMAT: u16 = 1;
/// The bytes of a tile before they're compressed.
const RAW_BYTES: usize = COLUMNS * 5;
/// How hard tiles are compressed, 0 to 10: quick, as they're written often.
const COMPRESSION: u8 = 3;

/// The top of the land in one column, as the map draws it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Top {
    /// The highest block's colour (with any fluid over it), in sRGB.
    pub color: [u8; 3],
    /// The voxel it's in.
    pub height: i16,
}

/// The height kept for a column nothing is known of.
const NO_HEIGHT: i16 = i16::MIN;

/// A [`TILE_SIZE`]-square piece of the map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapTile {
    colors: Vec<[u8; 3]>,
    heights: Vec<i16>,
}

impl Default for MapTile {
    fn default() -> Self {
        Self {
            colors: vec![[0; 3]; COLUMNS],
            heights: vec![NO_HEIGHT; COLUMNS],
        }
    }
}

/// Why a tile's file can't be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TileError {
    /// It's of a newer format than this build knows: left alone.
    Newer(u16),
    Damaged(&'static str),
}

/// The tile holding chunk column `chunk`, and the column's place in it.
pub fn tile_of_chunk(chunk: IVec2) -> (IVec2, IVec2) {
    let size = IVec2::splat(TILE_CHUNKS);
    (chunk.div_euclid(size), chunk.rem_euclid(size))
}

fn column_index(x: i32, z: i32) -> usize {
    debug_assert!((0..TILE_SIZE).contains(&x) && (0..TILE_SIZE).contains(&z));
    (z * TILE_SIZE + x) as usize
}

impl MapTile {
    /// The top of the column at `x`, `z` in the tile, if it's known.
    pub fn top(&self, x: i32, z: i32) -> Option<Top> {
        let index = column_index(x, z);
        let height = self.heights[index];
        (height != NO_HEIGHT).then(|| Top {
            color: self.colors[index],
            height,
        })
    }

    /// Sets the top of the column at `x`, `z` in the tile, and returns
    /// whether that changed anything.
    pub fn set(&mut self, x: i32, z: i32, top: Top) -> bool {
        let index = column_index(x, z);
        let height = top.height.max(NO_HEIGHT + 1);
        let changed = (self.colors[index], self.heights[index]) != (top.color, height);
        self.colors[index] = top.color;
        self.heights[index] = height;
        changed
    }

    /// Its file.
    pub fn encode(&self) -> Vec<u8> {
        let mut raw = Vec::with_capacity(RAW_BYTES);
        // Each height as what it adds to the one before, and the high and
        // low bytes apart, as the colours' are: that compresses far better.
        let mut deltas = Vec::with_capacity(COLUMNS);
        let mut before = 0i16;
        for &height in &self.heights {
            deltas.push(height.wrapping_sub(before));
            before = height;
        }
        raw.extend(deltas.iter().map(|delta| delta.to_le_bytes()[0]));
        raw.extend(deltas.iter().map(|delta| delta.to_le_bytes()[1]));
        for channel in 0..3 {
            raw.extend(self.colors.iter().map(|color| color[channel]));
        }
        let mut out = MAGIC.to_vec();
        out.extend(TILE_FORMAT.to_le_bytes());
        out.extend(miniz_oxide::deflate::compress_to_vec(&raw, COMPRESSION));
        out
    }

    /// The tile in a file's `bytes`.
    pub fn decode(bytes: &[u8]) -> Result<Self, TileError> {
        let body = (bytes.strip_prefix(MAGIC)).ok_or(TileError::Damaged("it isn't a map tile"))?;
        let (format, body) =
            (body.split_first_chunk::<2>()).ok_or(TileError::Damaged("it's cut short"))?;
        match u16::from_le_bytes(*format) {
            TILE_FORMAT => {}
            format if format > TILE_FORMAT => return Err(TileError::Newer(format)),
            _ => return Err(TileError::Damaged("it's of no known format")),
        }
        let raw = miniz_oxide::inflate::decompress_to_vec_with_limit(body, RAW_BYTES)
            .map_err(|_| TileError::Damaged("it doesn't decompress"))?;
        if raw.len() != RAW_BYTES {
            return Err(TileError::Damaged("it's the wrong size"));
        }
        let plane = |i: usize| &raw[i * COLUMNS..(i + 1) * COLUMNS];
        let mut before = 0i16;
        let heights = (plane(0).iter().zip(plane(1)))
            .map(|(&low, &high)| {
                before = before.wrapping_add(i16::from_le_bytes([low, high]));
                before
            })
            .collect();
        let colors = (plane(2).iter().zip(plane(3)).zip(plane(4)))
            .map(|((&r, &g), &b)| [r, g, b])
            .collect();
        Ok(Self { colors, heights })
    }
}

/// How much a column a block higher or lower than the ones north and west
/// of it is lightened or darkened, and the most it is.
const RELIEF: f32 = 0.07;
const MOST_RELIEF: f32 = 0.24;
/// How solid distant land is, of 255: fainter than what's explored.
const DISTANT_ALPHA: u8 = 120;

/// The tile as an image: sRGB RGBA8, clear where nothing's known, with
/// slopes facing north and west lightened and those facing away darkened.
/// `north` and `west` are the tiles there, for the edges. `distant` gives
/// the colour of distant land in a column, shown where nothing's explored.
pub fn paint(
    tile: Option<&MapTile>,
    north: Option<&MapTile>,
    west: Option<&MapTile>,
    distant: impl Fn(i32, i32) -> Option<[u8; 3]>,
) -> Vec<u8> {
    let height = |x: i32, z: i32| {
        let top = match (x, z) {
            (_, -1) => north?.top(x, TILE_SIZE - 1),
            (-1, _) => west?.top(TILE_SIZE - 1, z),
            _ => tile?.top(x, z),
        };
        top.map(|top| f32::from(top.height))
    };
    let mut pixels = Vec::with_capacity(COLUMNS * 4);
    for z in 0..TILE_SIZE {
        for x in 0..TILE_SIZE {
            let Some(top) = tile.and_then(|tile| tile.top(x, z)) else {
                pixels.extend(match distant(x, z) {
                    Some([r, g, b]) => [r, g, b, DISTANT_ALPHA],
                    None => [0; 4],
                });
                continue;
            };
            let here = f32::from(top.height);
            let rise = |other: Option<f32>| here - other.unwrap_or(here);
            let slope = rise(height(x, z - 1)) + rise(height(x - 1, z));
            let light = 1.0 + (slope * RELIEF).clamp(-MOST_RELIEF, MOST_RELIEF);
            let [r, g, b] = top.color.map(|c| (f32::from(c) * light).min(255.0) as u8);
            pixels.extend([r, g, b, 255]);
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tile of hills in two of its chunk columns.
    fn hills() -> MapTile {
        let mut tile = MapTile::default();
        for cell in [IVec2::ZERO, IVec2::new(3, 7)] {
            for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
                let top = Top {
                    color: [x as u8, z as u8, 200],
                    height: (x * z - 90) as i16,
                };
                tile.set(cell.x * 16 + x, cell.y * 16 + z, top);
            }
        }
        tile
    }

    #[test]
    fn tiles_come_back_from_their_files() {
        let tile = hills();
        let file = tile.encode();
        assert!(file.len() < 4000, "{} bytes", file.len());
        assert_eq!(MapTile::decode(&file), Ok(tile.clone()));
        assert_eq!(tile.top(0, 0).unwrap().height, -90);
        assert_eq!(tile.top(16, 0), None);
    }

    /// A file that's cut short, not a tile's, or a newer build's is an
    /// error that says which, never a panic.
    #[test]
    fn bad_files_are_refused() {
        let file = hills().encode();
        for len in 0..file.len() {
            assert!(matches!(
                MapTile::decode(&file[..len]),
                Err(TileError::Damaged(_))
            ));
        }
        let mut newer = file.clone();
        newer[4] = 99;
        assert_eq!(MapTile::decode(&newer), Err(TileError::Newer(99)));
    }

    /// Setting a column says whether it changed, and what's too low to
    /// keep is kept as the lowest there is, not as unknown.
    #[test]
    fn setting_a_column_says_if_it_changed() {
        let mut tile = MapTile::default();
        let top = Top {
            color: [1, 2, 3],
            height: i16::MIN,
        };
        assert!(tile.set(5, 6, top));
        assert!(!tile.set(5, 6, top));
        assert_eq!(tile.top(5, 6).unwrap().height, i16::MIN + 1);
    }

    #[test]
    fn chunks_are_in_their_tiles() {
        let of = |x, z| tile_of_chunk(IVec2::new(x, z));
        assert_eq!(of(0, 7), (IVec2::ZERO, IVec2::new(0, 7)));
        assert_eq!(of(8, -1), (IVec2::new(1, -1), IVec2::new(0, 7)));
    }

    /// Unknown columns are clear, flat land is its own colour, and a slope
    /// is lighter on the side facing north and west than behind, across
    /// the tiles' edges too.
    #[test]
    fn painting_shades_slopes() {
        let flat = |height| {
            let mut tile = MapTile::default();
            for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
                let color = [100; 3];
                tile.set(x, z, Top { color, height });
                tile.set(x, TILE_SIZE - 1 - z, Top { color, height });
            }
            tile
        };
        let mut tile = flat(10);
        let hill = Top {
            color: [100; 3],
            height: 12,
        };
        tile.set(4, 4, hill);
        let red = |pixels: &[u8], x: i32, z: i32| pixels[column_index(x, z) * 4];
        let pixels = paint(Some(&tile), None, None, |_, _| None);
        assert_eq!(pixels.len(), COLUMNS * 4);
        assert_eq!(pixels[column_index(20, 20) * 4 + 3], 0);
        assert_eq!(red(&pixels, 0, 0), 100);
        assert!(red(&pixels, 4, 4) > 100);
        assert!(red(&pixels, 4, 5) < 100 && red(&pixels, 5, 4) < 100);
        let far = |x, _| (x > 60).then_some([7; 3]);
        let pixels = paint(Some(&tile), Some(&flat(14)), None, far);
        assert!(red(&pixels, 0, 0) < 100);
        // Distant land only where nothing's explored.
        let at = |x, z| &pixels[column_index(x, z) * 4..][..4];
        assert_eq!(at(61, 0), [7, 7, 7, DISTANT_ALPHA]);
        assert_eq!(at(60, 0), [0; 4]);
        assert_eq!(paint(None, None, None, far)[..4], [0; 4]);
    }
}
