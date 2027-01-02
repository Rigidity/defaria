//! The layout of the inventory's pages, measured through the whole game:
//! every item's, and every recipe's, whatever its name, tabs and parts.

use std::collections::BTreeMap;

use bevy::{prelude::*, ui::UiGlobalTransform};
use defaria_client::inventory_screen::{
    carried::PickedItem,
    crafting::KnownByServer,
    page::{Looking, Page, Pane, Tab, view::Act},
};
use defaria_core::{
    content::{Content, HAND, ItemState},
    durability,
    game_mode::GameMode,
    inventory::{Inventory, ItemStack},
    player::LocalPlayer,
    testing::test_content,
    worn::Worn,
};

use crate::headless::{Script, run_more, settle, test_game};

/// What's laid out on the page that's open past its sides, or over something
/// else that's written there.
fn misplaced(app: &mut App) -> Vec<String> {
    let world = app.world_mut();
    let rect = |node: &ComputedNode, at: &UiGlobalTransform| {
        Rect::from_center_size(at.translation, node.size())
    };
    let mut panes = world.query::<(Entity, &Pane, &ComputedNode, &UiGlobalTransform)>();
    let panes: Vec<(Entity, Rect)> = (panes.iter(world))
        .filter(|(_, pane, ..)| **pane != Pane::List)
        .map(|(entity, _, node, at)| (entity, rect(node, at)))
        .collect();
    let mut nodes = world.query::<(
        Entity,
        &ComputedNode,
        &UiGlobalTransform,
        &InheritedVisibility,
        Option<&Text>,
        Has<Act>,
    )>();
    let mut parents = world.query::<&ChildOf>();
    let (mut wrong, mut texts) = (Vec::new(), Vec::<(Rect, String)>::new());
    for (entity, node, at, visible, text, acts) in nodes.iter(world) {
        if !visible.get() || node.is_empty() || !(acts || text.is_some()) {
            continue;
        }
        let parents = parents.query(world);
        let on = (parents.iter_ancestors(entity))
            .find_map(|above| panes.iter().find(|(pane, _)| *pane == above));
        let Some((_, pane)) = on else {
            continue;
        };
        let (own, says) = (rect(node, at), text.map_or("", |text| text.0.as_str()));
        if own.min.x < pane.min.x - 1.0 || own.max.x > pane.max.x + 1.0 {
            let (left, right) = (own.min.x, own.max.x);
            let (from, to) = (pane.min.x, pane.max.x);
            wrong.push(format!("`{says}` is at {left}-{right} of {from}-{to}"));
        }
        // What's scrolled out of sight is over nothing.
        let own = own.intersect(Rect::new(own.min.x, pane.min.y, own.max.x, pane.max.y));
        if !says.is_empty() && !own.is_empty() {
            for (other, said) in &texts {
                let over = own.intersect(*other);
                if over.width() > 1.0 && over.height() > 4.0 {
                    wrong.push(format!("`{says}` is over `{said}`"));
                }
            }
            texts.push((own, says.to_owned()));
        }
    }
    wrong
}

