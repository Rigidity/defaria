//! The drop key (Q unless rebound) throws one of the item in hand out in
//! front of the local player, and with Ctrl the whole stack of it (see `dropped_item` on the server).

use bevy::prelude::*;

use crate::{
    input::actions::Actions,
    net::ToServer,
    ui::{playing, typing},
};
use defaria_core::{
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    inventory::{Inventory, ItemStack},
    net::ClientMessage,
    player::LocalPlayer,
    settings::Action,
};

pub struct DropInputPlugin;

impl Plugin for DropInputPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, drop_held.run_if(playing).run_if(not(typing)));
    }
}

/// What dropping from the hand throws: one of the held item (all of it
/// with `all`), of the stack of it in hand ([`Hotbar::held`]); in creative one
/// of it, or a stack's worth, from nowhere if they have none. Nothing in
/// hand, or none of it in survival, throws nothing.
pub fn held_drop(
    hotbar: &Hotbar,
    active: ActiveSlot,
    inventory: Option<&Inventory>,
    mode: GameMode,
    all: bool,
) -> Option<ItemStack> {
    let item = hotbar.0.get(active.0).copied().flatten()?;
    // The copy in hand: of several (worn tools), the one the hotbar shows.
    let had = inventory.and_then(|inventory| hotbar.held(active, inventory).cloned());
    match had {
        Some(stack) => Some(ItemStack {
            count: if all { stack.count } else { 1 },
            ..stack
        }),
        None if mode == GameMode::Creative => Some(ItemStack::new(item, if all { 64 } else { 1 })),
        None => None,
    }
}

fn drop_held(
    actions: Actions,
    keys: Res<ButtonInput<KeyCode>>,
    players: Query<
        (&Hotbar, &ActiveSlot, Option<&Inventory>, Option<&GameMode>),
        With<LocalPlayer>,
    >,
    mut to_server: MessageWriter<ToServer>,
) {
    if !actions.just_pressed(Action::Drop) {
        return;
    }
    let all = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    for (hotbar, active, inventory, mode) in &players {
        let mode = mode.copied().unwrap_or_default();
        if let Some(stack) = held_drop(hotbar, *active, inventory, mode, all) {
            to_server.write(ToServer(ClientMessage::Drop(stack)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::fixture;

    /// One, or the stack with Ctrl, of what's in hand; creative throws
    /// from nowhere, survival only what it has.
    #[test]
    fn the_hand_throws_what_it_holds() {
        let content = fixture();
        let lamp = content.default_item("fixture:lamp").unwrap();
        let mut hotbar = Hotbar::default();
        hotbar.assign(0, Some(lamp));
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(lamp, 5));
        let held = |inventory: Option<&Inventory>, mode, all, slot| {
            held_drop(&hotbar, ActiveSlot(slot), inventory, mode, all)
        };
        let survival = GameMode::Survival;
        assert_eq!(
            held(Some(&inventory), survival, false, 0),
            Some(ItemStack::new(lamp, 1))
        );
        assert_eq!(
            held(Some(&inventory), survival, true, 0),
            Some(ItemStack::new(lamp, 5))
        );
        assert_eq!(
            held(Some(&inventory), survival, false, 1),
            None,
            "empty hand"
        );
        let empty = Inventory::new();
        assert_eq!(held(Some(&empty), survival, false, 0), None);
        assert_eq!(
            held(Some(&empty), GameMode::Creative, false, 0),
            Some(ItemStack::new(lamp, 1))
        );
    }

    /// Of several copies (tools worn differently), the one in hand: the
    /// latest, whose wear the hotbar shows.
    #[test]
    fn the_copy_in_hand_is_thrown() {
        let content = fixture();
        let pickaxe = content.default_item("fixture:pickaxe").unwrap();
        let mut hotbar = Hotbar::default();
        hotbar.assign(0, Some(pickaxe));
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::one(pickaxe));
        let mut worn = ItemStack::one(pickaxe);
        worn.data.wear = 7;
        inventory.add(content, worn);
        let thrown = held_drop(
            &hotbar,
            ActiveSlot(0),
            Some(&inventory),
            GameMode::Survival,
            false,
        );
        assert_eq!(thrown.map(|stack| stack.data.wear), Some(7));
    }
}
