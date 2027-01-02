//! What the player wears, on the inventory screen over what they carry: a
//! slot for each place the planet's player wears things in that some item
//! goes in (or that has something in it, whose mod is gone), with its name
//! and what's in it. Without any, nothing shows.
//!
//! - **Clicking** a slot, or dragging it onto what they carry, takes what's
//!   in it off. So does dragging it out of the screen, or onto a hotbar slot,
//!   which has it then.
//! - **Dragging** an entry, or a hotbar slot, onto a slot puts it on there
//!   (`gesture`), those it doesn't go in fading meanwhile, and a **Wear**
//!   button on the picked item's page ([`WearButton`]) puts it on
//!   wherever it goes. What was there comes off.
//!
//! What can't be done says why, by the same rules the server goes by
//! (`defaria_core::worn`): the pack that all they carry needs says by how
//! much it's too heavy without it.

use bevy::{
    picking::events::PointerClick, prelude::*, ui::InteractionDisabled, ui_widgets::Activate,
};

use super::{
    carried::{PickedItem, full_name, picked_stack},
    list::{ListSource, ListSystems, Owner, entry_slot},
    page::PageSystems,
};
use crate::{
    net::ToServer,
    ui::{ItemSlot, PointerTravel, Tooltip, UiTheme, item_slot},
};
use defaria_core::{
    content::Content,
    inventory::{Inventory, ItemStack},
    net::{Bind, ClientMessage},
    player::LocalPlayer,
    worn::{self, WearChange, Worn},
};

pub struct WornPlugin;

impl Plugin for WornPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<WornSlot>()
            .register_type::<WearButton>()
            .add_observer(take_off)
            .add_observer(wear_picked)
            .add_systems(
                Update,
                (
                    (spawn_slots, show_worn).chain().after(ListSystems),
                    // Once the page it's on is there.
                    show_wear_button.after(PageSystems),
                ),
            );
    }
}

/// How much room a slot and its words have at the least, before the next
/// goes on a line under it.
const SLOT_WIDTH: f32 = 160.0;

/// Where the slots go, hidden while there are none, and which it has.
#[derive(Component, Debug, Clone, Default)]
struct WornRow(Vec<String>);

/// The slot for one place the player wears something, on its [`ItemSlot`].
#[derive(Component, Reflect, Debug, Clone, PartialEq, Eq)]
#[reflect(Component)]
pub struct WornSlot(pub String);

/// The words beside a [`WornSlot`] that say what's in it.
#[derive(Component, Debug, Clone)]
struct WornName(String);

/// The button that puts the picked item on, by it. Gone where it isn't worn.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
#[require(Tooltip)]
pub struct WearButton;

/// The row, to be filled with a slot for each place.
pub fn worn_row(half: &mut ChildSpawnerCommands) {
    half.spawn((
        Name::new("Worn"),
        WornRow::default(),
        Node {
            display: Display::None,
            flex_shrink: 0.0,
            flex_wrap: FlexWrap::Wrap,
            column_gap: px(8),
            row_gap: px(8),
            ..default()
        },
    ));
}

/// Fills a new row, and again if the content or which slots it has changes.
fn spawn_slots(
    mut commands: Commands,
    theme: Res<UiTheme>,
    content: Res<Content>,
    player: Option<Single<Ref<Worn>, With<LocalPlayer>>>,
    mut rows: Query<(Entity, &mut WornRow, &mut Node)>,
) {
    let worn = player.map(|player| player.into_inner());
    for (entity, mut row, mut node) in &mut rows {
        let changed = content.is_changed() || worn.as_ref().is_some_and(|worn| worn.is_changed());
        if !row.is_added() && !changed {
            continue;
        }
        let has = |slot: &str| worn.as_ref().is_some_and(|worn| worn.0.contains_key(slot));
        let mut slots = content.wear_slots();
        slots.retain(|(slot, _)| content.is_worn_in(slot) || has(slot));
        let now: Vec<String> = slots.iter().map(|(slot, _)| (*slot).to_owned()).collect();
        if !content.is_changed() && row.0 == now {
            continue;
        }
        row.0 = now;
        commands
            .entity(entity)
            .despawn_related::<Children>()
            .with_children(|row| {
                for (slot, def) in &slots {
                    place(row, &theme, slot, def.display_name(slot));
                }
            });
        node.display = match slots.is_empty() {
            true => Display::None,
            false => Display::Flex,
        };
    }
}

/// One place: its slot, then its name over what's in it.
fn place(row: &mut ChildSpawnerCommands, theme: &UiTheme, slot: &str, name: String) {
    let whole = Node {
        flex_grow: 1.0,
        flex_basis: px(SLOT_WIDTH),
        min_width: px(0),
        column_gap: px(8),
        align_items: AlignItems::Center,
        ..default()
    };
    let words = Node {
        flex_direction: FlexDirection::Column,
        flex_grow: 1.0,
        flex_basis: px(0),
        min_width: px(0),
        overflow: Overflow::clip(),
        ..default()
    };
    let line = |color| (TextLayout::no_wrap(), theme.text_font(), TextColor(color));
    row.spawn(whole).with_children(|whole| {
        let own = WornSlot(slot.to_owned());
        (whole.spawn((own, item_slot(theme, ItemSlot::default()))))
            .entry::<Node>()
            .and_modify(|mut node| node.flex_shrink = 0.0);
        whole.spawn(words).with_children(|words| {
            words.spawn((Text::new(name), line(theme.text_dim)));
            words.spawn((WornName(slot.to_owned()), Text::default(), line(theme.text)));
        });
    });
}

