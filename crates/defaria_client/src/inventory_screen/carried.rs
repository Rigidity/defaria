//! What the player carries, as the left half of every menu shows it: its
//! weight, buttons to sort it and a box to search it, the items, and the
//! one picked at the bottom, with buttons to drop it (or [`trash`](super::trash)
//! it) or put it in the machine whose menu it is.
//!
//! - **Clicking** an item picks it, as well as whatever a click does there
//!   (into a machine, one of it goes in).
//! - **Kind** sorts under a heading for each category, **Heaviest** by what
//!   each stack weighs, **Newest** by which kind arrived last. The choice
//!   is one of the player's settings, so it's the same everywhere.
//! - While the pointer is over the items they keep their places, so the
//!   next click lands on the same one; they're sorted afresh once it
//!   leaves (`list`).

use bevy::{
    picking::{events::PointerClick, hover::Hovered},
    prelude::*,
    ui_widgets::{Activate, Button},
};

use super::{
    list::{EntryClicks, ItemList, ListSource, ListSystems, Owner, item_list},
    screen::{WeightBar, WeightLabel, heading, rule},
    search::SearchBox,
    tool_parts::PartsButton,
    trash::{ask_to_trash, trash_button},
    worn::{WearButton, worn_row},
};
use crate::{
    frame::LEFT_COLUMNS,
    net::ToServer,
    session::GameState,
    settings::PlayerSettings,
    ui::format::format_weight,
    ui::{
        Bar, ItemIcon, Prominent, UiTheme, UiWidgetSystems, button, button_node, line_bar,
        text_field,
    },
};
use defaria_core::{
    content::Content,
    inventory::{Inventory, ItemStack},
    net::{ClientMessage, Transfer},
    player::LocalPlayer,
    settings::SortItems,
};

pub struct CarriedPlugin;

impl Plugin for CarriedPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PickedItem>()
            .register_type::<SortButton>()
            .register_type::<ItemButton>()
            .add_observer(pick_item)
            .add_observer(choose_sort)
            .add_observer(use_picked)
            .add_systems(OnEnter(GameState::Playing), forget_pick)
            // After the screen spawns, so it opens showing the pick.
            .add_systems(Update, show_picked.after(ListSystems))
            .add_systems(PostUpdate, style_sorts.in_set(UiWidgetSystems));
    }
}

/// How wide the box that searches the items is.
const SEARCH_WIDTH: f32 = 160.0;
/// How tall a line of the picked item's row is, whatever it is.
const PICKED_HEIGHT: f32 = 40.0;
/// Between its lines, where its buttons are under it.
const PICKED_GAP: f32 = 8.0;

/// What the player picked of what they carry: a kind of item, or one copy
/// of a unique one (as it was when it was picked).
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct PickedItem(pub Option<ItemStack>);

impl PickedItem {
    pub fn is(&self, stack: &ItemStack) -> bool {
        self.0.as_ref().is_some_and(|picked| stack.is(picked))
    }
}

/// What the picked item's buttons do with it.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemUse {
    /// Throw it into the world.
    Drop,
    /// Put it in the machine whose menu it is.
    Put,
}

/// One of the picked item's buttons: for one of it, or for all.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct ItemButton {
    pub does: ItemUse,
    pub all: bool,
}

/// A button that sorts the items.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
#[require(Button, Hovered)]
pub struct SortButton(pub SortItems);

/// The row of the picked item, hidden while there's none.
#[derive(Component, Debug, Clone, Copy)]
struct PickedRow(ItemUse);

/// What shows in its place then.
#[derive(Component, Debug, Clone, Copy)]
struct PickedHint;

#[derive(Component, Debug, Clone, Copy)]
struct PickedIcon;

#[derive(Component, Debug, Clone, Copy)]
struct PickedName;

#[derive(Component, Debug, Clone, Copy)]
struct PickedAmount;

