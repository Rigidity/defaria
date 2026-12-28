//! The mouse on item lists and the hotbar, with a screen open.
//!
//! Each list says where its items go ([`ItemList::sends_to`]), such as
//! between the creative catalog and the player's inventory (there, moving
//! items into the catalog throws them away):
//!
//! - **Left click** an entry moves one to the other list; **Shift** moves
//!   them all (from the catalog, [`catalog_stack`]); **right click** moves
//!   half (from the catalog, [`CATALOG_HALF`]). The catalog gives a unique
//!   item, such as a pickaxe, one at a time ([`catalog_stack`]).
//! - **Dragging** an entry onto the other list moves them all (half with
//!   the right button).
//! - **Dragging** an entry onto a hotbar slot puts its item there, as do the
//!   **number keys** with the pointer over an entry.
//! - **Dragging** a hotbar slot onto another swaps them; dropping it
//!   on a machine transfers the stack in hand, anywhere else clears it.
//! - **Dragging** between machine groups moves all or half directly.
//! - **Dragging** from a machine to the pack or hotbar takes the stack
//!   (half with the right button), binding it if dropped on a shortcut.
//! - **Dragging** an entry of the player's inventory out of the inventory
//!   screen's panel throws them all (half with the right button) into
//!   the world, as dropped items.
//!
//! Clicks and drags are picking's (`PointerClick`, `PointerDragStart`,
//! `PointerDragDrop`, `PointerDragEnd`). A press that moves more than
//! `ui::DRAG_DISTANCE` is a drag, not a click, even if it ends where it
//! started ([`PointerTravel`]). A dragged item's icon follows the pointer.
//!
//! Both are of what the entry showed when it was pressed
//! ([`PressedEntries`]): items arriving since may have put another kind
//! there. A drag takes the kind pressed, and a click does nothing.

use bevy::{
    picking::{
        events::{PointerClick, PointerDragDrop, PointerDragEnd, PointerDragStart},
        hover::{HoverMap, Hovered},
        pointer::{PointerButton, PointerId},
    },
    prelude::*,
};

use super::list::{EntryClicks, ItemList, ListEntry, ListSource, Owner, PressedEntries};
use crate::{
    hotbar_ui::{HotbarInput, HotbarSlot},
    input::actions::{Actions, TypedKeys},
    machine_screen::{
        MachinePanel, MachineScreen, MachineSlot, PressedMachineSlots, send_to_machine,
    },
    net::ToServer,
    ui::{ItemIcon, PointerTravel, UiPointer, UiTheme, typing},
};
use defaria_core::{
    content::{Content, ItemState},
    hotbar::{ActiveSlot, Hotbar},
    inventory::{
        Inventory, ItemStack,
        transfer::{catalog_stack, half},
    },
    net::{Bind, ClientMessage, Transfer},
    player::LocalPlayer,
    settings::{Action, Binding},
};

/// How many a right click takes from the catalog.
pub const CATALOG_HALF: u32 = 10;

pub struct GesturePlugin;

impl Plugin for GesturePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Dragging>()
            .register_type::<DragIcon>()
            .add_observer(click_entry)
            .add_observer(start_drag)
            .add_observer(cancel_machine_drag)
            .add_observer(drop_on)
            .add_observer(end_drag)
            .add_systems(Startup, spawn_drag_icon)
            .add_systems(
                Update,
                (
                    // Before the hotbar, which takes the number keys
                    // that are left.
                    bind_with_keys.run_if(not(typing)).before(HotbarInput),
                    show_drag_icon.after(crate::ui::screen::CloseScreens),
                ),
            );
    }
}

/// The pointer can drag with both buttons. Only the first drag owns
/// the icon and may act on release.
#[derive(Resource, Default)]
pub struct Dragging(Option<Drag>);

impl Dragging {
    /// The machine's slot that what's being dragged came from.
    pub fn machine_slot(&self) -> Option<Entity> {
        let drag = self.0.as_ref()?;
        matches!(drag.source, Source::Machine(..)).then_some(drag.entity)
    }
}

