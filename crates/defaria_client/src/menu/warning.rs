//! The menu's pages about a world that can't be played, or that would be
//! missing something: why one couldn't be opened ([`WorldRefused`]), and,
//! before one is played, that some of the mods didn't load.

use std::path::PathBuf;

use bevy::{picking::events::PointerClick, prelude::*};
use defaria_core::{content::Content, save::WorldFolder};

use super::{
    MenuClick, MenuError, MenuPage, create, open_page,
    multiplayer::{capitalized, wrapped},
    show_worlds,
};
use crate::{
    session::{GameState, WorldsFolder},
    ui::{UiTheme, button},
};

/// How many of the mods' errors the page lists.
const ERRORS_SHOWN: usize = 4;

/// The page's line saying why the world couldn't be opened.
#[derive(Component, Debug, Clone, Copy)]
pub struct RefusedText;

/// What **Play anyway** does.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub enum PlayAnyway {
    /// Plays the saved world in this folder.
    World(PathBuf),
    /// Creates a world, and plays it.
    New { name: String, seed: u64 },
}

/// Says why a world couldn't be opened.
pub(super) fn refused_page(
    commands: &mut Commands,
    theme: &UiTheme,
    pages: &Query<Entity, With<MenuPage>>,
    why: &str,
) {
    open_page(
        commands,
        theme,
        pages,
        MenuPage::WorldRefused,
        "Can't open this world",
        |panel, theme| {
            panel.spawn((RefusedText, wrapped(theme, capitalized(why))));
            panel.spawn(wrapped(theme, "Nothing in it was changed."));
            panel
                .spawn((Name::new("Back"), button(theme, "Back")))
                .observe(show_worlds);
        },
    );
}

/// Warns that `errors` kept some of the mods from loading, before a world
/// is played: `then` is what **Play anyway** does.
pub(super) fn mod_errors_page(
    commands: &mut Commands,
    theme: &UiTheme,
    pages: &Query<Entity, With<MenuPage>>,
    errors: &[String],
    then: PlayAnyway,
) {
    open_page(
        commands,
        theme,
        pages,
        MenuPage::ModErrors,
        "Some mods didn't load",
        |panel, theme| {
            for error in errors.iter().take(ERRORS_SHOWN) {
                panel.spawn(wrapped(theme, error));
            }
            if let Some(more @ 1..) = errors.len().checked_sub(ERRORS_SHOWN) {
                panel.spawn(wrapped(theme, format!("And {more} more.")));
            }
            panel.spawn((
                wrapped(
                    theme,
                    "Blocks and items these define are missing until they load. The world \
                     keeps them, but a block you build over while it's missing is gone.",
                ),
                TextColor(theme.text),
            ));
            panel.spawn((MenuError, wrapped(theme, "")));
            // Back first, where the cursor is likely to be after clicking a
            // world, so a second click there doesn't play it.
            panel
                .spawn((Name::new("Back"), button(theme, "Back")))
                .observe(show_worlds);
            panel
                .spawn((Name::new("Play anyway"), then, button(theme, "Play anyway")))
                .observe(play_anyway);
        },
    );
}

fn play_anyway(
    click: On<PointerClick>,
    menu: MenuClick,
    mut commands: Commands,
    asked: Query<&PlayAnyway>,
    folder: Option<Res<WorldsFolder>>,
    content: Res<Content>,
    mut errors: Query<&mut Text, With<MenuError>>,
    mut next: ResMut<NextState<GameState>>,
) {
    if !menu.counts(&click) {
        return;
    }
    let Ok(asked) = asked.get(click.entity) else {
        return;
    };
    let world = match asked {
        PlayAnyway::World(folder) => Ok(folder.clone()),
        PlayAnyway::New { name, seed } => create(folder.as_deref(), &content, name, *seed),
    };
    match world {
        Ok(world) => {
            commands.insert_resource(WorldFolder(world));
            next.set(GameState::Playing);
        }
        Err(error) => {
            for mut text in &mut errors {
                text.0 = format!("Can't create it: {error}");
            }
        }
    }
}
