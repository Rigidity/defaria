//! Sending each client the distant land around its player (see
//! `defaria_core::far`), as many levels of it as the client asks for
//! (`ClientMessage::DistantLand`, none until it does) and the server's
//! [`StreamingSettings::far`] allows: the tiles of the columns wanted around the
//! player's chunk ([`far::wanted_columns`]), made by the generator on the
//! async task pool a column at a time, the nearest first, and sent once
//! the client has its chunks (nothing held back) and the network has room;
//! and those it has that it no longer wants dropped.
//!
//! The tiles are the generator's answer, but where blocks have changed
//! ([`BuiltChunks`]): there each cell is what's at its middle in the
//! world's chunk, loaded or saved ([`from_chunks`]). A column a client has with a
//! block changed in it is made again and sent once the changes there
//! have stopped for [`STALE_SECONDS`]. See "Distant land" in
//! `docs/decisions.md`.

pub mod built;

use std::{collections::VecDeque, sync::Arc};

use bevy::{
    platform::collections::{HashMap, HashSet},
    prelude::*,
    tasks::{Task, futures::check_ready},
};

use crate::{
    save::WorldStore,
    server::Connection,
    streaming::{BeforeChunkSave, ChunkLoader, SaveOnExit, WorldSource, loader_chunk},
    worldgen::Terrain,
};
pub use built::BuiltChunks;
use defaria_core::{
    content::{BlockState, Content, Direction, FULL_FLUID},
    far::{self, Tile, TileCells, cell_fluid},
    net::{ClientMessage, ServerMessage},
    profile::{self, Area},
    save::WorldFiles,
    streaming::StreamingSettings,
    world::{CHUNK_SIZE, Chunk, ChunkCoord, ChunkMap, VoxelChanged, VoxelFluid},
};

/// Columns of tiles being made at once for each client.
pub const MAKING: usize = 4;

/// Seconds after the last block changed in a column the client has before
/// it's made again and sent, so building doesn't remake it block by block.
pub const STALE_SECONDS: f32 = 2.0;

pub struct FarPlugin;

impl Plugin for FarPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BuiltChunks>()
            .init_resource::<WorldFiles>()
            .add_systems(PostStartup, built::open_built)
            .add_systems(
                Update,
                (built::note_built, built::save_built.after(BeforeChunkSave)),
            )
            .add_systems(SaveOnExit, built::save_built.after(BeforeChunkSave))
            .add_systems(
                Last,
                (start_far_land, note_far_levels, note_edits, send_far_land)
                    .chain()
                    // So a change of levels unsettles the client the same frame.
                    .before(crate::server::send_status),
            );
    }
}

/// A column of tiles: its level and place (in tiles of its level).
type Column = (u8, IVec2);

/// What a client has of the distant land, and what's on its way.
#[derive(Component, Default)]
pub struct FarLand {
    /// The levels the client asked for.
    asked: u8,
    /// The levels it was told it gets: what it asked for, at most what
    /// the settings allow.
    levels: Option<u8>,
    /// The chunk column the wanted columns were worked out around.
    center: Option<IVec2>,
    /// The columns wanted, for telling which are still wanted.
    wanted: HashSet<Column>,
    /// The columns wanted that aren't made yet, the nearest first.
    queue: VecDeque<Column>,
    /// The columns being made.
    making: Vec<(Column, Task<Vec<TileCells>>)>,
    /// The columns made, waiting for room to be sent.
    made: VecDeque<(Column, Vec<TileCells>)>,
    /// The tiles the client has, by column.
    sent: HashMap<Column, Vec<Tile>>,
    /// Columns the client has with blocks changed in them, and when they
    /// last changed: made again once they've stopped.
    stale: HashMap<Column, f32>,
}

impl FarLand {
    /// A client's that asks for `levels` levels already (one arriving from
    /// another planet's server, `planet`, which asked there).
    pub fn asking(levels: u8) -> Self {
        Self {
            asked: levels,
            ..default()
        }
    }

    /// The levels the client asked for.
    pub fn asked(&self) -> u8 {
        self.asked
    }

    /// The tiles the client has.
    pub fn tiles(&self) -> impl Iterator<Item = Tile> + '_ {
        self.sent.values().flatten().copied()
    }

    /// Whether every wanted column the client lacks has been sent: nothing
    /// to make, being made or waiting to go.
    pub fn done(&self) -> bool {
        self.queue.is_empty() && self.making.is_empty() && self.made.is_empty()
    }

    /// Whether it's [`Self::done`] around chunk column `center`: not
    /// before what's wanted there has been worked out (the frame a player
    /// jumps, it's still the old place's).
    pub fn done_around(&self, center: IVec2) -> bool {
        self.center == Some(center) && self.done()
    }

    /// How many tiles the client has.
    pub fn tiles_sent(&self) -> usize {
        self.sent.values().map(Vec::len).sum()
    }

    /// How many levels the client gets.
    pub fn levels(&self) -> u8 {
        self.levels.unwrap_or(0)
    }

    /// Whether `column` is being made or waiting to be sent.
    fn underway(&self, column: Column) -> bool {
        self.making.iter().any(|(c, _)| *c == column) || self.made.iter().any(|(c, _)| *c == column)
    }
}

