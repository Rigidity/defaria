//! Changing the parts of a tool through the real game, with the mouse: on
//! the client's inventory screen, and on the server that does it.

use bevy::{prelude::*, ui::UiGlobalTransform};
use defaria_client::inventory_screen::{
    carried::PickedItem,
    page::{Looking, Page, draw::PageNodes, view::Act},
};
use defaria_core::{
    content::{ItemState, fixture},
    durability::is_broken,
    hotbar::{ActiveSlot, Hotbar},
    inventory::Inventory,
    player::{LocalPlayer, Player},
    testing::test_content,
    tool_parts::PartsChange,
};

use super::inventory_screen::{act_at, click, mine_at};
use crate::headless::{Script, run_more, server, settle, test_game};

fn item(id: &str, values: &[(&str, &str)]) -> ItemState {
    fixture().item(id).unwrap().state(values).unwrap()
}

/// What the player carries and has in hand, on the server, which the client
/// shows the same.
fn carried(app: &mut App) -> (Inventory, Option<u64>) {
    let world = server(app);
    let mut players = world.query_filtered::<(&Inventory, &Hotbar), With<Player>>();
    let (inventory, hotbar) = players.single(world).unwrap();
    let in_hand = hotbar.held(ActiveSlot(0), inventory);
    let carried = (inventory.clone(), in_hand.and_then(|stack| stack.data.copy));
    let world = app.world_mut();
    let mut own = world.query_filtered::<&Inventory, With<LocalPlayer>>();
    assert_eq!(own.single(world).unwrap().entries(), carried.0.entries());
    carried
}

/// How many of the player's hotbar slots name `item`.
fn on_bar(app: &mut App, item: ItemState) -> usize {
    let world = server(app);
    let mut hotbars = world.query_filtered::<&Hotbar, With<Player>>();
    let hotbar = hotbars.single(world).unwrap();
    hotbar.0.iter().filter(|&&slot| slot == Some(item)).count()
}

/// Takes the kit from the player. Its blocks would push the tools down the
/// list, out of sight, and take up the bar, which has room for what shouldn't
/// go there.
fn drop_the_kit(app: &mut App) {
    let world = server(app);
    let mut players = world.query_filtered::<(&mut Inventory, &mut Hotbar), With<Player>>();
    let (mut inventory, mut hotbar) = players.single_mut(world).unwrap();
    for stack in inventory.entries().to_vec() {
        assert!(inventory.remove_kind(&stack, stack.count));
    }
    for slot in 0..9 {
        hotbar.assign(slot, None);
    }
}

/// A chainsaw with a broken chain is picked, another chain looked at, which
/// changes nothing, and fitted, which has it work again in the same slot.
/// Then it's taken apart: nothing's lost, and the old chain's still broken.
#[test]
fn a_broken_chain_is_changed_in_the_pack() {
    let mut app = test_game(Script::parse("camera 40.5 122.56 41.5 0 0\nsettle").unwrap());
    settle(&mut app);
    drop_the_kit(&mut app);
    run_more(
        &mut app,
        "wait 2\ngive chainsaw 1\nhotbar 1 chainsaw\ngive saw_chain[metal=copper] 1\nwait 2\n\
         hotbar 2 none\nhotbar 1 chainsaw\nwait 2\nwear 1000000\nhold MouseLeft 1\nwait 1\nhold KeyC 1\nwait 2\nhold KeyE 1\nwait 3",
    );
    let iron = item("fixture:chainsaw", &[("chain", "fixture:iron")]);
    let copper = item("fixture:chainsaw", &[("chain", "fixture:copper")]);
    let chain = |metal| item("fixture:saw_chain", &[("metal", metal)]);
    let (before, tool) = carried(&mut app);
    let tool = tool.expect("it's in hand");
    assert!(is_broken(fixture(), before.copy(tool).unwrap()));

    let at = mine_at(&mut app, iron);
    run_more(&mut app, &format!("{}\nwait 2", click("MouseLeft", at)));
    let copper_chain = |change: &PartsChange| match change {
        PartsChange::Swap { with, .. } => with.item == chain("fixture:copper"),
        _ => false,
    };
    let looks = |act: &Act| matches!(act, Act::Preview(change) if copper_chain(change));
    let at = act_at(&mut app, looks);
    run_more(&mut app, &format!("{}\nwait 3", click("MouseLeft", at)));
    assert_eq!(carried(&mut app), (before.clone(), Some(tool)));
    let fits = |act: &Act| matches!(act, Act::Change(change) if copper_chain(change));
    let at = act_at(&mut app, fits);
    // A double click fits it once: the second would be on whatever's there
    // now.
    let twice = click("MouseLeft", at);
    run_more(&mut app, &format!("{twice}\nwait 8\n{twice}\nwait 40"));

    let (after, in_hand) = carried(&mut app);
    assert_eq!(in_hand, Some(tool), "it's the same tool, in the same slot");
    assert_eq!(on_bar(&mut app, copper), 1, "and in no other");
    let old = on_bar(&mut app, chain("fixture:iron"));
    assert_eq!(old, 0, "the old one's in the pack");
    let saw = after.copy(tool).unwrap();
    assert_eq!((saw.item, saw.data.wear), (copper, 0));
    let old = after.latest(chain("fixture:iron")).unwrap();
    assert!(is_broken(fixture(), old));
    assert_eq!(after.count(chain("fixture:copper")), 0);
    assert_eq!(after.entries().len(), before.entries().len());

    // It's still what's picked, with the old chain now offered.
    let apart = |act: &Act| matches!(act, Act::Change(PartsChange::TakeApart { .. }));
    let at = act_at(&mut app, apart);
    run_more(&mut app, &format!("{}\nwait 5", click("MouseLeft", at)));
    let (parts, in_hand) = carried(&mut app);
    assert_eq!((parts.copy(tool), in_hand), (None, None));
    for part in [
        chain("fixture:copper"),
        chain("fixture:iron"),
        item("fixture:chainsaw_body", &[]),
    ] {
        assert_eq!(parts.count(part), 1, "{part:?}");
        assert_eq!(on_bar(&mut app, part), 0, "{part:?}");
    }
    assert!(is_broken(
        fixture(),
        parts.latest(chain("fixture:iron")).unwrap()
    ));
    let page = app.world().resource::<Page>();
    assert_eq!(page.at, Looking::Carried);
    let picked = app.world().resource::<PickedItem>().0.as_ref();
    assert_eq!(
        picked.map(|stack| stack.item),
        Some(chain("fixture:copper")),
        "the part that wears is what's open now"
    );
}

