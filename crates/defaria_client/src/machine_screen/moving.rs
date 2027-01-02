//! Moving items with a machine's screen's buttons: a Take button under
//! each slot group things are taken out of (a recipe machine's outputs, or
//! a crate's slots). And what the machine won't take: those of the
//! player's items are dim, saying why if it isn't plain, and the picked
//! one's Put buttons are off.

use bevy::{prelude::*, ui::InteractionDisabled, ui_widgets::Activate};

use super::{MachineScreen, SendsToMachine};
use crate::{
    inventory_screen::{
        carried::{PickedItem, PutButton},
        list::{ListEntry, ListSystems},
    },
    net::ToServer,
    ui::{ItemSlot, Prominent, Tooltip, UiTheme, button, button_node},
};
use defaria_core::{
    content::{Content, Machine},
    inventory::{Inventory, ItemStack},
    machine::{Orders, Slots, exchange::input_groups, most_by_weight, too_deep},
    net::{ClientMessage, Transfer},
    player::LocalPlayer,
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
#[require(Tooltip)]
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

/// Says how many there are to take, and turns off the button with none, or
/// none the player can carry, which its tooltip says.
fn show_take(
    mut commands: Commands,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&Slots>,
    content: Res<Content>,
    player: Option<Single<&Inventory, With<LocalPlayer>>>,
    mut buttons: Query<(
        Entity,
        &TakeButton,
        &Children,
        &mut Tooltip,
        Has<InteractionDisabled>,
    )>,
    mut labels: Query<&mut Text>,
) {
    let Some(slots) = screen.and_then(|screen| machines.get(screen.machine).ok()) else {
        return;
    };
    let spare = player.and_then(|inventory| inventory.spare_weight(&content));
    let fits = |stack: &ItemStack| Inventory::room_in(spare, stack.weight_each(&content)) > 0;
    for (entity, button, children, mut tooltip, disabled) in &mut buttons {
        let Some(group) = slots.0.get(button.0) else {
            continue;
        };
        let count = group.total();
        let text = match count {
            _ if group.slots.len() > 1 || group.max_weight.is_some() => "Take all".to_owned(),
            0 => "Take".to_owned(),
            count => format!("Take {count}"),
        };
        for &child in children {
            if let Ok(mut label) = labels.get_mut(child) {
                label.set_if_neq(Text(text.clone()));
            }
        }
        let none = !group.slots.iter().flatten().any(fits);
        let why = match none && count > 0 {
            true => "You can't carry any of it",
            false => "",
        };
        tooltip.set_if_neq(Tooltip(why.to_owned()));
        disable(&mut commands, entity, none, disabled);
    }
}

/// Turns a button off or on, if it isn't already (`disabled`).
pub(super) fn disable(commands: &mut Commands, button: Entity, off: bool, disabled: bool) {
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
    mut to_server: MessageWriter<ToServer>,
) {
    if let (Ok(&TakeButton(group)), true) = (buttons.get(pressed.entity), screen.is_some()) {
        let take = Transfer::AllOutOfMachine { group };
        to_server.write(ToServer(ClientMessage::Transfer(take)));
    }
}

/// Why nothing of a stack goes in a machine, however empty it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// It isn't what the machine works with.
    Kind,
    /// It holds something, and would be used up.
    Loaded,
    /// It's worn or charged, and what's made of it wouldn't be.
    Used,
    /// Its containers would go deeper than this many, the machine's own
    /// level counted.
    TooDeep(u32),
    /// One of it weighs more than this, all that the machine holds.
    TooHeavy(u32),
}

impl Refused {
    /// What its tooltip says, unless it's plain.
    fn why(self) -> Option<String> {
        match self {
            Self::Kind => None,
            Self::Loaded => Some("Won't go in with something in it".into()),
            Self::Used => Some("Won't go in: only an unused one does".into()),
            Self::TooDeep(1) => Some("Won't go in: containers don't go in this".into()),
            Self::TooDeep(most) => Some(format!("Won't go in: containers only go {most} deep")),
            Self::TooHeavy(most) => Some(format!(
                "Won't go in: this holds no more than {most} in weight"
            )),
        }
    }
}