/// Gives each connection its record of the distant land.
fn start_far_land(
    mut commands: Commands,
    new: Query<Entity, (With<Connection>, Without<FarLand>)>,
) {
    for entity in &new {
        commands.entity(entity).insert(FarLand::default());
    }
}

/// Takes the levels each client asks for, and tells it how many it gets
/// when that changes. Its land is worked out again then, in
/// [`send_far_land`]; the client drops the levels it no longer gets
/// without being told each tile.
fn note_far_levels(
    settings: Res<StreamingSettings>,
    mut connections: Query<(&mut Connection, &mut FarLand)>,
) {
    for (mut connection, mut far) in &mut connections {
        let asked = (connection.inbox().iter().rev()).find_map(|message| match message {
            ClientMessage::DistantLand(levels) => Some(*levels),
            _ => None,
        });
        if let Some(asked) = asked {
            far.asked = asked;
        }
        let levels = far.asked.min(settings.far).min(far::MAX_LEVELS);
        if far.levels != Some(levels) {
            far.levels = Some(levels);
            // Worked out again; what's of a level it no longer gets, the
            // client drops on being told.
            far.center = None;
            far.sent.retain(|&(level, _), _| level <= levels);
            far.made.retain(|&((level, _), _)| level <= levels);
            connection.send(ServerMessage::FarLevels(levels));
        }
    }
}

/// Notes the columns each client has with a block changed in them, to
/// make again once the changes have stopped for [`STALE_SECONDS`] (fluid
/// moving doesn't count: the sea's level is what far water shows).
fn note_edits(
    mut changes: MessageReader<VoxelChanged>,
    time: Res<Time>,
    mut connections: Query<&mut FarLand>,
) {
    let chunks: HashSet<IVec2> = (changes.read())
        .filter(|change| change.before != change.after)
        .map(|change| ChunkCoord::split(change.pos).0.0.xz())
        .collect();
    if chunks.is_empty() {
        return;
    }
    let now = time.elapsed_secs();
    for mut far in &mut connections {
        for &chunk in &chunks {
            for level in 1..=far.levels() {
                let column = (level, chunk.div_euclid(IVec2::splat(1 << level)));
                // Sent, or made from the chunks as they were: made again.
                // (One still to start reads them as they are.)
                if far.sent.contains_key(&column) || far.underway(column) {
                    far.stale.insert(column, now);
                }
            }
        }
    }
}

/// Whether each block state shows in a cell of distant land made from
/// the world's chunks: a full block (others, a torch or a slab, would be
/// drawn many blocks big), by state.
fn full_blocks(content: &Content) -> Arc<Vec<bool>> {
    let full = (content.states.iter())
        .map(|state| Direction::ALL.iter().all(|&side| state.occludes(side)))
        .collect();
    Arc::new(full)
}

