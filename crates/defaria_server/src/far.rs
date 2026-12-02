//! Sending each client the distant land around its player (see
//! `defaria_core::far`), as many levels of it as the client asks for
//! (`ClientMessage::DistantLand`, none until it does) and the server's
//! [`StreamingSettings::far`] allows: the tiles of the columns wanted around the
//! player's chunk ([`far::wanted_columns`]), made by the generator on the
//! async task pool a column at a time, the nearest first, and sent once
//! the client has its chunks (nothing held back) and the network has room;
//! and those it has that it no longer wants dropped.
//!
//! The tiles are the generator's answer, so land someone has changed
//! shows from afar as it was generated: see "Distant land" in
//! `docs/decisions.md`.

use std::collections::VecDeque;

use bevy::{
    platform::collections::{HashMap, HashSet},
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};

use crate::{
    server::Connection,
    streaming::{ChunkLoader, WorldSource, loader_chunk},
};
use defaria_core::{
    far::{self, Tile, TileCells},
    net::{ClientMessage, ServerMessage},
    streaming::StreamingSettings,
    world::CHUNK_SIZE,
};

/// Columns of tiles being made at once for each client.
pub const MAKING: usize = 4;

pub struct FarPlugin;

impl Plugin for FarPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Last,
            (start_far_land, note_far_levels, send_far_land)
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
}

impl FarLand {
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

/// See the module docs.
fn send_far_land(
    settings: Res<StreamingSettings>,
    source: Option<Res<WorldSource>>,
    loaders: Query<(&GlobalTransform, &ChildOf), With<ChunkLoader>>,
    mut connections: Query<(&mut Connection, &mut FarLand)>,
) {
    let Some(terrain) = source.as_ref().and_then(|source| source.terrain.clone()) else {
        // No land to show from afar: there's none to make wherever the
        // players are, so it's all sent around each.
        for (transform, parent) in &loaders {
            if let Ok((_, mut far)) = connections.get_mut(parent.parent()) {
                far.center = Some(loader_chunk(transform).xz());
            }
        }
        return;
    };
    for (transform, parent) in &loaders {
        let Ok((mut connection, mut far)) = connections.get_mut(parent.parent()) else {
            continue;
        };
        let (connection, far) = (&mut *connection, &mut *far);
        let center = loader_chunk(transform).xz();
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
                for tile in far.sent.remove(&column).unwrap_or_default() {
                    connection.send(ServerMessage::FarDrop(tile));
                }
            }
            // Made, being made or waiting to go: not made again.
            let underway: HashSet<Column> = (far.making.iter().map(|(column, _)| *column))
                .chain(far.made.iter().map(|(column, _)| *column))
                .collect();
            far.queue = (wanted.into_iter())
                .filter(|column| !far.sent.contains_key(column) && !underway.contains(column))
                .collect();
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
            let terrain = terrain.clone();
            let task = AsyncComputeTaskPool::get().spawn(async move { make(&terrain, column) });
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
            let sent = tiles.iter().map(|tile| tile.tile).collect();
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

/// Makes the tiles of `column` that hold its land.
fn make(terrain: &crate::worldgen::Terrain, (level, column): Column) -> Vec<TileCells> {
    let (low, high) = terrain.far_band(level, column);
    let size = (CHUNK_SIZE as i32) << level;
    (low.div_euclid(size)..=high.div_euclid(size))
        .map(|y| {
            let tile = Tile {
                level,
                coord: IVec3::new(column.x, y, column.y),
            };
            terrain.far_tile(tile)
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
}