/// However long its parts' and tools' names are, what a page says stays on it.
#[test]
fn long_names_stay_on_the_page() {
    let content = test_content(&[
        (
            "items/edge.json5",
            r##"{ name: "{metal} Reinforced Harvesting Edge", properties: { metal: { materials: "#metal", default: "fixture:iron" } },
                 texture: "fixture:mushroom", hardness: 1, unique: true, category: "fixture:materials" }"##,
        ),
        (
            "items/reaper.json5",
            r##"{ name: "{edge} Reinforced Harvesting Machine", texture: "fixture:mushroom", hardness: 1, unique: true,
                 category: "fixture:tools",
                 properties: { edge: { materials: "#metal", default: "fixture:iron" } },
                 parts: { edge: { item: "edge", wears: true } },
                 tool: { kind: "axe", interval: 0.1, durability: { materials: { edge: 1 }, default: 300 },
                         damage: { base: 40, materials: { edge: 100 }, default: 5 } } }"##,
        ),
    ]);
    let mut app = test_game(Script::parse("camera 64.5 70 92.5 0 0\nwait 2").unwrap());
    app.insert_resource(content);
    settle(&mut app);
    drop_the_kit(&mut app);
    run_more(
        &mut app,
        "give test:reaper 1\ngive test:edge[metal=fixture:copper] 1\nhold MouseLeft 1\nwait 1\n\
         hold KeyC 1\nwait 2\nhold KeyE 1\nwait 3\n\
         click Inventory list: Copper Reinforced Harvesting Edge\nwait 3",
    );
    let world = app.world_mut();
    let right =
        |(node, at): (&ComputedNode, &UiGlobalTransform)| at.translation.x + node.size().x / 2.0;
    let mut nodes = world.query::<&PageNodes>();
    let foot = nodes.single(world).unwrap().foot;
    let mut places = world.query::<(&ComputedNode, &UiGlobalTransform)>();
    let edge = right(places.get(world, foot).unwrap());
    let mut texts = world.query::<(&Text, &ComputedNode, &UiGlobalTransform)>();
    let (_, node, at) = (texts.iter(world))
        .find(|(text, ..)| text.0.starts_with("Beside the Iron Reinforced"))
        .expect("it's compared");
    assert!(
        right((node, at)) <= edge + 1.0,
        "{} > {edge}",
        right((node, at))
    );
}

/// A machine that's made and used in making others has a tab for each, on as
/// many rows as it takes to stay on the page and clear of Back.
#[test]
fn every_tab_stays_on_the_page() {
    const FURNACE: &str = "fixture:electric_furnace";
    let content = test_content(&[
        (
            "recipes/furnace.json5",
            r#"{ tags: "hand", inputs: [{ item: "fixture:stone" }],
                 outputs: [{ item: "fixture:electric_furnace" }], time: 1 }"#,
        ),
        (
            "recipes/better.json5",
            r#"{ tags: "hand", inputs: [{ item: "fixture:electric_furnace" }],
                 outputs: [{ item: "fixture:lamp" }], time: 1 }"#,
        ),
    ]);
    let furnace = content.default_item(FURNACE).unwrap();
    let mut app = test_game(Script::parse("camera 64.5 70 92.5 0 0\nwait 2").unwrap());
    app.insert_resource(content);
    settle(&mut app);
    run_more(&mut app, "hold KeyE 1\nwait 3");
    (app.world_mut().resource_mut::<Page>()).open(Looking::Catalog(furnace));
    run_more(&mut app, "wait 3");
    let world = app.world_mut();
    let mut nodes = world.query::<&PageNodes>();
    let foot = nodes.single(world).unwrap().foot;
    let side = |(node, at): (&ComputedNode, &UiGlobalTransform), way: f32| {
        at.translation.x + way * node.size().x / 2.0
    };
    let mut places = world.query::<(&ComputedNode, &UiGlobalTransform)>();
    let foot = places.get(world, foot).unwrap();
    let right = side(foot, 1.0) + 1.0;
    let mut backs = world.query::<(&Act, &ComputedNode, &UiGlobalTransform)>();
    let (_, node, at) = (backs.iter(world))
        .find(|(act, ..)| **act == Act::Back)
        .unwrap();
    let left = side((node, at), 1.0);
    let mut tabs = world.query::<(&Act, &ComputedNode, &UiGlobalTransform)>();
    let tabs: Vec<(f32, f32)> = (tabs.iter(world))
        .filter(|(act, ..)| matches!(act, Act::Tab(_)))
        .map(|(_, node, at)| (side((node, at), -1.0), side((node, at), 1.0)))
        .collect();
    assert_eq!(tabs.len(), 4);
    assert!(
        (tabs.iter()).all(|tab| tab.0 >= left && tab.1 <= right),
        "{tabs:?} in {left} to {right}"
    );
}
