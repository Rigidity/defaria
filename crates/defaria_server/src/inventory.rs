//! Players' inventories on the server: what they're registered as, and
//! giving each player theirs and saving it ([`player`]), and destroying
//! what they trash ([`trash`]). Inventories themselves are
//! `defaria_core::inventory`.

pub mod player;
pub mod trash;

use bevy::{platform::collections::HashSet, prelude::*};

use crate::server::SendSystems;
use defaria_core::{
    content::ItemState,
    game_mode::GameMode,
    hotbar::{ActiveSlot, HOTBAR_SLOTS, Hotbar},
    inventory::{Inventory, ItemStack},
    player::Player,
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
/// and a bucket's contents all share one hotbar slot per item state, but
/// what has something packed in it is a thing of its own, by its number.
#[derive(Component, Reflect, Default)]
#[reflect(Component)]
struct PreviouslyCarried {
    kinds: HashSet<ItemState>,
    loaded: HashSet<u64>,
}

impl PreviouslyCarried {
    fn of(inventory: &Inventory) -> Self {
        let mut carried = Self::default();
        for stack in inventory.entries() {
            match loaded(stack) {
                Some(copy) => carried.loaded.insert(copy),
                None => carried.kinds.insert(stack.item),
            };
        }
        carried
    }
}

/// `stack`'s number, if it has something packed in it.
fn loaded(stack: &ItemStack) -> Option<u64> {
    stack.data.copy.filter(|_| stack.data.packed.is_some())
}

/// Start with the kit or save, including items the player chose to
/// leave off the hotbar. Gains later in the join frame still count.
fn start_tracking(
    add: On<Add<Inventory>>,
    players: Query<&Inventory, With<Player>>,
    mut commands: Commands,
) {
    if let Ok(inventory) = players.get(add.entity) {
        (commands.entity(add.entity)).insert(PreviouslyCarried::of(inventory));
    }
}

/// After mining, pickups, crafting and other gains, walk the inventory
/// in arrival order, before the server sends the player their state. The
/// slots then name the copies of unique items they hold
/// ([`Hotbar::follow`]). A crate taken up with things in it goes on the slot
/// that has its kind with none to hold, as after placing it from there.
fn fill_hotbar(
    mut players: Query<
        (&Inventory, &GameMode, &mut PreviouslyCarried, &mut Hotbar),
        Or<(Changed<Inventory>, Changed<Hotbar>)>,
    >,
) {
    for (inventory, mode, mut carried, mut hotbar) in &mut players {
        if !mode.is_creative() {
            for stack in inventory.entries() {
                if let Some(copy) = loaded(stack) {
                    let spent = (0..HOTBAR_SLOTS).find(|&slot| {
                        hotbar.0[slot] == Some(stack.item)
                            && hotbar.held(ActiveSlot(slot), inventory).is_none()
                    });
                    if let Some(slot) = spent.or_else(|| hotbar.0.iter().position(Option::is_none))
                        && stack.item != ItemState::MISSING
                        && !carried.loaded.contains(&copy)
                        && (0..HOTBAR_SLOTS).all(|slot| hotbar.copy(slot) != Some(copy))
                    {
                        hotbar.bind(slot, stack);
                    }
                    continue;
                }
                let Some(slot) = hotbar.0.iter().position(Option::is_none) else {
                    continue;
                };
                // A slot can't say which of the items no mod defines it names.
                let named = |slot| {
                    let copy = hotbar.copy(slot).and_then(|copy| inventory.copy(copy));
                    hotbar.0[slot] == Some(stack.item) && copy.and_then(loaded).is_none()
                };
                if stack.item != ItemState::MISSING
                    && !carried.kinds.contains(&stack.item)
                    && !(0..HOTBAR_SLOTS).any(named)
                {
                    hotbar.0[slot] = Some(stack.item);
                }
            }
        }
        // Even gains in creative or with a full bar aren't new later.
        *carried = PreviouslyCarried::of(inventory);
        let mut followed = hotbar.clone();
        followed.follow(inventory);
        hotbar.set_if_neq(followed);
    }
}
