//! The menu's pages about a world that can't be played, or that would be
//! missing something: why one couldn't be opened ([`WorldRefused`]), and,
//! before one is played, that some of the mods didn't load. And, after one,
//! that it wasn't all saved ([`WorldUnsaved`]).
//!
//! [`WorldUnsaved`]: defaria_core::save::WorldUnsaved
//! [`WorldRefused`]: defaria_core::save::WorldRefused

use bevy::{picking::events::PointerClick, prelude::*};

use super::{
    MenuClick, MenuError, MenuPage, PlayWorld, ToPlay, capitalized, open_page, show_worlds, wrapped,
};
use crate::ui::{UiTheme, button, scroll_panel};

/// How tall the list of mods' errors is at most, in logical pixels, before
/// it scrolls, so the buttons under it are always on screen.
const ERROR_LIST_HEIGHT: f32 = 200.0;
/// How many of the errors the page lists: more are only in the log.
const ERRORS_LISTED: usize = 50;

/// The page's line saying why the world couldn't be opened, or all saved.
#[derive(Component, Debug, Clone, Copy)]
pub struct RefusedText;

/// Says why a world couldn't be opened, and, of one that was being
/// restarted with new mods, why it wasn't all saved first (`unsaved`), if it
/// wasn't.
pub(super) fn refused_page(
    commands: &mut Commands,
    theme: &UiTheme,
    pages: &Query<Entity, With<MenuPage>>,
    why: &str,
    unsaved: Option<&str>,
) {
    let lost = match unsaved {
        None => "Nothing in it was changed.".to_owned(),
        Some(why) => format!(
            "It wasn't all saved before that ({why}), so some of what changed since it was \
             last saved is lost."
        ),
    };
    open_page(
        commands,
        theme,
        pages,
        MenuPage::WorldRefused,
        "Can't open this world",
        |panel, theme| {
            panel.spawn((RefusedText, wrapped(theme, capitalized(why))));
            panel.spawn(wrapped(theme, lost));
            panel
                .spawn((Name::new("Back"), button(theme, "Back")))
                .observe(show_worlds);
        },
    );
}

/// Says that the world just left wasn't all saved.
pub(super) fn unsaved_page(
    commands: &mut Commands,
    theme: &UiTheme,
    pages: &Query<Entity, With<MenuPage>>,
    why: &str,
) {
    open_page(
        commands,
        theme,
        pages,
        MenuPage::WorldUnsaved,
        "The world wasn't all saved",
        |panel, theme| {
            panel.spawn((RefusedText, wrapped(theme, why)));
            panel.spawn(wrapped(
                theme,
                "Some of what changed since it was last saved is lost.",
            ));
            panel
                .spawn((Name::new("Back"), button(theme, "Back")))
                .observe(show_worlds);
        },
    );
}

/// Warns that `errors` kept some of the mods from loading, before `world`
/// is played: **Play anyway** plays it.
pub(super) fn mod_errors_page(
    commands: &mut Commands,
    theme: &UiTheme,
    pages: &Query<Entity, With<MenuPage>>,
    errors: &[String],
    world: ToPlay,
) {
    open_page(
        commands,
        theme,
        pages,
        MenuPage::ModErrors,
        "Some mods didn't load",
        |panel, theme| {
            let list = Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(10),
                max_height: px(ERROR_LIST_HEIGHT),
                flex_grow: 1.0,
                ..default()
            };
            scroll_panel(panel, theme, list, 46.0, Name::new("Mod errors"), |list| {
                for error in errors.iter().take(ERRORS_LISTED) {
                    list.spawn(wrapped(theme, error));
                }
                if let Some(more @ 1..) = errors.len().checked_sub(ERRORS_LISTED) {
                    list.spawn(wrapped(theme, format!("And {more} more, in the log.")));
                }
            });
            panel.spawn(wrapped(
                theme,
                "What these define is missing, or shows as something plainer, until they load. \
                 The world keeps it all, but a block you build over or break while it's missing \
                 is gone.",
            ));
            panel.spawn((MenuError, wrapped(theme, "")));
            // Back first, where the cursor is likely to be after clicking a
            // world, so a second click there doesn't play it.
            panel
                .spawn((Name::new("Back"), button(theme, "Back")))
                .observe(show_worlds);
            panel
                .spawn((
                    Name::new("Play anyway"),
                    world,
                    button(theme, "Play anyway"),
                ))
                .observe(play_anyway);
        },
    );
}

fn play_anyway(
    click: On<PointerClick>,
    menu: MenuClick,
    asked: Query<&ToPlay>,
    mut play: PlayWorld,
) {
    if menu.counts(&click)
        && let Ok(world) = asked.get(click.entity)
    {
        play.play(world);
    }
}
