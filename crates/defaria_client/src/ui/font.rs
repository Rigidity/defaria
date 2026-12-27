//! The UI's pixel font, Pixel Operator (CC0; see `assets/fonts/SOURCES.md`).
//!
//! It takes the place of Bevy's default font, so every [`TextFont`] that
//! doesn't name a font uses it, Bevy's own widgets included. Titles use its
//! bold cut, [`UiTheme::title_font`]. Both are built into the game, so text
//! has its font from the first frame, and in tests.
//!
//! The font is drawn on a 16-pixel grid. [`UiTheme::text_font`] turns off
//! smoothing, which would blur its pixels, but only sizes that are multiples
//! of 16 keep them all as big as each other, and the sizes text is read at
//! ([`UiTheme::text_height`]) mostly aren't.

use bevy::{prelude::*, text::FontSmoothing};

use super::UiTheme;

const REGULAR: &[u8] = include_bytes!("../../../../assets/fonts/PixelOperator.ttf");
const BOLD: &[u8] = include_bytes!("../../../../assets/fonts/PixelOperator-Bold.ttf");

pub struct FontPlugin;

impl Plugin for FontPlugin {
    fn build(&self, app: &mut App) {
        // Without the text plugin (tests of single systems) there's no text.
        let Some(mut fonts) = app.world_mut().get_resource_mut::<Assets<Font>>() else {
            return;
        };
        if let Err(error) = fonts.insert(AssetId::default(), Font::from_bytes(REGULAR.to_vec())) {
            error!("can't replace the default font: {error}");
        }
        let bold = fonts.add(Font::from_bytes(BOLD.to_vec()));
        app.world_mut().resource_mut::<UiTheme>().bold = bold;
    }
}

/// How tall the font's capitals are, for its size. The theme's sizes are of
/// capitals, so text is as big, and takes about as much room, in another
/// font with its own share here.
const CAPITALS: f32 = 9.0 / 16.0;

/// The font's size for capitals `height` tall.
fn font_size(height: f32) -> f32 {
    height / CAPITALS
}

impl UiTheme {
    /// How tall `count` lines of body text are, in whole pixels.
    pub fn lines(&self, count: u32) -> f32 {
        // Bevy's own line height, of the font's size.
        (count as f32 * 1.2 * font_size(self.text_height)).ceil()
    }

    /// Body text, [`UiTheme::text_height`] tall.
    pub fn text_font(&self) -> TextFont {
        self.font(self.text_height)
    }

    /// Titles within a menu: the bold cut, as tall as the text.
    pub fn title_font(&self) -> TextFont {
        TextFont {
            font: self.bold.clone().into(),
            ..self.text_font()
        }
    }

    /// A menu's title, [`UiTheme::title_height`] tall.
    pub fn big_font(&self) -> TextFont {
        self.font(self.title_height)
    }

    /// The game's name, [`UiTheme::name_height`] tall.
    pub fn name_font(&self) -> TextFont {
        self.font(self.name_height)
    }

    fn font(&self, height: f32) -> TextFont {
        TextFont {
            font_smoothing: FontSmoothing::None,
            ..TextFont::from_font_size(font_size(height))
        }
    }
}