/// Why taking off or putting on `change` can't be done, if it can't.
fn why_not(
    content: &Content,
    inventory: &Inventory,
    worn: &Worn,
    change: &WearChange,
) -> Option<String> {
    let refused = worn::change(content, inventory, worn, change).err()?;
    refused.text(content)
}

/// Keeps each slot in step with what's worn, and what its tooltip says a
/// click does with what's carried.
fn show_worn(
    content: Res<Content>,
    player: Option<Single<(Ref<Inventory>, Ref<Worn>), With<LocalPlayer>>>,
    mut slots: Query<(&WornSlot, &mut ItemSlot)>,
    mut names: Query<(&WornName, &mut Text)>,
    spawned: Query<(), Added<WornSlot>>,
) {
    let Some((inventory, worn)) = player.map(|player| player.into_inner()) else {
        return;
    };
    let changed = inventory.is_changed() || worn.is_changed() || content.is_changed();
    if slots.is_empty() || !(changed || !spawned.is_empty()) {
        return;
    }
    let source = ListSource::Inventory(Owner::LocalPlayer);
    for (WornSlot(slot), mut shown) in &mut slots {
        let (wearing, note) = match worn.0.get(slot) {
            Some(stack) => {
                let slot = slot.clone();
                let off = WearChange::TakeOff { slot, bind: None };
                let note = why_not(&content, &inventory, &worn, &off);
                let note = note.unwrap_or_else(|| "Click to take it off".to_owned());
                (entry_slot(&content, source, stack), note)
            }
            None => (
                ItemSlot::default(),
                "Drag something here to wear it".to_owned(),
            ),
        };
        let refuses = shown.refuses;
        shown.set_if_neq(ItemSlot {
            note: Some(note),
            refuses,
            ..wearing
        });
    }
    for (WornName(slot), mut text) in &mut names {
        let name =
            (worn.0.get(slot)).map_or("Nothing".to_owned(), |stack| full_name(&content, stack));
        text.set_if_neq(Text(name));
    }
}

/// Puts on `stack`: in `slot`, or wherever it goes.
pub(super) fn put_on(stack: &ItemStack, slot: Option<String>) -> ToServer {
    let stack = ItemStack {
        count: 1,
        ..stack.clone()
    };
    ToServer(ClientMessage::Wear(WearChange::PutOn { stack, slot }))
}

/// Takes off what's in `slot`, and binds a hotbar slot to it.
pub(super) fn off(slot: &str, bind: Option<Bind>) -> ToServer {
    let slot = slot.to_owned();
    ToServer(ClientMessage::Wear(WearChange::TakeOff { slot, bind }))
}

fn take_off(
    click: On<PointerClick>,
    slots: Query<&WornSlot>,
    travel: Res<PointerTravel>,
    player: Option<Single<&Worn, With<LocalPlayer>>>,
    mut to_server: MessageWriter<ToServer>,
) {
    let Ok(WornSlot(slot)) = slots.get(click.entity) else {
        return;
    };
    if travel.is_click(click.button) && player.is_some_and(|worn| worn.0.contains_key(slot)) {
        to_server.write(off(slot, None));
    }
}

/// Shows the button for what's worn, with what that does, and greys it,
/// with why, while it can't be put on.
fn show_wear_button(
    mut commands: Commands,
    content: Res<Content>,
    picked: Res<PickedItem>,
    player: Option<Single<(Ref<Inventory>, Ref<Worn>), With<LocalPlayer>>>,
    mut buttons: Query<(
        Entity,
        Ref<WearButton>,
        &mut Node,
        &mut Tooltip,
        Has<InteractionDisabled>,
    )>,
) {
    let Some((inventory, worn)) = player.map(|player| player.into_inner()) else {
        return;
    };
    let changed =
        picked.is_changed() || inventory.is_changed() || worn.is_changed() || content.is_changed();
    for (entity, button, mut node, mut tooltip, disabled) in &mut buttons {
        if !changed && !button.is_added() {
            continue;
        }
        let stack = picked_stack(&picked, &inventory)
            .filter(|stack| worn::slot_for(&content, &worn, stack.item).is_some());
        let display = match stack {
            Some(_) => Display::Flex,
            None => Display::None,
        };
        if node.display != display {
            node.display = display;
        }
        let does = stack.and_then(|stack| content.wear_text(stack.item));
        let why = stack.and_then(|stack| {
            let stack = stack.clone();
            let on = WearChange::PutOn { stack, slot: None };
            why_not(&content, &inventory, &worn, &on)
        });
        match (why.is_some(), disabled) {
            (true, false) => {
                commands.entity(entity).insert(InteractionDisabled);
            }
            (false, true) => {
                commands.entity(entity).remove::<InteractionDisabled>();
            }
            _ => {}
        }
        tooltip.set_if_neq(Tooltip(why.or(does).unwrap_or_default()));
    }
}

fn wear_picked(
    pressed: On<Activate>,
    buttons: Query<(), With<WearButton>>,
    picked: Res<PickedItem>,
    player: Option<Single<&Inventory, With<LocalPlayer>>>,
    mut to_server: MessageWriter<ToServer>,
) {
    if buttons.contains(pressed.entity)
        && let Some(inventory) = player
        && let Some(stack) = picked_stack(&picked, &inventory)
    {
        to_server.write(put_on(stack, None));
    }
}

#[cfg(test)]
mod tests;
