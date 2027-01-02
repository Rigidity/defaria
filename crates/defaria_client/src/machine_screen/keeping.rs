//! What tubes bring a slot group that's storage (a crate's), under its
//! slots: a switch that keeps it to the kinds in it now, and how many of
//! each kind to stop at. A row of crates told so sorts what comes along a
//! line, and a factory stops making what there's enough of. Putting things
//! in by hand is always up to the player.

use bevy::{
    prelude::*,
    ui::{Checked, InteractionDisabled},
    ui_widgets::{Activate, ValueChange},
};

use super::{MachineScreen, moving::disable};
use crate::{
    net::ToServer,
    ui::{ItemIcon, Tooltip, UiTheme, button, button_node, format_count, set_toggle, toggle},
};
use defaria_core::{
    content::{Content, ItemState},
    machine::{Keep, Order, Orders, Slots},
    net::ClientMessage,
};

pub struct KeepingPlugin;

impl Plugin for KeepingPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<OnlyToggle>()
            .register_type::<MostButton>()
            .add_observer(keep_to_whats_there)
            .add_observer(change_most)
            .add_systems(
                Update,
                (show_keeping, show_kept).after(super::show_machine_contents),
            );
    }
}

/// How many of each kind storage can be told to stop at.
const STEPS: [u32; 10] = [1, 5, 10, 25, 50, 100, 250, 500, 1000, 2500];
/// How wide the number between its buttons is, and each button.
const NUMBER_WIDTH: f32 = 72.0;
const BUTTON_WIDTH: f32 = 32.0;

/// Keeps slot group `.0` to the kinds in it.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
#[require(Tooltip)]
pub struct OnlyToggle(pub usize);

/// A step up or down in how many of each kind slot group `group` gets.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
#[require(Tooltip)]
pub struct MostButton {
    pub group: usize,
    pub up: bool,
}

/// How many of each that is.
#[derive(Component, Debug, Clone, Copy)]
struct MostText(usize);

/// The kinds slot group `group` is kept to, as last shown.
#[derive(Component, Debug, Clone)]
struct Kept {
    group: usize,
    kinds: Option<Vec<ItemState>>,
}

/// How many of them are shown, and how big.
const MOST_KEPT: usize = 5;
const KEPT_SIZE: f32 = 20.0;

/// The lines of controls for slot group `group`.
pub fn keep_controls(section: &mut ChildSpawnerCommands, theme: &UiTheme, group: usize) {
    let words = |text: &str| {
        (
            Text::new(text),
            theme.text_font(),
            TextColor(theme.text_dim),
            TextLayout::no_wrap(),
        )
    };
    let line = Node {
        width: percent(100),
        align_items: AlignItems::Center,
        column_gap: px(8),
        margin: UiRect::top(px(4)),
        ..default()
    };
    let step = |up: bool| {
        (
            MostButton { group, up },
            button(theme, if up { "+" } else { "-" }),
        )
    };
    let narrow = Node {
        width: px(BUTTON_WIDTH),
        padding: UiRect::ZERO,
        ..button_node(theme)
    };
    section.spawn(line.clone()).with_children(|line| {
        line.spawn((
            Name::new("Only these kinds"),
            OnlyToggle(group),
            toggle(theme),
        ));
        line.spawn(words("Only these kinds"));
        line.spawn((
            Kept { group, kinds: None },
            Node {
                align_items: AlignItems::Center,
                column_gap: px(4),
                ..default()
            },
        ));
    });
    section.spawn(line).with_children(|line| {
        line.spawn(words("Up to"));
        line.spawn(step(false)).insert(narrow.clone());
        line.spawn(Node {
            width: px(NUMBER_WIDTH),
            justify_content: JustifyContent::Center,
            ..default()
        })
        .with_child((
            MostText(group),
            Text::default(),
            theme.text_font(),
            TextColor(theme.text),
            TextLayout::no_wrap(),
        ));
        line.spawn(step(true)).insert(narrow);
        line.spawn(words("of each"));
    });
}

/// Shows the kinds storage is kept to, which may not be in it now.
fn show_kept(
    mut commands: Commands,
    theme: Res<UiTheme>,
    content: Res<Content>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&Orders>,
    mut kept: Query<(Entity, &mut Kept)>,
) {
    let Some(screen) = screen else { return };
    let (orders, machine) = (
        machines.get(screen.machine).ok(),
        content.machine(screen.state),
    );
    for (entity, mut kept) in &mut kept {
        let only = (orders
            .zip(machine)
            .and_then(|(orders, machine)| orders.kept(machine, kept.group)))
        .and_then(|keep| keep.only.clone());
        if kept.kinds == only {
            continue;
        }
        kept.kinds.clone_from(&only);
        let kinds = only.unwrap_or_default();
        commands
            .entity(entity)
            .despawn_children()
            .with_children(|row| {
                for &kind in kinds.iter().take(MOST_KEPT) {
                    let size = Node {
                        width: px(KEPT_SIZE),
                        height: px(KEPT_SIZE),
                        ..default()
                    };
                    row.spawn((ItemIcon(Some(kind)), size));
                }
                if kinds.len() > MOST_KEPT {
                    row.spawn((
                        Text::new(format!("+{}", kinds.len() - MOST_KEPT)),
                        theme.text_font(),
                        TextColor(theme.text_dim),
                    ));
                }
            });
    }
}

