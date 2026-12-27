//! The UI's font, Exo 2 (SIL Open Font License; see
//! `assets/fonts/SOURCES.md`).
//!
//! It takes the place of Bevy's default font, so every [`TextFont`] that
//! doesn't name a font uses it, Bevy's own widgets included. It's built
//! into the game, so text has its font from the first frame, and in tests.
//! One file has every weight: titles are bold, [`UiTheme::title_font`].

use bevy::{
    prelude::*,
    text::{FontFeatureTag, FontWeight},
};

use super::UiTheme;

const FONT: &[u8] = include_bytes!("../../../../assets/fonts/Exo2.ttf");

pub struct FontPlugin;

impl Plugin for FontPlugin {
    fn build(&self, app: &mut App) {
        // Without the text plugin (tests of single systems) there's no text.
        let Some(mut fonts) = app.world_mut().get_resource_mut::<Assets<Font>>() else {
            return;
        };
        if let Err(error) = fonts.insert(AssetId::default(), Font::from_bytes(FONT.to_vec())) {
            error!("can't replace the default font: {error}");
        }
    }
}

/// How tall the font's capitals are, for its size. The theme's sizes are of
/// capitals, so text is as big, and takes about as much room, in another
/// font with its own share here.
const CAPITALS: f32 = 0.69;

/// How thick text's strokes are: a little more than the usual 400, which is
/// thin for light words on dark panels.
const TEXT: FontWeight = FontWeight(500);
const BOLD: FontWeight = FontWeight::BOLD;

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

    /// What a slot's badge says, [`UiTheme::badge_height`] tall.
    pub fn badge_font(&self) -> TextFont {
        self.font(self.badge_height)
    }

    /// Titles within a menu: bold, and as tall as the text.
    pub fn title_font(&self) -> TextFont {
        TextFont {
            weight: BOLD,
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
            weight: TEXT,
            // Every digit as wide as the others, so what counts stays put.
            font_features: [FontFeatureTag::TABULAR_FIGURES].into(),
            ..TextFont::from_font_size(font_size(height))
        }
    }
}
