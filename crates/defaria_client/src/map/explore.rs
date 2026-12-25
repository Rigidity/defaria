//! Filling in the map: the tops of the chunk columns near the player, as
//! their chunks arrive from the server and change, a few a frame and the
//! nearest first.

use bevy::{platform::collections::HashMap, prelude::*};
use defaria_core::{
    content::Content,
    player::LocalPlayer,
    world::{CHUNK_SIZE, Chunk, ChunkCoord, ChunkMap},
};

use super::{
    store::WorldMap,
    surface::{Looks, tops},
    tile::tile_of_chunk,
};
use crate::{
    net::{ChunkReceived, UnderTheLand},
    voxel_material::BlockTiles,
};

/// How far from the player land goes on the map, in chunks: well within
/// the fog, so the map holds what the player could have seen, not all
/// that's loaded.
pub const EXPLORE_RADIUS: i32 = 10;
/// The most chunk columns worked out a frame.
const COLUMNS_A_FRAME: usize = 4;
/// Columns with chunks further than this from the player, in chunks, are
/// forgotten: past the furthest the server sends any.
const FORGET_RADIUS: i32 = 96;

/// The chunk columns the client has chunks of, and which are to be worked
/// out.
#[derive(Resource, Default)]
pub struct Exploring {
    columns: HashMap<IVec2, Column>,
    /// The columns to work out now, the nearest last.
    queue: Vec<IVec2>,
    /// The queue is out of date: chunks came, or the player moved.
    stale: bool,
    /// The chunk column the player's in.
    around: Option<IVec2>,
}

#[derive(Default)]
struct Column {
    /// The heights of its chunks, in chunks, the highest first. Some may
    /// have gone since.
    chunks: Vec<i32>,
    /// It's changed since it was last worked out.
    waiting: bool,
}

impl Exploring {
    fn note(&mut self, chunk: IVec3) {
        let column = self.columns.entry(chunk.xz()).or_default();
        if let Err(place) = column.chunks.binary_search_by(|y| chunk.y.cmp(y)) {
            column.chunks.insert(place, chunk.y);
        }
        column.waiting = true;
        self.stale = true;
    }

    /// Every column is worked out again.
    pub fn start_over(&mut self) {
        for column in self.columns.values_mut() {
            column.waiting = true;
        }
        self.stale = true;
    }

    /// The chunks of another planet: these are gone.
    pub fn forget(&mut self) {
        *self = Self::default();
    }

    fn line_up(&mut self, around: IVec2) {
        let within =
            |column: IVec2, radius: i32| (column - around).length_squared() <= radius * radius;
        self.columns
            .retain(|&column, _| within(column, FORGET_RADIUS));
        self.queue = (self.columns.iter())
            .filter(|&(&column, known)| known.waiting && within(column, EXPLORE_RADIUS))
            .map(|(&column, _)| column)
            .collect();
        // By place too, so every run goes the same way.
        self.queue.sort_by_key(|&column| {
            let distance = (column - around).length_squared();
            (std::cmp::Reverse(distance), column.x, column.y)
        });
        self.stale = false;
    }
}

/// Notes the chunks that came or changed.
pub fn note_chunks(mut received: MessageReader<ChunkReceived>, mut exploring: ResMut<Exploring>) {
    for &ChunkReceived(chunk) in received.read() {
        exploring.note(chunk);
    }
}

/// Works out the next few columns.
pub fn explore(
    mut exploring: ResMut<Exploring>,
    mut map: ResMut<WorldMap>,
    mut looks: Local<Looks>,
    content: Res<Content>,
    tiles: Res<BlockTiles>,
    chunk_map: Res<ChunkMap>,
    chunks: Query<(&Chunk, Has<UnderTheLand>)>,
    player: Option<Single<&Transform, With<LocalPlayer>>>,
) {
    if content.is_changed() || tiles.is_changed() {
        *looks = Looks::default();
        exploring.start_over();
    }
    // The blocks' colours aren't known yet.
    let (false, Some(player)) = (tiles.0.is_empty(), player) else {
        return;
    };
    let (chunk, _) = ChunkCoord::split(player.translation.floor().as_ivec3());
    let around = chunk.0.xz();
    if exploring.around != Some(around) {
        exploring.around = Some(around);
        exploring.stale = true;
    }
    if exploring.stale {
        exploring.line_up(around);
    }
    for _ in 0..COLUMNS_A_FRAME {
        let Some(at) = exploring.queue.pop() else {
            return;
        };
        let Some(column) = exploring.columns.get_mut(&at) else {
            continue;
        };
        // Those that have gone, and those under the land, whose tops
        // aren't the land's.
        let mut loaded: Vec<(i32, &Chunk)> = Vec::new();
        column.chunks.retain(|&y| {
            let coord = ChunkCoord(IVec3::new(at.x, y, at.y));
            let chunk = (chunk_map.get(coord)).and_then(|entity| chunks.get(entity).ok());
            if let Some((chunk, false)) = chunk {
                loaded.push((y, chunk));
            }
            chunk.is_some()
        });
        let found = tops(&loaded, |state| looks.of(&content, &tiles.0, state));
        let (tile, cell) = tile_of_chunk(at);
        let size = CHUNK_SIZE as i32;
        let changed = map.change(tile, |tile| {
            let mut changed = false;
            for (z, row) in found.iter().enumerate() {
                for (x, top) in row.iter().enumerate() {
                    let (x, z) = (cell.x * size + x as i32, cell.y * size + z as i32);
                    let Some(top) = *top else {
                        continue;
                    };
                    // Lower than it was, while the chunk it was in isn't
                    // here: that's gone out of range, not been dug away.
                    let gone = tile.top(x, z).is_some_and(|before| {
                        let y = i32::from(before.height).div_euclid(size);
                        top.height < before.height && !column.chunks.contains(&y)
                    });
                    if !gone {
                        changed |= tile.set(x, z, top);
                    }
                }
            }
            changed
        });
        // Still being read: again once it's here.
        if changed.is_none() {
            exploring.stale = true;
            return;
        }
        column.waiting = false;
    }
}
