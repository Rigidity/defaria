//! The game. `main.rs` only parses CLI flags and runs [`GamePlugin`]: a
//! client ([`ClientPlugin`]) and a server ([`ServerPlugin`]) in its own
//! app, in this process, talking through messages (`defaria_core::net`).
//!
//! The game's code is in three crates: `defaria_core` (what both sides
//! know: content, the world, the player and the protocol),
//! `defaria_server` (what only the server runs) and `defaria_client` (how
//! it's shown and played). Each feature is its own plugin in its own
//! module there, registered in [`ClientPlugin`] or [`ServerPlugin`]. The
//! client builds from `defaria_core` and `defaria_client` alone, the
//! server from `defaria_core` and `defaria_server`.

pub mod connecting;
pub mod content_tools;
pub mod dedicated;
mod devtools;
pub mod editor;
#[cfg(test)]
mod engine_names;
pub mod headless;
pub mod identity;
pub mod integrated;
pub mod mod_reload;
pub mod mod_transfer;
pub mod planets;
pub mod quic;
pub mod server;
pub mod signals;

pub use devtools::{Cli, DevToolsPlugin, ScreenshotMode};
pub use integrated::{
    ExitOnRefusal, IntegratedServer, IntegratedServerPlugin, ServerThread, StepServer,
};

use bevy::{prelude::*, render::RenderApp};
use defaria_core::profile::{self, Lane};

/// The game as it's played: the client, drawing and playing what a server
/// sends, and a server for it in this process ([`IntegratedServerPlugin`]).
pub struct GamePlugin;

impl Plugin for GamePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            ClientPlugin,
            IntegratedServerPlugin,
            crate::connecting::BackgroundConnectPlugin,
            crate::mod_reload::ModReloadPlugin,
            // Last, so that it finishes after them.
            TimeSystemsPlugin,
        ));
    }
}

/// Times every system for the frame profiler.
struct TimeSystemsPlugin;

impl Plugin for TimeSystemsPlugin {
    fn build(&self, _: &mut App) {}

    /// Now that the plugins before it have added theirs (some do in their own
    /// `finish`), and while the render world's are still at hand
    /// (pipelined rendering takes them in `cleanup`).
    fn finish(&self, app: &mut App) {
        profile::time_systems(app.world_mut(), Lane::Game);
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            profile::time_systems(render.world_mut(), Lane::Render);
        }
    }
}

/// The client: drawing the chunks a server sends, the UI, and the local
/// player, moved by the keys and mouse, whose intents go to the server.
pub struct ClientPlugin;

impl Plugin for ClientPlugin {
    fn build(&self, app: &mut App) {
        // Only core and the client: the client builds without the server.
        use defaria_client::*;
        use defaria_core::*;

        app.add_plugins((
            // First: the others read the content as they start.
            content::ContentPlugin,
            ui::UiPlugin,
            hotbar::HotbarPlugin,
            (origin::OriginPlugin, fly_camera::FlyCameraPlugin),
            physics::PhysicsPlugin,
            player::PlayerPlugin,
            view_bob::ViewBobPlugin,
            meshing::MeshingPlugin,
            voxel_material::VoxelMaterialPlugin,
            world::WorldPlugin,
            dynamic_light::DynamicLightPlugin,
            session::SessionPlugin,
            fog::FogPlugin,
            fov::FovPlugin,
            input::InputPlugin,
        ))
        // Bevy takes at most 15 plugins in one tuple.
        .add_plugins((
            crosshair::CrosshairPlugin,
            (
                cracks::CracksPlugin,
                mining_hint::MiningHintPlugin,
                defaria_client::looked_at::LookedAtPlugin,
                (
                    defaria_client::cables::CablesPlugin,
                    defaria_client::line_view::LineViewPlugin,
                ),
                defaria_client::tool_heat::ToolHeatPlugin,
            ),
            machine_screen::MachineScreenPlugin,
            inventory_screen::InventoryScreenPlugin,
            use_action::UseActionPlugin,
            hotbar_ui::HotbarUiPlugin,
            defaria_client::net::ClientNetPlugin,
            menu::MenuPlugin,
            pause::PausePlugin,
            defaria_client::replication::ReplicationPlugin,
            edit_prediction::EditPredictionPlugin,
            prediction::PredictionPlugin,
            defaria_client::script::ClientScriptPlugin,
            defaria_client::connecting::ConnectStatusPlugin,
            defaria_client::chat::ChatPlugin,
        ))
        .add_plugins((
            defaria_client::sky::SkyPlugin,
            defaria_client::sky_bodies::SkyBodiesPlugin,
            defaria_client::stats_hud::StatsHudPlugin,
            defaria_client::death::DeathPlugin,
            defaria_client::particles::ParticlePlugin,
            defaria_client::culling::ChunkCullingPlugin,
            defaria_client::quest_screen::QuestScreenPlugin,
            defaria_client::recipe_book::RecipeBookPlugin,
            defaria_client::settings::SettingsPlugin,
            (
                defaria_client::settings_screen::SettingsScreenPlugin,
                defaria_client::video::VideoPlugin,
            ),
            defaria_client::sound::SoundPlugin,
        ))
        .add_plugins((
            defaria_client::weather::WeatherPlugin,
            defaria_client::rain::RainPlugin,
            defaria_client::controls_screen::ControlsScreenPlugin,
            defaria_client::far::FarLandPlugin,
            defaria_client::item_target::ItemTargetPlugin,
            (
                defaria_client::hand::HandPlugin,
                defaria_client::hand::material::HandMaterialPlugin,
            ),
            (
                defaria_client::readouts::ReadoutsPlugin,
                defaria_client::arrival::ArrivalPlugin,
                defaria_client::map::MapPlugin,
                defaria_client::noclip_hud::NoclipHudPlugin,
                defaria_client::profiler::ProfilerPlugin,
            ),
            defaria_client::notice::NoticePlugin,
            defaria_client::journal::JournalPlugin,
            defaria_client::music::MusicPlugin,
            defaria_client::ambience::AmbiencePlugin,
            defaria_client::star_chart::StarChartPlugin,
            defaria_client::ship_screen::ShipScreenPlugin,
            defaria_client::ship_outline::ShipOutlinePlugin,
        ));
    }
}

