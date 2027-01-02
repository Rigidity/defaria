//! What the player carries, as the left of every menu shows it: its weight,
//! buttons to sort it and a box to search it, and the items. On the inventory
//! screen ([`pack`]) what they wear is there too, and what's picked has a
//! page of its own (`page`). In another menu ([`carried`]) it's at the bottom, with
//! buttons to put it in the machine whose menu it is.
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
    list::{EntryClicks, ItemList, ListSource, ListSystems, OpensPage, Owner, item_list},
    page::{Page, draw::PageNodes},
    screen::{WeightBar, WeightLabel, heading, rule},
    search::SearchBox,
    worn::worn_row,
};
use crate::{
    frame::{LEFT_COLUMNS, dim_label},
    net::ToServer,
    session::GameState,
    settings::PlayerSettings,
    ui::format::format_weight,
    ui::{Bar, ItemIcon, Prominent, UiTheme, UiWidgetSystems, button, line_bar, text_field},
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
            .register_type::<PutButton>()
            .add_observer(pick_item)
            .add_observer(choose_sort)
            .add_observer(put_picked)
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

/// What the player picked of what they carry: a kind of item, or one copy
/// of a unique one (as it was when it was picked).
#[derive(Resource, Debug, Clone, Default)]
pub struct PickedItem(pub Option<ItemStack>);

/// Two copies just alike aren't the same pick.
impl PartialEq for PickedItem {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => a.identical(b),
            (a, b) => a.is_none() && b.is_none(),
        }
    }
}

impl PickedItem {
    pub fn is(&self, stack: &ItemStack) -> bool {
        self.0.as_ref().is_some_and(|picked| stack.is(picked))
    }
}

/// A button that puts the picked item in the machine whose menu it is: one
/// of it, or all.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct PutButton {
    pub all: bool,
}

/// A button that sorts the items.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
#[require(Button, Hovered)]
pub struct SortButton(pub SortItems);

/// The row of the picked item, hidden while there's none.
#[derive(Component, Debug, Clone, Copy)]
struct PickedRow;

/// What shows in its place then.
#[derive(Component, Debug, Clone, Copy)]
struct PickedHint;

#[derive(Component, Debug, Clone, Copy)]
struct PickedIcon;

#[derive(Component, Debug, Clone, Copy)]
struct PickedName;

#[derive(Component, Debug, Clone, Copy)]
struct PickedAmount;

/// What the player carries, filling `half` of a menu's frame, with the
/// picked item and its buttons under it. `extra` goes on the list's node.
pub fn carried(half: &mut ChildSpawnerCommands, theme: &UiTheme, extra: impl Bundle) {
    weight(half, theme);
    sorts_and_search(half, theme);
    items(half, theme, extra);
    half.spawn(rule(theme));
    half.spawn(Node {
        height: px(PICKED_HEIGHT),
        flex_shrink: 0.0,
        align_items: AlignItems::Center,
        ..default()
    })
    .with_children(|bottom| {
        bottom.spawn((PickedHint, dim_label(theme, "Click an item to pick it.")));
        picked_row(bottom, theme);
    });
}

/// What the player wears and carries, filling `half` of the inventory
/// screen's frame. Clicking an item opens its page, and that's where what to
/// do with it is.
pub fn pack(half: &mut ChildSpawnerCommands, theme: &UiTheme) {
    weight(half, theme);
    worn_row(half);
    sorts_and_search(half, theme);
    items(half, theme, OpensPage);
}

/// The buttons that sort the items, and the box that searches them.
fn sorts_and_search(half: &mut ChildSpawnerCommands, theme: &UiTheme) {
    half.spawn(Node {
        align_items: AlignItems::Center,
        justify_content: JustifyContent::SpaceBetween,
        ..default()
    })
    .with_children(|row| {
        sorts(row, theme);
        row.spawn((SearchBox, text_field(theme, SEARCH_WIDTH, "Search", 64)));
    });
}

fn weight(half: &mut ChildSpawnerCommands, theme: &UiTheme) {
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
}

fn sorts(parent: &mut ChildSpawnerCommands, theme: &UiTheme) {
    let sorts = Node {
        column_gap: px(16),
        ..default()
    };
    parent.spawn(sorts).with_children(|sorts| {
        for sort in SortItems::ALL {
            sorts.spawn((
                SortButton(sort),
                Node {
                    padding: UiRect::vertical(px(8)),
                    ..default()
                },
                children![dim_label(theme, sort_name(sort))],
            ));
        }
    });
}

