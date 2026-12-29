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
pub(crate) struct PreviouslyCarried {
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

    /// `item` isn't something they've come by, so it takes no hotbar slot:
    /// it was part of what they had.
    pub(crate) fn had(&mut self, item: ItemState) {
        self.kinds.insert(item);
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
    for (inventory, mode, mut carried, mut on_bar) in &mut players {
        // First, so a tool that's become another item (given another head)
        // is known to be on the bar.
        let mut hotbar = on_bar.clone();
        hotbar.follow(inventory);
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
        hotbar.follow(inventory);
        on_bar.set_if_neq(hotbar);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::{content::fixture, testing::crate_of};

    /// A tool whose item changes, as with another head, stays on its slot
    /// and takes no other.
    #[test]
    fn a_changed_tool_keeps_to_its_slot() {
        let content = fixture();
        let saw = content.item("fixture:chainsaw").unwrap();
        let [iron, copper] = ["fixture:iron", "fixture:copper"]
            .map(|metal| saw.state(&[("chain", metal), ("body", metal)]).unwrap());
        let mut app = App::new();
        app.add_observer(start_tracking)
            .add_systems(Last, fill_hotbar);
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::one(iron));
        let copy = inventory.entries()[0].data.copy;
        let mut hotbar = Hotbar::default();
        hotbar.bind(3, &inventory.entries()[0]);
        let player = (app.world_mut())
            .spawn((Player::default(), inventory, GameMode::Survival, hotbar))
            .id();
        app.update();
        let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
        inventory.copy_mut(copy.unwrap()).unwrap().item = copper;
        app.update();
        let hotbar = app.world().get::<Hotbar>(player).unwrap();
        let mut only = [None; HOTBAR_SLOTS];
        only[3] = Some(copper);
        assert_eq!((hotbar.0, hotbar.copy(3)), (only, copy));
    }

    /// Changing the parts of a tool that's off the hotbar leaves it off, with
    /// what came off; one put together goes on it.
    #[test]
    fn only_a_new_tool_goes_on_the_hotbar() {
        use crate::{server::Connection, tool_parts::ToolPartsPlugin};
        use defaria_core::{net::ClientMessage, tool_parts::PartsChange};
        let content = fixture();
        let item =
            |id: &str, values: &[(&str, &str)]| content.item(id).unwrap().state(values).unwrap();
        let iron = [("metal", "fixture:iron")];
        let saw = item("fixture:chainsaw", &[("chain", "fixture:copper")]);
        let iron_saw = item("fixture:chainsaw", &[("chain", "fixture:iron")]);
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::one(saw));
        inventory.add(content, ItemStack::one(item("fixture:saw_chain", &iron)));
        let tool = inventory.entries()[0].data.copy.unwrap();
        let with = inventory.entries()[1].clone();
        let mut app = App::new();
        app.insert_resource(content.clone())
            .add_plugins(ToolPartsPlugin)
            .add_observer(start_tracking)
            .add_systems(Last, fill_hotbar);
        let (_, server) = defaria_core::net::link();
        let player = (Player::default(), GameMode::Survival, Hotbar::default());
        let player = (app.world_mut())
            .spawn((player, inventory, Connection::new(server)))
            .id();
        app.update();
        let mut ask = |change: PartsChange| {
            let mut connection = app.world_mut().get_mut::<Connection>(player).unwrap();
            connection.set_inbox(vec![ClientMessage::ChangeParts(change)]);
            app.update();
            let mut connection = app.world_mut().get_mut::<Connection>(player).unwrap();
            connection.set_inbox(Vec::new());
            let inventory = app.world().get::<Inventory>(player).unwrap().clone();
            let bar = app.world().get::<Hotbar>(player).unwrap().0;
            let bar: Vec<ItemState> = bar.into_iter().flatten().collect();
            (inventory, bar)
        };
        let swap = PartsChange::Swap {
            tool,
            part: 1,
            with,
        };
        let (after, bar) = ask(swap);
        assert_eq!(after.copy(tool).unwrap().item, iron_saw);
        assert_eq!(bar, []);
        let (parts, bar) = ask(PartsChange::TakeApart { tool });
        assert_eq!((parts.entries().len(), bar), (3, vec![]));
        let part = |id: &str, metal: &str| {
            let part = item(id, &[("metal", metal)]);
            parts.latest(part).unwrap().clone()
        };
        let parts = vec![
            part("fixture:chainsaw_body", "fixture:iron"),
            part("fixture:saw_chain", "fixture:iron"),
        ];
        let (_, bar) = ask(PartsChange::Assemble { item: saw, parts });
        assert_eq!(bar, [iron_saw]);
    }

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