/// See the module docs.
fn send_far_land(
    settings: Res<StreamingSettings>,
    source: Option<Res<WorldSource>>,
    loaders: Query<(&GlobalTransform, &ChildOf, &ChunkLoader)>,
    mut connections: Query<(&mut Connection, &mut FarLand)>,
    (map, data, content, time, built): (
        Res<ChunkMap>,
        Query<&Chunk>,
        Res<Content>,
        Res<Time>,
        Res<BuiltChunks>,
    ),
    mut full: Local<Option<Arc<Vec<bool>>>>,
    timer: Option<Res<far::FarTaskTimer>>,
) {
    let (Some(source), Some(terrain)) = (
        source.as_ref(),
        source.as_ref().and_then(|source| source.terrain.clone()),
    ) else {
        // No land to show from afar: there's none to make wherever the
        // players are, so it's all sent around each.
        for (transform, parent, loader) in &loaders {
            if let Ok((_, mut far)) = connections.get_mut(parent.parent()) {
                far.center = Some(loader_chunk(transform, loader).xz());
            }
        }
        return;
    };
    if content.is_changed() {
        *full = None;
    }
    let full = full.get_or_insert_with(|| full_blocks(&content)).clone();
    let built = built.chunks();
    let now = time.elapsed_secs();
    for (transform, parent, loader) in &loaders {
        let Ok((mut connection, mut far)) = connections.get_mut(parent.parent()) else {
            continue;
        };
        let (connection, far) = (&mut *connection, &mut *far);
        let center = loader_chunk(transform, loader).xz();
        if far.center != Some(center) || settings.is_changed() {
            far.center = Some(center);
            let (surface, levels) = (settings.surface, far.levels());
            let wanted = far::wanted_columns(center, surface, levels);
            // Kept: what's wanted with the chunks' margin to spare.
            let margin = settings.unload_margin;
            far.wanted = far::wanted_within(center, surface, levels, margin)
                .into_iter()
                .collect();
            // Dropped: what the client has that's no longer wanted.
            let gone: Vec<Column> = (far.sent.keys())
                .filter(|column| !far.wanted.contains(*column))
                .copied()
                .collect();
            for column in gone {
                far.stale.remove(&column);
                for tile in far.sent.remove(&column).unwrap_or_default() {
                    connection.send(ServerMessage::FarDrop(tile));
                }
            }
            // Made, being made or waiting to go: not made again; but
            // what's had and waiting to be made again still is, first.
            let again: Vec<Column> = (far.queue.iter())
                .filter(|column| far.sent.contains_key(*column) && far.wanted.contains(*column))
                .copied()
                .collect();
            let new: Vec<Column> = (wanted.into_iter())
                .filter(|column| !far.sent.contains_key(column) && !far.underway(*column))
                .collect();
            far.queue = again.into_iter().chain(new).collect();
        }
        // Changed a while ago, had and not on its way already: made again,
        // before the rest. One on its way stays noted, and is made again
        // once it's gone, as it was made from the chunks before.
        let settled: Vec<Column> = (far.stale.iter())
            .filter(|(column, since)| now - **since >= STALE_SECONDS && !far.underway(**column))
            .map(|(column, _)| *column)
            .collect();
        for column in settled {
            far.stale.remove(&column);
            if far.sent.contains_key(&column) && !far.queue.contains(&column) {
                far.queue.push_front(column);
            }
        }
        // Made: kept for sending if still wanted.
        let mut index = 0;
        while index < far.making.len() {
            if let Some(tiles) = check_ready(&mut far.making[index].1) {
                let (column, _) = far.making.swap_remove(index);
                if far.wanted.contains(&column) {
                    far.made.push_back((column, tiles));
                }
            } else {
                index += 1;
            }
        }
        // Started, the nearest first.
        while far.making.len() < MAKING
            && let Some(column) = far.queue.pop_front()
        {
            // The chunks blocks have changed in, under the column and
            // beside it: copies of those loaded, and the rest from the
            // save, read in the task.
            let (mut loaded, mut saved) = (HashMap::new(), Vec::new());
            for &coord in built.iter().filter(|&&coord| near(column, coord)) {
                match map.get(ChunkCoord(coord)).and_then(|e| data.get(e).ok()) {
                    Some(chunk) => {
                        loaded.insert(coord, chunk.clone());
                    }
                    None => saved.push(coord),
                }
            }
            let sources = Sources {
                terrain: terrain.clone(),
                store: source.store.clone(),
                loaded,
                saved,
                full: full.clone(),
            };
            let task = far::FarTaskTimer::spawn(timer.as_deref(), move || {
                let _time = profile::task("making distant land", Area::DistantLand);
                make(sources, column)
            });
            far.making.push((column, task));
        }
        // Sent, once the client has its chunks and there's room.
        while connection.held_back() == 0
            && connection.room() > 0
            && let Some((column, tiles)) = far.made.pop_front()
        {
            if !far.wanted.contains(&column) {
                continue;
            }
            let sent: Vec<Tile> = tiles.iter().map(|tile| tile.tile).collect();
            // Made again: what it no longer has goes.
            for old in far.sent.remove(&column).unwrap_or_default() {
                if !sent.contains(&old) {
                    connection.send(ServerMessage::FarDrop(old));
                }
            }
            // A column at once, so the client can show it whole.
            if !tiles.is_empty() {
                connection.send(ServerMessage::FarColumn(tiles));
            }
            // (Tiles all of one thing aren't made into `tiles`: the
            // coarser level draws them the same.)
            far.sent.insert(column, sent);
        }
    }
}

/// Whether chunk `coord` is under the tiles of `column` or near enough
/// beside them for what's beside them (a cell or a chunk, whichever's
/// more).
fn near((level, column): Column, coord: IVec3) -> bool {
    let size = 1 << level;
    let margin = (size / 2).max(1);
    let (min, max) = (column * size - margin, column * size + size - 1 + margin);
    coord.xz().cmpge(min).all() && coord.xz().cmple(max).all()
}