/// What the player carries, filling `half` of a menu's frame. Items go to
/// `sends_to` when clicked, and `does` is what the picked one's buttons
/// do. `extra` goes on the list's node.
pub fn carried(
    half: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    sends_to: Option<ListSource>,
    does: ItemUse,
    extra: impl Bundle,
) {
    let dim = || (theme.text_font(), TextColor(theme.text_dim));
    half.spawn(heading(
        theme,
        "You carry",
        (WeightLabel, Text::default(), dim()),
    ));
    let empty = Bar {
        fraction: 0.0,
        color: theme.text,
        vertical: false,
    };
    half.spawn((WeightBar, line_bar(theme, empty, percent(100))));
    // Where there's room, and no machine to fill.
    if does == ItemUse::Drop {
        worn_row(half);
    }
    half.spawn(Node {
        align_items: AlignItems::Center,
        justify_content: JustifyContent::SpaceBetween,
        ..default()
    })
    .with_children(|row| {
        let sorts = Node {
            column_gap: px(16),
            ..default()
        };
        row.spawn(sorts).with_children(|sorts| {
            for sort in SortItems::ALL {
                sorts.spawn((
                    SortButton(sort),
                    Node {
                        padding: UiRect::vertical(px(8)),
                        ..default()
                    },
                    children![(Text::new(sort_name(sort)), dim(), Pickable::IGNORE)],
                ));
            }
        });
        row.spawn((SearchBox, text_field(theme, SEARCH_WIDTH, "Search", 64)));
    });
    let list = ItemList {
        source: ListSource::Inventory(Owner::LocalPlayer),
        sends_to,
    };
    let extra = (Name::new("Inventory list"), extra);
    item_list(half, theme, list, LEFT_COLUMNS, extra);
    half.spawn(rule(theme));
    let height = if buttons_under(does) {
        2.0 * PICKED_HEIGHT + PICKED_GAP
    } else {
        PICKED_HEIGHT
    };
    half.spawn(Node {
        height: px(height),
        flex_shrink: 0.0,
        align_items: AlignItems::Center,
        ..default()
    })
    .with_children(|bottom| {
        bottom.spawn((PickedHint, Text::new("Click an item to pick it."), dim()));
        picked_row(bottom, theme, does);
    });
}

/// Whether the picked item's buttons are on a line of their own under its
/// name, which there'd be no room left for beside them.
fn buttons_under(does: ItemUse) -> bool {
    does == ItemUse::Drop
}

/// The picked item: its icon, name, and how many there are and what they
/// weigh, then its buttons.
fn picked_row(bottom: &mut ChildSpawnerCommands, theme: &UiTheme, does: ItemUse) {
    let under = buttons_under(does);
    let line = |width| Node {
        width,
        height: px(PICKED_HEIGHT),
        column_gap: px(8),
        align_items: AlignItems::Center,
        ..default()
    };
    bottom
        .spawn((
            PickedRow(does),
            Node {
                display: Display::None,
                width: percent(100),
                column_gap: px(8),
                row_gap: px(PICKED_GAP),
                flex_direction: if under {
                    FlexDirection::Column
                } else {
                    FlexDirection::Row
                },
                ..default()
            },
        ))
        .with_children(|row| {
            let about = Node {
                // Beside the buttons, it shrinks to what room they leave.
                min_width: px(0),
                ..line(percent(100))
            };
            row.spawn(about)
                .with_children(|about| picked_words(about, theme));
            let buttons = Node {
                flex_shrink: 0.0,
                ..line(if under { percent(100) } else { auto() })
            };
            row.spawn(buttons)
                .with_children(|buttons| picked_buttons(buttons, theme, does));
        });
}

fn picked_words(about: &mut ChildSpawnerCommands, theme: &UiTheme) {
    about.spawn((
        PickedIcon,
        ItemIcon(None),
        Node {
            width: px(theme.icon_size),
            height: px(theme.icon_size),
            margin: UiRect::right(px(4)),
            flex_shrink: 0.0,
            ..default()
        },
    ));
    let words = Node {
        flex_direction: FlexDirection::Column,
        flex_grow: 1.0,
        flex_basis: px(0),
        min_width: px(0),
        overflow: Overflow::clip(),
        ..default()
    };
    about.spawn(words).with_children(|words| {
        words.spawn((
            PickedName,
            Text::default(),
            TextLayout::no_wrap(),
            theme.title_font(),
            TextColor(theme.text),
        ));
        words.spawn((
            PickedAmount,
            Text::default(),
            TextLayout::no_wrap(),
            theme.text_font(),
            TextColor(theme.text_dim),
        ));
    });
    // For a tool or a part of one, where its parts can be shown.
    about
        .spawn((PartsButton, button(theme, "Parts")))
        .insert(Node {
            display: Display::None,
            ..button_node(theme)
        });
}

fn picked_buttons(row: &mut ChildSpawnerCommands, theme: &UiTheme, does: ItemUse) {
    let verb = match does {
        ItemUse::Drop => "Drop",
        ItemUse::Put => "Put",
    };
    let one = ItemButton { does, all: false };
    if does == ItemUse::Drop {
        // First, where the way to use it is looked for.
        row.spawn((WearButton, button(theme, "Wear"))).insert(Node {
            display: Display::None,
            ..button_node(theme)
        });
    }
    row.spawn((one, button(theme, format!("{verb} 1"))));
    let all = ItemButton { does, all: true };
    let mut all = row.spawn((all, button(theme, format!("{verb} all"))));
    match does {
        // At the other end, so it isn't clicked by mistake for these.
        ItemUse::Drop => {
            let end = Node {
                margin: UiRect::left(auto()),
                ..default()
            };
            row.spawn(end).with_children(|end| {
                end.spawn(trash_button(theme)).observe(ask_to_trash);
            });
        }
        // What a machine's menu is for; throwing everything away isn't.
        ItemUse::Put => {
            all.insert(Prominent);
        }
    }
}

