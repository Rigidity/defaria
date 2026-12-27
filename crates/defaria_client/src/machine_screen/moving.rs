//! Moving items with a machine's screen's buttons: a Take button under
//! each slot group things are taken out of (a recipe machine's outputs, or
//! a crate's slots). And what the machine won't take: those of the
//! player's items are dim, saying why if it isn't plain, and the picked
//! one's Put buttons are off.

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
    content::{Content, Machine},
    inventory::ItemStack,
    machine::{SlotGroup, Slots, exchange::input_groups, too_deep},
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
const TAKE_WIDTH: f32 = 98.0;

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

/// Why nothing of a stack goes in a machine, however empty it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// It isn't what the machine works with.
    Kind,
    /// It holds something, and would be used up.
    Loaded,
    /// Its containers would go deeper than this many, the machine's own
    /// level counted.
    TooDeep(u32),
}

impl Refused {
    /// What its tooltip says, unless it's plain.
    fn why(self) -> Option<String> {
        match self {
            Self::Kind => None,
            Self::Loaded => Some("Won't go in with something in it".into()),
            Self::TooDeep(1) => Some("Won't go in: containers don't go in this".into()),
            Self::TooDeep(most) => Some(format!("Won't go in: containers only go {most} deep")),
        }
    }
}

/// Why a player's click puts `stack` nowhere in `machine`, if it doesn't
/// for what it is.
pub fn refused(content: &Content, machine: &Machine, stack: &ItemStack) -> Option<Refused> {
    let mut why = Refused::Kind;
    for group in input_groups(machine) {
        let Some(spec) = machine.slots.get(group) else {
            continue;
        };
        if !content.slot_group_takes(machine, group, stack.item) {
            continue;
        }
        why = if stack.is_loaded() && !spec.loaded {
            Refused::Loaded
        } else if too_deep(content, stack, spec.nesting) {
            Refused::TooDeep(spec.nesting + 1)
        } else {
            return None;
        };
    }
    Some(why)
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
            let refused = refused(&content, machine, &entry.stack);
            let (faded, note) = (refused.is_some(), refused.and_then(Refused::why));
            if slot.faded != faded || slot.note != note {
                (slot.faded, slot.note) = (faded, note);
            }
        }
    }
    let refused =
        (picked.0.as_ref()).is_some_and(|stack| refused(&content, machine, stack).is_some());
    for (entity, button, disabled) in &buttons {
        if button.does == ItemUse::Put {
            disable(&mut commands, entity, refused, disabled);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, sync::Arc};

    use super::*;
    use defaria_core::{
        block_entity::{BlockEntityPart, SavedPart},
        content::fixture,
        inventory::packed::Packed,
    };

    /// A crate with `inside` in it, or an empty one for none.
    fn crate_of(inside: Option<ItemStack>) -> ItemStack {
        let content = fixture();
        let mut stack = ItemStack::one(content.default_item("fixture:crate").unwrap());
        if inside.is_some() {
            let state = content.default_state("fixture:crate").unwrap();
            let mut slots = Slots::new(state, content).unwrap();
            slots.0[0].slots[0] = inside;
            let part = SavedPart {
                version: Slots::VERSION,
                value: slots.save(content),
            };
            let parts = BTreeMap::from([(Slots::KEY.to_owned(), part)]);
            stack.data.packed = Some(Arc::new(Packed::new(content, state, parts)));
        }
        stack
    }

    /// A furnace takes what it smelts, and a crate anything, but crates
    /// already three deep.
    #[test]
    fn machines_take_what_they_use() {
        let content = fixture();
        let machine = |id| content.machine(content.default_state(id).unwrap()).unwrap();
        let pickaxe = ItemStack::one(content.default_item("fixture:pickaxe").unwrap());
        let furnace = machine("fixture:electric_furnace");
        let soil = content.item("fixture:soil").unwrap();
        let sand = ItemStack::one(soil.state(&[("soil", "fixture:sand")]).unwrap());
        assert_eq!(refused(content, furnace, &sand), None);
        assert_eq!(refused(content, furnace, &pickaxe), Some(Refused::Kind));
        let chest = machine("fixture:crate");
        assert_eq!(refused(content, chest, &pickaxe), None);

        let two = crate_of(Some(crate_of(None)));
        let three = crate_of(Some(two.clone()));
        assert_eq!(refused(content, chest, &two), None);
        let too_deep = refused(content, chest, &three).unwrap();
        assert_eq!(too_deep, Refused::TooDeep(3));
        let why = too_deep.why().unwrap();
        assert!(why.contains("only go 3 deep"), "{why}");
        // What the server goes by says the same.
        let state = content.default_state("fixture:crate").unwrap();
        let slots = Slots::new(state, content).unwrap();
        for stack in [&two, &three, &pickaxe] {
            let fits = slots.0[0].room_for(content, stack) > 0;
            assert_eq!(fits, refused(content, chest, stack).is_none());
        }
    }
}
