use super::*;
use crate::inventory_screen::carried::PickedItem;
use defaria_core::content::fixture;

const IRON: &str = "fixture:iron";
const COPPER: &str = "fixture:copper";

fn state(id: &str, values: &[(&str, &str)]) -> ItemState {
    fixture().item(id).unwrap().state(values).unwrap()
}

fn chain(metal: &str, wear: u32) -> ItemStack {
    let mut stack = ItemStack::one(state("fixture:saw_chain", &[("metal", metal)]));
    stack.data.wear = wear;
    stack
}

fn body(metal: &str) -> ItemStack {
    ItemStack::one(state("fixture:chainsaw_body", &[("metal", metal)]))
}

fn saw(chain: &str, body: &str) -> ItemStack {
    ItemStack::one(state(
        "fixture:chainsaw",
        &[("chain", chain), ("body", body)],
    ))
}

fn holding(stacks: impl IntoIterator<Item = ItemStack>) -> Inventory {
    let mut inventory = Inventory::new();
    for stack in stacks {
        inventory.add(fixture(), stack);
    }
    inventory
}

fn view(inventory: &Inventory, heats: Option<&ToolHeats>, picked: usize) -> Option<PartsView> {
    PartsView::of(fixture(), inventory, heats, &inventory.entries()[picked])
}

fn names(section: &Section) -> Vec<&str> {
    (section.choices.iter())
        .map(|choice| choice.name.as_str())
        .collect()
}

/// A tool's parts are listed, the one that wears first, each with what
/// else fits there and what that would change.
#[test]
fn a_tools_parts_are_listed_with_what_fits() {
    let content = fixture();
    let most = durability::most(content, chain(IRON, 0).item).unwrap();
    let inventory = holding([
        ItemStack {
            data: chain(IRON, most).data,
            ..saw(IRON, IRON)
        },
        chain(COPPER, 0),
        chain(IRON, 0),
        body(IRON),
        body(COPPER),
    ]);
    let shown = view(&inventory, None, 0).unwrap();
    let [first, second] = &shown.sections[..] else {
        panic!("{shown:#?}");
    };
    assert_eq!(
        (first.title.as_str(), second.title.as_str()),
        ("Chain", "Body")
    );
    let has = first.has.as_ref().unwrap();
    assert_eq!(
        (has.name.as_str(), has.note.as_str()),
        ("Iron Saw Chain", "broken")
    );
    assert_eq!(names(first), ["Copper Saw Chain", "Iron Saw Chain"]);
    assert!(first.choices[0].note.contains("uses left"), "{first:#?}");
    // The body that's just like the one it has isn't one to change it for.
    assert_eq!(names(second), ["Copper Chainsaw Body"]);
    let note = &second.choices[0].note;
    assert!(note.contains("heats") && note.contains("cools"), "{note}");
    assert!(!note.contains("uses"), "{note}");
    // All of it can be asked for as it says.
    for choice in first.choices.iter().chain(&second.choices) {
        let change = choice.change.as_ref().unwrap();
        assert!(tool_parts::change(content, &inventory, None, change).is_ok());
    }
    assert!(shown.apart.is_some());
    // A broken one says that and no more.
    let copper = holding([saw(COPPER, IRON), chain(IRON, most)]);
    let shown_broken = view(&copper, None, 0).unwrap();
    assert_eq!(shown_broken.sections[0].choices[0].note, "broken");
    // While it's hot, nothing can be done, and it's said why.
    let mut heats = ToolHeats::default();
    heats.add(content, saw(IRON, IRON).item, 0.5);
    let hot = view(&inventory, Some(&heats), 0).unwrap();
    assert!(hot.not_now.is_some() && hot.apart.is_none());
    // Nor is it offered to what could go on it.
    let onto = |heats| {
        let shown = view(&inventory, heats, 1).unwrap();
        shown.sections[0].choices.len()
    };
    assert_eq!((onto(None), onto(Some(&heats))), (1, 0));
}

