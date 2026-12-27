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
//! - Past what's explored, it shows the distant land the server sends,
//!   where the player has it on, fainter ([`distant`]).
//! - Anything shows it with a [`MapView`] ([`draw`]): the [`minimap`], and
//!   the map [`screen`] (M).
//! - On it are the places the player has marked ([`waypoints`]), which
//!   show in the world too ([`markers`]), and their gravestones
//!   ([`graves`]).
//!
//! It shows land, what the player marks and what they left behind: it
//! doesn't point out what's on the land, which players are to find for
//! themselves.

pub mod distant;
pub mod draw;
pub mod explore;
pub mod graves;
pub mod markers;
pub mod minimap;
pub mod screen;
pub mod store;
pub mod surface;
pub mod tile;
pub mod waypoint_editor;
pub mod waypoints;

use std::path::{Path, PathBuf};

use bevy::{
    app::MainScheduleOrder, camera::visibility::VisibilitySystems, ecs::schedule::ScheduleLabel,
    prelude::*,
};
use defaria_core::{
    net::ServerMessage,
    save::{DataFolder, WorldFolder, planet_folder_name},
    server_list::ServerList,
};

use crate::{
    connecting::ConnectStatus,
    fly_camera::place_the_camera,
    net::{FromServer, PlanetVisit, ReceiveSystems},
    session::GameState,
    ui::{playing, typing},
};
use distant::DistantMap;
use draw::{MapImages, MapView};
use explore::Exploring;
use graves::Graves;
use store::WorldMap;
use waypoints::Waypoints;

/// In a world's folder, its maps in single player.
pub const WORLD_MAPS: &str = "map";
/// In the data folder, the maps of the servers played on.
pub const SERVER_MAPS: &str = "maps";

pub struct MapPlugin;

/// Runs after [`Last`], so it sees an [`AppExit`] sent anywhere in the frame
/// the game stops after. A game that stops without one (Cmd+Q on macOS)
/// saves the map as it's dropped. The server stops after it, and with it
/// the world's lock goes: the map's in the world's folder too.
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct SaveMapOnExit;

/// Where the map is saved as the world's left, in [`OnExit`]. The server
/// stops after it too.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct CloseTheMap;

impl Plugin for MapPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(UiMaterialPlugin::<draw::RoundTile>::default())
            .register_type::<MapView>()
            .register_type::<minimap::Minimap>()
            .register_type::<minimap::MinimapRing>()
            .register_type::<minimap::PlayerArrow>()
            .register_type::<draw::RoundMap>()
            .register_type::<draw::OnMap>()
            .register_type::<draw::HeldAtEdge>()
            .register_type::<markers::Marker>()
            .register_type::<markers::InWorld>()
            .register_type::<waypoint_editor::WaypointEditor>()
            .register_type::<screen::MapScreen>()
            .register_type::<screen::MapCanvas>()
            .register_type::<screen::MapPod>()
            .register_type::<screen::MapPointerText>()
            .init_resource::<WorldMap>()
            .init_resource::<MapOf>()
            .init_resource::<Exploring>()
            .init_resource::<MapImages>()
            .init_resource::<DistantMap>()
            .init_resource::<screen::MapZoom>()
            .init_resource::<Waypoints>()
            .init_resource::<Graves>()
            .add_systems(
                Startup,
                (minimap::spawn_minimap, markers::spawn_world_markers),
            )
            .add_systems(
                PreUpdate,
                (
                    open_the_planets_map,
                    screen::close_on_another_planet,
                    explore::note_chunks,
                    distant::note_distant_land,
                    graves::note_graves,
                )
                    .chain()
                    .after(ReceiveSystems),
            )
            .add_systems(
                Update,
                (
                    update_the_map,
                    explore::explore.run_if(chunks_are_the_maps),
                    distant::map_distant_land,
                    screen::toggle_map.run_if(not(typing)),
                    screen::move_with_the_keys.run_if(not(typing)),
                    waypoint_editor::mark_where_the_player_is
                        .run_if(playing)
                        .run_if(not(typing)),
                    waypoint_editor::save_on_enter,
                    waypoint_editor::focus_the_name,
                    waypoint_editor::show_the_choices,
                    waypoints::say_what_went_wrong,
                )
                    .chain()
                    .run_if(in_state(GameState::Playing)),
            )
            // Once the player and the camera have moved, in time for this
            // frame's layout.
            .add_systems(
                PostUpdate,
                (
                    minimap::follow_the_player,
                    minimap::point_the_arrows,
                    screen::say_where_the_pointer_is,
                    draw::add_sheets,
                    draw::show_maps,
                    markers::make_markers,
                    draw::place_on_maps,
                    markers::place_in_the_world,
                )
                    .chain()
                    .after(place_the_camera)
                    .before(bevy::ui::UiSystems::Prepare)
                    .before(VisibilitySystems::VisibilityPropagate),
            )
            .add_systems(
                OnExit(GameState::Playing),
                close_the_map.in_set(CloseTheMap),
            )
            .init_schedule(SaveMapOnExit)
            .add_systems(SaveMapOnExit, save_on_exit);
        let mut order = app.world_mut().resource_mut::<MainScheduleOrder>();
        order.insert_after(Last, SaveMapOnExit);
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