/// What a column of distant land is made from: the generator, and the
/// world's chunks blocks have changed in ([`BuiltChunks`]), loaded (as
/// they are now) or saved.
struct Sources {
    terrain: Arc<Terrain>,
    store: Arc<WorldStore>,
    /// Copies of the loaded ones, under the column and beside it.
    loaded: HashMap<IVec3, Chunk>,
    /// The others, to read from the save.
    saved: Vec<IVec3>,
    /// Which block states a cell shows ([`full_blocks`]).
    full: Arc<Vec<bool>>,
}

/// Makes the tiles of `column` that hold its land: from the generator,
/// then, where blocks have changed, from the world's chunks
/// ([`from_chunks`]).
fn make(sources: Sources, (level, column): Column) -> Vec<TileCells> {
    let terrain = &sources.terrain;
    let ground = terrain.far_ground(level, column);
    let (low, high) = terrain.far_band_of(&ground);
    let size = (CHUNK_SIZE as i32) << level;
    let mut chunks = sources.loaded;
    for coord in sources.saved {
        if let Some(chunk) = sources.store.load_if_saved(coord) {
            chunks.insert(coord, chunk);
        }
    }
    (low.div_euclid(size)..=high.div_euclid(size))
        .map(|y| {
            let tile = Tile {
                level,
                coord: IVec3::new(column.x, y, column.y),
            };
            let mut cells = terrain.far_tile_on(tile, &ground);
            if !chunks.is_empty() {
                from_chunks(&mut cells, &sources.full, |coord| chunks.get(&coord));
            }
            cells
        })
        // All sky, all rock or all sea: the coarser level draws it the
        // same, and the client takes a tile that isn't there as one to
        // draw coarser.
        .filter(|tile| {
            let cells = &tile.cells;
            cells.voxels().uniform().is_none() || cells.fluid_layer().uniform().is_none()
        })
        .collect()
}

