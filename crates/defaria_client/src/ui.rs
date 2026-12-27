//! The UI toolkit: the pieces screens and the HUD are built from.
//!
//! - [`theme`]: the shared sizes and colors, [`UiTheme`].
//! - [`scale`]: the UI growing with the window.
//! - [`screen`]: the [`UiScreen`] marker on an open screen's root, which
//!   takes the mouse and keyboard from the game, and the [`playing`] run
//!   condition for gameplay input.
//! - [`pointer`]: the mouse over the UI, through Bevy's picking
//!   ([`UiPointer`]); widgets observe picking's pointer events.
//! - [`scroll`]: wheel scrolling and scrollbars ([`scroll_panel`]).
//! - [`icon`]: item icons drawn from the block textures ([`ItemIcon`]).
//! - [`slot`]: the item slot widget ([`item_slot`]).
//! - [`bar`]: bars filled part of the way ([`bar`](bar::bar)), for
//!   tanks, energy and progress.
//! - [`button`]: buttons ([`button`](button::button)), on Bevy's.
//! - [`slider`]: a knob to drag along a line ([`slider`](slider::slider)),
//!   on Bevy's.
//! - [`toggle`]: a switch that's on or off ([`toggle`](toggle::toggle)),
//!   on Bevy's checkbox.
//! - [`row`]: a list's rows, one of them picked ([`pick_row`]).
//! - [`text_field`]: single-line text fields ([`text_field`]), on Bevy's
//!   text input, and the [`typing`] run condition.
//! - [`font`]: the font every text uses.
//! - [`tooltip`]: text beside the pointer ([`Tooltip`]).
//!
//! Widgets are bundle-returning functions (or, where one part needs
//! another's entity, functions that spawn and return it, like
//! [`scroll_panel`]) plus the components and systems that keep them up to
//! date. They don't decide what a click does: the code that spawns one
//! observes picking's events on it (`PointerPress`, `PointerClick`,
//! `PointerDragDrop`, …), which bubble up from the node under the pointer
//! to its ancestors. Features build their own UI out
//! of these in their own modules (`hotbar`, `inventory`, `machine`).
//!
//! The widgets are meant to stay small and data-driven, so that a later
//! layout format (UI described in mod files) can map onto them one to one.

pub mod bar;
pub mod button;
mod contents;
pub mod fluid;
pub mod font;
pub mod format;
#[cfg(feature = "dev")]
pub mod gallery;
pub mod icon;
pub mod pointer;
pub mod row;
pub mod scale;
pub mod screen;
pub mod scroll;
pub mod slider;
pub mod slot;
pub mod text_field;
pub mod theme;
pub mod toggle;
pub mod tooltip;

use bevy::prelude::*;

pub use bar::{Bar, bar, line_bar};
pub use button::{
    Faded, Plain, Prominent, UiButton, button, button_node, plain_button, set_prominent,
};
pub use contents::contents_lines;
pub use fluid::{
    NO_FLUID, bright_fluid_color, fluid_color, fluid_name, format_count, format_fluid,
};
pub use icon::ItemIcon;
pub use pointer::{DRAG_DISTANCE, PointerTravel, UiPointer};
pub use row::{Mark, PickRow, mark, pick_row};
pub use screen::{OverOtherScreens, UiScreen, playing};
pub use scroll::scroll_panel;
pub use slider::slider;
pub use slot::{ItemSlot, OwnTooltip, SlotFluid, item_slot};
pub use text_field::{TextField, text_field, text_field_holding, typing};
pub use theme::UiTheme;
pub use toggle::{set_toggle, toggle};
pub use tooltip::Tooltip;

pub struct UiPlugin;

/// Systems that bring widgets in line with their data ([`ItemSlot`] to its
/// icon and frame, [`ItemIcon`] to its image), in `PostUpdate` before
/// layout, so whatever `Update` changed shows on the same frame.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct UiWidgetSystems;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        app.configure_sets(
            PostUpdate,
            UiWidgetSystems.before(bevy::ui::UiSystems::Prepare),
        )
        .add_plugins((
            // Before the font, which goes in the theme.
            theme::ThemePlugin,
            font::FontPlugin,
            scale::ScalePlugin,
            screen::ScreenPlugin,
            pointer::PointerPlugin,
            bar::BarPlugin,
            button::ButtonPlugin,
            slider::SliderPlugin,
            toggle::TogglePlugin,
            row::RowPlugin,
            text_field::TextFieldPlugin,
            scroll::ScrollPlugin,
            icon::IconPlugin,
            slot::SlotPlugin,
            tooltip::TooltipPlugin,
        ));
        #[cfg(feature = "dev")]
        app.add_plugins(gallery::GalleryPlugin);
    }
}
