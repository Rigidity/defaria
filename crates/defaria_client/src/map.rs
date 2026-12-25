//! The map: the land the player's been near, seen from above, kept by
//! world and planet, and the minimap that shows it. See "The map" in
//! `docs/world-format.md` for its files.
//!
//! - The client makes it from the chunks the server sends anyway
//!   ([`explore`]): each column's highest block, by the colour of its
//!   textures ([`surface`]). The server knows nothing of it.
//! - It's kept in tiles ([`tile`]), read as they're wanted and written in
//!   the background ([`store`]): in a world's own folder in single
//!   player, and in the data folder, by the server's key, on a server.
//! - Anything shows it with a [`MapView`] ([`draw`]); [`minimap`] is one.
//!
//! It shows land and nothing else: it doesn't point out what's on it,
//! which players are to find for themselves.

pub mod draw;
pub mod explore;
pub mod minimap;
pub mod store;
pub mod surface;
pub mod tile;

use std::path::{Path, PathBuf};

use bevy::prelude::*;
use defaria_core::{
    net::ServerMessage,
    save::{DataFolder, WorldFolder, planet_folder_name},
    server_list::ServerList,
};

use crate::{
    connecting::ConnectStatus,
    net::{ChunksOfVisit, FromServer, ReceiveSystems},
    session::GameState,
};
use draw::{MapImages, MapView};
use explore::Exploring;
use store::WorldMap;

/// In a world's folder, its maps in single player.
pub const WORLD_MAPS: &str = "map";
/// In the data folder, the maps of the servers played on.
pub const SERVER_MAPS: &str = "maps";

pub struct MapPlugin;

impl Plugin for MapPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<MapView>()
            .register_type::<minimap::Minimap>()
            .register_type::<minimap::PlayerArrow>()
            .init_resource::<WorldMap>()
            .init_resource::<MapOf>()
            .init_resource::<Exploring>()
            .init_resource::<MapImages>()
            .add_systems(Startup, minimap::spawn_minimap)
            .add_systems(
                PreUpdate,
                (open_the_planets_map, explore::note_chunks)
                    .chain()
                    .after(ReceiveSystems),
            )
            .add_systems(
                Update,
                (update_the_map, explore::explore.run_if(chunks_are_the_maps))
                    .chain()
                    .run_if(in_state(GameState::Playing)),
            )
            // Once the player has moved, in time for this frame's layout.
            .add_systems(
                PostUpdate,
                (
                    minimap::follow_the_player,
                    draw::add_sheets,
                    draw::show_maps,
                )
                    .chain()
                    .before(bevy::ui::UiSystems::Prepare),
            )
            .add_systems(OnExit(GameState::Playing), close_the_map)
            .add_systems(Last, save_on_exit);
    }
}

/// Which planet the map is of: the one the server last said the player's
/// on, and which of the player's visits to a planet that is.
#[derive(Resource, Debug, Default)]
struct MapOf(Option<(String, u32)>);

/// Where the maps of the world being played are kept: in its folder in
/// single player, or for a server in the data folder, by the server's
/// key. `None` for one that's kept nowhere.
fn maps_folder(
    status: Option<&ConnectStatus>,
    world: Option<&Path>,
    data: Option<&Path>,
) -> Option<PathBuf> {
    let Some(ConnectStatus::Playing { server }) = status else {
        return Some(world?.join(WORLD_MAPS));
    };
    let data = data?;
    let servers = ServerList::load(Some(data)).ok()?;
    let key = servers.fingerprint(&server.address)?;
    Some(data.join(SERVER_MAPS).join(key.to_string()))
}

/// Opens the map of the planet the server says the player's on, saving
/// the last one's.
fn open_the_planets_map(
    mut messages: MessageReader<FromServer>,
    mut of: ResMut<MapOf>,
    mut map: ResMut<WorldMap>,
    mut images: ResMut<MapImages>,
    status: Option<Res<ConnectStatus>>,
    world: Option<Res<WorldFolder>>,
    data: Option<Res<DataFolder>>,
) {
    for FromServer(message) in messages.read() {
        let ServerMessage::Planet { id, visit } = message else {
            continue;
        };
        if of.0.as_ref().is_none_or(|(planet, _)| planet != id) {
            map.save_now();
            let folder = maps_folder(
                status.as_deref(),
                world.as_ref().map(|folder| folder.0.as_path()),
                data.as_ref().map(|folder| folder.0.as_path()),
            );
            *map = WorldMap::open(folder.map(|folder| folder.join(planet_folder_name(id))));
            images.forget();
        }
        of.0 = Some((id.clone(), *visit));
    }
}

/// Whether the chunks the client has are of the planet the map is of:
/// going to another, the chunks and the planet are told of apart, in
/// either order.
fn chunks_are_the_maps(of: Res<MapOf>, chunks: Res<ChunksOfVisit>) -> bool {
    (of.0.as_ref()).is_some_and(|&(_, visit)| chunks.0 == Some(visit))
}

fn update_the_map(mut map: ResMut<WorldMap>, time: Res<Time<Real>>) {
    map.update(time.delta_secs());
}

/// Leaving the world: its map is saved, and the next has its own.
fn close_the_map(
    mut of: ResMut<MapOf>,
    mut map: ResMut<WorldMap>,
    mut images: ResMut<MapImages>,
    mut exploring: ResMut<Exploring>,
) {
    map.save_now();
    *map = WorldMap::default();
    of.0 = None;
    images.forget();
    exploring.forget();
}

/// The game stopping while in a world.
fn save_on_exit(mut exits: MessageReader<AppExit>, mut map: ResMut<WorldMap>) {
    if exits.read().next().is_some() {
        map.save_now();
    }
}
