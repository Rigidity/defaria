//! The inventory screen (E): what the player carries on the left, and on the
//! right what there is to make or take, with a page over that of whatever's
//! picked.
//!
//! - E opens and closes it, while no other screen is open; Escape closes it
//!   too (see [`crate::ui::screen`]). It opens on the list.
//! - On the left is what the player carries ([`pack`]): what they wear, and
//!   their inventory, sorted, with how many of each and the weight they
//!   carry out of what they can.
//! - On the right, in survival, is everything made by hand (`crafting`). In
//!   creative it's the catalog of every item the mods define.
//! - Clicking something in either half opens its [`page`] over the list on
//!   the right: what it's like, which variant of it, what can be done with
//!   it, and the recipes that make it and take it. Back goes to the list as
//!   it was left. Right click and Shift make or take several from the list
//!   at once.
//! - The hotbar below stays where it is and takes part: items are dragged
//!   onto it, and its slots dragged around (`gesture`). Dragging something
//!   carried onto the catalog throws it away.
//! - The search box at the top right narrows that half to what matches (see
//!   `search`).

use bevy::prelude::*;

use super::{
    carried::pack,
    crafting::{crafting_section, queue_section, show_buttons, show_buttons_width},
    list::{ItemList, ListSource, ListSystems, item_list},
    page::{
        Page, Pane,
        draw::{page, page_foot},
    },
    search::SearchBox,
};
use crate::{
    frame::{FrameTitle, RIGHT_COLUMNS, columns_width, frame, frame_root},
    input::actions::Actions,
    ui::format::format_weight,
    ui::{Bar, UiScreen, UiTheme, text_field, typing},
};
use defaria_core::inventory::Inventory;
use defaria_core::{content::Content, game_mode::GameMode, player::LocalPlayer, settings::Action};

pub struct ScreenPlugin;

impl Plugin for ScreenPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<InventoryScreen>()
            .register_type::<WeightLabel>()
            .register_type::<WeightBar>()
            .add_systems(
                Update,
                (
                    // Before the lists fill, so they're full on the first
                    // frame the screen shows.
                    toggle_inventory.run_if(not(typing)).before(ListSystems),
                    show_weight.after(toggle_inventory),
                ),
            );
    }
}

/// The inventory screen's root; despawning it closes the inventory.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
#[require(UiScreen)]
pub struct InventoryScreen;

/// The line showing how much the player carries.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct WeightLabel;

/// The bar of how much the player carries of what they can.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct WeightBar;

pub fn toggle_inventory(
    mut commands: Commands,
    actions: Actions,
    inventories: Query<Entity, With<InventoryScreen>>,
    screens: Query<(), With<UiScreen>>,
    theme: Res<UiTheme>,
    player: Option<Single<&GameMode, With<LocalPlayer>>>,
    mut page: ResMut<Page>,
) {
    if !actions.just_pressed(Action::Inventory) {
        return;
    }
    if let Some(inventory) = inventories.iter().next() {
        // Escape may close it this frame too.
        commands.entity(inventory).try_despawn();
    } else if screens.is_empty() {
        let creative = player.is_none_or(|mode| mode.is_creative());
        let key = actions.binding(Action::Inventory).label();
        page.close();
        spawn_inventory(&mut commands, &theme, creative, key);
    }
}

/// A section's heading row: its title, and `extra` at its right.
pub fn heading(theme: &UiTheme, title: &str, extra: impl Bundle) -> impl Bundle {
    (
        Node {
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            ..default()
        },
        children![
            (Text::new(title), theme.title_font(), TextColor(theme.text)),
            extra
        ],
    )
}

/// A thin line across, between one section and the next.
pub fn rule(theme: &UiTheme) -> impl Bundle {
    (
        Node {
            height: px(theme.panel_edge),
            flex_shrink: 0.0,
            ..default()
        },
        BackgroundColor(theme.slot_edge),
    )
}

