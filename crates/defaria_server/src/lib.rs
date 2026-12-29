//! What only the server app runs: generating terrain, streaming chunks in
//! and out and saving them, light propagation, fluid flow, networks and
//! their solvers, machines and recipes, mod scripts and their hooks,
//! mining, placing and what breaks with it, each client's connection
//! ([`server`]), chat ([`chat`]) and server commands ([`command`]). The
//! types both sides share are `defaria_core`; a module here named as one
//! there has that one's systems.

pub mod block_edit;
pub mod block_entity;
pub mod burner;
pub mod catch_up;
pub mod chat;
pub mod clue;
pub mod command;
pub mod connections;
pub mod crafting;
pub mod day;
pub mod dropped_item;
pub mod durability;
pub mod far;
pub mod fluid;
pub mod fluid_container;
pub mod fluid_network;
pub mod food;
pub mod game_mode;
pub mod grave;
pub mod hazard;
pub mod inventory;
pub mod laid_item;
pub mod leaf_decay;
pub mod light;
pub mod loader_block;
pub mod location;
pub mod machine;
pub mod mining;
pub mod network;
pub mod packed;
pub mod planet;
pub mod quest;
pub mod recipe;
pub mod recipe_knowledge;
pub mod respawn_point;
pub mod save;
pub mod script;
pub mod server;
pub mod ship;
pub mod simulation;
pub mod spawn;
pub mod stats;
pub mod streaming;
pub mod support;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod tool_heat;
pub mod tool_parts;
pub mod warnings;
pub mod weather;
pub mod worldgen;
pub mod worn;
pub mod wrench;