/// The server: the world, its simulation, scripts and saving, and its
/// players' connections. Everything the game decides happens here.
pub struct ServerPlugin;

impl Plugin for ServerPlugin {
    fn build(&self, app: &mut App) {
        // Only core and the server: the server builds without the client.
        use defaria_core::{content, hotbar, physics, player, use_action, world};
        use defaria_server::*;

        app.register_type::<player::Player>()
            .register_type::<player::Look>()
            .add_plugins((
                // First: the others read the content as they start.
                content::ContentPlugin,
                world::WorldPlugin,
                physics::PhysicsPlugin,
                hotbar::HotbarPlugin,
                inventory::InventoryPlugin,
                block_edit::BlockEditPlugin,
                light::LightPlugin,
                streaming::StreamingPlugin,
                mining::MiningPlugin,
                fluid::FluidPlugin,
                game_mode::GameModePlugin,
                connections::ConnectionsPlugin,
                network::NetworkPlugin,
                block_entity::BlockEntityPlugin,
                machine::MachinePlugin,
            ))
            .add_plugins((
                (recipe::RecipePlugin, defaria_server::burner::BurnerPlugin),
                script::ScriptPlugin,
                script::machine::MachineScriptPlugin,
                wrench::WrenchPlugin,
                fluid_container::FluidContainerPlugin,
                support::SupportPlugin,
                use_action::UseActionPlugin,
                (
                    defaria_server::server::ServerNetPlugin,
                    defaria_server::server::looked_at::LookedAtPlugin,
                    defaria_server::server::line_view::LineViewPlugin,
                    defaria_server::server::cables::CablesPlugin,
                ),
                defaria_server::chat::ChatPlugin,
                defaria_server::command::CommandPlugin,
                defaria_server::day::DayPlugin,
                (
                    defaria_server::crafting::CraftingPlugin,
                    defaria_server::tool_parts::ToolPartsPlugin,
                    defaria_server::worn::WornPlugin,
                ),
                defaria_server::stats::StatsPlugin,
                defaria_server::food::FoodPlugin,
                defaria_server::spawn::SpawnPlugin,
            ))
            .add_plugins(defaria_server::leaf_decay::LeafDecayPlugin)
            .add_plugins(defaria_server::quest::QuestPlugin)
            .add_plugins(defaria_server::clue::CluePlugin)
            .add_plugins(defaria_server::dropped_item::DroppedItemPlugin)
            .add_plugins(defaria_server::loader_block::LoaderBlockPlugin)
            .add_plugins(defaria_server::grave::GravePlugin)
            .add_plugins(defaria_server::laid_item::LaidItemPlugin)
            .add_plugins(defaria_server::respawn_point::RespawnPointPlugin)
            .add_plugins(defaria_server::hazard::HazardPlugin)
            .add_plugins(defaria_server::location::LocationPlugin)
            .add_plugins(defaria_server::ship::ShipPlugin)
            .add_plugins(defaria_server::catch_up::CatchUpPlugin)
            .add_plugins(defaria_server::simulation::SimulationPlugin)
            .add_plugins(defaria_server::durability::DurabilityPlugin)
            .add_plugins(defaria_server::recipe_knowledge::RecipeKnowledgePlugin)
            .add_plugins(defaria_server::weather::WeatherPlugin)
            .add_plugins(defaria_server::far::FarPlugin)
            .add_plugins(defaria_server::planet::PlanetPlugin)
            .add_plugins(defaria_server::warnings::WarningsPlugin);
    }
}