/// Spawns the screen, with the catalog in `creative`. `key` closes it, as
/// its frame says.
pub fn spawn_inventory(commands: &mut Commands, theme: &UiTheme, creative: bool, key: String) {
    let title = FrameTitle {
        name: "Inventory".into(),
        icon: None,
        close: key,
        ..default()
    };
    let left = |half: &mut ChildSpawnerCommands| pack(half, theme);
    let list = |list: &mut ChildSpawnerCommands| {
        let width = columns_width(theme, RIGHT_COLUMNS);
        if creative {
            let hint = "Search: words, category:, material:";
            list.spawn((SearchBox, text_field(theme, width, hint, 64)));
            let catalog = ItemList {
                source: ListSource::Catalog,
            };
            item_list(list, theme, catalog, RIGHT_COLUMNS, Name::new("Catalog"));
        } else {
            list.spawn(Node::default()).with_children(|row| {
                let width = width - show_buttons_width();
                row.spawn((SearchBox, text_field(theme, width, "Search", 64)));
                show_buttons(row, theme);
            });
            crafting_section(list, theme, RIGHT_COLUMNS);
        }
    };
    // One at a time shows, in all the room but the queue's. Both keep their
    // size, and with it how far they're scrolled.
    let pane = || Node {
        position_type: PositionType::Absolute,
        width: percent(100),
        height: percent(100),
        flex_direction: FlexDirection::Column,
        row_gap: px(10),
        ..default()
    };
    let right = |half: &mut ChildSpawnerCommands| {
        let room = Node {
            flex_grow: 1.0,
            flex_basis: px(0),
            min_height: px(0),
            ..default()
        };
        let mut parts = None;
        half.spawn(room).with_children(|room| {
            room.spawn((Pane::List, pane())).with_children(list);
            room.spawn((Pane::Page, pane(), Visibility::Hidden))
                .with_children(|pane| parts = Some(page(pane, theme)));
        });
        if !creative {
            queue_section(half, theme);
        }
        page_foot(half, parts.expect("the page was just spawned"));
    };
    commands
        .spawn((Name::new("Inventory"), InventoryScreen, frame_root(theme)))
        .with_children(|root| {
            let throws = super::gesture::ThrowsOutside;
            frame(root, theme, title, throws, left, right);
        });
}

/// What the weight's text says for `carried` of `max`.
pub fn weight_text(carried: f32, max: Option<f32>) -> String {
    match max {
        Some(max) => format!("{} of {}", format_weight(carried), format_weight(max)),
        None => format_weight(carried),
    }
}

/// Keeps the weight's text and bar up to date. With no limit there's
/// nothing to fill, so no bar.
pub fn show_weight(
    content: Res<Content>,
    player: Option<Single<&Inventory, With<LocalPlayer>>>,
    mut labels: Query<&mut Text, With<WeightLabel>>,
    mut bars: Query<(&mut Bar, &mut Visibility), With<WeightBar>>,
) {
    let Some(inventory) = player else {
        return;
    };
    let weight = inventory.weight(&content);
    for (mut bar, mut visibility) in &mut bars {
        visibility.set_if_neq(match inventory.max_weight {
            Some(_) => Visibility::Inherited,
            None => Visibility::Hidden,
        });
        let fraction = inventory.max_weight.map_or(0.0, |max| weight / max);
        if bar.fraction != fraction {
            bar.fraction = fraction;
        }
    }
    let text = weight_text(weight, inventory.max_weight);
    for mut label in &mut labels {
        if label.0 != text {
            label.0.clone_from(&text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nothing carried reads "0", not "-0" (an empty sum is -0.0).
    #[test]
    fn weights_read_well() {
        assert_eq!(format_weight(-0.0), "0");
        assert_eq!(format_weight(2.5), "2.5");
        assert_eq!(format_weight(12.4), "12");
        assert_eq!(weight_text(0.0, Some(500.0)), "0 of 500");
    }
}
