//! Trash: a player destroys some of what they carry, for good, once
//! they've confirmed it (`defaria_client::inventory_screen::trash`).
//!
//! The server takes only what was confirmed, data and all (and that very
//! copy, if it's one that's told apart), no more than were, and none if
//! the player has fewer than when they were asked: some went since, perhaps
//! by the same answer given twice while the first was on its way, so what
//! they agreed to is no longer so.
//! It errs towards keeping items. One is only ever taken out of the
//! inventory of the player who asked, so none is destroyed for someone
//! else.

use bevy::prelude::*;

use crate::{server::Connection, stats::Dead, streaming::BeforeChunkSave};
use defaria_core::{inventory::Inventory, net::ClientMessage, player::Player};

pub struct TrashPlugin;

impl Plugin for TrashPlugin {
    fn build(&self, app: &mut App) {
        // Before the save, so what's gone isn't saved again.
        app.add_systems(Update, trash.before(BeforeChunkSave));
    }
}

/// Players' inventories lose what they ask to trash, if they still have
/// all they were asked about.
fn trash(mut players: Query<(&Connection, &mut Inventory), (With<Player>, Without<Dead>)>) {
    for (connection, mut inventory) in &mut players {
        for message in connection.inbox() {
            let ClientMessage::Trash { stack, of } = message else {
                continue;
            };
            let had = inventory.count_unchanged(stack);
            let count = stack.count.min(had);
            if had >= *of && count > 0 {
                inventory.remove_kind(stack, count);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::{
        content::{ItemState, fixture},
        game_mode::GameMode,
        inventory::{ItemStack, model::ItemData},
    };

    fn item(id: &str) -> ItemState {
        fixture().default_item(id).unwrap()
    }

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TrashPlugin));
        app
    }

    /// A player carrying `stacks`.
    fn player(app: &mut App, stacks: &[ItemStack]) -> Entity {
        let mut inventory = Inventory::new();
        for stack in stacks {
            assert_eq!(inventory.add(fixture(), stack.clone()), None);
        }
        let (_link, server) = defaria_core::net::link();
        let parts = (Player::default(), inventory, Connection::new(server));
        app.world_mut().spawn(parts).id()
    }

    /// `player` asks to trash each of `stacks`, all in one frame, having
    /// been asked about just those.
    fn ask(app: &mut App, player: Entity, stacks: &[ItemStack]) {
        let asked = stacks.iter().map(|stack| (stack.clone(), stack.count));
        ask_of(app, player, asked.collect());
    }

    /// [`ask`], each when they had so many.
    fn ask_of(app: &mut App, player: Entity, asked: Vec<(ItemStack, u32)>) {
        let messages = (asked.into_iter())
            .map(|(stack, of)| ClientMessage::Trash { stack, of })
            .collect();
        let mut connection = app.world_mut().get_mut::<Connection>(player).unwrap();
        connection.set_inbox(messages);
        app.update();
        let mut connection = app.world_mut().get_mut::<Connection>(player).unwrap();
        connection.set_inbox(vec![]);
        app.update();
    }

    fn carried(app: &App, player: Entity) -> Vec<ItemStack> {
        let inventory = app.world().get::<Inventory>(player).unwrap();
        inventory.entries().to_vec()
    }

    /// As many as asked go, once, and never more than there are; only of
    /// that item, and only the player's who asked.
    #[test]
    fn only_what_was_asked_goes() {
        let mut app = app();
        let (stone, lamp) = (item("fixture:stone"), item("fixture:lamp"));
        let had = [ItemStack::new(stone, 10), ItemStack::new(lamp, 4)];
        let one = player(&mut app, &had);
        let other = player(&mut app, &had);
        ask(&mut app, one, &[ItemStack::new(stone, 3)]);
        let left = [ItemStack::new(stone, 7), ItemStack::new(lamp, 4)];
        assert_eq!(carried(&app, one), left);
        // Asking twice for all of them takes them all, and no others.
        let all = ItemStack::new(stone, 7);
        ask(&mut app, one, &[all.clone(), all]);
        assert_eq!(carried(&app, one), [ItemStack::new(lamp, 4)]);
        ask_of(&mut app, one, vec![(ItemStack::new(lamp, u32::MAX), 4)]);
        assert_eq!(carried(&app, one), []);
        assert_eq!(carried(&app, other), had);
    }

    /// Copies whose data isn't what was confirmed stay: another fluid or
    /// amount in a bucket, another tool's wear.
    #[test]
    fn a_copy_that_differs_stays() {
        let mut app = app();
        let bucket = item("fixture:bucket");
        let holding = |amount| ItemStack {
            item: bucket,
            data: ItemData::holding("fixture:water", amount),
            count: 1,
        };
        let mut worn = ItemStack::one(item("fixture:pickaxe"));
        worn.data.wear = 7;
        let had = [ItemStack::one(bucket), holding(500), worn.clone()];
        let who = player(&mut app, &had);
        let new = ItemStack::one(worn.item);
        ask(&mut app, who, &[holding(1000), new]);
        assert_eq!(carried(&app, who), had);
        ask(&mut app, who, &[ItemStack::one(bucket)]);
        assert_eq!(carried(&app, who), [holding(500), worn.clone()]);
        ask(&mut app, who, &[worn]);
        assert_eq!(carried(&app, who), [holding(500)]);
    }

    /// Of two tools alike, the one that was picked goes; not once it's worn
    /// more than it was when they were asked.
    #[test]
    fn the_copy_picked_goes_if_its_as_it_was() {
        let mut app = app();
        let mut worn = ItemStack::one(item("fixture:pickaxe"));
        worn.data.wear = 7;
        let who = player(&mut app, &[worn.clone(), worn]);
        let had = carried(&app, who);
        let copies = |app: &App| {
            let left = carried(app, who);
            (left.iter().map(|stack| stack.data.copy)).collect::<Vec<_>>()
        };
        let mut before = had[0].clone();
        before.data.wear = 6;
        ask(&mut app, who, &[before]);
        assert_eq!(copies(&app).len(), 2);
        ask(&mut app, who, &had[..1]);
        assert_eq!(copies(&app), [had[1].data.copy]);
    }

    /// A crate with things in it goes, with them, only if they're what the
    /// player was shown, as their client has it (which isn't sent what's in
    /// it, only what that's about): not once they've changed, nor for
    /// another with the same in it, nor for a plain one, nor by a client
    /// that says nothing of what's in it.
    #[test]
    fn a_loaded_crate_goes_only_as_it_was_shown() {
        use defaria_core::{net, testing::crate_of};
        let content = fixture();
        let glass = |count| ItemStack::new(item("fixture:glass"), count);
        let nested = |count| crate_of(content, &[crate_of(content, &[glass(count)])]);
        let plain = ItemStack::one(item("fixture:crate"));
        let mut app = app();
        let had = [nested(3), nested(3), plain.clone()];
        let who = player(&mut app, &had);
        let there = carried(&app, who);
        let shown: ItemStack = net::decode(&net::encode(&there[0])).unwrap();
        assert!(shown.data.packed.is_some() && shown.data.copy.is_some());

        let mut before = shown.clone();
        before.data.packed = nested(2).data.packed;
        let mut silent = shown.clone();
        silent.data.packed = None;
        let mut unnamed = shown.clone();
        unnamed.data.copy = None;
        ask(&mut app, who, &[before, silent, unnamed]);
        assert_eq!(carried(&app, who), there);
        ask(&mut app, who, std::slice::from_ref(&plain));
        assert_eq!(carried(&app, who), there[..2]);
        // Twice, it's still only the one.
        ask(&mut app, who, &[shown.clone(), shown]);
        let left = carried(&app, who);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].data.copy, there[1].data.copy);
    }

    /// Asked about more than there are now, none go: half of ten twice,
    /// the second asked before the first was done, leaves half. More than
    /// there were then is no matter. Tools alike count too.
    #[test]
    fn none_go_if_there_are_fewer_than_when_asked() {
        let mut app = app();
        let (stone, pickaxe) = (item("fixture:stone"), item("fixture:pickaxe"));
        let had = [ItemStack::new(stone, 10), ItemStack::new(pickaxe, 2)];
        let who = player(&mut app, &had);
        let half = (ItemStack::new(stone, 5), 10);
        let one = (ItemStack::one(pickaxe), 2);
        ask_of(&mut app, who, vec![half.clone(), half, one.clone(), one]);
        let left = [ItemStack::new(stone, 5), ItemStack::one(pickaxe)];
        assert_eq!(carried(&app, who), left);
        ask_of(&mut app, who, vec![(ItemStack::new(stone, 2), 4)]);
        assert_eq!(carried(&app, who)[0], ItemStack::new(stone, 3));
    }

    /// What's trashed in the frame the world's saved is gone from the
    /// save too, rather than back the next time it's played.
    #[test]
    fn what_was_trashed_isnt_saved() {
        use crate::testing::{finish_saving, world_app};
        use crate::{inventory::InventoryPlugin, streaming::SaveNow};
        use defaria_core::{identity::PlayerId, testing::temp_folder};

        let folder = temp_folder("trash-saved");
        let mut app = world_app(fixture().clone())
            .plugins(InventoryPlugin)
            .folder(Some(&folder))
            .build();
        let (_link, server) = defaria_core::net::link();
        let (id, stone) = (PlayerId([4; 32]), item("fixture:stone"));
        let feet = bevy::math::DVec3::new(8.5, 45.0, 8.5);
        let player = defaria_core::player::player(feet, default());
        let player = app.world_mut().spawn((id, player)).id();
        let mut inventory = Inventory::new();
        inventory.add(fixture(), ItemStack::new(stone, 5));
        let mut connection = Connection::new(server);
        connection.set_inbox(vec![ClientMessage::Trash {
            stack: ItemStack::new(stone, 3),
            of: 5,
        }]);
        let parts = (inventory, connection);
        app.world_mut().entity_mut(player).insert(parts);
        *app.world_mut().resource_mut::<SaveNow>() = SaveNow::Now;
        app.update();
        let mut connection = app.world_mut().get_mut::<Connection>(player).unwrap();
        connection.set_inbox(vec![]);
        finish_saving(&mut app);
        let saved = crate::save::player::read(&folder, id).unwrap().unwrap();
        let (saved, ..) = crate::inventory::player::load(&saved, fixture());
        assert_eq!(saved.count(stone), 2);
    }

    /// Of several copies alike, one goes for each asked.
    #[test]
    fn one_of_several_like_tools_goes() {
        let mut app = app();
        let pickaxe = item("fixture:pickaxe");
        let who = player(&mut app, &[ItemStack::new(pickaxe, 3)]);
        ask(&mut app, who, &[ItemStack::one(pickaxe)]);
        assert_eq!(carried(&app, who).len(), 2);
    }

    /// Nothing's made or taken by asking for none, for what isn't
    /// carried (creative too), or once dead; nor is the inventory sent
    /// again for it.
    #[test]
    fn asking_for_nothing_changes_nothing() {
        let mut app = app();
        let (stone, lamp) = (item("fixture:stone"), item("fixture:lamp"));
        let had = [ItemStack::new(stone, 2)];
        let who = player(&mut app, &had);
        app.world_mut().entity_mut(who).insert(GameMode::Creative);
        app.update();
        let changed = app
            .world_mut()
            .register_system(|players: Query<(), Changed<Inventory>>| players.iter().count());
        app.world_mut().run_system(changed).unwrap();
        ask(
            &mut app,
            who,
            &[ItemStack::new(stone, 0), ItemStack::one(lamp)],
        );
        assert_eq!(app.world_mut().run_system(changed).unwrap(), 0);
        app.world_mut().entity_mut(who).insert(Dead("fell".into()));
        ask(&mut app, who, &had);
        assert_eq!(carried(&app, who), had);
    }
}
