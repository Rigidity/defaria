//! The inventory screen (E), and the item lists, search and mouse
//! gestures it and other screens are built from.
//!
//! - [`carried`]: what the player carries, the left half of every menu.
//! - [`crafting`]: what's made by hand and the queue, on the screen in
//!   survival.
//! - [`list`]: lists of items on screen, sorted ([`list::ItemList`]).
//! - [`gesture`]: the mouse on lists and the hotbar.
//! - [`search`]: search queries for item lists.
//! - [`screen`]: the inventory screen.
//! - [`page`]: the page that opens on it of the one thing that's picked.
//!   Each kind of page works out what it says, and `page` draws it:
//!   [`carrying`] for something carried (with the working out of what its
//!   parts could be, [`tool_parts`]), [`making`] for something to make (with
//!   what that uses and gives, [`outcome`]) and [`catalog`] for something to
//!   take in creative. [`attributes`] is what things are like in numbers, and
//!   [`lookup`] the recipes they're part of.
//! - [`worn`]: what the player wears, over what they carry.
//! - [`trash`]: destroying the picked item, once the player confirms it.
//! - [`second_click`]: what keeps a double click from doing more than one.

pub mod attributes;
pub mod carried;
pub mod carrying;
pub mod catalog;
pub mod crafting;
pub mod gesture;
pub mod list;
pub mod lookup;
pub mod making;
pub mod outcome;
pub mod page;
pub mod screen;
pub mod search;
pub mod second_click;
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
            page::PagePlugin,
            trash::TrashPlugin,
            second_click::SecondClickPlugin,
            worn::WornPlugin,
        ));
    }
}