/// Why a player's click puts `stack` nowhere in `machine`, if it doesn't
/// for what it is.
pub fn refused(
    content: &Content,
    machine: &Machine,
    orders: Option<&Orders>,
    stack: &ItemStack,
) -> Option<Refused> {
    let mut why = Refused::Kind;
    for group in input_groups(machine) {
        let Some(spec) = machine.slots.get(group) else {
            continue;
        };
        if !content.group_takes(machine, group, stack.item, orders) {
            continue;
        }
        why = if stack.is_loaded() && !spec.loaded {
            Refused::Loaded
        } else if spec.plain && !stack.is_plain() {
            // A full bucket, or a worn tool.
            match stack.data.fluid {
                Some(_) => Refused::Loaded,
                None => Refused::Used,
            }
        } else if too_deep(content, stack, spec.nesting) {
            Refused::TooDeep(spec.nesting + 1)
        } else {
            // One too heavy for all it holds; or nothing's wrong.
            let too_little = |&max: &u32| most_by_weight(content, stack, max) == 0;
            Refused::TooHeavy(spec.max_weight.filter(too_little)?)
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
    machines: Query<&Orders>,
    picked: Res<PickedItem>,
    lists: Query<&Children, With<SendsToMachine>>,
    mut entries: Query<(&ListEntry, &mut ItemSlot)>,
    buttons: Query<(Entity, Has<InteractionDisabled>), With<PutButton>>,
) {
    let Some(screen) = screen else {
        return;
    };
    let Some(machine) = content.machine(screen.state) else {
        return;
    };
    let orders = machines.get(screen.machine).ok();
    for &child in lists.iter().flatten() {
        if let Ok((entry, mut slot)) = entries.get_mut(child) {
            let refused = refused(&content, machine, orders, &entry.stack);
            let (faded, note) = (refused.is_some(), refused.and_then(Refused::why));
            if slot.faded != faded || slot.note != note {
                (slot.faded, slot.note) = (faded, note);
            }
        }
    }
    let refused = (picked.0.as_ref())
        .is_some_and(|stack| refused(&content, machine, orders, stack).is_some());
    for (entity, disabled) in &buttons {
        disable(&mut commands, entity, refused, disabled);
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
        assert_eq!(refused(content, furnace, None, &sand), None);
        assert_eq!(
            refused(content, furnace, None, &pickaxe),
            Some(Refused::Kind)
        );
        let chest = machine("fixture:crate");
        assert_eq!(refused(content, chest, None, &pickaxe), None);

        let two = crate_of(Some(crate_of(None)));
        let three = crate_of(Some(two.clone()));
        assert_eq!(refused(content, chest, None, &two), None);
        let too_deep = refused(content, chest, None, &three).unwrap();
        assert_eq!(too_deep, Refused::TooDeep(3));
        let why = too_deep.why().unwrap();
        assert!(why.contains("only go 3 deep"), "{why}");
        // What the server goes by says the same.
        let state = content.default_state("fixture:crate").unwrap();
        let slots = Slots::new(state, content).unwrap();
        for stack in [&two, &three, &pickaxe] {
            let fits = slots.0[0].room_for(content, stack) > 0;
            assert_eq!(fits, refused(content, chest, None, stack).is_none());
        }
    }

    /// What's been used doesn't go where it would be used up, and says why;
    /// it goes in a crate like anything else.
    #[test]
    fn used_things_arent_used_up() {
        use defaria_core::inventory::model::ItemData;
        let content = fixture();
        let machine = |id| content.machine(content.default_state(id).unwrap()).unwrap();
        let (assembler, chest) = (machine("fixture:assembler"), machine("fixture:crate"));
        let plain = ItemStack::one(content.default_item("fixture:planks").unwrap());
        let (mut worn, mut full) = (plain.clone(), plain.clone());
        worn.data.wear = 1;
        full.data = ItemData::holding("fixture:water", 1000);
        for (stack, why) in [
            (&plain, None),
            (&worn, Some(Refused::Used)),
            (&full, Some(Refused::Loaded)),
        ] {
            assert_eq!(refused(content, assembler, None, stack), why);
            assert_eq!(refused(content, chest, None, stack), None);
        }
        let why = Refused::Used.why().unwrap();
        assert!(why.contains("unused"), "{why}");
    }

    /// One limited by weight takes anything up to all of it, and says so of
    /// what's heavier, as the server goes by.
    #[test]
    fn whats_too_heavy_for_a_bin_is_refused() {
        let content = defaria_core::testing::test_content(&[
            (
                "items/anvil.json5",
                r#"{ name: "Anvil", texture: "fixture:glass", weight: 900 }"#,
            ),
            (
                "items/girder.json5",
                r#"{ name: "Girder", texture: "fixture:glass", weight: 901 }"#,
            ),
        ]);
        let state = content.default_state("fixture:bin").unwrap();
        let bin = content.machine(state).unwrap();
        let slots = Slots::new(state, &content).unwrap();
        let one = |id: &str| ItemStack::one(content.default_item(id).unwrap());
        for (id, why) in [
            ("fixture:stone", None),
            ("fixture:pickaxe", None),
            ("test:anvil", None),
            ("test:girder", Some(Refused::TooHeavy(900))),
        ] {
            assert_eq!(refused(&content, bin, None, &one(id)), why, "{id}");
            let fits = slots.0[0].room_for(&content, &one(id)) > 0;
            assert_eq!(fits, why.is_none(), "{id}");
        }
    }

    /// Take is off with nothing to take, or nothing the player can carry,
    /// which it says.
    #[test]
    fn take_is_off_when_none_can_be_taken() {
        let content = fixture();
        let state = content.default_state("fixture:crate").unwrap();
        let stone = ItemStack::new(content.default_item("fixture:stone").unwrap(), 3);
        let each = stone.weight_each(content);
        let mut full = Slots::new(state, content).unwrap();
        full.0[0].slots[1] = Some(stone);
        let mut app = App::new();
        app.insert_resource(content.clone())
            .add_systems(Update, show_take);
        let button = app.world_mut().spawn(TakeButton(0)).id();
        app.world_mut().spawn((Text::default(), ChildOf(button)));
        for (held, room, off) in [
            (full.clone(), each * 0.5, true),
            (full, each * 1.5, false),
            (Slots::new(state, content).unwrap(), each * 1.5, true),
        ] {
            let machine = app.world_mut().spawn(held).id();
            let pos = IVec3::ZERO;
            let screen = MachineScreen {
                pos,
                state,
                machine,
            };
            let screen = app.world_mut().spawn(screen).id();
            let inventory = Inventory::new().with_max_weight(room);
            let player = app.world_mut().spawn((inventory, LocalPlayer)).id();
            app.update();
            let is_off = app.world().get::<InteractionDisabled>(button).is_some();
            assert_eq!(is_off, off, "{room}");
            let says = !app.world().get::<Tooltip>(button).unwrap().0.is_empty();
            assert_eq!(says, room < each, "{room}");
            let label = app.world().get::<Children>(button).unwrap()[0];
            assert_eq!(app.world().get::<Text>(label).unwrap().0, "Take all");
            for entity in [machine, screen, player] {
                app.world_mut().despawn(entity);
            }
        }
    }
}
