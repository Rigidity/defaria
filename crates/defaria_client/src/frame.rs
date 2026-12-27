//! The frame menus open in: the same size and place for every one,
//! whatever's in it, so nothing jumps from one to the next.
//!
//! It's in the middle of the window, over the hotbar, which stays
//! clickable. Its title is a pill in the middle of its top line, with a
//! button to close it at the right end, and it's in two halves with a line
//! between: usually, what the player carries on the left
//! (`inventory_screen::carried`), and on the right what the menu is about
//! (crafting, a machine, a crate). A search box in a half searches that
//! half.
//!
//! A menu spawns its root with [`frame_root`] and, in it, a [`frame`].

use bevy::{prelude::*, ui_widgets::Activate};

use crate::{
    inventory_screen::search::SearchArea,
    ui::{ItemIcon, UiButton, UiScreen, UiTheme, button::button_node, screen::StaysOnEscape},
};
use defaria_core::content::ItemState;

/// How big the frame is, its edge included, in the UI's pixels.
pub const SIZE: Vec2 = Vec2::new(860.0, 548.0);
/// Slots in a row of the left half, and of the right.
pub const LEFT_COLUMNS: usize = 7;
pub const RIGHT_COLUMNS: usize = 8;
/// Between the frame's edge and what's in it.
const PADDING: f32 = 16.0;
/// Above what's in it, clear of the title.
const TOP_PADDING: f32 = 36.0;
/// How tall the title and the button to close are, and how far in from
/// the frame's side the button is.
const TITLE_HEIGHT: f32 = 44.0;
const CLOSE_HEIGHT: f32 = 32.0;
const CLOSE_INSET: f32 = 28.0;

/// What a [`frame`] is titled.
#[derive(Debug, Clone, Default)]
pub struct FrameTitle {
    pub name: String,
    /// The item shown before the name, if any.
    pub icon: Option<ItemState>,
    /// The key that closes the menu too, as it's shown.
    pub close: String,
    /// Whether closing it goes back to another menu, rather than to the
    /// game.
    pub back: bool,
}

/// How wide what's beside the frame may be, in the least room screens are
/// laid out in.
pub const BESIDE: f32 = (crate::ui::scale::ROOM.x - SIZE.x) / 2.0;

/// How wide `columns` of slots and their scrollbar are.
pub fn columns_width(theme: &UiTheme, columns: usize) -> f32 {
    let columns = columns as f32;
    columns * theme.slot_size
        + (columns - 1.0) * theme.slot_gap
        + theme.scrollbar_gap
        + theme.scrollbar_width
}

/// Marks the root of a menu that notices go beside: one with a frame in it,
/// or a tall panel.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct Framed;

/// The root of a menu with a frame in it: the whole window, dimmed.
pub fn frame_root(theme: &UiTheme) -> impl Bundle {
    (
        Framed,
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(theme.backdrop),
        // Over the hotbar, which stays clickable.
        Pickable::IGNORE,
    )
}

/// The root of a screen opened over another, with a [`panel`] in it: the
/// whole window, dimmed, with nothing under it to be clicked.
pub fn panel_root(theme: &UiTheme) -> impl Bundle {
    (
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        },
        GlobalZIndex(1),
        BackgroundColor(theme.backdrop),
    )
}

/// How big a small panel is, its edge included: the menu's pages.
pub const PANEL: Vec2 = Vec2::new(480.0, 400.0);

/// A small panel titled `title`, [`PANEL`] wide and `height` tall, filled by
/// `fill` from the top down: for what there's too little of for a frame.
pub fn panel(
    root: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    title: &str,
    height: Val,
    fill: impl FnOnce(&mut ChildSpawnerCommands),
) {
    root.spawn((
        Node {
            flex_direction: FlexDirection::Column,
            width: px(PANEL.x),
            height,
            // A window with less room than it needs gets a smaller one.
            max_height: percent(100),
            flex_shrink: 0.0,
            row_gap: px(10),
            padding: UiRect {
                top: px(TOP_PADDING),
                ..UiRect::all(px(PADDING))
            },
            border: UiRect::all(px(theme.panel_edge)),
            border_radius: BorderRadius::all(px(theme.panel_radius)),
            ..default()
        },
        BackgroundColor(theme.panel),
        BorderColor::all(theme.panel_border),
    ))
    .with_children(|panel| {
        fill(panel);
        let title = FrameTitle {
            name: title.into(),
            ..default()
        };
        title_pill(panel, theme, &title);
    });
}