struct Drag {
    entity: Entity,
    button: PointerButton,
    source: Source,
    taken: bool,
}

enum Source {
    Entry(ListEntry),
    Hotbar(usize),
    Machine(IVec3, MachineSlot, ItemStack),
}

/// Asks the server to move up to `count` of `kind` from `from` to `to`:
/// between the local player and the creative catalog, the only lists
/// there are to move between.
fn move_items(
    to_server: &mut MessageWriter<ToServer>,
    from: ListSource,
    to: ListSource,
    kind: &ItemStack,
    count: u32,
) {
    let player = ListSource::Inventory(Owner::LocalPlayer);
    let to_player = match (from, to) {
        (ListSource::Catalog, to) if to == player => true,
        (from, ListSource::Catalog) if from == player => false,
        _ => return,
    };
    to_server.write(ToServer(ClientMessage::Transfer(Transfer::Catalog {
        kind: kind.clone(),
        count,
        to_player,
    })));
}

/// How many a click or drag moves of `entry`.
fn amount(content: &Content, entry: &ListEntry, button: PointerButton, all: bool) -> u32 {
    if entry.source != ListSource::Catalog {
        return amount_of(entry.stack.count, button, all);
    }
    let stack = catalog_stack(content, entry.stack.item);
    match (button, all) {
        (PointerButton::Secondary, _) => stack.min(CATALOG_HALF),
        (_, true) => stack,
        _ => 1,
    }
}

/// How many of `count` a click or drag moves: one, half with the right
/// button, all with `all` (Shift, or a drag with the left button).
pub fn amount_of(count: u32, button: PointerButton, all: bool) -> u32 {
    match (button, all) {
        (PointerButton::Secondary, _) => half(count),
        (_, true) => count,
        _ => 1,
    }
}

/// Where `entry`'s list sends items: its parent's [`ItemList::sends_to`].
fn sends_to(
    entry: Entity,
    parents: &Query<&ChildOf>,
    lists: &Query<&ItemList>,
) -> Option<ListSource> {
    let list = parents.get(entry).ok()?.parent();
    lists.get(list).ok()?.sends_to
}

fn click_entry(
    click: On<PointerClick>,
    keys: Res<ButtonInput<KeyCode>>,
    clicks: EntryClicks,
    content: Res<Content>,
    parents: Query<&ChildOf>,
    lists: Query<&ItemList>,
    mut to_server: MessageWriter<ToServer>,
) {
    let Some(entry) = clicks.clicked(&click) else {
        return;
    };
    let Some(to) = sends_to(click.entity, &parents, &lists) else {
        return;
    };
    let shift = crate::machine_screen::shift(&keys);
    let count = amount(&content, entry, click.button, shift);
    move_items(&mut to_server, entry.source, to, &entry.stack, count);
}

fn start_drag(
    drag: On<PointerDragStart>,
    entries: Query<(), With<ListEntry>>,
    pressed: Res<PressedEntries>,
    slots: Query<&HotbarSlot>,
    machine_slots: Query<(), With<MachineSlot>>,
    screen: Option<Single<&MachineScreen>>,
    machine_press: Option<Res<PressedMachineSlots>>,
    mut dragging: ResMut<Dragging>,
) {
    if drag.button == PointerButton::Middle
        || dragging
            .0
            .as_ref()
            .is_some_and(|current| current.button != drag.button)
    {
        return;
    }
    let source = if entries.contains(drag.entity)
        && let Some(entry) = pressed.get(drag.button)
    {
        Source::Entry(entry.clone())
    } else if let Ok(&HotbarSlot(index)) = slots.get(drag.entity)
        && (drag.button == PointerButton::Primary || screen.is_some())
    {
        Source::Hotbar(index)
    } else if machine_slots.contains(drag.entity)
        && let Some((pos, slot, stack)) = machine_press
            .as_deref()
            .and_then(|p| p.get(drag.entity, drag.button))
    {
        Source::Machine(pos, slot, stack.clone())
    } else {
        return;
    };
    dragging.0 = Some(Drag {
        entity: drag.entity,
        button: drag.button,
        source,
        taken: false,
    });
}