/// The pages of everything in the game `script` plays that don't fit, and how
/// many there are of each kind. To measure the base game's, have it start
/// `mods mods`, with no `content` to play instead.
fn sweep(script: &str, content: Option<Content>) -> (Vec<String>, BTreeMap<String, usize>) {
    let mut app = test_game(Script::parse(script).unwrap());
    if let Some(content) = content {
        app.insert_resource(content);
    }
    settle(&mut app);
    run_more(&mut app, "hold KeyE 1\nwait 3");
    let content = app.world().resource::<Content>().clone();
    // Of each item, as it is by itself and with its longest name.
    let mut items: Vec<ItemState> = Vec::new();
    for item in &content.items {
        let states = item.first_state..item.first_state + item.state_count;
        let long = |state: &ItemState| content.item_full_name(*state).map(|name| name.len());
        items.push(ItemState(item.first_state));
        items.extend(states.map(ItemState).max_by_key(long));
    }
    items.dedup();
    // One recipe of each file, by its longest name.
    let mut recipes: BTreeMap<String, String> = BTreeMap::new();
    for recipe in content
        .recipes
        .iter()
        .filter(|recipe| recipe.tags.iter().any(|tag| tag == HAND))
    {
        let file = recipe.id.split('[').next().unwrap().to_owned();
        let longest = recipes.entry(file).or_default();
        if recipe.id.len() > longest.len() {
            *longest = recipe.id.clone();
        }
    }
    let (mut wrong, mut pages) = (Vec::new(), BTreeMap::new());
    let mut look = |app: &mut App, at: Looking, tab: Tab, name: &str| {
        let mut page = app.world_mut().resource_mut::<Page>();
        page.open(at);
        page.tab = tab;
        app.update();
        app.update();
        let page = app.world().resource::<Page>();
        // There's no such tab, or nothing to do there.
        if page.tab != tab || page.at == Looking::Nothing {
            return;
        }
        let world = app.world_mut();
        let mut acts = world.query::<&Act>();
        let previews = acts.iter(world).filter_map(|act| match act {
            Act::Preview(change) => Some(Some(change.clone())),
            _ => None,
        });
        // As it is, then with each of a few changes to its parts.
        let looks: Vec<_> = [None].into_iter().chain(previews.take(6)).collect();
        for preview in looks {
            if preview.is_some() {
                app.world_mut().resource_mut::<Page>().preview = preview.clone();
                app.update();
                app.update();
            }
            let (kind, _) = name.split_once(',').unwrap();
            let kind = match &preview {
                Some(_) => format!("{kind}, changed"),
                None => kind.to_owned(),
            };
            *pages.entry(kind).or_insert(0) += 1;
            let found = misplaced(app).into_iter();
            wrong.extend(found.map(|found| format!("{name}, {tab:?}, {preview:?}: {found}")));
        }
    };
    const TABS: [Tab; 4] = [Tab::About, Tab::Made, Tab::Used, Tab::Runs];
    for &item in &items {
        let name = content.item_full_name(item).unwrap_or_default();
        for tab in TABS {
            look(
                &mut app,
                Looking::Catalog(item),
                tab,
                &format!("catalog, {name}"),
            );
        }
    }
    // In survival, knowing everything and with one of each.
    let world = app.world_mut();
    let mut players = world.query_filtered::<(&mut GameMode, &mut Inventory), With<LocalPlayer>>();
    let (mut mode, mut inventory) = players.single_mut(world).unwrap();
    *mode = GameMode::Survival;
    let mut all = Inventory::new();
    for &item in &items {
        all.add(&content, ItemStack::one(item));
        // And one that's worn, and one that's worn out.
        let most = durability::most(&content, item).unwrap_or(0);
        for wear in [most / 3, most] {
            let mut stack = ItemStack::one(item);
            stack.data.wear = wear;
            if wear > 0 {
                all.add(&content, stack);
            }
        }
    }
    *inventory = all.clone();
    app.insert_resource(KnownByServer(None));
    for id in recipes.values() {
        look(
            &mut app,
            Looking::Making(id.clone()),
            Tab::About,
            &format!("making, {id}"),
        );
    }
    for stack in all.entries() {
        app.insert_resource(PickedItem(Some(stack.clone())));
        let name = content.item_full_name(stack.item).unwrap_or_default();
        let name = format!("{name} worn by {}", stack.data.wear);
        // The other tabs say nothing of how worn it is.
        let tabs = match stack.data.wear {
            0 => &TABS[..],
            _ => &TABS[..1],
        };
        for &tab in tabs {
            look(&mut app, Looking::Carried, tab, &format!("carried, {name}"));
        }
    }
    // Beside something worn in each slot.
    let wearable = |slot: &str| {
        all.entries().iter().find(|stack| {
            let item = content.item_of(stack.item);
            let wear = item.and_then(|item| item.wear.as_ref());
            wear.is_some_and(|wear| wear.slots.iter().any(|of| of == slot))
        })
    };
    let on: BTreeMap<String, ItemStack> = (content.wear_slots().iter())
        .filter_map(|&(slot, _)| Some((slot.to_owned(), wearable(slot)?.clone())))
        .collect();
    let world = app.world_mut();
    let mut worn = world.query_filtered::<&mut Worn, With<LocalPlayer>>();
    worn.single_mut(world).unwrap().0 = on;
    for stack in all.entries() {
        let item = content.item_of(stack.item);
        if item.is_some_and(|item| item.wear.is_some()) {
            app.insert_resource(PickedItem(Some(stack.clone())));
            let name = content.item_full_name(stack.item).unwrap_or_default();
            let name = format!("beside worn, {name}");
            look(&mut app, Looking::Carried, Tab::About, &name);
        }
    }
    (wrong, pages)
}

/// Nothing on any item's page leaves it or is written over something else.
/// What says the most is a tool with long numbers and nothing left.
#[test]
fn every_page_fits() {
    let content = test_content(&[
        (
            "items/edge.json5",
            r##"{ name: "{metal} Saw Edge", properties: { metal: { materials: "#metal", default: "fixture:iron" } },
                 texture: "fixture:mushroom", hardness: 1, unique: true, category: "fixture:materials" }"##,
        ),
        (
            "items/saw.json5",
            r##"{ name: "{edge} Saw", texture: "fixture:mushroom", hardness: 1, unique: true,
                 category: "fixture:tools",
                 properties: { edge: { materials: "#metal", default: "fixture:iron" } },
                 parts: { edge: { item: "edge", wears: true } },
                 tool: { kind: "axe", interval: 0.1, durability: { materials: { edge: 1 }, default: 300 },
                         damage: { base: 1.137, materials: { edge: 1 }, default: 1.7 },
                         heat: { heating: 0.2, cooling: 0.8, hot: 0.5, speed: 1.87, vent: 2 } } }"##,
        ),
    ]);
    let (wrong, pages) = sweep("camera 64.5 70 92.5 0 0\nwait 2", Some(content));
    assert!(wrong.is_empty(), "{wrong:#?}");
    // It looked at some of every kind, and not only the odd one.
    for (kind, least) in [
        ("catalog", 150),
        ("making", 15),
        ("carried", 150),
        ("carried, changed", 75),
        ("beside worn", 5),
    ] {
        let looked = pages.get(kind).copied().unwrap_or(0);
        assert!(looked >= least, "{kind}: {pages:?}");
    }
}
