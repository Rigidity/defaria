//! Distant land on the map: where the player has it on, land further than
//! they've explored shows fainter and in squares of [`SQUARE`] blocks,
//! from the same tiles the client draws it with (`far`).
//!
//! It never takes the place of explored land, and isn't saved: the server
//! sends what's around the player again. Its squares are too big to show
//! anything standing on the land.

use std::collections::VecDeque;

use bevy::{platform::collections::HashMap, prelude::*};
use defaria_core::{
    content::Content,
    far::TileCells,
    net::ServerMessage,
    world::{CHUNK_SIZE, Chunk},
};

use super::{
    surface::{Looks, tops},
    tile::{TILE_SIZE, Top},
};
use crate::{net::FromServer, voxel_material::BlockTiles};

/// The blocks along each side of one square of distant land.
pub const SQUARE: i32 = 8;
/// Squares along each side of a tile of the map.
const SQUARES: i32 = TILE_SIZE / SQUARE;
/// The most columns of distant land worked out a frame.
const COLUMNS_A_FRAME: usize = 2;

/// The distant land known around the player, by tile of the map.
#[derive(Resource, Default)]
pub struct DistantMap {
    tiles: HashMap<IVec2, DistantTile>,
    /// Columns sent, to be worked out.
    waiting: VecDeque<Vec<TileCells>>,
    versions: u32,
}

/// The distant land of one tile of the map.
pub struct DistantTile {
    /// Its squares' tops, with the level of detail each is from. Boxed, as
    /// the map moves its tiles whenever it grows, and there are tens of
    /// thousands.
    squares: Box<[Option<(u8, [u8; 3])>; (SQUARES * SQUARES) as usize]>,
    version: u32,
}

impl DistantTile {
    /// The colour of the land at column `x`, `z` of the tile, if it's
    /// known.
    pub fn color(&self, x: i32, z: i32) -> Option<[u8; 3]> {
        let index = (z / SQUARE) * SQUARES + x / SQUARE;
        self.squares[index as usize].map(|(_, color)| color)
    }
}

impl DistantMap {
    /// The tile at `coord`, if anything's known of it, and its version,
    /// which changes as it does.
    pub fn get(&self, coord: IVec2) -> Option<(&DistantTile, u32)> {
        let tile = self.tiles.get(&coord)?;
        Some((tile, tile.version))
    }

    pub fn forget(&mut self) {
        self.tiles.clear();
        self.waiting.clear();
    }

    /// The server sends `levels` levels of detail now, which the player
    /// asked for: what's from any further goes.
    fn keep_levels(&mut self, levels: u8) {
        (self.waiting).retain(|column| column.iter().all(|cells| cells.tile.level <= levels));
        self.tiles.retain(|_, tile| {
            let mut dropped = false;
            for square in tile.squares.iter_mut() {
                if square.is_some_and(|(level, _)| level > levels) {
                    *square = None;
                    dropped = true;
                }
            }
            if dropped {
                self.versions += 1;
                tile.version = self.versions;
            }
            tile.squares.iter().any(Option::is_some)
        });
    }

    /// Sets square `square` (in squares from the world's origin), unless
    /// it's known in finer detail.
    fn set(&mut self, square: IVec2, level: u8, color: [u8; 3]) {
        let size = IVec2::splat(SQUARES);
        let place = square.rem_euclid(size);
        let tile = (self.tiles.entry(square.div_euclid(size))).or_insert_with(|| DistantTile {
            squares: Box::new([None; (SQUARES * SQUARES) as usize]),
            version: 0,
        });
        let known = &mut tile.squares[(place.y * SQUARES + place.x) as usize];
        if known.is_some_and(|(finest, _)| level > finest) {
            return;
        }
        if known.is_none_or(|(_, before)| before != color) {
            self.versions += 1;
            tile.version = self.versions;
        }
        *known = Some((level, color));
    }

    /// Takes in a column of tiles: `tops` are its cells', by `z` then
    /// `x`.
    fn take(&mut self, level: u8, column: IVec2, tops: &[[Option<Top>; CHUNK_SIZE]; CHUNK_SIZE]) {
        let cell = 1 << level;
        let across = CHUNK_SIZE as i32 * cell;
        let origin = column * across;
        // The middle of each square, in blocks from the column's corner.
        // (A level 1 column is 32 blocks across, a whole number of them.)
        for z in (0..across).step_by(SQUARE as usize) {
            for x in (0..across).step_by(SQUARE as usize) {
                let middle = (IVec2::new(x, z) + SQUARE / 2) / cell;
                if let Some(top) = tops[middle.y as usize][middle.x as usize] {
                    let square = (origin + IVec2::new(x, z)).div_euclid(IVec2::splat(SQUARE));
                    self.set(square, level, top.color);
                }
            }
        }
    }
}

