//! Players' inventories on the server: what they're registered as, and
//! giving each player theirs and saving it ([`player`]), and destroying
//! what they trash ([`trash`]). Inventories themselves are
//! `defaria_core::inventory`.

pub mod player;
pub mod trash;

use bevy::{platform::collections::HashSet, prelude::*};

use crate::server::SendSystems;
use defaria_core::{
    content::ItemState, game_mode::GameMode, hotbar::Hotbar, inventory::Inventory, player::Player,
};

pub struct InventoryPlugin;

impl Plugin for InventoryPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Inventory>()
            .register_type::<PreviouslyCarried>()
            .add_plugins((player::PlayerInventoryPlugin, trash::TrashPlugin))
            .add_observer(start_tracking)
            .add_systems(Last, fill_hotbar.before(SendSystems));
    }
}

/// What the player carried at the end of the last frame. Copies, wear
/// and a bucket's contents all share one hotbar slot per item state.
#[derive(Component, Reflect)]
#[reflect(Component)]
struct PreviouslyCarried(HashSet<ItemState>);

/// Start with the kit or save, including items the player chose to
/// leave off the hotbar. Gains later in the join frame still count.
fn start_tracking(
    add: On<Add<Inventory>>,
    players: Query<&Inventory, With<Player>>,
    mut commands: Commands,
) {
    if let Ok(inventory) = players.get(add.entity) {
        commands.entity(add.entity).insert(PreviouslyCarried(
            inventory.entries().iter().map(|stack| stack.item).collect(),
        ));
    }
}

/// After mining, pickups, crafting and other gains, walk the inventory
/// in arrival order, before the server sends the player their state. The
/// slots then name the copies of unique items they hold
/// ([`Hotbar::follow`]).
fn fill_hotbar(
    mut players: Query<
        (&Inventory, &GameMode, &mut PreviouslyCarried, &mut Hotbar),
        Or<(Changed<Inventory>, Changed<Hotbar>)>,
    >,
) {
    for (inventory, mode, mut carried, mut hotbar) in &mut players {
        if !mode.is_creative() {
            for stack in inventory.entries() {
                let Some(slot) = hotbar.0.iter().position(Option::is_none) else {
                    break;
                };
                // A slot can't say which of the items no mod defines it names.
                if stack.item != ItemState::MISSING
                    && !carried.0.contains(&stack.item)
                    && !hotbar.0.contains(&Some(stack.item))
                {
                    hotbar.0[slot] = Some(stack.item);
                }
            }
        }
        // Even gains in creative or with a full bar aren't new later.
        carried.0.clear();
        carried
            .0
            .extend(inventory.entries().iter().map(|stack| stack.item));
        let mut followed = hotbar.clone();
        followed.follow(inventory);
        hotbar.set_if_neq(followed);
    }
}
