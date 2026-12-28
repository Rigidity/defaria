use super::*;
use defaria_core::{
    content::{ItemState, fixture},
    testing::MAX_WEIGHT,
};

/// A row of what `player` wears, the way the screen spawns it.
fn app(inventory: Inventory, worn: Worn) -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(fixture().clone())
        .insert_resource(UiTheme::default())
        .init_resource::<PickedItem>()
        .add_message::<ToServer>()
        .add_observer(wear_picked)
        .add_systems(Update, (spawn_slots, show_worn, show_wear_button).chain());
    let player = app.world_mut().spawn((LocalPlayer, inventory, worn)).id();
    (app.world_mut().commands().spawn(Node::default())).with_children(worn_row);
    app.world_mut().spawn((WearButton, Node::default()));
    app.update();
    (app, player)
}

fn one(id: &str) -> ItemStack {
    ItemStack::one(fixture().default_item(id).unwrap())
}

/// Each slot's name, whether something's in it, and what its tooltip says a
/// click does.
fn slots(app: &mut App) -> Vec<(String, bool, String)> {
    let world = app.world_mut();
    let mut slots = world.query::<(&WornSlot, &ItemSlot)>();
    let slots = slots.iter(world);
    slots
        .map(|(WornSlot(slot), shown)| {
            let note = shown.note.clone().unwrap_or_default();
            (slot.clone(), shown.item.is_some(), note)
        })
        .collect()
}

/// A slot shows for each place something goes in, with what's in it, and
/// says when the pack can't come off, and by how much. The one nothing goes
/// in doesn't show.
#[test]
fn slots_say_whats_worn_and_what_can_be_taken_off() {
    let content = fixture();
    let pack = Worn([("back".to_owned(), one("fixture:pack"))].into());
    let mut inventory = Inventory::new().with_max_weight(MAX_WEIGHT + 100.0);
    let each = one("fixture:stone").weight(content);
    let over = ((MAX_WEIGHT + 50.0) / each).ceil();
    let stone = ItemStack {
        count: over as u32,
        ..one("fixture:stone")
    };
    assert_eq!(inventory.add(content, stone), None);
    let by = over * each + one("fixture:pack").weight(content) - MAX_WEIGHT;
    let (mut app, player) = app(inventory, pack);
    let shown = slots(&mut app);
    let empty = "Drag something here to wear it";
    assert_eq!(shown[0], ("head".into(), false, empty.into()));
    let (slot, filled, note) = &shown[1];
    assert_eq!((slot.as_str(), filled, shown.len()), ("back", &true, 2));
    let by = (by * 10.0).ceil() / 10.0;
    assert_eq!(*note, format!("Put down {by} weight to take off the Pack"));

    let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
    let stone = one("fixture:stone").item;
    inventory.remove(stone, over as u32);
    app.update();
    assert_eq!(slots(&mut app)[1].2, "Click to take it off");
    *app.world_mut().get_mut::<Worn>(player).unwrap() = Worn::default();
    app.update();
    assert_eq!(slots(&mut app)[1], ("back".into(), false, empty.into()));
}

/// Something whose mod is gone shows where it is, though nothing else goes
/// there, until it's taken off.
#[test]
fn what_no_mod_defines_can_be_taken_off() {
    let mut gone = ItemStack::one(ItemState::MISSING);
    gone.data.missing = Some("gone:pouch".into());
    let worn = Worn([("belt".to_owned(), gone)].into());
    let (mut app, player) = app(Inventory::new(), worn);
    let names = |app: &mut App| -> Vec<(String, bool)> {
        let slots = slots(app).into_iter();
        slots.map(|(slot, filled, _)| (slot, filled)).collect()
    };
    let slot = |name: &str, filled| (name.to_owned(), filled);
    let all = [slot("head", false), slot("back", false), slot("belt", true)];
    assert_eq!(names(&mut app), all);
    *app.world_mut().get_mut::<Worn>(player).unwrap() = Worn::default();
    app.update();
    assert_eq!(names(&mut app), all[..2]);
}

/// The button's grey, and says why, for a smaller pack than what they carry
/// needs.
#[test]
fn the_wear_button_says_why_not() {
    let content = fixture();
    let worn = Worn([("back".to_owned(), one("fixture:pack"))].into());
    let mut inventory = Inventory::new().with_max_weight(MAX_WEIGHT + 100.0);
    let each = one("fixture:stone").weight(content);
    let stone = ItemStack {
        count: ((MAX_WEIGHT + 90.0) / each) as u32,
        ..one("fixture:stone")
    };
    for stack in [stone, one("fixture:satchel")] {
        assert_eq!(inventory.add(content, stack), None);
    }
    let satchel = inventory
        .latest(one("fixture:satchel").item)
        .unwrap()
        .clone();
    let (mut app, _) = app(inventory, worn);
    app.insert_resource(PickedItem(Some(satchel)));
    app.update();
    app.update();
    let world = app.world_mut();
    let mut buttons = world.query::<(&WearButton, &Tooltip, Has<InteractionDisabled>)>();
    let (_, tooltip, disabled) = buttons.single(world).unwrap();
    assert!(disabled);
    // The stone (590) and the pack (2), of 540.
    assert_eq!(
        tooltip.0,
        "Put down 52 weight to swap the Pack for the Satchel"
    );
}

/// The button's there for what's worn and nothing else, and asks for it to
/// be put on.
#[test]
fn the_wear_button_is_for_what_is_worn() {
    let mut inventory = Inventory::new();
    for id in ["fixture:lamp_cap", "fixture:stone"] {
        inventory.add(fixture(), one(id));
    }
    let (mut app, _) = app(inventory, Worn::default());
    let button = {
        let world = app.world_mut();
        let mut buttons = world.query_filtered::<Entity, With<WearButton>>();
        buttons.single(world).unwrap()
    };
    let mut shown_for = |id: &str| {
        app.insert_resource(PickedItem(Some(one(id))));
        app.update();
        let shown = app.world().get::<Node>(button).unwrap().display == Display::Flex;
        if shown {
            app.world_mut().trigger(Activate { entity: button });
        }
        let mut sent = app.world_mut().resource_mut::<Messages<ToServer>>();
        let sent: Vec<_> = sent.drain().map(|ToServer(message)| message).collect();
        (shown, sent)
    };
    assert_eq!(shown_for("fixture:stone"), (false, vec![]));
    let put_on = WearChange::PutOn {
        stack: one("fixture:lamp_cap"),
        slot: None,
    };
    let asked = vec![ClientMessage::Wear(put_on)];
    assert_eq!(shown_for("fixture:lamp_cap"), (true, asked));
}