/// Puts in `tile` what the world's chunks hold, where `chunk` gives one
/// (by coordinate): each cell solid where the block at its middle is a
/// full one (`full`, by state), showing the highest full block of its
/// middle column (the grass at the ground's top); otherwise air, with the
/// fluid in the voxels of its middle column (so far water stays at its
/// level); and what's beside the tile likewise.
fn from_chunks<'a>(
    tile: &mut TileCells,
    full: &[bool],
    chunk: impl Fn(IVec3) -> Option<&'a Chunk>,
) {
    let (cell, origin) = (tile.tile.cell(), tile.tile.origin());
    let size = CHUNK_SIZE as i32;
    let middle = |local: IVec3| origin + local * cell + cell / 2;
    let voxel = |pos: IVec3| {
        let (coord, at) = ChunkCoord::split(pos);
        let chunk = chunk(coord.0)?;
        Some((chunk.at(at), chunk.fluid_at(at)))
    };
    let shows = |state: BlockState| full.get(state.0 as usize).copied().unwrap_or(false);
    for (x, y, z) in Chunk::positions() {
        let local = IVec3::new(x as i32, y as i32, z as i32);
        let at = middle(local);
        let Some((block, _)) = voxel(at) else {
            continue;
        };
        let bottom = origin.y + local.y * cell;
        if shows(block) {
            // Solid: the highest full block of its middle column, so a
            // cell at the top of the ground shows the top (grass), not
            // what's under it.
            let top = (bottom..bottom + cell)
                .rev()
                .filter_map(|y| voxel(IVec3::new(at.x, y, at.z)))
                .map(|(state, _)| state)
                .find(|&state| shows(state))
                .unwrap_or(block);
            tile.cells.set_at(local, top);
            tile.cells.start_fluid_at(local, None, 0);
            continue;
        }
        tile.cells.set_at(local, BlockState::AIR);
        // As much fluid as the voxels of its middle column hold.
        // (Of the voxels read: a cell of 32 blocks spans two chunks, not
        // both of which need be the world's.)
        let (mut kind, mut amount, mut read) = (None, 0u32, 0u32);
        for y in bottom..bottom + cell {
            if let Some((_, fluid)) = voxel(IVec3::new(at.x, y, at.z)) {
                read += 1;
                if let Some(fluid) = fluid {
                    kind.get_or_insert(fluid.kind);
                    amount += fluid.amount as u32;
                }
            }
        }
        let fluid = kind.and_then(|kind| {
            let amount = (amount / read.max(1)).min(FULL_FLUID as u32) as u16;
            VoxelFluid::of(kind, cell_fluid(amount, cell))
        });
        tile.cells.start_fluid_at(local, fluid, FULL_FLUID);
    }
    // Beside it: the cells just outside each face.
    for a in 0..size {
        for b in 0..size {
            for outside in [
                IVec3::new(-1, a, b),
                IVec3::new(size, a, b),
                IVec3::new(a, -1, b),
                IVec3::new(a, size, b),
                IVec3::new(a, b, -1),
                IVec3::new(a, b, size),
            ] {
                if let Some((block, _)) = voxel(middle(outside)) {
                    tile.sides.set(outside, shows(block));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::testing::world_app;
    use defaria_core::{content::fixture, net::link, world::Chunk};

    /// A client's record that has asked for `levels`.
    fn asking(levels: u8) -> FarLand {
        FarLand {
            asked: levels,
            ..default()
        }
    }

    /// Steps the app (a few frames at least, so a moved loader is seen)
    /// until `player`'s distant land is `done`, however busy the machine.
    fn run_until(app: &mut App, player: Entity, done: impl Fn(&FarLand) -> bool) {
        for frame in 0..10_000 {
            app.update();
            let far = app.world().get::<FarLand>(player).unwrap();
            if frame >= 5 && far.center.is_some() && done(far) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("the distant land never got there");
    }

    /// A client gets the distant land's tiles around its player, each
    /// once, every wanted column's, and is told to drop those it no
    /// longer wants when the player moves far.
    #[test]
    fn a_client_gets_the_land_around_it_and_drops_what_it_leaves() {
        let settings = StreamingSettings {
            radius: 2,
            above: 1,
            below: 1,
            surface: 3,
            far: 2,
            ..default()
        };
        let mut app = world_app(fixture().clone())
            .resource(settings.clone())
            .plugins(FarPlugin)
            .build();
        let (mut client, server) = link();
        let player = app
            .world_mut()
            .spawn((Connection::new(server), Transform::default(), asking(2)))
            .id();
        let loader = app
            .world_mut()
            .spawn((
                ChunkLoader::default(),
                Transform::from_xyz(8.0, 40.0, 8.0),
                ChildOf(player),
            ))
            .id();
        let mut tiles = HashMap::<Tile, Chunk>::new();
        let mut receive = |app: &mut App, tiles: &mut HashMap<Tile, Chunk>| {
            run_until(app, player, FarLand::done);
            for message in client.receive() {
                match message {
                    ServerMessage::FarColumn(column) => {
                        let level = column[0].tile.level;
                        let place = column[0].tile.coord.xz();
                        for TileCells { tile, cells, .. } in column {
                            assert_eq!((tile.level, tile.coord.xz()), (level, place), "one column");
                            assert!(tiles.insert(tile, cells).is_none(), "{tile:?} twice");
                        }
                    }
                    ServerMessage::FarDrop(tile) => {
                        assert!(tiles.remove(&tile).is_some(), "{tile:?} dropped unsent");
                    }
                    _ => {}
                }
            }
        };
        receive(&mut app, &mut tiles);
        let wanted = far::wanted_columns(IVec2::ZERO, 3, 2);
        let far = app.world().get::<FarLand>(player).unwrap();
        let columns: HashSet<Column> = far.sent.keys().copied().collect();
        assert_eq!(columns, wanted.iter().copied().collect::<HashSet<_>>());
        // Only tiles not all one thing.
        assert!(tiles.values().all(|cells| {
            cells.voxels().uniform().is_none() || cells.fluid_layer().uniform().is_none()
        }));
        assert!(tiles.keys().any(|t| t.level == 2));
        // Far away: everything it had is dropped, and the new land sent.
        app.world_mut()
            .get_mut::<Transform>(loader)
            .unwrap()
            .translation = Vec3::new(5000.0, 40.0, 0.0);
        receive(&mut app, &mut tiles);
        let center = IVec2::new(5000 / 16, 0);
        let wanted: HashSet<Column> = far::wanted_columns(center, 3, 2).into_iter().collect();
        assert!(
            tiles
                .keys()
                .all(|t| wanted.contains(&(t.level, t.coord.xz())))
        );
        assert_eq!(
            app.world().get::<FarLand>(player).unwrap().tiles_sent(),
            tiles.len()
        );
    }

    /// While the link has no room, nothing goes; moving back and forth
    /// meanwhile makes each column once; with room again, each column's
    /// tiles go once.
    #[test]
    fn nothing_goes_without_room_and_nothing_twice() {
        let settings = StreamingSettings {
            radius: 2,
            above: 1,
            below: 1,
            surface: 3,
            far: 2,
            ..default()
        };
        let mut app = world_app(fixture().clone())
            .resource(settings.clone())
            .plugins(FarPlugin)
            .build();
        let (mut client, server) = link();
        // A budget of a byte, all of it taken: no room.
        client.backlog().set_budget(1);
        client.backlog().carried(0, 1);
        let player = app
            .world_mut()
            .spawn((Connection::new(server), Transform::default(), asking(2)))
            .id();
        let loader = app
            .world_mut()
            .spawn((
                ChunkLoader::default(),
                Transform::from_xyz(8.0, 40.0, 8.0),
                ChildOf(player),
            ))
            .id();
        let step = |app: &mut App, x: f32| {
            app.world_mut()
                .get_mut::<Transform>(loader)
                .unwrap()
                .translation
                .x = x;
            // Until everything's made (and, with room, sent).
            run_until(app, player, |far| {
                far.queue.is_empty() && far.making.is_empty()
            });
        };
        for x in [8.0, 24.0, 8.0, 24.0] {
            step(&mut app, x);
        }
        let far_tiles = |client: &mut defaria_core::net::ClientLink| {
            (client.receive().into_iter())
                .flat_map(|m| match m {
                    ServerMessage::FarColumn(column) => column,
                    _ => Vec::new(),
                })
                .map(|tile| tile.tile)
                .collect::<Vec<_>>()
        };
        assert!(far_tiles(&mut client).is_empty(), "sent without room");
        let far = app.world().get::<FarLand>(player).unwrap();
        let made: Vec<Column> = far.made.iter().map(|(column, _)| *column).collect();
        let unique: HashSet<Column> = made.iter().copied().collect();
        assert_eq!(made.len(), unique.len(), "made twice");
        // Room again: each tile once.
        client.backlog().set_budget(0);
        step(&mut app, 24.0);
        let sent = far_tiles(&mut client);
        let unique: HashSet<Tile> = sent.iter().copied().collect();
        assert!(!sent.is_empty());
        assert_eq!(sent.len(), unique.len(), "sent twice");
    }

    /// Crossing a chunk's edge back and forth, with room to send, drops
    /// nothing and sends nothing again: what's kept has a margin.
    #[test]
    fn back_and_forth_keeps_the_land() {
        let settings = StreamingSettings {
            radius: 2,
            above: 1,
            below: 1,
            surface: 3,
            far: 2,
            unload_margin: 2,
            ..default()
        };
        let mut app = world_app(fixture().clone())
            .resource(settings)
            .plugins(FarPlugin)
            .build();
        let (mut client, server) = link();
        let player = app
            .world_mut()
            .spawn((Connection::new(server), Transform::default(), asking(2)))
            .id();
        let loader = app
            .world_mut()
            .spawn((
                ChunkLoader::default(),
                Transform::from_xyz(15.0, 40.0, 8.0),
                ChildOf(player),
            ))
            .id();
        let settle = |app: &mut App| run_until(app, player, FarLand::done);
        settle(&mut app);
        client.receive();
        for x in [17.0, 15.0, 17.0, 15.0] {
            app.world_mut()
                .get_mut::<Transform>(loader)
                .unwrap()
                .translation
                .x = x;
            settle(&mut app);
        }
        let mut sent = HashSet::new();
        for message in client.receive() {
            match message {
                ServerMessage::FarDrop(tile) => panic!("dropped {tile:?}"),
                ServerMessage::FarColumn(column) => {
                    for tile in column {
                        assert!(sent.insert(tile.tile), "{:?} sent again", tile.tile);
                    }
                }
                _ => {}
            }
        }
    }

    /// A client gets no distant land until it asks, then as many levels as
    /// it asks for, at most the settings', and told so; asking for none,
    /// it's told so and has none, without being told each tile.
    #[test]
    fn levels_follow_what_the_client_asks() {
        let settings = StreamingSettings {
            radius: 2,
            above: 1,
            below: 1,
            surface: 3,
            far: 2,
            ..default()
        };
        let mut app = world_app(fixture().clone())
            .resource(settings)
            .plugins(FarPlugin)
            .build();
        let (mut client, server) = link();
        let player = app
            .world_mut()
            .spawn((Connection::new(server), Transform::default()))
            .id();
        app.world_mut().spawn((
            ChunkLoader::default(),
            Transform::from_xyz(8.0, 40.0, 8.0),
            ChildOf(player),
        ));
        let mut ask = |app: &mut App, levels: Option<u8>| {
            if let Some(levels) = levels {
                let mut connection = app.world_mut().get_mut::<Connection>(player).unwrap();
                connection.set_inbox(vec![ClientMessage::DistantLand(levels)]);
            }
            run_until(app, player, FarLand::done);
            client.receive()
        };
        let told = |messages: &[ServerMessage]| {
            (messages.iter())
                .filter_map(|message| match message {
                    ServerMessage::FarLevels(levels) => Some(*levels),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let columns = |messages: &[ServerMessage]| {
            (messages.iter())
                .filter(|message| matches!(message, ServerMessage::FarColumn(_)))
                .count()
        };
        // Not asked: none.
        let messages = ask(&mut app, None);
        assert_eq!(told(&messages), [0]);
        assert_eq!(columns(&messages), 0);
        // More than the settings allow: theirs.
        let messages = ask(&mut app, Some(5));
        assert_eq!(told(&messages), [2]);
        assert!(columns(&messages) > 0);
        let far = app.world().get::<FarLand>(player).unwrap();
        assert!(far.tiles_sent() > 0 && far.levels() == 2);
        // Fewer: told so, and the finer level's tiles kept, none dropped
        // one by one.
        let messages = ask(&mut app, Some(1));
        assert_eq!(told(&messages), [1]);
        assert!(!(messages.iter()).any(|m| matches!(m, ServerMessage::FarDrop(_))));
        let far = app.world().get::<FarLand>(player).unwrap();
        assert!(far.tiles_sent() > 0 && far.sent.keys().all(|&(level, _)| level == 1));
        // None: told so, and nothing dropped one by one.
        let messages = ask(&mut app, Some(0));
        assert_eq!(told(&messages), [0]);
        assert!(
            !(messages.iter())
                .any(|m| matches!(m, ServerMessage::FarDrop(_) | ServerMessage::FarColumn(_)))
        );
        assert_eq!(app.world().get::<FarLand>(player).unwrap().tiles_sent(), 0);
    }

    /// Where the world has chunks, a tile's cells are what's at their
    /// middles there: full blocks as they are, anything else air, and
    /// fluid as much as fills the cell's middle column; elsewhere the
    /// generator's. What's beside it is read the same way.
    #[test]
    fn cells_come_from_the_worlds_chunks_where_it_has_them() {
        use defaria_core::content::block;
        let terrain = crate::worldgen::Terrain::new(
            crate::worldgen::TerrainSettings::default().seed,
            fixture().planet().unwrap(),
        );
        let full = full_blocks(fixture());
        let tile = Tile {
            level: 1,
            coord: IVec3::new(1, 0, 2),
        };
        let generated = terrain.far_tile(tile);
        // Its eighth 0 is chunk (2, 0, 4), 1 (3, 0, 4), 2 (2, 1, 4).
        let (built, flooded, tufted) = (
            IVec3::new(2, 0, 4),
            IVec3::new(3, 0, 4),
            IVec3::new(2, 1, 4),
        );
        let mut half = Chunk::default();
        for (x, y, z) in Chunk::positions() {
            let pos = IVec3::new(x as i32, y as i32, z as i32);
            // The lower voxel of each pair: half of every cell's column.
            if pos.y % 2 == 0 {
                half.fill_fluid_at(pos, block("water"));
            }
        }
        let chunks: HashMap<IVec3, Chunk> = [
            (built, Chunk::filled(block("planks"))),
            (flooded, half),
            (tufted, Chunk::filled(block("tuft"))),
            // Beside the tile, open.
            (IVec3::new(4, 0, 4), Chunk::default()),
        ]
        .into_iter()
        .collect();
        let mut cells = generated.clone();
        from_chunks(&mut cells, &full, |coord| chunks.get(&coord));
        for (x, y, z) in Chunk::positions() {
            let local = IVec3::new(x as i32, y as i32, z as i32);
            let middle = tile.origin() + local * 2 + 1;
            let chunk = ChunkCoord::split(middle).0.0;
            let (state, fluid) = (cells.cells.at(local), cells.cells.fluid_at(local));
            if chunk == built {
                assert_eq!(state, block("planks"), "{local}");
            } else if chunk == flooded {
                assert!(state.is_air());
                assert_eq!(
                    fluid.map(|f| (f.kind, f.amount)),
                    Some((block("water"), FULL_FLUID / 2))
                );
            } else if chunk == tufted {
                assert!(
                    state.is_air() && fluid.is_none(),
                    "a tuft, not a cell of it"
                );
            } else {
                assert_eq!(state, generated.cells.at(local), "{local}");
            }
        }
        // Beside the tile, in the open chunk: open, where the generator
        // has ground.
        let beside = IVec3::new(16, 0, 0);
        assert_eq!(generated.sides.solid(beside), Some(true));
        assert_eq!(cells.sides.solid(beside), Some(false));
    }

    /// The sea read from the world's chunks stands in each cell where the
    /// generator's own far sea does, so land someone has built on by a far
    /// lake leaves no step in it.
    #[test]
    fn the_sea_is_as_high_from_chunks_as_from_the_generator() {
        let planet = (fixture().planets.iter())
            .find(|planet| planet.id == "fixture:pools")
            .unwrap();
        let settings = crate::worldgen::TerrainSettings::default();
        let terrain = crate::worldgen::Terrain::new(settings.seed, planet);
        let sea = planet.sea_for(settings.generator);
        // Chunks of nothing but the sea, by height.
        let chunks: HashMap<i32, Chunk> = (-16..16)
            .map(|height| {
                let mut chunk = Chunk::default();
                for (x, y, z) in Chunk::positions() {
                    let pos = IVec3::new(x as i32, y as i32, z as i32);
                    let under = i64::from(height * CHUNK_SIZE as i32 + pos.y);
                    let amount = sea.surface() - under * i64::from(FULL_FLUID);
                    let amount = amount.clamp(0, i64::from(FULL_FLUID)) as u16;
                    chunk.start_fluid_at(pos, VoxelFluid::of(sea.fluid, amount), FULL_FLUID);
                }
                (height, chunk)
            })
            .collect();
        let full = full_blocks(fixture());
        for level in 1..=3 {
            let mut surfaces = 0;
            for (x, z) in (-2..2).flat_map(|x| (-2..2).map(move |z| (x, z))) {
                let coord = IVec3::new(x, 0, z);
                let generated = terrain.far_tile(Tile { level, coord });
                let mut read = generated.clone();
                from_chunks(&mut read, &full, |coord| chunks.get(&coord.y));
                for (index, fluid) in generated.cells.fluids() {
                    let local = Chunk::position_of(index);
                    let same = read.cells.fluid_at(local);
                    assert_eq!(same, Some(fluid), "level {level}, {local} of {coord}");
                    surfaces += (fluid.amount < FULL_FLUID) as u32;
                }
            }
            assert!(surfaces > 0, "level {level}");
        }
    }

    /// A block changed in a column the client has makes it again, once
    /// the changes have stopped for a while, from the world's chunk with
    /// the change, and sends it again; not before.
    #[test]
    fn a_column_with_a_block_changed_is_sent_again() {
        let settings = StreamingSettings {
            radius: 2,
            above: 1,
            below: 1,
            surface: 3,
            far: 1,
            ..default()
        };
        let mut app = world_app(fixture().clone())
            .resource(settings)
            .plugins(FarPlugin)
            .build();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(100),
        ));
        let (mut client, server) = link();
        let player = app
            .world_mut()
            .spawn((Connection::new(server), Transform::default(), asking(1)))
            .id();
        app.world_mut().spawn((
            ChunkLoader::default(),
            Transform::from_xyz(8.0, 40.0, 8.0),
            ChildOf(player),
        ));
        run_until(&mut app, player, FarLand::done);
        client.receive();
        // A cell of a tile it has, beyond the loaded chunks, built on.
        let far = app.world().get::<FarLand>(player).unwrap();
        let (column, tile) = (far.sent.iter())
            .flat_map(|(column, tiles)| tiles.iter().map(move |tile| (*column, *tile)))
            .find(|(_, tile)| {
                let chunk = ChunkCoord::split(tile.origin()).0;
                app.world().resource::<ChunkMap>().get(chunk).is_none()
            })
            .expect("a tile beyond the loaded chunks");
        let local = IVec3::new(0, 8, 0);
        let middle = tile.origin() + local * 2 + 1;
        let (coord, at) = ChunkCoord::split(middle);
        let planks = defaria_core::content::block("planks");
        let store = app.world().resource::<WorldSource>().store.clone();
        let mut chunk = store
            .load(coord.0)
            .map_or_else(Chunk::default, |(chunk, _)| chunk);
        chunk.set_at(at, planks);
        chunk.set_at(at + IVec3::Y, planks);
        store.save(coord.0, chunk, 0);
        app.world_mut().write_message(VoxelChanged {
            moved: false,
            pos: middle,
            before: BlockState::AIR,
            after: planks,
            fluid_before: None,
            fluid_after: None,
        });
        // Not at once.
        app.update();
        let columns = |client: &mut defaria_core::net::ClientLink| {
            (client.receive().into_iter())
                .filter_map(|m| match m {
                    ServerMessage::FarColumn(tiles) => Some(tiles),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert!(
            columns(&mut client).is_empty(),
            "sent before the edits stopped"
        );
        for _ in 0..(STALE_SECONDS * 10.0) as usize + 5 {
            app.update();
        }
        run_until(&mut app, player, FarLand::done);
        let sent = columns(&mut client);
        assert_eq!(sent.len(), 1, "one column sent again");
        assert!(
            sent[0]
                .iter()
                .all(|t| (t.tile.level, t.tile.coord.xz()) == column)
        );
        let again = sent[0].iter().find(|t| t.tile == tile).expect("the tile");
        assert_eq!(
            again.cells.at(local),
            planks,
            "made from the chunk built on"
        );
    }
}