fn items(half: &mut ChildSpawnerCommands, theme: &UiTheme, extra: impl Bundle) {
    let list = ItemList {
        source: ListSource::Inventory(Owner::LocalPlayer),
    };
    item_list(
        half,
        theme,
        list,
        LEFT_COLUMNS,
        (Name::new("Inventory list"), extra),
    );
}

/// The picked item: its icon, name, and how many there are and what they
/// weigh, then its buttons.
fn picked_row(bottom: &mut ChildSpawnerCommands, theme: &UiTheme) {
    let line = |width| Node {
        width,
        height: px(PICKED_HEIGHT),
        column_gap: px(8),
        align_items: AlignItems::Center,
        ..default()
    };
    bottom
        .spawn((
            PickedRow,
            Node {
                display: Display::None,
                ..line(percent(100))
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
                ..line(auto())
            };
            row.spawn(buttons).with_children(|row| {
                row.spawn((PutButton { all: false }, button(theme, "Put 1")));
                // What a machine's menu is for.
                let all = PutButton { all: true };
                row.spawn((all, Prominent, button(theme, "Put all")));
            });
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

/// A click on an item the player carries picks it, and opens its page if the
/// list it's in has one.
fn pick_item(
    click: On<PointerClick>,
    clicks: EntryClicks,
    parents: Query<&ChildOf>,
    lists: Query<(), With<OpensPage>>,
    scrolled: Option<Single<&ScrollPosition, With<PageNodes>>>,
    mut picked: ResMut<PickedItem>,
    mut page: ResMut<Page>,
) {
    let Some(entry) = clicks.clicked(&click) else {
        return;
    };
    if entry.source == ListSource::Inventory(Owner::LocalPlayer) {
        let mut above = parents.iter_ancestors(click.entity);
        if above.any(|list| lists.contains(list)) {
            let scrolled = scrolled.map_or(Vec2::ZERO, |scrolled| scrolled.0);
            page.open_carried(&picked, scrolled);
        }
        if !picked.is(&entry.stack) {
            picked.0 = Some(entry.stack.clone());
        }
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
    let (name, amount) = (full_name(&content, stack), amount_text(&content, stack));
    for mut text in &mut names {
        text.set_if_neq(Text(name.clone()));
    }
    for mut text in &mut amounts {
        text.set_if_neq(Text(amount.clone()));
    }
}

/// The picked item's buttons ask the server to put it in.
fn put_picked(
    pressed: On<Activate>,
    buttons: Query<&PutButton>,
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
    to_server.write(ToServer(ClientMessage::Transfer(Transfer::IntoMachine {
        kind: stack.clone(),
        count,
        first: None,
    })));
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::fixture;

    /// The picked item's row follows how many are left, and goes once
    /// there are none; its buttons ask for one or all.
    #[test]
    fn the_picked_item_can_be_put_in_a_machine() {
        let content = fixture();
        let stone = content.default_item("fixture:stone").unwrap();
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(stone, 7));
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(content.clone())
            .init_resource::<PickedItem>()
            .add_message::<ToServer>()
            .add_observer(put_picked)
            .add_systems(Update, show_picked);
        let player = app.world_mut().spawn((LocalPlayer, inventory)).id();
        let theme = UiTheme::default();
        (app.world_mut().commands().spawn(Node::default()))
            .with_children(|bottom| picked_row(bottom, &theme));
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
        let mut buttons = world.query::<(Entity, &PutButton)>();
        let buttons: Vec<_> = buttons.iter(world).map(|(e, b)| (e, b.all)).collect();
        for (entity, all) in buttons {
            app.world_mut().trigger(Activate { entity });
            let mut sent = app.world_mut().resource_mut::<Messages<ToServer>>();
            let sent: Vec<ClientMessage> = sent.drain().map(|ToServer(message)| message).collect();
            let count = if all { 7 } else { 1 };
            let put = Transfer::IntoMachine {
                kind: ItemStack::new(stone, 7),
                count,
                first: None,
            };
            assert_eq!(sent, [ClientMessage::Transfer(put)]);
        }

        let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
        inventory.remove(stone, 7);
        app.update();
        assert_eq!(shown(&mut app), None);
    }
}
