//! The inventory screen (E): what the player carries, and the creative
//! catalog of every item.
//!
//! - E opens and closes it, while no other screen is open; Escape closes it
//!   too (see [`crate::ui::screen`]).
//! - In creative, the left half of its frame is the catalog, which lists
//!   every item the mods define, scrolling when there are more than fit.
//!   In survival, crafting takes its place (see `crafting`).
//! - On the right is what the player carries ([`carried`]): their
//!   inventory, sorted, with how many of each and the weight they carry
//!   out of what they can.
//! - The hotbar below stays where it is and takes part: items are dragged
//!   onto it, and its slots dragged around.
//! - Items move between the two lists with the mouse as `gesture`
//!   describes. Moving them into the catalog throws them away.
//! - The search box at the top left narrows both halves to what matches (see
//!   `search`).

use bevy::prelude::*;

use super::{
    crafting::{crafting_section, show_buttons, show_buttons_width},
    list::{ItemList, ListSource, ListSystems, Owner, item_list},
    search::SearchBox,
};
use crate::{
    frame::{FrameTitle, LEFT_COLUMNS, RIGHT_COLUMNS, columns_width, frame, frame_root},
    input::actions::Actions,
    ui::{Bar, UiScreen, UiTheme, line_bar, text_field, typing},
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

/// What the player carries, as the right half of a menu's frame shows it:
/// its weight, and their inventory's list, whose items go to `sends_to`
/// when clicked. `extra` goes on the list's node.
pub fn carried(
    half: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    sends_to: Option<ListSource>,
    extra: impl Bundle,
) {
    half.spawn(heading(
        theme,
        "You carry",
        (
            WeightLabel,
            Text::default(),
            theme.text_font(),
            TextColor(theme.text_dim),
        ),
    ));
    let empty = Bar {
        fraction: 0.0,
        color: theme.text,
        vertical: false,
    };
    half.spawn((WeightBar, line_bar(theme, empty, percent(100))));
    let list = ItemList {
        source: ListSource::Inventory(Owner::LocalPlayer),
        sends_to,
    };
    let extra = (Name::new("Inventory list"), extra);
    item_list(half, theme, list, RIGHT_COLUMNS, extra);
}

/// Spawns the screen, with the catalog in `creative`. `key` closes it, as
/// its frame says.
pub fn spawn_inventory(commands: &mut Commands, theme: &UiTheme, creative: bool, key: String) {
    let title = FrameTitle {
        name: "Inventory".into(),
        icon: None,
        close: key,
    };
    let left = |half: &mut ChildSpawnerCommands| {
        let width = columns_width(theme, LEFT_COLUMNS);
        if creative {
            let hint = "Search: words, category:, material:";
            half.spawn((SearchBox, text_field(theme, width, hint, 64)));
            let list = ItemList {
                source: ListSource::Catalog,
                sends_to: Some(ListSource::Inventory(Owner::LocalPlayer)),
            };
            item_list(half, theme, list, LEFT_COLUMNS, Name::new("Catalog"));
        } else {
            half.spawn(Node::default()).with_children(|row| {
                let width = width - show_buttons_width();
                row.spawn((SearchBox, text_field(theme, width, "Search", 64)));
                show_buttons(row, theme);
            });
            crafting_section(half, theme, LEFT_COLUMNS);
        }
    };
    let right = |half: &mut ChildSpawnerCommands| {
        // In survival there's nowhere for the items to go.
        carried(half, theme, creative.then_some(ListSource::Catalog), ());
    };
    commands
        .spawn((Name::new("Inventory"), InventoryScreen, frame_root(theme)))
        .with_children(|root| {
            frame(
                root,
                theme,
                title,
                super::gesture::ThrowsOutside,
                left,
                right,
            );
        });
}

/// A weight for people, on the game's scale (unitless: a block of stone
/// weighs 2): a tenth under 10, whole numbers from there.
pub fn format_weight(weight: f32) -> String {
    // An empty sum is -0.0, which would read "-0"; adding 0.0 makes it
    // 0.0 (`max` may keep either zero).
    let weight = weight.max(0.0) + 0.0;
    if weight < 10.0 {
        let text = format!("{weight:.1}");
        text.trim_end_matches(".0").to_string()
    } else {
        format!("{}", weight.round())
    }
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
