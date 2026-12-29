use super::*;
use defaria_core::{
    block_entity::Value,
    content::{ItemState, fixture},
    net::{ClientLink, link},
    testing::MAX_WEIGHT,
    use_action::{Use, UseActionPlugin},
};

const PACK: &str = "fixture:pack";
const SATCHEL: &str = "fixture:satchel";
const CAP: &str = "fixture:lamp_cap";
const STONE: &str = "fixture:stone";

fn item(id: &str) -> ItemState {
    fixture().default_item(id).unwrap()
}

fn app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(fixture().clone())
        .add_plugins((UseActionPlugin, WornPlugin));
    app
}

/// A survival player with `items`, the first of them in hand.
fn spawn(app: &mut App, items: &[(&str, u32)]) -> (Entity, ClientLink) {
    let mut inventory = Inventory::new().with_max_weight(MAX_WEIGHT);
    for &(id, count) in items {
        let stack = ItemStack::new(item(id), count);
        assert_eq!(inventory.add(fixture(), stack), None);
    }
    let mut hotbar = Hotbar::default();
    hotbar.assign(0, Some(item(items[0].0)));
    let (client, server) = link();
    let player = app.world_mut().spawn((
        GameMode::Survival,
        inventory,
        Worn::default(),
        hotbar,
        ActiveSlot(0),
        UseAction::default(),
        Connection::new(server),
    ));
    (player.id(), client)
}

fn ask(app: &mut App, player: Entity, changes: &[WearChange]) {
    let inbox = changes.iter().cloned().map(ClientMessage::Wear).collect();
    let mut connection = app.world_mut().get_mut::<Connection>(player).unwrap();
    connection.set_inbox(inbox);
    app.update();
    // Nothing else empties it here.
    let mut connection = app.world_mut().get_mut::<Connection>(player).unwrap();
    connection.set_inbox(Vec::new());
}

/// A right click at nothing.
fn using(sneak: bool) -> UseAction {
    UseAction(Some(Use {
        eyes: Transform::default().into(),
        target: None,
        sneak,
        on_item: false,
    }))
}

fn put_on(id: &str) -> WearChange {
    WearChange::PutOn {
        stack: ItemStack::one(item(id)),
        slot: None,
    }
}

fn take_off(slot: &str) -> WearChange {
    WearChange::TakeOff {
        slot: slot.into(),
        bind: None,
    }
}

/// The slots the player wears something in, and how many of each `ids` they
/// carry.
fn has(app: &App, player: Entity, ids: &[&str]) -> (Vec<String>, Vec<u32>) {
    let worn = app.world().get::<Worn>(player).unwrap();
    let inventory = app.world().get::<Inventory>(player).unwrap();
    let counts = ids.iter().map(|id| inventory.count(item(id)));
    (worn.0.keys().cloned().collect(), counts.collect())
}

fn slots(slots: &[&str]) -> Vec<String> {
    slots.iter().map(|slot| slot.to_string()).collect()
}

/// Asked for, it's put on, and off again; asked twice in a frame, once. A
/// dead player changes nothing.
#[test]
fn players_put_on_what_they_carry() {
    let mut app = app();
    let ids = [PACK, CAP];
    let (player, _client) = spawn(&mut app, &[(PACK, 1), (CAP, 1)]);
    let all = [put_on(PACK), put_on(PACK), put_on(CAP)];
    ask(&mut app, player, &all);
    let on = slots(&["back", "head"]);
    assert_eq!(has(&app, player, &ids), (on, vec![0, 0]));
    let limit = app.world().get::<Inventory>(player).unwrap().max_weight;
    assert_eq!(limit, Some(MAX_WEIGHT + 100.0));
    ask(&mut app, player, &[take_off("back"), take_off("back")]);
    assert_eq!(has(&app, player, &ids), (slots(&["head"]), vec![1, 0]));

    let (dead, _client) = spawn(&mut app, &[(PACK, 1), (CAP, 1)]);
    let fell = Dead("They fell".into());
    app.world_mut().entity_mut(dead).insert(fell);
    ask(&mut app, dead, &all);
    assert_eq!(has(&app, dead, &ids), (vec![], vec![1, 1]));
}

/// The notices the server sent a player since this was last asked.
fn told(client: &mut ClientLink) -> Vec<String> {
    let sent = client.receive().into_iter();
    sent.filter_map(|message| match message {
        ServerMessage::Notice { heading, title, .. } => Some(format!("{heading}: {title}")),
        _ => None,
    })
    .collect()
}

/// A pack that what they carry needs stays on, nothing changes and they're
/// told why, once, whether it's taken off, swapped or swapped from the hand.
#[test]
fn a_full_pack_isnt_taken_off() {
    let mut app = app();
    let (player, mut client) = spawn(&mut app, &[(SATCHEL, 1), (PACK, 1)]);
    ask(&mut app, player, &[put_on(PACK)]);
    assert!(told(&mut client).is_empty());
    let each = ItemStack::one(item(STONE)).weight(fixture());
    let count = ((MAX_WEIGHT + 98.0) / each) as u32;
    let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
    let stone = ItemStack::new(item(STONE), count);
    assert_eq!(inventory.add(fixture(), stone), None);
    let before = has(&app, player, &[PACK, STONE]);
    ask(&mut app, player, &[take_off("back"), take_off("back")]);
    let without = |by: &str| vec![format!("To take off the Pack: Put down {by} weight")];
    let swap = ["To swap the Pack for the Satchel: Put down 60 weight"];
    // The satchel (1), the stone (598) and the pack (2), of 500.
    assert_eq!(told(&mut client), without("101"));
    // One there's nothing to say of doesn't hide it.
    ask(&mut app, player, &[take_off("back"), take_off("head")]);
    assert_eq!(told(&mut client), without("101"));
    ask(&mut app, player, &[put_on(SATCHEL)]);
    assert_eq!(told(&mut client), swap);
    app.world_mut().entity_mut(player).insert(using(false));
    app.update();
    assert_eq!(told(&mut client), swap);
    assert_eq!(has(&app, player, &[PACK, STONE]), before);
}