/// Closing or replacing the screen retires its slots. Stop showing the
/// dragged item and ignore the release, even over another machine.
fn cancel_machine_drag(removed: On<Remove<MachineSlot>>, mut dragging: ResMut<Dragging>) {
    if dragging
        .0
        .as_ref()
        .is_some_and(|drag| drag.entity == removed.entity)
    {
        dragging.0 = None;
    }
}

enum Target {
    Hotbar(usize),
    List(ListSource),
    Machine(Option<usize>),
}

/// A slot, list or panel may have children under the pointer.
fn drop_on(
    drop: On<PointerDragDrop>,
    content: Res<Content>,
    slots: Query<&HotbarSlot>,
    lists: Query<&ItemList>,
    panels: Query<(), With<MachinePanel>>,
    machine_slots: Query<&MachineSlot>,
    parents: Query<&ChildOf>,
    mut players: Query<(&mut Hotbar, &Inventory), With<LocalPlayer>>,
    mut to_server: MessageWriter<ToServer>,
    mut dragging: ResMut<Dragging>,
    travel: Res<PointerTravel>,
) {
    if drop.entity != drop.original_event_target()
        || travel.is_click(drop.button)
        || drop.button == PointerButton::Middle
    {
        return;
    }
    let Some(drag) = dragging.0.as_mut() else {
        return;
    };
    if drag.taken || drag.entity != drop.dropped || drag.button != drop.button {
        return;
    }
    let target = std::iter::once(drop.entity)
        .chain(parents.iter_ancestors(drop.entity))
        .find_map(|entity| {
            if let Ok(&HotbarSlot(index)) = slots.get(entity) {
                Some(Target::Hotbar(index))
            } else if let Ok(list) = lists.get(entity) {
                Some(Target::List(list.source))
            } else if let Ok(slot) = machine_slots.get(entity) {
                Some(Target::Machine(Some(slot.group)))
            } else {
                panels.contains(entity).then_some(Target::Machine(None))
            }
        });
    let Some(target) = target else { return };
    let player = ListSource::Inventory(Owner::LocalPlayer);
    let Ok((mut bar, inventory)) = players.single_mut() else {
        return;
    };
    let count = |n| amount_of(n, drop.button, true);
    match (&drag.source, target) {
        (Source::Entry(entry), Target::Hotbar(slot)) => {
            bar.bind(slot, &entry.stack);
            drag.taken = true;
        }
        (Source::Entry(entry), Target::List(list)) => {
            drag.taken = true;
            if list != entry.source {
                let all = drag.button == PointerButton::Primary;
                let count = amount(&content, entry, drag.button, all);
                move_items(&mut to_server, entry.source, list, &entry.stack, count);
            }
        }
        (Source::Entry(entry), Target::Machine(group)) if entry.source == player => {
            drag.taken = true;
            send_to_machine(
                &mut to_server,
                &entry.stack,
                count(entry.stack.count),
                group,
            );
        }
        (Source::Hotbar(from), Target::Hotbar(to)) if drop.button == PointerButton::Primary => {
            bar.swap(*from, to);
            drag.taken = true;
        }
        (Source::Hotbar(from), Target::Machine(group)) => {
            // A shortcut is never consumed, even if the stack is empty
            // or the server refuses it. Keep the held copy's item data.
            drag.taken = true;
            if let Some(stack) = bar.held(ActiveSlot(*from), inventory) {
                send_to_machine(&mut to_server, stack, count(stack.count), group);
            }
        }
        (Source::Machine(pos, slot, stack), target) => {
            let stack = ItemStack {
                count: count(stack.count),
                ..stack.clone()
            };
            let group = slot.group;
            let index = slot.index;
            let transfer = match target {
                Target::Machine(Some(to)) if to != group => Transfer::WithinMachine {
                    pos: *pos,
                    group,
                    index,
                    stack,
                    to,
                },
                target => {
                    let bind = match target {
                        Target::Hotbar(slot) => Some(Bind {
                            slot,
                            saw: bar.0[slot],
                        }),
                        Target::List(list) if list == player => None,
                        _ => return,
                    };
                    Transfer::OutOfMachine {
                        group,
                        index,
                        stack,
                        bind,
                    }
                }
            };
            drag.taken = true;
            to_server.write(ToServer(ClientMessage::Transfer(transfer)));
        }
        _ => {}
    }
}