/// Goes on to the map of the planet the server says the player's on.
fn open_the_planets_map(
    mut messages: MessageReader<FromServer>,
    mut of: ResMut<MapOf>,
    mut map: ResMut<WorldMap>,
    mut images: ResMut<MapImages>,
    mut waypoints: ResMut<Waypoints>,
    status: Option<Res<ConnectStatus>>,
    world: Option<Res<WorldFolder>>,
    data: Option<Res<DataFolder>>,
) {
    for FromServer(message) in messages.read() {
        let ServerMessage::Planet { id, visit } = message else {
            continue;
        };
        if of.0.as_ref().is_none_or(|(planet, _)| planet != id) {
            let folder = maps_folder(
                status.as_deref(),
                world.as_ref().map(|folder| folder.0.as_path()),
                data.as_ref().map(|folder| folder.0.as_path()),
            )
            .map(|folder| folder.join(planet_folder_name(id)));
            *waypoints = Waypoints::open(folder.as_deref());
            map.go_to(folder);
            images.forget();
        }
        of.0 = Some((id.clone(), *visit));
    }
}

/// Whether the chunks the client has are of the planet the map is of:
/// going to another, the chunks and the planet are told of apart, in
/// either order.
fn chunks_are_the_maps(of: Res<MapOf>, visits: Res<PlanetVisit>) -> bool {
    (of.0.as_ref()).is_some_and(|&(_, visit)| visits.chunks == Some(visit))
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
    mut distant: ResMut<DistantMap>,
    mut waypoints: ResMut<Waypoints>,
    mut graves: ResMut<Graves>,
) {
    map.save_now();
    *waypoints = Waypoints::default();
    *graves = Graves::default();
    *map = WorldMap::default();
    of.0 = None;
    images.forget();
    exploring.forget();
    distant.forget();
}

/// The game stopping while in a world.
fn save_on_exit(mut exits: MessageReader<AppExit>, mut map: ResMut<WorldMap>) {
    if exits.read().next().is_some() {
        map.save_now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connecting::ServerTarget;
    use defaria_core::{server_list::Fingerprint, testing::temp_folder};

    /// Chunks go on the map only once they and it are of the same visit,
    /// whichever of the two the client hears of first.
    #[test]
    fn chunks_go_on_their_own_planets_map() {
        for planet_first in [true, false] {
            let mut app = App::new();
            app.init_resource::<MapOf>()
                .init_resource::<WorldMap>()
                .init_resource::<MapImages>()
                .init_resource::<PlanetVisit>()
                .init_resource::<Waypoints>()
                .add_message::<FromServer>()
                .add_systems(Update, open_the_planets_map);
            let theirs = |app: &mut App| {
                app.update();
                app.world_mut()
                    .run_system_cached(chunks_are_the_maps)
                    .unwrap()
            };
            let planet = |app: &mut App, visit: u32| {
                let id = format!("test:planet_{visit}");
                let message = ServerMessage::Planet { id, visit };
                app.world_mut().write_message(FromServer(message));
            };
            let chunks = |app: &mut App, visit: u32| {
                app.world_mut().resource_mut::<PlanetVisit>().chunks = Some(visit);
            };
            assert!(!theirs(&mut app));
            for visit in 0..2 {
                if planet_first {
                    planet(&mut app, visit);
                } else {
                    chunks(&mut app, visit);
                }
                assert!(!theirs(&mut app), "only one of them says {visit}");
                if planet_first {
                    chunks(&mut app, visit);
                } else {
                    planet(&mut app, visit);
                }
                assert!(theirs(&mut app));
            }
        }
    }

    /// A server's maps go by its key, and never in the world last played
    /// alone.
    #[test]
    fn a_world_and_a_server_each_have_their_own_maps() {
        let data = temp_folder("map-folders");
        let world = data.join("worlds").join("home");
        let key = Fingerprint([7; 32]);
        let mut servers = ServerList::load(Some(&data)).unwrap();
        servers.remember("known:1", key).unwrap();
        let playing = |address: &str| ConnectStatus::Playing {
            server: ServerTarget {
                name: String::new(),
                address: address.into(),
            },
        };
        let folder = |status: &ConnectStatus| maps_folder(Some(status), Some(&world), Some(&data));
        assert_eq!(folder(&ConnectStatus::Idle), Some(world.join(WORLD_MAPS)));
        assert_eq!(
            folder(&playing("known:1")),
            Some(data.join(SERVER_MAPS).join(key.to_string()))
        );
        assert_eq!(folder(&playing("unknown:1")), None);
        assert_eq!(maps_folder(None, None, Some(&data)), None, "in memory");
    }
}