/// A loose part is listed with the tools it could go on and what it could
/// be put together with, and anything else with nothing.
#[test]
fn a_loose_part_is_listed_with_what_it_goes_with() {
    let content = fixture();
    let ingot = content.default_item("fixture:ingot").unwrap();
    let inventory = holding([
        chain(IRON, 40),
        saw(COPPER, IRON),
        body(COPPER),
        ItemStack::new(ingot, 2),
    ]);
    let shown = view(&inventory, None, 0).unwrap();
    let [onto, together] = &shown.sections[..] else {
        panic!("{shown:#?}");
    };
    assert_eq!(names(onto), ["Copper Chainsaw (Body: Iron)"]);
    assert_eq!(names(together), ["Iron Chainsaw"]);
    let note = &together.choices[0].note;
    let worn = condition(content, &chain(IRON, 40));
    assert_eq!(*note, format!("with Copper Chainsaw Body, {worn}"));
    assert_eq!(shown.apart, None);
    let change = together.choices[0].change.as_ref().unwrap();
    let after = tool_parts::change(content, &inventory, None, change).unwrap();
    let made = after.latest(saw(IRON, COPPER).item).unwrap();
    assert_eq!(made.data.wear, 40);
    assert_eq!(view(&inventory, None, 3), None);
    assert!(!has_parts(content, ingot));

    // A body goes with each chain, and with the broken one it's what comes
    // of it that's said to be.
    let most = durability::most(content, chain(IRON, 0).item).unwrap();
    let inventory = holding([body(COPPER), chain(IRON, most), chain(IRON, 0)]);
    let shown = view(&inventory, None, 0).unwrap();
    let notes: Vec<bool> = (shown.sections[1].choices.iter())
        .map(|choice| {
            choice
                .note
                .ends_with("would be broken until its chain is mended")
        })
        .collect();
    assert_eq!(notes, [true, false]);
    // As it is of a tool that works.
    let inventory = holding([chain(IRON, most), saw(COPPER, IRON)]);
    let onto = &view(&inventory, None, 0).unwrap().sections[0].choices[0];
    assert_eq!(onto.note, "would be broken until its chain is mended");
}

/// The panel opens from its button for what's picked, asks for what's
/// clicked, follows what's carried after, and closes when what's picked is
/// gone.
#[test]
fn the_panel_asks_for_whats_clicked() {
    let inventory = holding([saw(IRON, IRON), chain(COPPER, 7)]);
    let picked = inventory.entries()[0].clone();
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(fixture().clone())
        .insert_resource(PickedItem(Some(picked.clone())))
        .init_resource::<UiTheme>()
        .init_resource::<PartsOpen>()
        .add_message::<ToServer>()
        .add_observer(toggle)
        .add_observer(change)
        .add_systems(Update, show_parts);
    let player = app.world_mut().spawn((LocalPlayer, inventory)).id();
    let opens = app.world_mut().spawn((PartsButton, Node::default())).id();
    let mut commands = app.world_mut().commands();
    let half = commands
        .spawn(Node::default())
        .with_children(parts_panel)
        .id();
    let beside = (app.world_mut())
        .spawn((Node::default(), ChildOf(half)))
        .id();
    let hidden = |app: &App| app.world().get::<Visibility>(beside) == Some(&Visibility::Hidden);
    app.update();
    assert!(!hidden(&app));
    let rows = |app: &mut App| -> Vec<(Entity, PartsChange)> {
        let world = app.world_mut();
        let mut rows = world.query::<(Entity, &ChangeButton)>();
        rows.iter(world).map(|(e, b)| (e, b.0.clone())).collect()
    };
    assert_eq!(rows(&mut app), []);
    app.world_mut().trigger(Activate { entity: opens });
    app.update();
    let swap = |rows: Vec<(Entity, PartsChange)>| {
        rows.into_iter()
            .find(|(_, change)| matches!(change, PartsChange::Swap { .. }))
    };
    let (row, asks) = swap(rows(&mut app)).unwrap();
    assert!(hidden(&app), "what's under it is out of the way");
    app.world_mut().trigger(Activate { entity: row });
    let mut sent = app.world_mut().resource_mut::<Messages<ToServer>>();
    let sent: Vec<_> = sent.drain().map(|ToServer(message)| message).collect();
    assert_eq!(sent, [ClientMessage::ChangeParts(asks.clone())]);

    // As the server does it: the tool's the same one, so it's still shown.
    let world = app.world_mut();
    let before = world.get::<Inventory>(player).unwrap().clone();
    let after = tool_parts::change(fixture(), &before, None, &asks).unwrap();
    *world.get_mut::<Inventory>(player).unwrap() = after;
    app.update();
    let (_, back) = swap(rows(&mut app)).unwrap();
    assert_ne!(back, asks);
    // Hot, there's nothing to click, until it's cold.
    let mut heats = ToolHeats::default();
    let tool = app.world().get::<Inventory>(player).unwrap().entries()[0].item;
    heats.add(fixture(), tool, 0.5);
    app.world_mut().entity_mut(player).insert(heats);
    app.update();
    assert_eq!(rows(&mut app), []);
    (app.world_mut().entity_mut(player)).insert(ToolHeats::default());
    app.update();
    assert!(swap(rows(&mut app)).is_some());
    assert_eq!(*app.world().resource::<PartsOpen>(), PartsOpen(true));

    *app.world_mut().get_mut::<Inventory>(player).unwrap() = Inventory::new();
    app.update();
    assert_eq!(rows(&mut app), []);
    assert_eq!(*app.world().resource::<PartsOpen>(), PartsOpen(false));
    assert!(!hidden(&app));
}