/// The next number up or down from `most`, where past the last is any.
fn stepped(most: Option<u32>, up: bool) -> Option<u32> {
    match (most, up) {
        (None, true) => None,
        (None, false) => STEPS.last().copied(),
        (Some(most), true) => STEPS.into_iter().find(|&step| step > most),
        (Some(most), false) => {
            (STEPS.into_iter().rev().find(|&step| step < most)).or(Some(STEPS[0]))
        }
    }
}

fn show_keeping(
    mut commands: Commands,
    content: Res<Content>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<(Option<&Orders>, Option<&Slots>)>,
    mut toggles: Query<(Entity, &OnlyToggle, Has<Checked>, &mut Tooltip), Without<MostButton>>,
    mut buttons: Query<(Entity, &MostButton, Has<InteractionDisabled>, &mut Tooltip)>,
    mut numbers: Query<(&MostText, &mut Text)>,
) {
    let Some(screen) = screen else { return };
    let Ok((orders, slots)) = machines.get(screen.machine) else {
        return;
    };
    let told = orders.zip(content.machine(screen.state));
    let keep = |group: usize| -> Keep {
        (told
            .and_then(|(orders, machine)| orders.kept(machine, group))
            .cloned())
        .unwrap_or_default()
    };
    for (toggle, &OnlyToggle(group), on, mut tooltip) in &mut toggles {
        let keep = keep(group);
        set_toggle(&mut commands, toggle, keep.only.is_some(), on);
        let empty = (slots.and_then(|slots| slots.0.get(group))).is_none_or(|g| g.total() == 0);
        let text = match &keep.only {
            Some(only) => {
                let names: Vec<&str> = only
                    .iter()
                    .filter_map(|&item| content.item_name(item))
                    .collect();
                format!("Tubes bring only:\n{}", names.join("\n"))
            }
            None if empty => "Put in what it should keep first".to_owned(),
            None => "Have tubes bring only the kinds that are in it now".to_owned(),
        };
        tooltip.set_if_neq(Tooltip(text));
    }
    for (button, &MostButton { group, up }, disabled, mut tooltip) in &mut buttons {
        let most = keep(group).most;
        let off = stepped(most, up) == most;
        disable(&mut commands, button, off, disabled);
        tooltip.set_if_neq(Tooltip("How many of each kind tubes stop at".to_owned()));
    }
    for (&MostText(group), mut text) in &mut numbers {
        let says = keep(group)
            .most
            .map_or("any".to_owned(), |most| format_count(most.into()));
        text.set_if_neq(Text(says));
    }
}

fn keep_to_whats_there(
    change: On<ValueChange<bool>>,
    toggles: Query<&OnlyToggle>,
    mut to_server: MessageWriter<ToServer>,
    screen: Option<Single<&MachineScreen>>,
) {
    if let (Ok(&OnlyToggle(group)), Some(screen)) = (toggles.get(change.source), screen) {
        let order = Order::Only {
            group,
            kinds_in_it: change.value,
        };
        to_server.write(ToServer(ClientMessage::Order {
            pos: screen.pos,
            order,
        }));
    }
}

fn change_most(
    pressed: On<Activate>,
    content: Res<Content>,
    buttons: Query<&MostButton>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&Orders>,
    mut to_server: MessageWriter<ToServer>,
) {
    let (Ok(&MostButton { group, up }), Some(screen)) = (buttons.get(pressed.entity), screen)
    else {
        return;
    };
    let told = (machines.get(screen.machine).ok()).zip(content.machine(screen.state));
    let keep = told.and_then(|(orders, machine)| orders.kept(machine, group));
    let most = stepped(keep.and_then(|keep| keep.most), up);
    to_server.write(ToServer(ClientMessage::Order {
        pos: screen.pos,
        order: Order::Most { group, most },
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_numbers_go_up_to_any_and_back_down_to_one() {
        let mut most = None;
        for step in STEPS.into_iter().rev() {
            most = stepped(most, false);
            assert_eq!(most, Some(step));
        }
        assert_eq!(stepped(most, false), most);
        for step in &STEPS[1..] {
            most = stepped(most, true);
            assert_eq!(most, Some(*step));
        }
        assert_eq!(stepped(most, true), None);
        assert_eq!(stepped(None, true), None);
    }
}
