//! Filling in the map: the tops of the chunk columns near the player, as
//! their chunks arrive from the server and change, a few a frame and the
//! nearest first.

use bevy::{platform::collections::HashMap, prelude::*};
use defaria_core::{
    content::Content,
    player::LocalPlayer,
    streaming::StreamingStatus,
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

/// How far from the player land goes on the map, in chunks: what they can
/// see in full, and no further however much is loaded. Distant land starts
/// within it (at 22, with the 24 chunks of land a player loads), so there's
/// no gap between the two on the map.
pub const EXPLORE_RADIUS: i32 = 23;
/// The most chunk columns worked out a frame.
const COLUMNS_A_FRAME: usize = 4;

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
    /// Everything around the player had come, last frame.
    settled: bool,
}

#[derive(Default)]
struct Column {
    /// The heights of its chunks, in chunks, the highest first. Some may
    /// have gone since.
    chunks: Vec<i32>,
    /// It's changed since it was last worked out.
    waiting: bool,
    /// It was lower than the map has it, with chunks still to come: the
    /// map was left as it was.
    held_back: bool,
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

    /// The player's in another chunk column: columns whose chunks have all
    /// gone are forgotten.
    fn move_to(&mut self, around: IVec2, has: impl Fn(IVec3) -> bool) {
        self.columns.retain(|&column, known| {
            (known.chunks.iter()).any(|&y| has(IVec3::new(column.x, y, column.y)))
        });
        self.around = Some(around);
        self.stale = true;
    }

    /// Everything around the player has come, so where a chunk's still
    /// missing there's nothing: columns held back are worked out again.
    fn settle(&mut self) {
        for column in self.columns.values_mut() {
            column.waiting |= std::mem::take(&mut column.held_back);
        }
        self.stale = true;
    }