fn sort_name(sort: SortItems) -> &'static str {
    match sort {
        SortItems::Kind => "Kind",
        SortItems::Heaviest => "Heaviest",
        SortItems::Newest => "Newest",
    }
}

/// A new world's items are its own.
fn forget_pick(mut picked: ResMut<PickedItem>) {
    picked.set_if_neq(PickedItem::default());
}

/// A click on an item the player carries picks it.
fn pick_item(click: On<PointerClick>, clicks: EntryClicks, mut picked: ResMut<PickedItem>) {
    let Some(entry) = clicks.clicked(&click) else {
        return;
    };
    if entry.source == ListSource::Inventory(Owner::LocalPlayer) && !picked.is(&entry.stack) {
        picked.0 = Some(entry.stack.clone());
    }
}

fn choose_sort(
    pressed: On<Activate>,
    buttons: Query<&SortButton>,
    mut settings: ResMut<PlayerSettings>,
) {
    if let Ok(&SortButton(sort)) = buttons.get(pressed.entity)
        && settings.0.sort_items != sort
    {
        settings.0.sort_items = sort;
    }
}

/// The sort that's on is in the picked colour.
fn style_sorts(
    theme: Res<UiTheme>,
    settings: Res<PlayerSettings>,
    buttons: Query<(&SortButton, &Hovered, &Children)>,
    mut labels: Query<&mut TextColor>,
) {
    for (button, hovered, children) in &buttons {
        let color = if button.0 == settings.0.sort_items {
            theme.slot_selected
        } else if hovered.get() {
            theme.text
        } else {
            theme.text_dim
        };
        for &child in children {
            if let Ok(mut label) = labels.get_mut(child) {
                label.set_if_neq(TextColor(color));
            }
        }
    }
}

/// How many there are and what they weigh: `21, weigh 15.8`.
pub(super) fn amount_text(content: &Content, stack: &ItemStack) -> String {
    let weight = format_weight(stack.weight(content));
    if stack.count == 1 {
        format!("weighs {weight}")
    } else {
        format!("{}, weigh {weight}", stack.count)
    }
}

/// An item's name with what sets its kind apart, or for one no mod
/// defines, the name it was saved under.
pub(super) fn full_name(content: &Content, stack: &ItemStack) -> String {
    (stack.data.missing_name())
        .or_else(|| content.item_full_name(stack.item))
        .unwrap_or_default()
}

/// Leave room beside Parts by putting the extra properties with the weight.
fn picked_lines(content: &Content, stack: &ItemStack, does: ItemUse) -> (String, String) {
    let full = full_name(content, stack);
    let amount = amount_text(content, stack);
    // On a machine, Put buttons use the right side of both lines.
    if buttons_under(does)
        && stack.data.missing.is_none()
        && content
            .item_of(stack.item)
            .is_some_and(|item| !item.parts.is_empty())
        && let Some(name) = content.item_name(stack.item)
        && let Some(extra) = full.strip_prefix(name).filter(|s| !s.is_empty())
    {
        return (name.to_owned(), format!("{}  {amount}", extra.trim()));
    }
    (full, amount)
}

/// The player's stack of the kind picked, if they still have any.
pub(super) fn picked_stack<'a>(
    picked: &PickedItem,
    inventory: &'a Inventory,
) -> Option<&'a ItemStack> {
    inventory.entries().iter().find(|stack| picked.is(stack))
}

/// Keeps the picked item's row in step with the pick and how many are left.
fn show_picked(
    content: Res<Content>,
    picked: Res<PickedItem>,
    player: Option<Single<Ref<Inventory>, With<LocalPlayer>>>,
    mut rows: Query<(Ref<PickedRow>, &mut Node), Without<PickedHint>>,
    mut hints: Query<&mut Node, With<PickedHint>>,
    mut icons: Query<&mut ItemIcon, With<PickedIcon>>,
    mut names: Query<&mut Text, (With<PickedName>, Without<PickedAmount>)>,
    mut amounts: Query<&mut Text, With<PickedAmount>>,
) {
    let Some(inventory) = player else {
        return;
    };
    let new = rows.iter().any(|(row, _)| row.is_added());
    if rows.is_empty()
        || !(new || picked.is_changed() || inventory.is_changed() || content.is_changed())
    {
        return;
    }
    let stack = picked_stack(&picked, &inventory);
    let display = |shown: bool| if shown { Display::Flex } else { Display::None };
    for (_, mut node) in &mut rows {
        node.display = display(stack.is_some());
    }
    for mut node in &mut hints {
        node.display = display(stack.is_none());
    }
    let Some(stack) = stack else {
        return;
    };
    for mut icon in &mut icons {
        icon.set_if_neq(ItemIcon(Some(stack.item)));
    }
    let Some((row, _)) = rows.iter().next() else {
        return;
    };
    let (name, amount) = picked_lines(&content, stack, row.0);
    for mut text in &mut names {
        text.set_if_neq(Text(name.clone()));
    }
    for mut text in &mut amounts {
        text.set_if_neq(Text(amount.clone()));
    }
}

