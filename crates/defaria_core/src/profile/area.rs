//! What a frame's time is said to have gone on, and which of it each
//! system is.

/// The parts of the game a frame's time is divided among, as a player
/// would name them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Area {
    Meshing,
    Lighting,
    Chunks,
    DistantLand,
    Fluids,
    Machines,
    Scripts,
    World,
    Player,
    Messages,
    Saving,
    Interface,
    Map,
    Effects,
    Sound,
    /// Preparing what the GPU draws.
    Drawing,
    /// New meshes and textures going to the GPU.
    Uploading,
    /// Shaders being made ready, the first time they're drawn with.
    Shaders,
    /// The frame done, waiting for the screen's next refresh or for the
    /// GPU to finish an earlier one.
    Screen,
    /// The window's own events, between frames.
    Window,
    /// The server's frame, where it's stepped with the client's.
    Server,
    /// The server's systems, run by the thread the game's frames are on
    /// while it waited for its own: they share the threads they run on.
    Borrowed,
    /// The game's systems, run by a thread of the server's while it waited
    /// for its own.
    Lent,
    /// The rest of Bevy.
    Engine,
    /// The profiler, the headless runner and other developer tools.
    Tools,
    /// Nothing that's timed was running.
    Unknown,
}

impl Area {
    pub const ALL: [Area; 26] = [
        Area::Meshing,
        Area::Lighting,
        Area::Chunks,
        Area::DistantLand,
        Area::Fluids,
        Area::Machines,
        Area::Scripts,
        Area::World,
        Area::Player,
        Area::Messages,
        Area::Saving,
        Area::Interface,
        Area::Map,
        Area::Effects,
        Area::Sound,
        Area::Drawing,
        Area::Uploading,
        Area::Shaders,
        Area::Screen,
        Area::Window,
        Area::Server,
        Area::Borrowed,
        Area::Lent,
        Area::Engine,
        Area::Tools,
        Area::Unknown,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Area::Meshing => "Terrain meshing",
            Area::Lighting => "Lighting",
            Area::Chunks => "Chunk loading",
            Area::DistantLand => "Distant land",
            Area::Fluids => "Fluids",
            Area::Machines => "Machines",
            Area::Scripts => "Mods' scripts",
            Area::World => "World rules",
            Area::Player => "Player",
            Area::Messages => "Server messages",
            Area::Saving => "Saving",
            Area::Interface => "Interface",
            Area::Map => "Map",
            Area::Effects => "Sky and effects",
            Area::Sound => "Sound",
            Area::Drawing => "Drawing",
            Area::Uploading => "Sending to the GPU",
            Area::Shaders => "Preparing shaders",
            Area::Screen => "Waiting for screen or GPU",
            Area::Window => "Window events",
            Area::Server => "Server's tick",
            Area::Borrowed => "Helping the server",
            Area::Lent => "Helping the game",
            Area::Engine => "Engine",
            Area::Tools => "Developer tools",
            Area::Unknown => "Not accounted for",
        }
    }
}

/// Whose frames a system is part of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lane {
    /// The client's own.
    Game,
    /// Handing a frame over to be drawn, which the client's thread does
    /// after its own systems, once the last one's drawn.
    Extract,
    /// Drawing it, on other threads, beside the client's next frame.
    Render,
    /// The server's.
    Server,
    /// Work given to other threads, which no frame waits for.
    Task,
}

/// How a span counts towards a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    Work,
    /// Runs other systems, which count before it.
    Runs,
    /// Waits for something outside the game.
    Waits,
    /// Sleeps on purpose, in a headless run: not part of the frame.
    Sleeps,
}

