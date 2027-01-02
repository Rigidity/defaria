//! What both sides of the game know: content and mods, the world's chunks
//! and how they're read and written ([`world::Voxels`]), physics and the
//! player model, the messages between server and client ([`net`]) and
//! what they carry (inventories, the hotbar, machines' parts, light), the
//! script runtime both sides run mods' scripts in ([`script`]), and the
//! rules a client predicts by. What only the server runs (terrain,
//! streaming and saving, light, fluid flow, networks, machines, the
//! gameplay script hooks, players' connections) is `defaria_server`;
//! drawing, UI and input are `defaria_client`. Nothing here draws, shows
//! UI or reads input.

// Only so dev builds share the editor's Bevy features (see Cargo.toml).
#[cfg(feature = "dev")]
use bevy_egui as _;

pub mod block_edit;
pub mod block_entity;
pub mod cables;
pub mod chat;
pub mod clue;
pub mod content;
pub mod crafting;
pub mod day;
pub mod dropped_item;
pub mod durability;
pub mod effect;
pub mod far;
pub mod feel;
pub mod fluid;
pub mod fluid_container;
pub mod game_mode;
pub mod hotbar;
pub mod identity;
pub mod inventory;
pub mod light;
pub mod line_view;
pub mod looked_at;
pub mod machine;
pub mod mending;
pub mod mining;
pub mod net;
pub mod network;
pub mod perlin;
pub mod physics;
pub mod player;
pub mod portable;
pub mod profile;
pub mod quest;
pub mod recipe;
pub mod recipe_knowledge;
pub mod replication;
pub mod save;
pub mod script;
pub mod server_list;
pub mod settings;
pub mod ship;
pub mod stats;
pub mod streaming;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod tool_heat;
pub mod tool_parts;
pub mod use_action;
pub mod weather;
pub mod world;
pub mod worn;