/// The picked item's buttons ask the server to drop it or put it in.
fn use_picked(
    pressed: On<Activate>,
    buttons: Query<&ItemButton>,
    picked: Res<PickedItem>,
    player: Option<Single<&Inventory, With<LocalPlayer>>>,
    mut to_server: MessageWriter<ToServer>,
) {
    let (Ok(button), Some(inventory)) = (buttons.get(pressed.entity), player) else {
        return;
    };
    let Some(stack) = picked_stack(&picked, &inventory) else {
        return;
    };
    let count = if button.all { stack.count } else { 1 };
    let kind = stack.clone();
    to_server.write(ToServer(match button.does {
        ItemUse::Drop => ClientMessage::Drop(ItemStack { count, ..kind }),
        ItemUse::Put => ClientMessage::Transfer(Transfer::IntoMachine {
            kind,
            count,
            first: None,
        }),
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::fixture;

    #[test]
    fn a_tools_extra_properties_go_with_its_weight() {
        let content = fixture();
        let stack = ItemStack::one(content.default_item("fixture:mallet").unwrap());
        let (name, amount) = picked_lines(content, &stack, ItemUse::Drop);
        assert_eq!(
            picked_lines(content, &stack, ItemUse::Put).1,
            amount_text(content, &stack)
        );
        assert_eq!(name, "Iron Mallet");
        assert_eq!(
            amount,
            format!("(Handle: Oak)  {}", amount_text(content, &stack))
        );
    }

    /// Only the inventory screen's row can trash: a machine's puts in.
    #[test]
    fn a_machines_menu_has_no_trash() {
        for (does, trash) in [(ItemUse::Drop, 1), (ItemUse::Put, 0)] {
            let mut world = World::new();
            let theme = UiTheme::default();
            (world.commands().spawn(Node::default()))
                .with_children(|bottom| picked_row(bottom, &theme, does));
            world.flush();
            let mut names = world.query::<&Name>();
            let found = names.iter(&world).filter(|name| name.as_str() == "Trash");
            assert_eq!(found.count(), trash, "{does:?}");
        }
    }

    /// The picked item's row follows how many are left, and goes once
    /// there are none; its buttons ask for one or all.
    #[test]
    fn the_picked_item_can_be_dropped() {
        let content = fixture();
        let stone = content.default_item("fixture:stone").unwrap();
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(stone, 7));
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(content.clone())
            .init_resource::<PickedItem>()
            .add_message::<ToServer>()
            .add_observer(use_picked)
            .add_systems(Update, show_picked);
        let player = app.world_mut().spawn((LocalPlayer, inventory)).id();
        let theme = UiTheme::default();
        (app.world_mut().commands().spawn(Node::default()))
            .with_children(|bottom| picked_row(bottom, &theme, ItemUse::Drop));
        app.update();
        let shown = |app: &mut App| {
            let world = app.world_mut();
            let mut rows = world.query_filtered::<&Node, With<PickedRow>>();
            let shown = rows.single(world).unwrap().display == Display::Flex;
            let mut amounts = world.query_filtered::<&Text, With<PickedAmount>>();
            shown.then(|| amounts.single(world).unwrap().0.clone())
        };
        assert_eq!(shown(&mut app), None);
        app.insert_resource(PickedItem(Some(ItemStack::new(stone, 1))));
        app.update();
        let weight = format_weight(7.0 * content.item_state(stone).unwrap().weight);
        assert_eq!(shown(&mut app), Some(format!("7, weigh {weight}")));

        let world = app.world_mut();
        let mut buttons = world.query::<(Entity, &ItemButton)>();
        let buttons: Vec<_> = buttons.iter(world).map(|(e, b)| (e, b.all)).collect();
        for (entity, all) in buttons {
            app.world_mut().trigger(Activate { entity });
            let mut sent = app.world_mut().resource_mut::<Messages<ToServer>>();
            let sent: Vec<ClientMessage> = sent.drain().map(|ToServer(message)| message).collect();
            let count = if all { 7 } else { 1 };
            assert_eq!(sent, [ClientMessage::Drop(ItemStack::new(stone, count))]);
        }

        let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
        inventory.remove(stone, 7);
        app.update();
        assert_eq!(shown(&mut app), None);
    }
}
