//! Sizes and colors every widget shares, so screens look alike and a
//! restyle is one place.

use bevy::prelude::*;

/// The look of the UI. Widgets read it when they're spawned; the colours
/// that change with state (a slot's frame) are read as they change.
#[derive(Resource, Debug, Clone)]
pub struct UiTheme {
    /// Width and height of an item slot, border included, in logical pixels.
    pub slot_size: f32,
    /// The item icon inside a slot. A multiple of 16, so flat 16-pixel
    /// item icons scale up by a whole number.
    pub icon_size: f32,
    pub slot_border: f32,
    /// Space between neighbouring slots.
    pub slot_gap: f32,
    pub panel_padding: f32,
    /// How round a panel's corners are, and how thick its frame.
    pub panel_radius: f32,
    pub panel_edge: f32,
    /// How round the corners of a picked row in a list are.
    pub row_radius: f32,
    /// How thick the rings around a slot that show a tool's wear and the
    /// like are.
    pub ring: f32,
    /// How wide the moon on a selected slot is, its dark edge included.
    pub moon: f32,
    /// Inside a button, left and right; half that above and below.
    pub button_padding: f32,
    /// Inside a text field.
    pub field_padding: f32,
    pub scrollbar_width: f32,
    /// Between a scrolled area and its scrollbar.
    pub scrollbar_gap: f32,
    /// The shortest a scrollbar's thumb gets, however long the content.
    pub scrollbar_min_thumb: f32,
    /// Multiples of 16, for the pixel font (see [`super::font`]).
    pub font_size: f32,
    pub title_font_size: f32,
    /// A menu's title.
    pub big_font_size: f32,
    /// The pixel font's bold cut, for titles. Set when the font loads.
    pub bold: Handle<Font>,

    pub panel: Color,
    pub panel_border: Color,
    /// Behind a screen, over the world.
    pub backdrop: Color,
    /// Behind what the HUD says over the world.
    pub pod: Color,
    /// Behind the pause menu and the screens from it, and the stars there.
    pub space: Color,
    pub far_star: Color,
    /// The orbits on the star chart.
    pub orbit: Color,
    pub slot: Color,
    pub slot_edge: Color,
    pub slot_hovered: Color,
    /// What's picked: a slot's frame and its moon, a row's frame.
    pub slot_selected: Color,
    pub slot_selected_fill: Color,
    /// Text on something filled with `slot_selected`.
    pub text_on_selected: Color,
    /// The part of a slot's ring that isn't filled.
    pub ring_track: Color,
    pub text: Color,
    pub text_dim: Color,
    pub tooltip: Color,
    pub scrollbar_track: Color,
    pub scrollbar_thumb: Color,
    pub button: Color,
    pub button_edge: Color,
    pub button_hovered: Color,
    pub button_pressed: Color,
    pub field: Color,
    /// A text field's frame while it has the keyboard.
    pub field_focused: Color,
    /// A bar of stored energy.
    pub energy: Color,
    /// A bar of how far along something is.
    pub progress: Color,
    /// Words saying there's enough of something, that some has to be made
    /// first, and that there isn't.
    pub enough: Color,
    pub made_first: Color,
    pub missing: Color,
    /// The player's health bar, and the flash when they're hurt.
    pub health: Color,
    /// The colours a waypoint may have, which their files number: add to
    /// the end, so those saved keep theirs.
    pub waypoints: [Color; 8],
    /// The markers of the player's gravestones.
    pub grave: Color,
}

impl UiTheme {
    /// The waypoint colour numbered `color`.
    pub fn waypoint_color(&self, color: u8) -> Color {
        self.waypoints[usize::from(color) % self.waypoints.len()]
    }
}

impl Default for UiTheme {
    /// Dark ink, thin lines and circles, as a star chart's drawn.
    fn default() -> Self {
        let ink = Color::srgb_u8(14, 16, 34);
        let line = Color::srgb_u8(109, 112, 154);
        let dim_line = Color::srgb_u8(75, 79, 122);
        let paper = Color::srgb_u8(236, 231, 216);
        let amber = Color::srgb_u8(255, 196, 92);
        Self {
            slot_size: 48.0,
            icon_size: 32.0,
            slot_border: 2.0,
            slot_gap: 4.0,
            panel_padding: 14.0,
            panel_radius: 24.0,
            panel_edge: 2.0,
            row_radius: 14.0,
            ring: 3.0,
            moon: 14.0,
            button_padding: 12.0,
            field_padding: 6.0,
            scrollbar_width: 6.0,
            scrollbar_gap: 4.0,
            scrollbar_min_thumb: 24.0,
            font_size: 16.0,
            title_font_size: 16.0,
            big_font_size: 32.0,
            bold: Handle::default(),

            panel: ink.with_alpha(0.98),
            panel_border: line,
            backdrop: Color::srgba_u8(8, 9, 20, 115),
            pod: ink.with_alpha(0.86),
            space: ink,
            far_star: paper,
            orbit: dim_line,
            slot: Color::srgba_u8(27, 30, 59, 217),
            slot_edge: dim_line,
            slot_hovered: paper,
            slot_selected: amber,
            slot_selected_fill: Color::srgba_u8(58, 51, 80, 240),
            text_on_selected: ink,
            ring_track: Color::srgb_u8(48, 51, 86),
            text: paper,
            text_dim: Color::srgb_u8(157, 159, 187),
            tooltip: ink.with_alpha(0.97),
            scrollbar_track: dim_line.with_alpha(0.4),
            scrollbar_thumb: Color::srgb_u8(157, 159, 187),
            button: Color::srgba_u8(27, 30, 59, 217),
            button_edge: Color::srgb_u8(157, 159, 187),
            button_hovered: Color::srgb_u8(43, 47, 87),
            button_pressed: ink,
            field: Color::srgba_u8(8, 9, 20, 160),
            field_focused: amber,
            energy: Color::srgb_u8(255, 224, 138),
            progress: Color::srgb_u8(139, 212, 139),
            enough: Color::srgb_u8(139, 212, 139),
            made_first: Color::srgb_u8(232, 160, 84),
            missing: Color::srgb_u8(240, 112, 102),
            health: Color::srgb_u8(224, 72, 64),
            waypoints: [
                Color::srgb(0.95, 0.35, 0.3),
                Color::srgb(0.98, 0.62, 0.2),
                Color::srgb(0.98, 0.88, 0.3),
                Color::srgb(0.5, 0.88, 0.35),
                Color::srgb(0.35, 0.85, 0.9),
                Color::srgb(0.4, 0.55, 1.0),
                Color::srgb(0.78, 0.45, 0.95),
                Color::srgb(0.95, 0.95, 0.95),
            ],
            grave: Color::srgb(0.6, 0.6, 0.66),
        }
    }
}
