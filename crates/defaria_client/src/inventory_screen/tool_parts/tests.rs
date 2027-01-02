use super::*;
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
    (section.offers.iter())
        .map(|offer| offer.name.as_str())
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
    let changes = |offer: &Offer| offer.changes.join("\n");
    assert!(
        changes(&first.offers[0]).contains("Uses left: "),
        "{first:#?}"
    );
    // The body that's just like the one it has isn't one to change it for.
    assert_eq!(names(second), ["Copper Chainsaw Body"]);
    let says = changes(&second.offers[0]);
    assert!(
        says.contains("Overheats after: ") && says.contains("Cools down in: "),
        "{says}"
    );
    assert!(!says.contains("Uses"), "{says}");
    // All of it can be asked for as it says.
    for offer in first.offers.iter().chain(&second.offers) {
        let change = offer.change.as_ref().unwrap();
        assert!(tool_parts::change(content, &inventory, None, change).is_ok());
    }
    assert!(shown.apart.is_some());
    // A broken one says that and no more.
    let copper = holding([saw(COPPER, IRON), chain(IRON, most)]);
    let shown_broken = view(&copper, None, 0).unwrap();
    let broken = &shown_broken.sections[0].offers[0];
    assert_eq!((broken.note.as_str(), broken.changes.len()), ("broken", 0));
    // While it's hot, nothing can be done, and it's said why.
    let mut heats = ToolHeats::default();
    heats.add(content, saw(IRON, IRON).item, 0.5);
    let hot = view(&inventory, Some(&heats), 0).unwrap();
    assert!(hot.hot && hot.says.is_some() && hot.apart.is_none());
    // Nor is it offered to what could go on it, which says why there's none.
    let onto = |heats| view(&inventory, heats, 1).unwrap().sections.remove(0);
    assert_eq!(onto(None).offers.len(), 1);
    let hot = onto(Some(&heats));
    assert_eq!(hot.offers.len(), 0);
    assert_eq!(hot.none, "Your Iron Chainsaw is too hot: let it cool.");
    // Though there's another it could go on.
    let two = holding([saw(IRON, IRON), saw(IRON, COPPER), chain(COPPER, 0)]);
    let onto = |heats| view(&two, heats, 2).unwrap().sections.remove(0);
    let (cold, one_hot) = (onto(None), onto(Some(&heats)));
    assert_eq!((cold.offers.len(), cold.note.as_str()), (2, ""));
    assert_eq!(
        (one_hot.offers.len(), one_hot.note.as_str()),
        (1, "Your Iron Chainsaw is too hot: let it cool.")
    );
}

/// A part a script keeps something on can't be fitted, nor a tool taken apart,
/// which says why rather than that there's none, or none that's different.
#[test]
fn what_would_be_lost_is_said() {
    let content = fixture();
    let keeps = |inventory: &mut Inventory, at: usize| {
        let copy = inventory.entries()[at].data.copy.unwrap();
        let table = [("mine".to_owned(), defaria_core::block_entity::Value::Int(1))];
        let table: std::collections::BTreeMap<_, _> = table.into();
        assert!(inventory.set_table(content, copy, table));
    };
    let at = |inventory: &Inventory, id: &str| {
        let kind = |stack: &ItemStack| content.item_of(stack.item).unwrap().id == id;
        inventory.entries().iter().position(kind).unwrap()
    };
    let mut inventory = holding([saw(IRON, IRON), chain(COPPER, 0)]);
    let (tool, part) = (
        at(&inventory, "fixture:chainsaw"),
        at(&inventory, "fixture:saw_chain"),
    );
    keeps(&mut inventory, part);
    let shown = view(&inventory, None, tool).unwrap();
    assert_eq!(shown.sections[0].none, "another would lose what it keeps");
    assert!(shown.apart.is_some() && shown.says.is_none());
    let shown = view(&inventory, None, part).unwrap();
    assert_eq!(shown.sections[0].none, "It would lose what it keeps.");

    let mut inventory = holding([saw(IRON, IRON), chain(IRON, 0)]);
    let tool = at(&inventory, "fixture:chainsaw");
    let shown = view(&inventory, None, tool).unwrap();
    assert_eq!(shown.sections[0].none, "the others you have are the same");
    keeps(&mut inventory, tool);
    let shown = view(&inventory, None, tool).unwrap();
    assert!(
        shown.apart.is_none() && !shown.hot,
        "its parts can still be changed"
    );
    assert_eq!(
        shown.says.as_deref(),
        Some("Taken apart, it would lose what it keeps.")
    );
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
    let note = &together.offers[0].note;
    let worn = condition(content, &chain(IRON, 40));
    assert_eq!(*note, format!("with Copper Chainsaw Body, {worn}"));
    assert_eq!(shown.apart, None);
    let change = together.offers[0].change.as_ref().unwrap();
    let after = tool_parts::change(content, &inventory, None, change).unwrap();
    let made = after.latest(saw(IRON, COPPER).item).unwrap();
    assert_eq!(made.data.wear, 40);
    assert_eq!(view(&inventory, None, 3), None);

    // A body goes with each chain, and with the broken one it's what comes
    // of it that's said to be.
    let most = durability::most(content, chain(IRON, 0).item).unwrap();
    let inventory = holding([body(COPPER), chain(IRON, most), chain(IRON, 0)]);
    let shown = view(&inventory, None, 0).unwrap();
    let notes: Vec<bool> = (shown.sections[1].offers.iter())
        .map(|offer| {
            offer
                .note
                .ends_with("would be broken until its chain is mended")
        })
        .collect();
    assert_eq!(notes, [true, false]);
    // As it is of a tool that works.
    let inventory = holding([chain(IRON, most), saw(COPPER, IRON)]);
    let onto = &view(&inventory, None, 0).unwrap().sections[0].offers[0];
    assert_eq!(onto.note, "would be broken until its chain is mended");
}

/// With only the same as what's on it there's nothing to offer, which isn't
/// for want of one that fits.
#[test]
fn spares_that_are_the_same_are_told_from_none() {
    let saw = saw(IRON, IRON);
    let none = |inventory: &Inventory| {
        let view = view(inventory, None, 0).unwrap();
        let of: Vec<String> = view.sections.into_iter().map(|part| part.none).collect();
        of
    };
    let (other, same) = ("no other that fits", "the others you have are the same");
    assert_eq!(none(&holding([saw.clone()])), [other, other]);
    assert_eq!(none(&holding([saw, chain(IRON, 0)])), [same, other]);
}
