//! The inventory screen (E), and the item lists, search and mouse
//! gestures it and other screens are built from.
//!
//! - [`carried`]: what the player carries, the right half of every menu.
//! - [`crafting`]: crafting by hand, on the screen in survival.
//! - [`recipe_details`]: what the picked recipe takes, and the buttons
//!   that make it.
//! - [`list`]: lists of items on screen, sorted ([`list::ItemList`]).
//! - [`gesture`]: the mouse on lists and the hotbar.
//! - [`search`]: search queries for item lists.
//! - [`screen`]: the inventory screen.
//! - [`tool_parts`]: the parts of the tool picked on it, to change them.
//! - [`worn`]: what the player wears, over what they carry.
//! - [`trash`]: destroying the picked item, once the player confirms it.

pub mod carried;
pub mod crafting;
pub mod gesture;
pub mod list;
pub mod recipe_details;
pub mod screen;
pub mod search;
pub mod tool_parts;
pub mod trash;
pub mod worn;

use bevy::prelude::*;

pub struct InventoryScreenPlugin;

impl Plugin for InventoryScreenPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            list::ListPlugin,
            search::SearchPlugin,
            gesture::GesturePlugin,
            screen::ScreenPlugin,
            carried::CarriedPlugin,
            crafting::CraftingPlugin,
            recipe_details::RecipeDetailsPlugin,
            tool_parts::ToolPartsPlugin,
            trash::TrashPlugin,
            worn::WornPlugin,
        ));
    }
}
