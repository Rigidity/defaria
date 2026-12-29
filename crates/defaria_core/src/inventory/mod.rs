//! Inventories: what's carried (the screen for it is `inventory_screen`).
//!
//! - [`model`]: [`Inventory`], how many of each item ([`ItemStack`]s),
//!   limited only by an optional weight, as a component anything can
//!   have.
//! - [`packed`]: what a block held, in the item it was broken into.
//! - [`player`]: what a new player starts with, and its weight limit
//!   (the server gives players theirs and saves them:
//!   `defaria_server::inventory`).
//! - [`saved`]: an item stack as block entities save it.
//! - [`transfer`]: moving items between inventories and the catalog.

pub mod model;
pub mod packed;
pub mod player;
pub mod saved;
pub mod transfer;

pub use model::{Inventory, ItemStack};