/// A row of buttons at the bottom of a [`panel`]: the way back at its left,
/// and what the panel's for at its right.
pub fn button_row(panel: &mut ChildSpawnerCommands, fill: impl FnOnce(&mut ChildSpawnerCommands)) {
    panel
        .spawn(Node {
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(10),
            margin: UiRect::top(auto()),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(fill);
}

/// The frame, titled `title`, with `left` and `right` filling its halves
/// from the top down. `extra` goes on the frame's node.
pub fn frame(
    root: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    title: FrameTitle,
    extra: impl Bundle,
    left: impl FnOnce(&mut ChildSpawnerCommands),
    right: impl FnOnce(&mut ChildSpawnerCommands),
) {
    let half = |columns| Node {
        flex_direction: FlexDirection::Column,
        width: px(columns_width(theme, columns)),
        height: percent(100),
        // Its lists scroll, rather than push it past the frame.
        min_height: px(0),
        row_gap: px(10),
        ..default()
    };
    root.spawn((
        Node {
            width: px(SIZE.x),
            height: px(SIZE.y),
            // A window with less room than it needs gets a smaller one.
            max_width: percent(100),
            max_height: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            padding: UiRect {
                top: px(TOP_PADDING),
                ..UiRect::all(px(PADDING))
            },
            border: UiRect::all(px(theme.panel_edge)),
            border_radius: BorderRadius::all(px(theme.panel_radius)),
            ..default()
        },
        BackgroundColor(theme.panel),
        BorderColor::all(theme.panel_border),
        extra,
    ))
    .with_children(|frame| {
        frame
            .spawn((half(LEFT_COLUMNS), SearchArea))
            .with_children(left);
        frame.spawn((
            Node {
                width: px(theme.panel_edge),
                height: percent(100),
                ..default()
            },
            BackgroundColor(theme.slot_edge),
        ));
        frame
            .spawn((half(RIGHT_COLUMNS), SearchArea))
            .with_children(right);
        title_line(frame, theme, &title);
    });
}

/// The title and the button to close, on the top line of the node they're
/// spawned in: a [`frame`], or a screen that has none and still wants them
/// (the map).
pub fn title_line(parent: &mut ChildSpawnerCommands, theme: &UiTheme, title: &FrameTitle) {
    title_pill(parent, theme, title);
    close_button(parent, theme, title);
}

/// Where something `height` tall goes for the middle of the frame's top
/// line to run through its middle.
fn on_the_line(theme: &UiTheme, height: f32) -> Val {
    px(-(height + theme.panel_edge) / 2.0)
}

fn title_pill(frame: &mut ChildSpawnerCommands, theme: &UiTheme, title: &FrameTitle) {
    // As wide as the frame, for the pill to be in the middle of.
    let line = Node {
        position_type: PositionType::Absolute,
        top: on_the_line(theme, TITLE_HEIGHT),
        left: px(0),
        right: px(0),
        justify_content: JustifyContent::Center,
        ..default()
    };
    let mut line = frame.spawn((line, Pickable::IGNORE));
    line.with_children(|line| {
        line.spawn((
            Node {
                height: px(TITLE_HEIGHT),
                padding: UiRect::horizontal(px(22)),
                border: UiRect::all(px(theme.panel_edge)),
                border_radius: BorderRadius::MAX,
                align_items: AlignItems::Center,
                column_gap: px(12),
                ..default()
            },
            BackgroundColor(theme.panel.with_alpha(1.0)),
            BorderColor::all(theme.panel_border),
        ))
        .with_children(|pill| {
            if let Some(icon) = title.icon {
                pill.spawn((
                    ItemIcon(Some(icon)),
                    Node {
                        width: px(theme.icon_size),
                        height: px(theme.icon_size),
                        ..default()
                    },
                ));
            }
            pill.spawn((
                Text::new(&title.name),
                theme.big_font(),
                TextColor(theme.text),
                TextLayout::no_wrap(),
            ));
        });
    });
}

/// A key, as it's named, in a ring.
pub fn key_pill(theme: &UiTheme, key: impl Into<String>) -> impl Bundle {
    (
        Node {
            // As wide as it's tall, or wider for a long name.
            min_width: px(theme.badge),
            height: px(theme.badge),
            padding: UiRect::horizontal(px(4)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::MAX,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BorderColor::all(theme.text_dim),
        Pickable::IGNORE,
        children![dim_label(theme, key)],
    )
}

/// Words in the dim colour, that the pointer passes through.
pub fn dim_label(theme: &UiTheme, text: impl Into<String>) -> impl Bundle {
    (
        Text::new(text),
        theme.text_font(),
        TextColor(theme.text_dim),
        Pickable::IGNORE,
    )
}

/// A button that closes the menu it's in, saying which `key` does too.
/// It's on a frame already; a [`panel`] has it in its [`button_row`].
pub fn spawn_close_button(
    parent: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    key: &str,
    word: &str,
) {
    parent
        .spawn((
            Name::new("Close"),
            CloseButton,
            UiButton,
            Node {
                height: px(CLOSE_HEIGHT),
                column_gap: px(8),
                ..button_node(theme)
            },
            BackgroundColor(theme.button),
            BorderColor::all(theme.button_edge),
            children![key_pill(theme, key), dim_label(theme, word)],
        ))
        .observe(close_its_screen);
}

/// The [`CloseButton`] on the frame's top line.
fn close_button(frame: &mut ChildSpawnerCommands, theme: &UiTheme, title: &FrameTitle) {
    let word = if title.back { "back" } else { "close" };
    // Solid behind it, so what it's over doesn't show through.
    let back = (
        Node {
            position_type: PositionType::Absolute,
            top: on_the_line(theme, CLOSE_HEIGHT),
            right: px(CLOSE_INSET),
            border_radius: BorderRadius::MAX,
            ..default()
        },
        BackgroundColor(theme.panel.with_alpha(1.0)),
    );
    frame.spawn(back).with_children(|back| {
        spawn_close_button(back, theme, &title.close, word);
    });
}

/// The button on a frame that closes its menu. A menu that stays on
/// Escape has its own way back, which this button takes too.
#[derive(Component, Debug, Clone, Copy)]
pub struct CloseButton;

fn close_its_screen(
    pressed: On<Activate>,
    mut commands: Commands,
    parents: Query<&ChildOf>,
    screens: Query<(), (With<UiScreen>, Without<StaysOnEscape>)>,
) {
    let screen = (parents.iter_ancestors(pressed.entity)).find(|&entity| screens.contains(entity));
    if let Some(screen) = screen {
        commands.entity(screen).try_despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both halves fit side by side, with room for the line between.
    #[test]
    fn the_halves_fit_in_the_frame() {
        let theme = UiTheme::default();
        let inside = SIZE.x - 2.0 * (PADDING + theme.panel_edge);
        let halves = columns_width(&theme, LEFT_COLUMNS) + columns_width(&theme, RIGHT_COLUMNS);
        let spare = inside - halves - theme.panel_edge;
        assert!(spare >= 16.0, "{spare} between them");
    }

    /// The frame, in the middle of the least room screens are laid out in,
    /// is clear of the hotbar, and its title of the top.
    #[test]
    fn the_frame_fits_over_the_hotbar() {
        let theme = UiTheme::default();
        let room = (crate::ui::scale::ROOM.y - SIZE.y) / 2.0;
        assert!(room > crate::hotbar_ui::hotbar_height(&theme), "{room}");
        assert!(room > TITLE_HEIGHT / 2.0, "{room}");
    }

    /// Clicking the button closes the menu it's on, and no other.
    #[test]
    fn the_button_closes_its_menu() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        let theme = UiTheme::default();
        let mut menu = |name: &str| {
            let mut commands = app.world_mut().commands();
            let menu = (commands.spawn((UiScreen, frame_root(&theme))))
                .with_children(|root| {
                    let title = FrameTitle {
                        name: name.to_owned(),
                        ..default()
                    };
                    frame(root, &theme, title, (), |_| {}, |_| {});
                })
                .id();
            app.world_mut().flush();
            menu
        };
        let (crate_menu, other) = (menu("Crate"), menu("Other"));
        let mut buttons = app
            .world_mut()
            .query_filtered::<Entity, (With<UiButton>, With<Name>)>();
        let button = buttons
            .iter(app.world())
            .find(|&button| {
                let parent = |&node: &Entity| Some(app.world().get::<ChildOf>(node)?.parent());
                std::iter::successors(Some(button), parent).any(|node| node == crate_menu)
            })
            .unwrap();
        app.world_mut().trigger(Activate { entity: button });
        app.world_mut().flush();
        assert!(app.world().get_entity(crate_menu).is_err());
        assert!(app.world().get_entity(other).is_ok());
    }
}