/// Using something to wear puts it on; with Shift, it's as for any other
/// use. In creative there's always one to put on.
#[test]
fn using_something_to_wear_puts_it_on() {
    let mut app = app();
    let (player, mut client) = spawn(&mut app, &[(CAP, 2)]);
    app.world_mut().entity_mut(player).insert(using(true));
    app.update();
    assert_eq!(has(&app, player, &[CAP]), (vec![], vec![2]));
    assert!(told(&mut client).is_empty());
    app.world_mut().entity_mut(player).insert(using(false));
    app.update();
    assert_eq!(has(&app, player, &[CAP]), (slots(&["head"]), vec![1]));
    let worn = "Worn (Head): lights your way: Lamp Cap";
    assert_eq!(told(&mut client), [worn]);

    let (maker, _client) = spawn(&mut app, &[(CAP, 1)]);
    let mut inventory = app.world_mut().get_mut::<Inventory>(maker).unwrap();
    inventory.remove(item(CAP), 1);
    let mut maker_now = app.world_mut().entity_mut(maker);
    maker_now.insert((GameMode::Creative, using(false)));
    app.update();
    assert_eq!(has(&app, maker, &[CAP]), (slots(&["head"]), vec![0]));
    // As one from the catalog does, but not where it doesn't go.
    let back = Some("back".to_owned());
    for (id, slot) in [(PACK, back.clone()), (CAP, back), (STONE, None)] {
        let stack = ItemStack::one(item(id));
        ask(&mut app, maker, &[WearChange::PutOn { stack, slot }]);
    }
    let both = slots(&["back", "head"]);
    assert_eq!(has(&app, maker, &[PACK, CAP, STONE]), (both, vec![0, 0, 0]));
}

/// In creative, one that isn't like what they carry is still there to put
/// on, and what they carry stays.
#[test]
fn creative_wears_a_plain_one_beside_a_changed_one() {
    let mut app = app();
    let (maker, _client) = spawn(&mut app, &[(STONE, 1)]);
    let mut changed = ItemStack::one(item(SATCHEL));
    changed.data.table = Some([("title".to_owned(), Value::Int(1))].into());
    let mut inventory = app.world_mut().get_mut::<Inventory>(maker).unwrap();
    assert_eq!(inventory.add(fixture(), changed.clone()), None);
    app.world_mut().entity_mut(maker).insert(GameMode::Creative);
    ask(&mut app, maker, &[put_on(SATCHEL)]);
    let worn = &app.world().get::<Worn>(maker).unwrap().0["back"];
    assert_eq!(worn.data.table, None);
    let inventory = app.world().get::<Inventory>(maker).unwrap();
    assert_eq!(inventory.count_kind(&changed), 1);
    assert_eq!(inventory.count(item(SATCHEL)), 1);
}

/// Taken off onto a hotbar slot, that very one is there, though they carry
/// another; one that isn't there any more, or that can't come off, changes
/// no slot.
#[test]
fn taken_off_onto_the_hotbar() {
    let mut app = app();
    let (player, _client) = spawn(&mut app, &[(SATCHEL, 1), (STONE, 1)]);
    let copy = |inventory: &Inventory| inventory.latest(item(SATCHEL)).unwrap().data.copy;
    let first = copy(app.world().get(player).unwrap());
    ask(&mut app, player, &[put_on(SATCHEL)]);
    let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
    inventory.add(fixture(), ItemStack::one(item(SATCHEL)));
    assert_ne!(copy(&inventory), first);
    let off = |to: usize| WearChange::TakeOff {
        slot: "back".into(),
        bind: Some(Bind {
            slot: to,
            saw: None,
        }),
    };
    let bar = |app: &App| app.world().get::<Hotbar>(player).unwrap().clone();
    let before = bar(&app);
    // No such slot, so nothing's done.
    ask(&mut app, player, &[off(99)]);
    assert_eq!(has(&app, player, &[]).0, slots(&["back"]));
    ask(&mut app, player, &[off(6), off(7)]);
    assert_eq!(has(&app, player, &[SATCHEL]), (vec![], vec![2]));
    let after = bar(&app);
    assert_eq!((after.0[6], after.copy(6)), (Some(item(SATCHEL)), first));
    assert_eq!((after.0[7], before.0[7]), (None, None));

    ask(&mut app, player, &[put_on(SATCHEL)]);
    let before = bar(&app);
    let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
    let each = ItemStack::one(item(STONE)).weight(fixture());
    let full = ItemStack::new(item(STONE), ((MAX_WEIGHT + 30.0) / each) as u32);
    assert_eq!(inventory.add(fixture(), full), None);
    ask(&mut app, player, &[off(8)]);
    assert_eq!(has(&app, player, &[]).0, slots(&["back"]));
    assert_eq!(bar(&app), before);
}