    fn line_up(&mut self, around: IVec2) {
        let within = |column: IVec2| {
            (column - around).as_i64vec2().length_squared() <= i64::from(EXPLORE_RADIUS).pow(2)
        };
        self.queue = (self.columns.iter())
            .filter(|&(&column, known)| known.waiting && within(column))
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
    origin: crate::origin::Origin,
    mut exploring: ResMut<Exploring>,
    mut map: ResMut<WorldMap>,
    mut looks: Local<Looks>,
    content: Res<Content>,
    tiles: Res<BlockTiles>,
    chunk_map: Res<ChunkMap>,
    chunks: Query<(&Chunk, Has<UnderTheLand>)>,
    status: Res<StreamingStatus>,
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
    let (chunk, _) = ChunkCoord::split(origin.voxel(player.translation));
    let around = chunk.0.xz();
    if exploring.around != Some(around) {
        exploring.move_to(around, |chunk| chunk_map.get(ChunkCoord(chunk)).is_some());
    }
    let settled = status.settled;
    if settled && !exploring.settled {
        exploring.settle();
    }
    exploring.settled = settled;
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
        let mut held_back = false;
        let changed = map.change(tile, |tile| {
            let mut changed = false;
            for (z, row) in found.iter().enumerate() {
                for (x, top) in row.iter().enumerate() {
                    let (x, z) = (cell.x * size + x as i32, cell.y * size + z as i32);
                    let Some(top) = *top else {
                        continue;
                    };
                    // Lower than it was, while the chunk it was in isn't
                    // here and may be on its way: not dug away.
                    let gone = tile.top(x, z).is_some_and(|before| {
                        let y = i32::from(before.height).div_euclid(size);
                        !settled && top.height < before.height && !column.chunks.contains(&y)
                    });
                    held_back |= gone;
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
        column.held_back = held_back;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::tile::Top;
    use defaria_core::{
        content::{block, fixture},
        testing::{chunk_app, insert_chunk, unload_chunk},
    };
    use std::time::Duration;

    /// The player at the origin, and the map worked out as chunks come.
    fn app() -> App {
        let content = fixture().clone();
        let tiles = vec![[90, 120, 60, 255].repeat(256); content.textures.len()];
        let mut app = chunk_app(content, Duration::from_millis(16));
        app.insert_resource(BlockTiles(tiles))
            .init_resource::<WorldMap>()
            .init_resource::<Exploring>()
            .init_resource::<StreamingStatus>()
            .add_message::<ChunkReceived>()
            .add_systems(Update, (note_chunks, explore).chain());
        app.world_mut().spawn((LocalPlayer, Transform::default()));
        app
    }

    /// A chunk comes: a floor of stone at its bottom, or air.
    fn send(app: &mut App, coord: IVec3, floor: bool) {
        let mut chunk = Chunk::default();
        if floor {
            for x in 0..CHUNK_SIZE {
                for z in 0..CHUNK_SIZE {
                    chunk.set(x, 0, z, block("stone"));
                }
            }
        }
        if app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(coord))
            .is_some()
        {
            unload_chunk(app, coord);
        }
        insert_chunk(app, coord, chunk);
        app.world_mut().write_message(ChunkReceived(coord));
        app.update();
    }

    fn height(app: &App, chunk: IVec2) -> Option<i16> {
        let (tile, cell) = tile_of_chunk(chunk);
        let place = cell * CHUNK_SIZE as i32;
        let (tile, _) = app.world().resource::<WorldMap>().get(tile)?;
        tile.top(place.x, place.y).map(|top: Top| top.height)
    }

    fn settle(app: &mut App, settled: bool) {
        app.world_mut().resource_mut::<StreamingStatus>().settled = settled;
        app.update();
    }

    #[test]
    fn only_land_near_the_player_goes_on_the_map() {
        let mut app = app();
        let far = EXPLORE_RADIUS + 1;
        send(&mut app, IVec3::new(far, 0, 0), true);
        send(&mut app, IVec3::new(EXPLORE_RADIUS, 0, 0), true);
        app.update();
        assert_eq!(height(&app, IVec2::new(EXPLORE_RADIUS, 0)), Some(0));
        assert_eq!(height(&app, IVec2::new(far, 0)), None);
        // Until they're nearer.
        let mut players = app.world_mut().query::<&mut Transform>();
        for mut player in players.iter_mut(app.world_mut()) {
            player.translation.x = 40.0;
        }
        app.update();
        app.update();
        assert_eq!(height(&app, IVec2::new(far, 0)), Some(0));
    }

    /// What was higher isn't lost to its chunk being out of range or on
    /// its way; dug away, or with everything here, it is.
    #[test]
    fn a_top_whose_chunk_isnt_here_stays_until_everything_is() {
        let mut app = app();
        let (low, high, sky) = (IVec3::ZERO, IVec3::Y * 2, IVec3::Y * 3);
        send(&mut app, sky, false);
        send(&mut app, high, true);
        send(&mut app, low, true);
        assert_eq!(height(&app, IVec2::ZERO), Some(32));
        // Gone out of range, and then the land under it changes.
        unload_chunk(&mut app, high);
        unload_chunk(&mut app, sky);
        send(&mut app, IVec3::Y, false);
        send(&mut app, low, true);
        assert_eq!(height(&app, IVec2::ZERO), Some(32));
        settle(&mut app, true);
        app.update();
        assert_eq!(height(&app, IVec2::ZERO), Some(0));
        // Dug away while it's here.
        settle(&mut app, false);
        send(&mut app, sky, false);
        send(&mut app, high, true);
        assert_eq!(height(&app, IVec2::ZERO), Some(32));
        send(&mut app, high, false);
        assert_eq!(height(&app, IVec2::ZERO), Some(0));
    }

    #[test]
    fn a_far_teleport_leaves_the_old_columns_out_of_the_queue() {
        let mut exploring = Exploring::default();
        for x in [-62500, 0, 62500] {
            exploring.note(IVec3::splat(x));
        }
        for x in [-62500, 62500] {
            exploring.line_up(IVec2::splat(x));
            assert_eq!(exploring.queue, [IVec2::splat(x)]);
        }
    }
}