/// What the system called `name` is part of, and how it counts, by the
/// first of these found in its path.
pub(super) fn place(name: &str, lane: Lane) -> (Area, Kind) {
    use Area::*;
    let kind = match name {
        _ if name.ends_with("::render_system") => return (Screen, Kind::Waits),
        _ if name.ends_with("::prepare_windows") => return (Screen, Kind::Waits),
        _ if name.ends_with("::hold_the_frame_rate") => return (Screen, Kind::Waits),
        _ if name.ends_with("::keep_pace_with_the_server") => return (Tools, Kind::Sleeps),
        _ if name.ends_with("::camera_driver") => Kind::Runs,
        _ => Kind::Work,
    };
    let table: &[(&str, Area)] = match lane {
        Lane::Render | Lane::Extract => &[
            ("process_pipeline_queue", Shaders),
            ("::allocate_and_free_meshes", Uploading),
            ("::prepare_assets<", Uploading),
            ("::prepare_erased_assets<", Uploading),
            ("::extract_render_asset<", Uploading),
            ("::extract_erased_render_asset<", Uploading),
            ("", Drawing),
        ],
        Lane::Game | Lane::Server | Lane::Task => &[
            ("::profiler::", Tools),
            ("defaria::headless::", Tools),
            ("defaria::devtools::", Tools),
            ("bevy_remote::", Tools),
            ("defaria::integrated::", Server),
            ("defaria::mod_reload::", Engine),
            ("defaria::", Messages),
            ("defaria_client::meshing::", Meshing),
            ("defaria_client::block_texture::", Meshing),
            ("defaria_client::voxel_material::", Meshing),
            ("defaria_client::far::", DistantLand),
            ("defaria_client::map::", Map),
            ("defaria_client::culling::", Drawing),
            ("defaria_client::net::", Messages),
            ("defaria_client::replication::", Messages),
            ("defaria_client::edit_prediction::", Messages),
            ("defaria_client::prediction::", Player),
            ("defaria_client::input::", Player),
            ("defaria_client::fly_camera::", Player),
            ("defaria_client::view_bob::", Player),
            ("defaria_client::hand::", Player),
            ("defaria_client::lighting::", Lighting),
            ("defaria_client::dynamic_light::", Lighting),
            ("defaria_client::particles::", Effects),
            ("defaria_client::rain::", Effects),
            ("defaria_client::weather::", Effects),
            ("defaria_client::sky", Effects),
            ("defaria_client::fog::", Effects),
            ("defaria_client::cracks::", Effects),
            ("defaria_client::surroundings::", Effects),
            ("defaria_client::sound::", Sound),
            ("defaria_client::music::", Sound),
            ("defaria_client::ambience::", Sound),
            ("defaria_client::script::", Scripts),
            ("defaria_client::settings::", Saving),
            ("defaria_client::", Interface),
            ("defaria_core::script::", Scripts),
            ("defaria_core::save::", Saving),
            ("defaria_core::world::", Chunks),
            ("defaria_core::physics::", Player),
            ("defaria_core::player::", Player),
            ("defaria_core::", World),
            ("defaria_server::light::", Lighting),
            ("defaria_server::streaming::", Chunks),
            ("defaria_server::worldgen::", Chunks),
            ("defaria_server::simulation::", Chunks),
            ("defaria_server::loader_block::", Chunks),
            ("defaria_server::far::", DistantLand),
            ("defaria_server::fluid::", Fluids),
            ("defaria_server::fluid_container::", Fluids),
            ("defaria_server::fluid_network::", Machines),
            ("defaria_server::network::", Machines),
            ("defaria_server::connections::", Machines),
            ("defaria_server::machine::", Machines),
            ("defaria_server::burner::", Machines),
            ("defaria_server::recipe::", Machines),
            ("defaria_server::catch_up::", Machines),
            ("defaria_server::block_entity::", Machines),
            ("defaria_server::script::", Scripts),
            ("defaria_server::save::", Saving),
            ("defaria_server::server::movement::", Player),
            ("defaria_server::server::", Messages),
            ("defaria_server::", World),
            ("bevy_ui", Interface),
            ("bevy_text::", Interface),
            ("bevy_picking::", Interface),
            ("bevy_input_focus::", Interface),
            ("bevy_audio::", Sound),
            ("bevy_render::", Drawing),
            ("bevy_pbr::", Drawing),
            ("bevy_camera::", Drawing),
            ("bevy_core_pipeline::", Drawing),
            ("bevy_light::", Drawing),
            ("bevy_mesh::", Drawing),
            ("bevy_sprite", Drawing),
            ("", Engine),
        ],
    };
    // Its own path, not that of the types it's generic over.
    let own = name.split_inclusive('<').next().unwrap_or(name);
    let area = (table.iter())
        .find(|(part, _)| own.contains(part))
        .map_or(Engine, |&(_, area)| area);
    (area, kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_area_is_listed_in_order() {
        for (index, area) in Area::ALL.into_iter().enumerate() {
            assert_eq!(area as usize, index, "{area:?}");
        }
    }

    #[test]
    fn systems_go_by_where_they_are() {
        let area = |name, lane| place(name, lane).0;
        for (name, lane, expected) in [
            (
                "defaria_client::meshing::remesh_changed_chunks",
                Lane::Game,
                Area::Meshing,
            ),
            (
                "defaria_client::inventory_screen::list::fill",
                Lane::Game,
                Area::Interface,
            ),
            (
                "defaria_server::fluid::flow::flow",
                Lane::Server,
                Area::Fluids,
            ),
            (
                "defaria_server::fluid_network::solve",
                Lane::Server,
                Area::Machines,
            ),
            (
                "bevy_ui::layout::ui_layout_system",
                Lane::Game,
                Area::Interface,
            ),
            // The type it's for isn't where it is.
            (
                "bevy_asset::assets::track_assets<bevy_ui::Thing>",
                Lane::Game,
                Area::Engine,
            ),
            (
                "bevy_render::render_asset::prepare_assets<bevy_render::mesh::RenderMesh>",
                Lane::Render,
                Area::Uploading,
            ),
            (
                "defaria_client::meshing::extract",
                Lane::Render,
                Area::Drawing,
            ),
        ] {
            assert_eq!(area(name, lane), expected, "{name}");
        }
    }

    /// The systems told apart by name are still called that.
    #[test]
    fn some_systems_go_by_name() {
        use bevy::{core_pipeline::schedule::camera_driver, render::renderer::render_system};
        use std::any::type_name_of_val;
        let render = |name| place(name, Lane::Render);
        let waits = (Area::Screen, Kind::Waits);
        assert_eq!(render(type_name_of_val(&render_system)), waits);
        assert_eq!(render("bevy_render::view::window::prepare_windows"), waits);
        assert_eq!(render(type_name_of_val(&camera_driver)).1, Kind::Runs);
        assert_eq!(
            render("bevy_render::render_resource::pipeline_cache::process_pipeline_queue_system"),
            (Area::Shaders, Kind::Work)
        );
        assert_eq!(
            place("defaria::integrated::keep_pace_with_the_server", Lane::Game),
            (Area::Tools, Kind::Sleeps)
        );
    }
}
