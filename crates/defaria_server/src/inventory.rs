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
    stack.data.copy.filter(|_| stack.is_loaded())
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

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::{content::fixture, testing::crate_of};

    /// A crate with things in it goes on the slot plain ones ran out of,
    /// or else a free one, apart from them; and one the player takes off
    /// the bar stays off it.
    #[test]
    fn a_loaded_crate_goes_on_the_hotbar_once() {
        let content = fixture();
        let item = |id: &str| content.default_item(id).unwrap();
        let (stone, crates) = (item("fixture:stone"), item("fixture:crate"));
        let loaded = crate_of(content, &[ItemStack::new(stone, 3)]);
        let mut app = App::new();
        app.add_observer(start_tracking)
            .add_systems(Last, fill_hotbar);
        let mut hotbar = Hotbar::default();
        hotbar.0[..2].copy_from_slice(&[Some(stone), Some(crates)]);
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(stone, 5));
        inventory.add(content, ItemStack::new(crates, 1));
        let player = (app.world_mut())
            .spawn((Player::default(), inventory, GameMode::Survival, hotbar))
            .id();
        app.update();
        let change = |app: &mut App, change: &dyn Fn(&mut Inventory, &mut Hotbar)| {
            let mut players = app.world_mut().query::<(&mut Inventory, &mut Hotbar)>();
            let (mut inventory, mut hotbar) = players.get_mut(app.world_mut(), player).unwrap();
            change(&mut inventory, &mut hotbar);
            app.update();
            let (inventory, hotbar) = players.get(app.world(), player).unwrap();
            (0..4)
                .map(|slot| {
                    let held = hotbar.held(ActiveSlot(slot), inventory);
                    held.map(|stack| (stack.item, stack.is_loaded()))
                })
                .collect::<Vec<_>>()
        };
        let (plain, full) = (Some((crates, false)), Some((crates, true)));
        let rock = Some((stone, false));
        // With a plain one still there, it has a slot of its own.
        let slots = change(&mut app, &|inventory, _| {
            inventory.add(content, loaded.clone());
        });
        assert_eq!(slots, [rock, plain, full, None]);
        // Cleared, it isn't put back.
        let slots = change(&mut app, &|_, hotbar| hotbar.assign(2, None));
        assert_eq!(slots, [rock, plain, None, None]);
        // The plain one placed, another taken up goes where it was.
        change(&mut app, &|inventory, _| {
            assert!(inventory.remove(crates, 1));
        });
        let slots = change(&mut app, &|inventory, _| {
            inventory.add(content, loaded.clone());
        });
        assert_eq!(slots, [rock, full, None, None]);
    }
}