/// Queues the distant land the server sends.
pub fn note_distant_land(mut messages: MessageReader<FromServer>, mut distant: ResMut<DistantMap>) {
    for FromServer(message) in messages.read() {
        match message {
            ServerMessage::FarColumn(column) if !column.is_empty() => {
                distant.waiting.push_back(column.clone());
            }
            ServerMessage::FarLevels(levels) => distant.keep_levels(*levels),
            // Another planet's comes after this, on the same stream.
            ServerMessage::Planet { .. } => distant.forget(),
            _ => {}
        }
    }
}

/// Works out the next few columns.
pub fn map_distant_land(
    mut distant: ResMut<DistantMap>,
    mut looks: Local<Looks>,
    content: Res<Content>,
    tiles: Res<BlockTiles>,
) {
    if content.is_changed() || tiles.is_changed() {
        *looks = Looks::default();
    }
    // The blocks' colours aren't known yet.
    if tiles.0.is_empty() {
        return;
    }
    for _ in 0..COLUMNS_A_FRAME {
        let Some(mut column) = distant.waiting.pop_front() else {
            return;
        };
        column.sort_by_key(|cells| std::cmp::Reverse(cells.tile.coord.y));
        let cells: Vec<(i32, &Chunk)> = (column.iter())
            .map(|cells| (cells.tile.coord.y, &cells.cells))
            .collect();
        let found = tops(&cells, |state| looks.of(&content, &tiles.0, state));
        let tile = column[0].tile;
        distant.take(tile.level, tile.coord.xz(), &found);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(color: [u8; 3]) -> [[Option<Top>; CHUNK_SIZE]; CHUNK_SIZE] {
        [[Some(Top { color, height: 3 }); CHUNK_SIZE]; CHUNK_SIZE]
    }

    fn color(map: &DistantMap, x: i32, z: i32) -> Option<[u8; 3]> {
        let size = IVec2::splat(TILE_SIZE);
        let place = IVec2::new(x, z).rem_euclid(size);
        let (tile, _) = map.get(IVec2::new(x, z).div_euclid(size))?;
        tile.color(place.x, place.y)
    }

    /// Each level covers the land its tiles do, finer over coarser and
    /// never the other way.
    #[test]
    fn finer_land_takes_the_place_of_coarser() {
        let mut map = DistantMap::default();
        let (far, near) = ([1; 3], [2; 3]);
        // 512 blocks each way, west and north of the origin.
        map.take(5, IVec2::splat(-1), &flat(far));
        assert_eq!(color(&map, -512, -1), Some(far));
        assert_eq!(color(&map, -513, -1), None);
        assert_eq!(color(&map, 0, -1), None);
        // 32 blocks each way.
        map.take(1, IVec2::new(-1, -1), &flat(near));
        assert_eq!(color(&map, -1, -32), Some(near));
        assert_eq!(color(&map, -33, -1), Some(far));
        let (_, version) = map.get(IVec2::splat(-1)).unwrap();
        map.take(5, IVec2::splat(-1), &flat(far));
        assert_eq!(color(&map, -1, -32), Some(near));
        assert_eq!(map.get(IVec2::splat(-1)).unwrap().1, version, "no change");
        map.take(1, IVec2::new(-1, -1), &flat([3; 3]));
        assert_eq!(color(&map, -1, -32), Some([3; 3]));
        assert!(map.get(IVec2::splat(-1)).unwrap().1 > version);
        // Finer land the same colour is finer all the same.
        map.take(1, IVec2::new(-3, -1), &flat(far));
        map.take(5, IVec2::splat(-1), &flat([4; 3]));
        assert_eq!(color(&map, -90, -1), Some(far));
    }

    /// A map of tens of thousands grows within a frame only if they're
    /// quick to move.
    #[test]
    fn tiles_are_small_to_move() {
        assert!(size_of::<DistantTile>() <= 16);
    }

    /// Turned down, only the levels still sent stay, and turned off, none.
    #[test]
    fn land_from_levels_no_longer_sent_goes() {
        let mut map = DistantMap::default();
        map.take(5, IVec2::splat(-1), &flat([1; 3]));
        map.take(1, IVec2::splat(-1), &flat([2; 3]));
        let (_, version) = map.get(IVec2::splat(-1)).unwrap();
        map.keep_levels(5);
        assert_eq!(map.get(IVec2::splat(-1)).unwrap().1, version);
        map.keep_levels(2);
        assert_eq!(color(&map, -1, -1), Some([2; 3]));
        assert_eq!(color(&map, -40, -1), None);
        assert!(map.get(IVec2::splat(-1)).unwrap().1 > version);
        map.keep_levels(0);
        assert!(map.get(IVec2::splat(-1)).is_none());
    }
}