/// The panel of the inventory screen, and the hotbar: an entry of the
/// player's dragged out of them, with the inventory screen open, is
/// thrown into the world.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct ThrowsOutside;

/// The drag is over. An unclaimed left drag clears the shortcut, and an
/// entry of the player's inventory dropped outside the
/// panel that [`ThrowsOutside`] is thrown.
fn end_drag(
    drag: On<PointerDragEnd>,
    travel: Res<PointerTravel>,
    hovers: Res<HoverMap>,
    panels: Query<Entity, With<ThrowsOutside>>,
    screens: Query<(), With<super::screen::InventoryScreen>>,
    parents: Query<&ChildOf>,
    mut to_server: MessageWriter<ToServer>,
    mut dragging: ResMut<Dragging>,
    mut players: Query<&mut Hotbar, With<LocalPlayer>>,
) {
    let Some(current) = dragging.0.as_ref() else {
        return;
    };
    if current.entity != drag.entity || current.button != drag.button {
        return;
    }
    let Some(current) = dragging.0.take() else {
        return;
    };
    if current.taken || travel.is_click(drag.button) {
        return;
    }
    if let Source::Entry(entry) = &current.source
        && entry.source == ListSource::Inventory(Owner::LocalPlayer)
        && !screens.is_empty()
    {
        let over_panel = hovers.get(&PointerId::Mouse).is_some_and(|hovered| {
            hovered.keys().any(|&entity| {
                std::iter::once(entity)
                    .chain(parents.iter_ancestors(entity))
                    .any(|entity| panels.contains(entity))
            })
        });
        if !over_panel {
            let all = drag.button == PointerButton::Primary;
            let count = amount_of(entry.stack.count, drag.button, all);
            to_server.write(ToServer(ClientMessage::Drop(ItemStack {
                count,
                ..entry.stack.clone()
            })));
        }
    }
    // Only a real drag: a click that moved a pixel as it was let go is
    // still a click (and picking may not have sent a drop onto the slot).
    if let Source::Hotbar(slot) = current.source
        && drag.button == PointerButton::Primary
        && let Ok(mut hotbar) = players.single_mut()
    {
        hotbar.assign(slot, None);
    }
}

/// A hotbar key over an entry puts its item in that hotbar slot, and uses
/// the key up so the hotbar doesn't also pick that slot.
fn bind_with_keys(
    mut input: ParamSet<(
        Actions,
        ResMut<ButtonInput<KeyCode>>,
        Option<ResMut<ButtonInput<MouseButton>>>,
        Option<ResMut<TypedKeys>>,
    )>,
    entries: Query<(&ListEntry, &Hovered)>,
    mut players: Query<&mut Hotbar, With<LocalPlayer>>,
) {
    let actions = input.p0();
    let Some(slot) = Action::HOTBAR
        .iter()
        .position(|&action| actions.just_pressed(action))
    else {
        return;
    };
    let binding = actions.binding(Action::HOTBAR[slot]);
    let Some(entry) = entries
        .iter()
        .find(|(_, hovered)| hovered.get())
        .map(|(entry, _)| entry)
    else {
        return;
    };
    if let Ok(mut hotbar) = players.single_mut() {
        match binding {
            Binding::Mouse(button) => {
                if let Some(mut mouse) = input.p2() {
                    mouse.clear_just_pressed(button);
                }
            }
            Binding::Typed(character) => {
                if let Some(mut typed) = input.p3() {
                    typed.use_up(character);
                }
            }
            Binding::Key(_) => {
                for key in binding.keys() {
                    input.p1().clear_just_pressed(key);
                }
            }
        }
        hotbar.bind(slot, &entry.stack);
    }
}

