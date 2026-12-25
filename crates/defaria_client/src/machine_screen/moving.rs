//! Moving items with a machine's screen's buttons: a Take button under
//! each slot group things are taken out of (a recipe machine's outputs, or
//! a crate's slots). And what the machine won't take: those of the
//! player's items are dim, and the picked one's Put buttons are off.

use bevy::{prelude::*, ui::InteractionDisabled, ui_widgets::Activate};

use super::{MachineScreen, SendsToMachine};
use crate::{
    inventory_screen::{
        carried::{ItemButton, ItemUse, PickedItem},
        list::{ListEntry, ListSystems},
    },
    net::ToServer,
    ui::{ItemSlot, Prominent, UiTheme, button, button_node},
};
use defaria_core::{
    content::{Content, ItemState, Machine},
    machine::{SlotGroup, Slots, exchange::input_groups},
    net::{ClientMessage, Transfer},
};

pub struct MovingPlugin;

impl Plugin for MovingPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<TakeButton>()
            .add_observer(take)
            .add_systems(
                Update,
                (show_take, dim_refused)
                    .after(super::show_machine_contents)
                    .after(ListSystems),
            );
    }
}

/// How wide a Take button is, so it doesn't change with what it says.
const TAKE_WIDTH: f32 = 80.0;

/// A button that takes everything out of a slot group, an index into
/// [`Slots`].
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct TakeButton(pub usize);

/// The button for slot group `group`. `made` for what the machine made,
/// which is what its menu's opened for.
pub fn take_button(section: &mut ChildSpawnerCommands, theme: &UiTheme, group: usize, made: bool) {
    let mut button = section.spawn((TakeButton(group), button(theme, "Take")));
    button.insert(Node {
        width: px(TAKE_WIDTH),
        margin: UiRect::top(px(4)),
        ..button_node(theme)
    });
    if made {
        button.insert(Prominent);
    }
}

fn in_group(group: &SlotGroup) -> u32 {
    group.slots.iter().flatten().map(|stack| stack.count).sum()
}

/// Says how many there are to take, and turns off the button with none.
fn show_take(
    mut commands: Commands,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&Slots>,
    buttons: Query<(Entity, &TakeButton, &Children, Has<InteractionDisabled>)>,
    mut labels: Query<&mut Text>,
) {
    let Some(slots) = screen.and_then(|screen| machines.get(screen.machine).ok()) else {
        return;
    };
    for (entity, button, children, disabled) in &buttons {
        let Some(group) = slots.0.get(button.0) else {
            continue;
        };
        let count = in_group(group);
        let text = match count {
            0 => "Take".to_owned(),
            _ if group.slots.len() > 1 => "Take all".to_owned(),
            count => format!("Take {count}"),
        };
        for &child in children {
            if let Ok(mut label) = labels.get_mut(child) {
                label.set_if_neq(Text(text.clone()));
            }
        }
        disable(&mut commands, entity, count == 0, disabled);
    }
}

/// Turns a button off or on, if it isn't already (`disabled`).
fn disable(commands: &mut Commands, button: Entity, off: bool, disabled: bool) {
    match (off, disabled) {
        (true, false) => {
            commands.entity(button).insert(InteractionDisabled);
        }
        (false, true) => {
            commands.entity(button).remove::<InteractionDisabled>();
        }
        _ => {}
    }
}

/// Everything in the group goes to the player, as much as they can carry.
fn take(
    pressed: On<Activate>,
    buttons: Query<&TakeButton>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&Slots>,
    mut to_server: MessageWriter<ToServer>,
) {
    let (Ok(&TakeButton(group)), Some(screen)) = (buttons.get(pressed.entity), screen) else {
        return;
    };
    let Some(slots) = (machines.get(screen.machine).ok()).and_then(|slots| slots.0.get(group))
    else {
        return;
    };
    for (index, stack) in slots.slots.iter().enumerate() {
        if let Some(stack) = stack {
            to_server.write(ToServer(ClientMessage::Transfer(Transfer::OutOfMachine {
                group,
                index,
                stack: stack.clone(),
                bind: None,
            })));
        }
    }
}

/// Whether a player's click puts `item` somewhere in `machine`.
pub fn takes(content: &Content, machine: &Machine, item: ItemState) -> bool {
    (input_groups(machine).into_iter()).any(|group| content.slot_group_takes(machine, group, item))
}

/// Dims the items the machine won't take, and turns off the Put buttons
/// while one's picked.
fn dim_refused(
    mut commands: Commands,
    content: Res<Content>,
    screen: Option<Single<&MachineScreen>>,
    picked: Res<PickedItem>,
    lists: Query<&Children, With<SendsToMachine>>,
    mut entries: Query<(&ListEntry, &mut ItemSlot)>,
    buttons: Query<(Entity, &ItemButton, Has<InteractionDisabled>)>,
) {
    let Some(machine) = screen.and_then(|screen| content.machine(screen.state)) else {
        return;
    };
    for &child in lists.iter().flatten() {
        if let Ok((entry, mut slot)) = entries.get_mut(child) {
            let faded = !takes(&content, machine, entry.stack.item);
            if slot.faded != faded {
                slot.faded = faded;
            }
        }
    }
    let refused = (picked.0.as_ref()).is_some_and(|stack| !takes(&content, machine, stack.item));
    for (entity, button, disabled) in &buttons {
        if button.does == ItemUse::Put {
            disable(&mut commands, entity, refused, disabled);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::fixture;

    /// A furnace takes what it smelts, and a crate anything.
    #[test]
    fn machines_take_what_they_use() {
        let content = fixture();
        let machine = |id| content.machine(content.default_state(id).unwrap()).unwrap();
        let pickaxe = content.default_item("fixture:pickaxe").unwrap();
        let furnace = machine("fixture:electric_furnace");
        let soil = content.item("fixture:soil").unwrap();
        let sand = soil.state(&[("soil", "fixture:sand")]).unwrap();
        assert!(takes(content, furnace, sand));
        assert!(!takes(content, furnace, pickaxe));
        assert!(takes(content, machine("fixture:crate"), pickaxe));
    }
}
