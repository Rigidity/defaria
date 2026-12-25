//! How the game is shown and played: drawing chunks and the sky, the
//! camera and fog, the UI and its screens, the keyboard and mouse turned
//! into the local player's intents, and mods' client scripts. Built on
//! `defaria_core`.

pub mod ambience;
pub mod block_texture;
pub mod chat;
pub mod connecting;
pub mod content_swap;
pub mod controls_screen;
pub mod cracks;
pub mod crosshair;
pub mod culling;
pub mod death;
pub mod dynamic_light;
pub mod edit_prediction;
pub mod far;
pub mod fly_camera;
pub mod fog;
pub mod fov;
pub mod hand;
pub mod hotbar_ui;
pub mod input;
pub mod inventory_screen;
pub mod item_target;
pub mod journal;
pub mod lighting;
pub mod machine_screen;
pub mod map;
pub mod menu;
pub mod meshing;
pub mod mining_hint;
pub mod music;
pub mod net;
pub mod noclip_hud;
pub mod notice;
pub mod particles;
pub mod pause;
pub mod prediction;
pub mod quest_screen;
pub mod rain;
pub mod readouts;
pub mod recipe_book;
pub mod replication;
pub mod script;
pub mod session;
pub mod settings;
pub mod sky;
pub mod sky_bodies;
pub mod sound;
pub mod stats_hud;
pub mod surroundings;
pub mod tool_heat;
pub mod ui;
pub mod view_bob;
pub mod voxel_material;
pub mod weather;