/// The icon of what's being dragged, under the pointer.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct DragIcon;

fn spawn_drag_icon(mut commands: Commands, theme: Res<UiTheme>) {
    commands.spawn((
        Name::new("Dragged item"),
        DragIcon,
        Node {
            position_type: PositionType::Absolute,
            width: px(theme.icon_size),
            height: px(theme.icon_size),
            ..default()
        },
        ItemIcon(None),
        // Above the screens, below the tooltip.
        GlobalZIndex(i32::MAX - 1),
        Pickable::IGNORE,
        Visibility::Hidden,
    ));
}

fn show_drag_icon(
    pointer: UiPointer,
    theme: Res<UiTheme>,
    dragging: Res<Dragging>,
    players: Query<&Hotbar, With<LocalPlayer>>,
    mut icons: Query<(&mut Node, &mut ItemIcon, &mut Visibility), With<DragIcon>>,
) {
    let item: Option<ItemState> = match dragging.0.as_ref().map(|drag| &drag.source) {
        Some(Source::Entry(entry)) => Some(entry.stack.item),
        Some(Source::Hotbar(slot)) => players.single().ok().and_then(|hotbar| hotbar.0[*slot]),
        Some(Source::Machine(_, _, stack)) => Some(stack.item),
        None => None,
    };
    for (mut node, mut icon, mut visibility) in &mut icons {
        let (Some(item), Some(at)) = (item, pointer.position()) else {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        };
        visibility.set_if_neq(Visibility::Inherited);
        icon.set_if_neq(ItemIcon(Some(item)));
        let corner = at - Vec2::splat(theme.icon_size / 2.0);
        let (left, top) = (px(corner.x), px(corner.y));
        if node.left != left || node.top != top {
            node.left = left;
            node.top = top;
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::{input::keyboard::KeyboardInput, picking::hover::Hovered};
    use defaria_core::content::dirt_item;

    use super::*;
    use crate::{
        hotbar_ui::select_with_keys, input::actions::ActionsPlugin, settings::PlayerSettings,
    };

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<PlayerSettings>()
            .add_message::<KeyboardInput>()
            .add_plugins(ActionsPlugin)
            .add_systems(Update, (bind_with_keys, select_with_keys).chain());
        app.world_mut()
            .spawn((LocalPlayer, Hotbar::default(), ActiveSlot(0)));
        app
    }

    fn hotbar(app: &mut App) -> (Hotbar, ActiveSlot) {
        let mut players = app
            .world_mut()
            .query_filtered::<(&Hotbar, &ActiveSlot), With<LocalPlayer>>();
        let (hotbar, active) = players.single(app.world()).unwrap();
        (hotbar.clone(), *active)
    }

    /// A hotbar key over an entry puts its item in that slot and picks
    /// nothing, whatever it's bound to (a digit, a mouse button); away
    /// from any entry, it picks the slot.
    #[test]
    fn hotbar_keys_over_an_entry_bind_it() {
        let mut app = app();
        let entry = app
            .world_mut()
            .spawn((
                ListEntry {
                    source: ListSource::Catalog,
                    stack: ItemStack::new(dirt_item(), 1),
                },
                Hovered(true),
            ))
            .id();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Digit3);
        app.update();
        let (bar, active) = hotbar(&mut app);
        assert_eq!(bar.0[2], Some(dirt_item()));
        assert_eq!(active, ActiveSlot(0));

        app.world_mut()
            .resource_mut::<PlayerSettings>()
            .0
            .bindings
            .set(Action::Hotbar5, Binding::Mouse(MouseButton::Back));
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Back);
        app.update();
        let (bar, active) = hotbar(&mut app);
        assert_eq!(bar.0[4], Some(dirt_item()));
        assert_eq!(active, ActiveSlot(0));

        app.world_mut().entity_mut(entry).insert(Hovered(false));
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release_all();
        keys.clear();
        keys.press(KeyCode::Digit3);
        app.update();
        assert_eq!(hotbar(&mut app).1, ActiveSlot(2));
    }
}
