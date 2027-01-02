//! The inventory screen in the game: opening it, moving items, the
//! hotbar and searching.

use bevy::prelude::*;
use defaria_client::inventory_screen::screen::*;
use defaria_client::inventory_screen::{
    carried::{PickedItem, SortButton},
    catalog::CatalogPicks,
    list::{ItemList, ListSource, Owner},
    page::{Looking, Page, Tab, draw::PageNodes, view::Act},
    search::SearchBox,
    trash::{TrashCount, TrashPrompt},
};
use defaria_client::ui::{
    ItemSlot, Prominent, UiScreen, UiTheme, format::format_weight, scroll::max_scroll,
};
use defaria_core::inventory::Inventory;
use defaria_core::{content::Content, player::LocalPlayer};

use crate::headless::{Script, run_more, settle, test_game};
use bevy::{
    ui::UiGlobalTransform,
    ui_widgets::{Activate, Scrollbar},
    window::{CursorGrabMode, CursorOptions},
};
use defaria_client::{
    hotbar_ui::HotbarSlot,
    inventory_screen::{
        gesture::CATALOG_HALF,
        list::{CatalogGroup, ListEntry, sorted_entries},
    },
    net::ToServer,
};
use defaria_core::{
    content::ItemState,
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    inventory::{ItemStack, transfer::CATALOG_BATCH},
    net::{ClientMessage, Transfer},
    player::Player,
    settings::SortItems,
    testing::KIT_COUNT as STARTING_COUNT,
};

fn inventory(app: &mut App) -> Inventory {
    let mut players = app
        .world_mut()
        .query_filtered::<&Inventory, With<LocalPlayer>>();
    players.single(app.world()).unwrap().clone()
}

pub(super) fn hotbar(app: &mut App) -> Hotbar {
    let mut players = app
        .world_mut()
        .query_filtered::<&Hotbar, With<LocalPlayer>>();
    players.single(app.world()).unwrap().clone()
}

fn active(app: &mut App) -> ActiveSlot {
    let mut players = app
        .world_mut()
        .query_filtered::<&ActiveSlot, With<LocalPlayer>>();
    *players.single(app.world()).unwrap()
}

fn is_open(app: &mut App) -> bool {
    let mut screens = app.world_mut().query::<&InventoryScreen>();
    screens.iter(app.world()).count() > 0
}

fn cursor(app: &mut App) -> CursorGrabMode {
    let mut cursors = app.world_mut().query::<&CursorOptions>();
    cursors.single(app.world()).unwrap().grab_mode
}

/// Where on screen the entry for `item` in the list of `source` is.
fn entry_at(app: &mut App, source: ListSource, item: ItemState) -> Vec2 {
    let mut entries =
        (app.world_mut()).query::<(&ListEntry, &UiGlobalTransform, &InheritedVisibility)>();
    // The list behind an open page has one too, out of sight.
    (entries.iter(app.world()))
        .find(|(entry, _, seen)| seen.get() && entry.source == source && entry.stack.item == item)
        .expect("no entry for the item")
        .1
        .translation
}

/// Where the catalog's tile for an item is, which shows this variant of it as
/// if it was the last one picked on its page.
pub(super) fn catalog_at(app: &mut App, item: ItemState) -> Vec2 {
    let content = app.world().resource::<Content>().clone();
    let world = app.world_mut();
    world.resource_mut::<CatalogPicks>().pick(&content, item);
    world.resource_mut::<Page>().close();
    run_more(app, "wait 2");
    entry_at(app, ListSource::Catalog, item)
}

fn in_catalog(app: &App) -> bool {
    matches!(app.world().resource::<Page>().at, Looking::Catalog(_))
}

/// Opens the page of something carried without a click, as it may be scrolled
/// out of sight.
pub(super) fn open_carried(app: &mut App, stack: ItemStack) {
    app.insert_resource(PickedItem(Some(stack)));
    (app.world_mut().resource_mut::<Page>()).open(Looking::Carried);
}

/// Where there's something to click on the page that does what `is` the one.
pub(super) fn act_at(app: &mut App, is: impl Fn(&Act) -> bool) -> Vec2 {
    button_at(app, is)
}

/// Clicks the first thing on the page that does what `is` the one.
pub(super) fn act(app: &mut App, is: impl Fn(&Act) -> bool) {
    let at = act_at(app, is);
    run_more(app, &format!("{}\nwait 3", click("MouseLeft", at)));
}

/// The names of what there is to choose on the page, and whether each is
/// what's chosen.
fn choices(app: &mut App, is: impl Fn(&Act) -> bool) -> Vec<(String, bool)> {
    let world = app.world_mut();
    let mut options = world.query::<(&Act, &Children, Has<Prominent>)>();
    let mut texts = world.query::<&Text>();
    (options.iter(world))
        .filter(|(act, ..)| is(act))
        .map(|(_, children, chosen)| {
            let name = children
                .iter()
                .find_map(|child| texts.get(world, child).ok());
            (name.unwrap().0.clone(), chosen)
        })
        .collect()
}

fn group_at(app: &mut App, item: ItemState) -> Vec2 {
    let key = app
        .world()
        .resource::<Content>()
        .item_of(item)
        .unwrap()
        .first_state;
    let mut groups = app
        .world_mut()
        .query::<(&CatalogGroup, &UiGlobalTransform)>();
    groups
        .iter(app.world())
        .find(|(group, _)| group.kind == key)
        .unwrap()
        .1
        .translation
}

pub(super) fn mine_at(app: &mut App, item: ItemState) -> Vec2 {
    entry_at(app, ListSource::Inventory(Owner::LocalPlayer), item)
}

pub(super) fn hotbar_slot_at(app: &mut App, index: usize) -> Vec2 {
    let mut slots = app.world_mut().query::<(&HotbarSlot, &UiGlobalTransform)>();
    slots
        .iter(app.world())
        .find(|(slot, _)| slot.0 == index)
        .unwrap()
        .1
        .translation
}

/// The middle of the player's inventory list.
fn my_list_at(app: &mut App) -> Vec2 {
    let mut lists = app.world_mut().query::<(&ItemList, &UiGlobalTransform)>();
    lists
        .iter(app.world())
        .find(|(list, _)| list.source == ListSource::Inventory(Owner::LocalPlayer))
        .unwrap()
        .1
        .translation
}

fn scrolled(app: &mut App) -> f32 {
    let mut lists = app.world_mut().query::<(&ItemList, &ScrollPosition)>();
    lists
        .iter(app.world())
        .find(|(list, _)| list.source == ListSource::Catalog)
        .unwrap()
        .1
        .y
}

fn scrollbars_shown(app: &mut App) -> usize {
    let mut bars = app
        .world_mut()
        .query_filtered::<&Visibility, With<Scrollbar>>();
    bars.iter(app.world())
        .filter(|visibility| **visibility != Visibility::Hidden)
        .count()
}

fn camera(app: &mut App) -> Vec3 {
    defaria_core::player::tests::local_eyes(app).translation
}

fn flying(app: &mut App) -> bool {
    let mut players = app.world_mut().query::<&Player>();
    players.single(app.world()).unwrap().flying
}

pub(super) fn click(button: &str, at: Vec2) -> String {
    format!("cursor {} {}\nwait 1\nhold {button} 1\nwait 1", at.x, at.y)
}

/// Pressing at `from`, moving to `to` and letting go there.
pub(super) fn drag(button: &str, from: Vec2, to: Vec2) -> String {
    format!(
        "cursor {} {}\nwait 1\npress {button}\nwait 1\ncursor {} {}\nwait 1\ncursor {} {}\nwait 1\nrelease {button}\nwait 2",
        from.x,
        from.y,
        (from.x + to.x) / 2.0,
        (from.y + to.y) / 2.0,
        to.x,
        to.y
    )
}

/// A game with the inventory open, the cursor locked first so closing
/// it locks it again.
pub(super) fn open_inventory() -> App {
    let mut app = test_game(Script::parse("camera 64.5 70 92.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    run_more(&mut app, "hold MouseLeft 1\nwait 1\nhold KeyE 1\nwait 3");
    assert!(is_open(&mut app));
    app
}

fn item(app: &App, id: &str) -> ItemState {
    app.world().resource::<Content>().default_item(id).unwrap()
}

/// The item for plain soil of `material` (`fixture:sand`, say).
fn soil(app: &App, material: &str) -> ItemState {
    let content = app.world().resource::<Content>();
    let soil = content.item("fixture:soil").unwrap();
    soil.state(&[("soil", material)]).unwrap()
}

/// E opens it and frees the cursor, the player stops moving, the
/// catalog scrolls under the wheel, and E closes it again.
#[test]
fn e_opens_and_closes_the_inventory() {
    let mut app = test_game(Script::parse("camera 64.5 70 92.5 0 0\nwait 2").unwrap());
    // Plenty of items, so the catalog scrolls: the fixture's, then
    // copies of planks.
    {
        let mut content = app.world_mut().resource_mut::<Content>();
        let planks = content.default_item("fixture:planks").unwrap();
        for i in 0..100 {
            let mut copy = content.item_state(planks).unwrap().clone();
            let mut kind = content.items[copy.item].clone();
            kind.id = format!("test:planks_{i}");
            kind.first_state = content.item_states.len() as u32;
            kind.state_count = 1;
            copy.item = content.items.len();
            content.items.push(kind);
            content.item_states.push(copy);
        }
    }
    settle(&mut app);
    run_more(&mut app, "hold MouseLeft 1\nwait 1");
    assert_eq!(cursor(&mut app), CursorGrabMode::Locked);
    assert!(flying(&mut app));

    run_more(&mut app, "hold KeyE 1\nwait 3");
    assert!(is_open(&mut app));
    assert_eq!(cursor(&mut app), CursorGrabMode::None);
    assert!(scrollbars_shown(&mut app) >= 1);

    // Walking keys and double-tapping Space do nothing now.
    let before = camera(&mut app);
    run_more(
        &mut app,
        "hold KeyW 20\nhold Space 2\nwait 2\nhold Space 2\nwait 2",
    );
    assert_eq!(camera(&mut app), before);
    assert!(flying(&mut app));

    // The wheel over the catalog scrolls it, and leaves the hotbar's
    // active slot alone.
    let stone = item(&app, "fixture:stone");
    let at = group_at(&mut app, stone);
    run_more(
        &mut app,
        &format!("cursor {} {}\nscroll -2\nwait 2", at.x, at.y),
    );
    let theme = app.world().resource::<UiTheme>();
    let row = theme.slot_size + theme.slot_gap;
    assert_eq!(scrolled(&mut app), 2.0 * row);

    // A page opens over it, and Back leads to it as it was.
    let planks = item(&app, "fixture:planks");
    let at = group_at(&mut app, planks);
    run_more(&mut app, &click("MouseLeft", at));
    assert!(in_catalog(&app));
    act(&mut app, |act| *act == Act::Back);
    assert_eq!(app.world().resource::<Page>().at, Looking::Nothing);
    assert_eq!(scrolled(&mut app), 2.0 * row);
    assert_eq!(group_at(&mut app, planks), at);
    assert_eq!(active(&mut app), ActiveSlot(0));

    run_more(&mut app, "hold KeyE 1\nwait 3");
    assert!(!is_open(&mut app));
    assert_eq!(cursor(&mut app), CursorGrabMode::Locked);
}

/// An item that comes in several variants is one tile. Its page names every
/// value of each thing that varies; choosing them changes only what's shown,
/// and that variant is the one the tile, the hotbar and the buttons give.
#[test]
fn every_variant_is_chosen_by_name_on_the_page() {
    let mut app = open_inventory();
    let content = app.world().resource::<Content>().clone();
    let catalog = ListSource::Catalog;
    let of = |app: &mut App| -> Vec<ItemState> {
        let kind = content.item("fixture:pickaxe").unwrap();
        let first = kind.first_state;
        (entries_of(app, catalog).into_iter())
            .filter(|item| (first..first + kind.state_count).contains(&item.0))
            .collect()
    };
    let search = search_boxes(&mut app)[1];
    run_more(&mut app, &click("MouseLeft", search));
    run_more(&mut app, "type pickaxe\nwait 3");
    let shown = of(&mut app);
    assert_eq!(shown.len(), 1, "one tile");
    let before = inventory(&mut app);
    let at = group_at(&mut app, shown[0]);
    run_more(&mut app, &format!("{}\nwait 3", click("MouseLeft", at)));
    let all = choices(&mut app, |act| matches!(act, Act::Catalog(_)));
    let mut chosen: Vec<&str> = (all.iter())
        .filter(|(_, chosen)| *chosen)
        .map(|(name, _)| name.as_str())
        .collect();
    chosen.sort();
    assert_eq!(chosen, ["Iron", "Oak"]);
    for name in ["Copper", "Stone", "Birch", "Spruce"] {
        assert!(all.iter().any(|(other, _)| other == name), "{all:?}");
    }

    let wanted = content.item("fixture:pickaxe").unwrap();
    let state = |head, handle| wanted.state(&[("head", head), ("handle", handle)]).unwrap();
    for (head, handle) in [
        ("fixture:copper", "fixture:oak"),
        ("fixture:copper", "fixture:birch"),
    ] {
        act(&mut app, |act| *act == Act::Catalog(state(head, handle)));
    }
    let birch = state("fixture:copper", "fixture:birch");
    assert_eq!(inventory(&mut app).entries(), before.entries());
    // Its slot there is an entry too, for the hotbar's keys.
    let at = entry_at(&mut app, catalog, birch);
    run_more(
        &mut app,
        &format!("cursor {} {}\nwait 2\nhold Digit9 1\nwait 2", at.x, at.y),
    );
    assert_eq!(hotbar(&mut app).0[8], Some(birch));
    act(&mut app, |act| matches!(act, Act::Take(_)));
    assert_eq!(inventory(&mut app).count(birch), 1);
    act(&mut app, |act| *act == Act::Back);
    // (The page's own slot is still there, out of sight.)
    assert!(of(&mut app).iter().all(|item| *item == birch));
}

/// Dropping the last of something closes its page, and the second click of a
/// double click does nothing to the list that's there then. The wheel scrolls
/// what's under it all the same.
#[test]
fn a_double_click_that_ends_a_page_stops_there() {
    let mut app = open_inventory();
    let stone = item(&app, "fixture:stone");
    let one = ItemStack::new(stone, 1);
    let world = crate::headless::server(&mut app);
    let mut bags = world.query::<&mut Inventory>();
    let mut bag = bags.single_mut(world).unwrap();
    let all = bag.count(stone);
    bag.remove(stone, all - 1);
    run_more(&mut app, "wait 3");
    let catalog = |app: &mut App| {
        let world = app.world_mut();
        let mut lists = world.query::<(&ItemList, &ScrollPosition)>();
        let mut lists = lists.iter(world);
        let (_, scroll) = lists
            .find(|(list, _)| list.source == ListSource::Catalog)
            .unwrap();
        scroll.y
    };
    open_carried(&mut app, one);
    run_more(&mut app, "wait 35");
    let at = act_at(&mut app, |act| matches!(act, Act::Drop(_)));
    // Over an entry of the catalog.
    let world = app.world_mut();
    let mut entries = world.query::<(&ListEntry, &ComputedNode, &UiGlobalTransform)>();
    let under = (entries.iter(world))
        .filter(|(entry, ..)| entry.source == ListSource::Catalog)
        .any(|(_, node, place)| Rect::from_center_size(place.translation, node.size).contains(at));
    assert!(under, "nothing's under the button");
    let once = click("MouseLeft", at);
    run_more(
        &mut app,
        &format!("{once}\nwait 3\nhold MouseLeft 1\nwait 2\nscroll -1\nwait 2"),
    );
    assert_eq!(app.world().resource::<Page>().at, Looking::Nothing);
    assert!(catalog(&mut app) > 0.0);
    run_more(&mut app, "wait 35\nhold MouseLeft 1\nwait 3");
    assert!(in_catalog(&app));
}

/// A page's own slot is an entry of the catalog too, but a click on it stays
/// where it is, tab and all.
#[test]
fn a_click_on_the_pages_own_slot_stays_there() {
    let mut app = open_inventory();
    let search = search_boxes(&mut app)[1];
    run_more(&mut app, &click("MouseLeft", search));
    run_more(&mut app, "type planks\nwait 3");
    let planks = item(&app, "fixture:planks");
    let at = group_at(&mut app, planks);
    run_more(&mut app, &format!("{}\nwait 3", click("MouseLeft", at)));
    act(&mut app, |act| *act == Act::Tab(Tab::Made));
    let world = app.world_mut();
    let mut slots =
        world.query_filtered::<(Entity, &ListEntry, &UiGlobalTransform), Without<CatalogGroup>>();
    let (_, _, at) = (slots.iter(world))
        .find(|(_, entry, _)| entry.source == ListSource::Catalog)
        .expect("the page's slot");
    let at = at.translation;
    run_more(&mut app, &format!("{}\nwait 3", click("MouseLeft", at)));
    assert_eq!(app.world().resource::<Page>().tab, Tab::Made);
}

/// What's picked in the pack is marked there for as long as its page is open,
/// and a tile of the catalog that's still there is the same one, which may be
/// under the pointer.
#[test]
fn a_pick_is_marked_while_its_page_is_open() {
    let mut app = open_inventory();
    let stone = item(&app, "fixture:stone");
    let marked = |app: &mut App| {
        let world = app.world_mut();
        let mut entries = world.query_filtered::<(&ListEntry, &ItemSlot), Without<CatalogGroup>>();
        (entries.iter(world))
            .filter(|(entry, _)| matches!(entry.source, ListSource::Inventory(_)))
            .filter(|(entry, slot)| entry.stack.item == stone && slot.selected)
            .count()
    };
    let at = mine_at(&mut app, stone);
    assert_eq!(marked(&mut app), 0);
    run_more(&mut app, &format!("{}\nwait 3", click("MouseLeft", at)));
    assert_eq!(marked(&mut app), 1);
    // The slot at the top of its page is as good as the one in the pack.
    let world = app.world_mut();
    let mut slots = world
        .query_filtered::<(&ListEntry, &ItemSlot, &UiGlobalTransform), Without<CatalogGroup>>();
    let (.., on_page) = (slots.iter(world))
        .find(|(entry, slot, _)| entry.stack.item == stone && !slot.selected)
        .expect("the page's slot");
    let Vec2 { x, y } = on_page.translation;
    run_more(
        &mut app,
        &format!("cursor {x} {y}\nwait 2\nhold Digit9 1\nwait 2"),
    );
    let world = app.world_mut();
    let bar = world.query_filtered::<&Hotbar, With<LocalPlayer>>();
    let bound = { bar }.single(world).unwrap().0[8];
    assert_eq!(bound, Some(stone));
    act(&mut app, |act| *act == Act::Back);
    assert_eq!(marked(&mut app), 0);

    let planks = item(&app, "fixture:planks");
    let tile = |app: &mut App| {
        let content = app.world().resource::<Content>().clone();
        let kind = content.item_of(planks).unwrap().first_state;
        let mut groups = app.world_mut().query::<(Entity, &CatalogGroup)>();
        (groups.iter(app.world()))
            .find(|(_, group)| group.kind == kind)
            .unwrap()
            .0
    };
    let before = tile(&mut app);
    let search = search_boxes(&mut app)[1];
    run_more(&mut app, &click("MouseLeft", search));
    run_more(&mut app, "type plan\nwait 3");
    assert_eq!(tile(&mut app), before);
}

/// A search finds variants by name: an item's tile is of one that matches,
/// and how many do is on it. Its page has them all.
#[test]
fn a_search_finds_variants_in_the_catalog() {
    let mut app = open_inventory();
    let search = search_boxes(&mut app)[1];
    run_more(&mut app, &click("MouseLeft", search));
    run_more(&mut app, "type material:bl\nwait 3");
    let glass = item(&app, "fixture:stained_glass");
    let content = app.world().resource::<Content>().clone();
    let kind = content.item_of(glass).unwrap();
    let (key, states) = (kind.first_state, kind.state_count);
    let mut groups = app.world_mut().query::<(&CatalogGroup, &ListEntry)>();
    let (group, entry) = (groups.iter(app.world()))
        .find(|(group, _)| group.kind == key)
        .unwrap();
    assert_eq!(group.count, 2);
    let blues = ["fixture:black_glass", "fixture:blue_glass"]
        .map(|color| kind.state(&[("color", color)]).unwrap());
    assert!(blues.contains(&entry.stack.item));
    let at = group_at(&mut app, glass);
    run_more(&mut app, &format!("{}\nwait 3", click("MouseLeft", at)));
    let all = choices(&mut app, |act| matches!(act, Act::Catalog(_)));
    assert_eq!(all.len(), states as usize);
    // They all fit, with what it's like.
    let mut pages = app
        .world_mut()
        .query_filtered::<&ComputedNode, With<PageNodes>>();
    let page = pages.single(app.world()).unwrap();
    assert_eq!(max_scroll(page), 0.0);
    // Back to what was found.
    act(&mut app, |act| *act == Act::Back);
    assert_eq!(group_at(&mut app, glass), at);
}

/// In the catalog a click only opens the page, where buttons take one, a few
/// or many; a right click takes a few at once, and Shift many, without it.
/// What's carried is never thrown away by a click.
#[test]
fn clicks_take_items_from_the_catalog() {
    let mut app = open_inventory();
    let sand = soil(&app, "fixture:sand");
    let gravel = soil(&app, "fixture:gravel");
    let start = inventory(&mut app).count(sand);
    let at = catalog_at(&mut app, sand);
    run_more(&mut app, &click("MouseRight", at));
    assert_eq!(inventory(&mut app).count(sand), start + CATALOG_HALF);
    run_more(&mut app, "press ShiftLeft\nwait 1");
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "release ShiftLeft\nwait 1");
    let have = start + CATALOG_HALF + CATALOG_BATCH;
    assert_eq!(inventory(&mut app).count(sand), have);
    assert_eq!(app.world().resource::<Page>().at, Looking::Nothing);

    let at = catalog_at(&mut app, gravel);
    run_more(&mut app, &format!("{}\nwait 3", click("MouseLeft", at)));
    assert!(in_catalog(&app));
    assert_eq!(inventory(&mut app).count(gravel), 0);
    let mut had = 0;
    for count in [1, CATALOG_HALF, CATALOG_BATCH] {
        act(
            &mut app,
            |act| matches!(act, Act::Take(stack) if stack.count == count),
        );
        had += count;
        assert_eq!(inventory(&mut app).count(gravel), had);
    }

    for button in ["MouseLeft", "MouseRight"] {
        let mine = mine_at(&mut app, sand);
        run_more(&mut app, &format!("{}\nwait 2", click(button, mine)));
        assert_eq!(inventory(&mut app).count(sand), have, "{button}");
    }
    assert_eq!(app.world().resource::<Page>().at, Looking::Carried);
}

/// The catalog gives a unique item one at a time, however it's asked for:
/// each is an entry of its own.
#[test]
fn the_catalog_gives_one_of_a_unique_item() {
    let mut app = open_inventory();
    let wrench = item(&app, "fixture:wrench");
    let have = |app: &mut App| inventory(app).count(wrench);
    let start = have(&mut app);
    let search = format!(
        "{}\ntype wrench\nwait 3",
        click("MouseLeft", search_boxes(&mut app)[1])
    );
    run_more(&mut app, &search);
    let (at, to) = (catalog_at(&mut app, wrench), my_list_at(&mut app));
    run_more(&mut app, "press ShiftLeft\nwait 1");
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "release ShiftLeft\nwait 1");
    assert_eq!(have(&mut app), start + 1, "Shift");
    run_more(&mut app, &click("MouseRight", at));
    assert_eq!(have(&mut app), start + 2, "right click");
    run_more(&mut app, &drag("MouseLeft", at, to));
    assert_eq!(have(&mut app), start + 3, "a drag");
    // The server holds a client that asks for more to it.
    let asked = Transfer::Catalog {
        kind: ItemStack::one(wrench),
        count: u32::MAX,
        to_player: true,
    };
    app.world_mut()
        .write_message(ToServer(ClientMessage::Transfer(asked)));
    run_more(&mut app, "wait 3");
    assert_eq!(have(&mut app), start + 4, "asking for them all");
}

/// Dragging: catalog items onto the inventory list (a batch) and onto a
/// hotbar slot (it goes there); hotbar slots onto each other (they
/// swap) and off the hotbar (cleared); and the number keys over an
/// entry put it in the hotbar.
#[test]
fn dragging_moves_items_and_fills_the_hotbar() {
    let mut app = open_inventory();
    let (glass, stone, dirt) = (
        soil(&app, "fixture:gravel"),
        item(&app, "fixture:stone"),
        soil(&app, "fixture:dirt"),
    );
    let (from, to) = (catalog_at(&mut app, glass), my_list_at(&mut app));
    run_more(&mut app, &drag("MouseLeft", from, to));
    assert_eq!(inventory(&mut app).count(glass), 1);
    run_more(&mut app, &drag("MouseRight", from, to));
    assert_eq!(inventory(&mut app).count(glass), 1 + CATALOG_HALF);
    let all = drag("MouseLeft", from, to);
    run_more(
        &mut app,
        &format!("press ShiftLeft\n{all}\nrelease ShiftLeft\nwait 1"),
    );
    let have = 1 + CATALOG_HALF + CATALOG_BATCH;
    assert_eq!(inventory(&mut app).count(glass), have);

    // Back to the catalog: half of it, and then the rest. A hotbar slot that
    // names it stays, so it's got again after.
    run_more(&mut app, "wait 1");
    let mine = mine_at(&mut app, glass);
    run_more(&mut app, &drag("MouseRight", mine, from));
    assert_eq!(inventory(&mut app).count(glass), have - have.div_ceil(2));
    let mine = mine_at(&mut app, glass);
    run_more(&mut app, &drag("MouseLeft", mine, from));
    assert_eq!(inventory(&mut app).count(glass), 0);
    run_more(&mut app, &drag("MouseLeft", from, to));
    let have = 1;

    let slot_9 = hotbar_slot_at(&mut app, 8);
    run_more(&mut app, &drag("MouseLeft", from, slot_9));
    assert_eq!(hotbar(&mut app).0[8], Some(glass));
    assert_eq!(inventory(&mut app).count(glass), have);

    let (slot_1, slot_2) = (hotbar_slot_at(&mut app, 0), hotbar_slot_at(&mut app, 1));
    run_more(&mut app, &drag("MouseLeft", slot_1, slot_2));
    assert_eq!(hotbar(&mut app).0[..2], [Some(dirt), Some(stone)]);
    run_more(&mut app, &drag("MouseLeft", slot_1, to));
    assert_eq!(hotbar(&mut app).0[0], None);
    assert_eq!(inventory(&mut app).count(dirt), STARTING_COUNT);

    // Digit 3 over the glass in the inventory: slot 3 gets glass (and
    // slot 9 loses it), and the active slot (1) stays.
    let mine = mine_at(&mut app, glass);
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 1\nhold Digit3 1\nwait 2",
            mine.x, mine.y
        ),
    );
    assert_eq!(hotbar(&mut app).0[2], Some(glass));
    assert_eq!(hotbar(&mut app).0[8], None);
    assert_eq!(active(&mut app), ActiveSlot(0));
}

/// A drag that comes back where it started isn't a click: nothing
/// moves. A click that wobbles a pixel or two still is one.
#[test]
fn a_drag_back_to_the_start_moves_nothing() {
    let mut app = open_inventory();
    let sand = soil(&app, "fixture:sand");
    let start = inventory(&mut app).count(sand);
    let at = catalog_at(&mut app, sand);
    let away = at + Vec2::new(0.0, 200.0);
    run_more(
        &mut app,
        &format!(
            // A first small step, as a real mouse makes, then away and
            // back.
            "cursor {} {}\nwait 1\npress MouseRight\nwait 1\ncursor {} {}\nwait 1\ncursor {} {}\nwait 1\ncursor {} {}\nwait 1\nrelease MouseRight\nwait 2",
            at.x,
            at.y,
            at.x + 2.0,
            at.y + 1.0,
            away.x,
            away.y,
            at.x,
            at.y
        ),
    );
    assert_eq!(inventory(&mut app).count(sand), start);
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 1\npress MouseLeft\nwait 1\ncursor {} {}\nwait 1\nrelease MouseLeft\nwait 2",
            at.x,
            at.y,
            at.x + 2.0,
            at.y + 1.0
        ),
    );
    assert!(in_catalog(&app));
}

/// Dragging hotbar slots: a right drag does nothing (not even away and
/// back), and a left drag that swaps two slots leaves the active slot
/// as it was.
#[test]
fn dragging_hotbar_slots_keeps_what_is_in_hand() {
    let mut app = open_inventory();
    let before = hotbar(&mut app);
    let (slot_3, slot_7) = (hotbar_slot_at(&mut app, 2), hotbar_slot_at(&mut app, 6));
    run_more(&mut app, &drag("MouseRight", slot_3, slot_7));
    let away = slot_3 - Vec2::new(0.0, 200.0);
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 1\npress MouseRight\nwait 1\ncursor {} {}\nwait 1\ncursor {} {}\nwait 1\nrelease MouseRight\nwait 2",
            slot_3.x, slot_3.y, away.x, away.y, slot_3.x, slot_3.y
        ),
    );
    assert_eq!(hotbar(&mut app), before);
    let (slot_1, slot_8) = (hotbar_slot_at(&mut app, 0), hotbar_slot_at(&mut app, 7));
    run_more(&mut app, &drag("MouseLeft", slot_8, slot_1));
    assert_eq!(hotbar(&mut app).0[0], before.0[7]);
    assert_eq!(hotbar(&mut app).0[7], before.0[0]);
    assert_eq!(active(&mut app), ActiveSlot(0));
}

/// A click on a hotbar slot that moves a pixel or two on the frame
/// it's let go is still a click: the slot is made active, not cleared.
#[test]
fn a_jittery_click_keeps_the_hotbar_slot() {
    let mut app = open_inventory();
    let before = hotbar(&mut app);
    let slot_3 = hotbar_slot_at(&mut app, 2);
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 1\npress MouseLeft\nwait 1\ncursor {} {}\nrelease MouseLeft\nwait 2",
            slot_3.x,
            slot_3.y,
            slot_3.x + 2.0,
            slot_3.y
        ),
    );
    assert_eq!(hotbar(&mut app), before);
    assert_eq!(active(&mut app), ActiveSlot(2));
}

/// The lists are full on the first frame the screen shows.
#[test]
fn lists_are_full_when_the_screen_opens() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    settle(&mut app);
    run_more(&mut app, "hold MouseLeft 1\nwait 1\npress KeyE");
    assert!(is_open(&mut app));
    let mut entries = app.world_mut().query::<&ListEntry>();
    assert!(entries.iter(app.world()).count() > 0);
}

/// With the screen open, clicking a hotbar slot makes it active, and
/// right clicking clears it.
#[test]
fn hotbar_slots_are_clicked_in_the_screen() {
    let mut app = open_inventory();
    let slot_3 = hotbar_slot_at(&mut app, 2);
    run_more(&mut app, &click("MouseLeft", slot_3));
    assert_eq!(active(&mut app), ActiveSlot(2));
    assert!(hotbar(&mut app).0[2].is_some());
    run_more(&mut app, &click("MouseRight", slot_3));
    assert_eq!(hotbar(&mut app).0[2], None);
}

/// Escape closes it too and locks the cursor again.
#[test]
fn escape_closes_the_inventory() {
    let mut app = open_inventory();
    run_more(&mut app, "hold Escape 1\nwait 2");
    assert!(!is_open(&mut app));
    assert_eq!(cursor(&mut app), CursorGrabMode::Locked);
}

/// While playing, the pointer doesn't reach the HUD: right clicking
/// with the cursor over a hotbar slot doesn't clear it.
#[test]
fn the_hotbar_isnt_clicked_while_playing() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    settle(&mut app);
    let before = hotbar(&mut app);
    let slot_2 = hotbar_slot_at(&mut app, 1);
    run_more(&mut app, &click("MouseLeft", slot_2));
    assert_eq!(cursor(&mut app), CursorGrabMode::Locked);
    run_more(&mut app, &click("MouseRight", slot_2));
    assert_eq!(hotbar(&mut app), before);
    let mut slots = app
        .world_mut()
        .query::<(&HotbarSlot, &bevy::picking::hover::Hovered)>();
    assert!(slots.iter(app.world()).all(|(_, hovered)| !hovered.get()));
}

/// E doesn't open the inventory over another screen.
#[test]
fn e_does_nothing_while_another_screen_is_open() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    settle(&mut app);
    app.world_mut().spawn(UiScreen);
    run_more(&mut app, "hold KeyE 1\nwait 2");
    assert!(!is_open(&mut app));
}

/// In survival the screen is just what's carried: no catalog, and
/// clicking an entry moves nothing.
#[test]
fn survival_has_no_catalog() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "hold MouseLeft 1\nwait 1\nhold KeyC 1\nwait 2\nhold KeyE 1\nwait 3",
    );
    assert!(is_open(&mut app));
    let mut lists = app.world_mut().query::<&ItemList>();
    let sources: Vec<ListSource> = lists.iter(app.world()).map(|list| list.source).collect();
    assert_eq!(sources, [ListSource::Inventory(Owner::LocalPlayer)]);
    let before = inventory(&mut app);
    let stone = item(&app, "fixture:stone");
    let at = mine_at(&mut app, stone);
    run_more(&mut app, &click("MouseLeft", at));
    assert_eq!(inventory(&mut app), before);
}

/// Both lists group their items under headings: the catalog all four
/// of the fixture's, the inventory those of what's carried.
/// A list's children in the order they're drawn: `#Name` for a
/// heading, the item's name for an entry; and their entities.
fn shown(app: &mut App, source: ListSource) -> (Vec<String>, Vec<Entity>) {
    let mut lists = app.world_mut().query::<(&ItemList, &Children)>();
    let children: Vec<Entity> = lists
        .iter(app.world())
        .find(|(list, _)| list.source == source)
        .map(|(_, children)| children.iter().collect())
        .unwrap();
    let content = app.world().resource::<Content>();
    let names = children
        .iter()
        .map(|&child| {
            if let Some(entry) = app.world().get::<ListEntry>(child) {
                content.item_name(entry.stack.item).unwrap().to_owned()
            } else {
                format!("#{}", app.world().get::<Text>(child).unwrap().0)
            }
        })
        .collect();
    (names, children)
}

/// What the player's list should show, from the model.
fn expected(app: &mut App) -> Vec<String> {
    let content = app.world().resource::<Content>().clone();
    let entries = sorted_entries(&content, &inventory(app), SortItems::Kind);
    defaria_client::inventory_screen::list::sections(&content, entries)
        .into_iter()
        .flat_map(|section| {
            let heading = section.category.map_or("Other".to_owned(), |index| {
                content.categories[index].name.clone()
            });
            std::iter::once(format!("#{heading}")).chain(
                section
                    .entries
                    .into_iter()
                    .map(|stack| content.item_name(stack.item).unwrap().to_owned()),
            )
        })
        .collect()
}

/// The player's list stays in step with the inventory, in order:
/// a count changing keeps the same entities; a category emptied and
/// filled again (Building, between Natural and Lighting) comes back in
/// its place.
#[test]
fn lists_stay_in_order_as_the_inventory_changes() {
    let mut app = open_inventory();
    let mine = ListSource::Inventory(Owner::LocalPlayer);
    let (names, entities) = shown(&mut app, mine);
    assert_eq!(names, expected(&mut app));

    // More stone: same entities, same order.
    let stone = item(&app, "fixture:stone");
    let at = catalog_at(&mut app, stone);
    run_more(&mut app, &click("MouseRight", at));
    let (names, again) = shown(&mut app, mine);
    assert_eq!(names, expected(&mut app));
    assert_eq!(again, entities);

    // Empty Building (planks and the stone slab), then add planks back.
    let (planks, slab) = (
        item(&app, "fixture:planks"),
        item(&app, "fixture:slab(fixture:stone)"),
    );
    let change = |app: &mut App, change: &dyn Fn(&mut Inventory)| {
        let server = crate::headless::server(app);
        let mut players =
            server.query_filtered::<&mut Inventory, With<defaria_core::player::Player>>();
        change(&mut players.single_mut(server).unwrap());
        run_more(app, "wait 2");
    };
    change(&mut app, &|inventory| {
        let (p, s) = (inventory.count(planks), inventory.count(slab));
        inventory.remove(planks, p);
        inventory.remove(slab, s);
    });
    let (names, _) = shown(&mut app, mine);
    assert!(!names.contains(&"#Building".to_owned()), "{names:?}");
    assert_eq!(names, expected(&mut app));
    let content = app.world().resource::<Content>().clone();
    change(&mut app, &|inventory| {
        inventory.add(&content, defaria_core::inventory::ItemStack::one(planks));
    });
    let (names, _) = shown(&mut app, mine);
    assert_eq!(names, expected(&mut app));
    let position = |name: &str| names.iter().position(|n| n == name).unwrap();
    assert!(position("#Natural") < position("#Building"));
    assert!(position("#Building") < position("#Lighting"));
}

#[test]
fn lists_show_category_headings() {
    let mut app = open_inventory();
    let mut headings = app
        .world_mut()
        .query_filtered::<(&Text, &ChildOf), With<defaria_client::inventory_screen::list::ListHeading>>(
        );
    let found: Vec<(String, Entity)> = headings
        .iter(app.world())
        .map(|(text, parent)| (text.0.clone(), parent.parent()))
        .collect();
    let mut lists = app.world_mut().query::<(Entity, &ItemList)>();
    let catalog = lists
        .iter(app.world())
        .find(|(_, list)| list.source == ListSource::Catalog)
        .unwrap()
        .0;
    let names = |of_catalog: bool| -> Vec<&str> {
        found
            .iter()
            .filter(|(_, parent)| (*parent == catalog) == of_catalog)
            .map(|(name, _)| name.as_str())
            .collect()
    };
    assert_eq!(
        names(true),
        [
            "Natural",
            "Materials",
            "Building",
            "Lighting",
            "Machines",
            "Tools"
        ]
    );
    // The new player's hotbar items: natural blocks, building blocks
    // and lamps.
    assert_eq!(names(false), ["Natural", "Building", "Lighting"]);
}

fn entries_of(app: &mut App, source: ListSource) -> Vec<ItemState> {
    let mut entries = app.world_mut().query::<&ListEntry>();
    entries
        .iter(app.world())
        .filter(|entry| entry.source == source)
        .map(|entry| entry.stack.item)
        .collect()
}

fn heading_texts(app: &mut App) -> Vec<String> {
    let mut headings = app
        .world_mut()
        .query_filtered::<&Text, With<defaria_client::inventory_screen::list::ListHeading>>();
    headings
        .iter(app.world())
        .map(|text| text.0.clone())
        .collect()
}

/// Where the search box of the left half is, and of the right.
pub(super) fn search_boxes(app: &mut App) -> [Vec2; 2] {
    let mut boxes = app
        .world_mut()
        .query_filtered::<&UiGlobalTransform, With<SearchBox>>();
    let mut at: Vec<Vec2> = (boxes.iter(app.world()).map(|at| at.translation)).collect();
    at.sort_by(|a, b| a.x.total_cmp(&b.x));
    at.try_into().unwrap()
}

/// Typing in a search box narrows the list in its half as you type, with
/// the screen staying open and the game's keys typed rather than acted on
/// (a digit over an entry doesn't put it in the hotbar); a search that
/// matches nothing says so; and the next time the screen opens it's
/// cleared.
#[test]
fn searching_narrows_the_lists() {
    let mut app = open_inventory();
    let catalog = ListSource::Catalog;
    let mine = ListSource::Inventory(Owner::LocalPlayer);
    let all = entries_of(&mut app, catalog).len();
    let all_mine = entries_of(&mut app, mine).len();
    let [left, right] = search_boxes(&mut app);
    run_more(&mut app, &click("MouseLeft", right));
    run_more(&mut app, "type stone\nwait 2");
    let content = app.world().resource::<Content>().clone();
    let named = |items: &[ItemState], word: &str| {
        items.iter().all(|&item| {
            content
                .item_name(item)
                .unwrap()
                .to_lowercase()
                .contains(word)
        })
    };
    let stones = entries_of(&mut app, catalog);
    assert!(!stones.is_empty() && stones.len() < all && named(&stones, "stone"));
    assert_eq!(entries_of(&mut app, mine).len(), all_mine);

    // With the pointer over an entry, a digit is typed: the hotbar
    // stays as it was.
    let before = hotbar(&mut app);
    let over = entry_at(&mut app, catalog, stones[0]);
    run_more(
        &mut app,
        &format!("cursor {} {}\nwait 2\ntype 2\nwait 2", over.x, over.y),
    );
    assert_eq!(hotbar(&mut app), before);
    assert!(
        entries_of(&mut app, catalog).is_empty(),
        "\"stone2\" matches nothing"
    );
    run_more(&mut app, "hold Backspace 1\nwait 2");

    // The other box narrows what the player carries.
    run_more(&mut app, &click("MouseLeft", left));
    run_more(&mut app, "type stone\nwait 2");
    let carried = entries_of(&mut app, mine);
    assert_eq!(carried.len(), 2, "stone and stone slab");
    assert!(named(&carried, "stone"));
    assert_eq!(entries_of(&mut app, catalog).len(), stones.len());

    // Erased back to nothing, the player's list widens in place, in
    // order; then narrow it again.
    run_more(&mut app, &"hold Backspace 1\nwait 1\n".repeat(5));
    run_more(&mut app, "wait 2");
    assert_eq!(shown(&mut app, mine).0, expected(&mut app));
    run_more(&mut app, "type stone\nwait 2");

    // Typing goes on, and the screen stays open.
    run_more(&mut app, "hold Space 1\nwait 1\ntype slab\nwait 2");
    assert!(is_open(&mut app));
    assert_eq!(entries_of(&mut app, mine).len(), 1);

    run_more(&mut app, "type zzz\nwait 2");
    assert!(entries_of(&mut app, mine).is_empty());
    assert!(heading_texts(&mut app).contains(&"No items match".to_owned()));

    run_more(&mut app, "hold Escape 1\nwait 2\nhold KeyE 1\nwait 3");
    assert_eq!(entries_of(&mut app, catalog).len(), all);
}

/// In survival, clicking an item opens its page, whose button drops one; the
/// sort chosen is there the next time the screen opens.
#[test]
fn a_picked_item_is_dropped_and_the_sort_lasts() {
    let mut app = test_game(Script::parse("camera 64.5 70 92.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    let open = "hold KeyE 1\nwait 3";
    run_more(&mut app, "hold MouseLeft 1\nwait 1\nhold KeyC 1\nwait 2");
    run_more(&mut app, open);
    let content = app.world().resource::<Content>().clone();
    let stone = content.default_item("fixture:stone").unwrap();
    let before = inventory(&mut app).count(stone);
    let at = mine_at(&mut app, stone);
    run_more(&mut app, &click("MouseLeft", at));
    assert_eq!(inventory(&mut app).count(stone), before, "only picked");
    let at = act_at(
        &mut app,
        |act| matches!(act, Act::Drop(one) if one.count == 1),
    );
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 2");
    assert_eq!(inventory(&mut app).count(stone), before - 1);

    let sorted = |button: &SortButton| button.0 == SortItems::Heaviest;
    let at = button_at(&mut app, sorted);
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "hold Escape 1\nwait 2");
    run_more(&mut app, open);
    let heaviest = sorted_entries(&content, &inventory(&mut app), SortItems::Heaviest);
    let heaviest: Vec<String> = (heaviest.iter())
        .map(|stack| content.item_name(stack.item).unwrap().to_owned())
        .collect();
    let mine = ListSource::Inventory(Owner::LocalPlayer);
    assert_eq!(shown(&mut app, mine).0, heaviest, "and no headings");
    // It opens on the list, whatever page was open.
    assert_eq!(app.world().resource::<Page>().at, Looking::Nothing);
}

pub(super) fn trash_prompt(app: &mut App) -> Option<ItemStack> {
    let mut prompts = app.world_mut().query::<&TrashPrompt>();
    let open = prompts.iter(app.world()).next();
    open.map(|prompt| prompt.stack.clone())
}

/// Where the trash prompt's button for `count` is.
pub(super) fn trash_at(app: &mut App, count: u32) -> Vec2 {
    button_at(app, |button: &TrashCount| button.0 == count)
}

/// Clicking a button that closes the trash prompt, and waiting out the
/// time a second click does nothing.
pub(super) fn close_with(at: Vec2) -> String {
    format!("{}\nwait 35", click("MouseLeft", at))
}

pub(super) fn named_at(app: &mut App, name: &str) -> Vec2 {
    button_at(app, |named: &Name| named.as_str() == name)
}

/// A game with a floor under the player, who'd fall to their death once
/// in survival.
fn on_a_floor() -> App {
    let script = "camera 64.5 70 92.5 0 0\nfill 62 67 90 67 67 95 stone\nwait 2";
    test_game(Script::parse(script).unwrap())
}

/// Trashing takes a second, separate click: opening the prompt, clicking
/// twice, keeping, Escape and closing the inventory all lose nothing. The
/// buttons then trash as many as they say, with nothing left lying.
#[test]
fn trashing_the_picked_item_has_to_be_confirmed() {
    use defaria_server::dropped_item::DroppedItem;

    let mut app = on_a_floor();
    settle(&mut app);
    run_more(
        &mut app,
        "hold MouseLeft 1\nwait 1\nhold KeyC 1\nwait 2\nhold KeyE 1\nwait 3",
    );
    let stone = item(&app, "fixture:stone");
    let before = inventory(&mut app);
    let had = before.count(stone);
    let at = mine_at(&mut app, stone);
    run_more(&mut app, &click("MouseLeft", at));

    let open = click("MouseLeft", named_at(&mut app, "Trash"));
    // Clicked twice, it's still only asking.
    run_more(&mut app, &format!("{open}\n{open}"));
    assert_eq!(trash_prompt(&mut app), Some(ItemStack::new(stone, had)));
    let keep = named_at(&mut app, "Keep");
    run_more(&mut app, &close_with(keep));
    assert_eq!(trash_prompt(&mut app), None);
    assert!(is_open(&mut app));

    run_more(&mut app, &open);
    // Pressed again some other way, there's still the one.
    let mut buttons = app.world_mut().query::<(Entity, &Name)>();
    let button = buttons
        .iter(app.world())
        .find(|(_, name)| name.as_str() == "Trash");
    let entity = button.unwrap().0;
    app.world_mut().trigger(Activate { entity });
    run_more(&mut app, "wait 1");
    let mut prompts = app.world_mut().query::<&TrashPrompt>();
    assert_eq!(prompts.iter(app.world()).count(), 1);
    let all = trash_at(&mut app, had);
    // Neither is another button of the mouse, nor letting go elsewhere.
    run_more(&mut app, &click("MouseRight", all));
    run_more(&mut app, &drag("MouseLeft", all, Vec2::new(4.0, 4.0)));
    assert!(trash_prompt(&mut app).is_some());
    run_more(&mut app, "hold Escape 1\nwait 2");
    assert_eq!(trash_prompt(&mut app), None);
    assert!(is_open(&mut app), "Escape goes back to the inventory");

    run_more(&mut app, &open);
    assert!(trash_prompt(&mut app).is_some());
    run_more(&mut app, "hold KeyE 1\nwait 3");
    assert_eq!(trash_prompt(&mut app), None);
    assert!(!is_open(&mut app));
    assert_eq!(inventory(&mut app), before, "nothing's gone yet");

    run_more(&mut app, "hold KeyE 1\nwait 3");
    let at = mine_at(&mut app, stone);
    run_more(&mut app, &click("MouseLeft", at));
    let mut left = had;
    for count in [1, (had - 1).div_ceil(2)] {
        run_more(&mut app, &open);
        let at = trash_at(&mut app, count);
        run_more(&mut app, &close_with(at));
        left -= count;
        assert_eq!(trash_prompt(&mut app), None);
        assert_eq!(inventory(&mut app).count(stone), left);
    }
    run_more(&mut app, &open);
    let at = trash_at(&mut app, left);
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 2");
    let mut expected = before;
    assert!(expected.remove(stone, had));
    assert_eq!(inventory(&mut app), expected, "the rest is as it was");
    let world = crate::headless::server(&mut app);
    assert_eq!(world.query::<&DroppedItem>().iter(world).count(), 0);
}

/// A bucket of water is what's trashed, not the empty one beside it.
#[test]
fn trashing_a_filled_bucket_leaves_the_empty_one() {
    let mut app = on_a_floor();
    settle(&mut app);
    run_more(
        &mut app,
        "give bucket 1\ngive bucket 1 water 0.5\nwait 3\nhold MouseLeft 1\nwait 1\n\
         hold KeyC 1\nwait 2\nhold KeyE 1\nwait 3",
    );
    let bucket = item(&app, "fixture:bucket");
    let buckets = |app: &mut App| -> Vec<ItemStack> {
        let carried = inventory(app);
        let entries = carried.entries().iter();
        (entries.filter(|stack| stack.item == bucket).cloned()).collect()
    };
    let had = buckets(&mut app);
    assert_eq!(had.len(), 2);
    let full = had.iter().find(|stack| stack.data.fluid.is_some());
    let full = full.unwrap().clone();
    open_carried(&mut app, full.clone());
    run_more(&mut app, "wait 2");
    let at = named_at(&mut app, "Trash");
    run_more(&mut app, &click("MouseLeft", at));
    assert_eq!(trash_prompt(&mut app), Some(full.clone()));
    let mut texts = app.world_mut().query::<&Text>();
    let says = |text: &Text| text.0 == "The 500 L of Water in it goes too.";
    assert!(texts.iter(app.world()).any(says));
    let keep = named_at(&mut app, "Keep");
    run_more(&mut app, &close_with(keep));
    assert_eq!(trash_prompt(&mut app), None);
    assert_eq!(buckets(&mut app), had);

    run_more(&mut app, &click("MouseLeft", at));
    assert_eq!(trash_prompt(&mut app), Some(full));
    let at = trash_at(&mut app, 1);
    run_more(&mut app, &close_with(at));
    assert_eq!(buckets(&mut app), [ItemStack::one(bucket)]);
}

/// Clicking the prompt's button twice doesn't click the item that was under
/// it. A while later it can be clicked again.
#[test]
fn a_double_click_on_the_prompt_stops_there() {
    let mut app = open_inventory();
    let content = app.world().resource::<Content>().clone();
    let world = crate::headless::server(&mut app);
    let mut bags = world.query::<&mut Inventory>();
    let mut bag = bags.single_mut(world).unwrap();
    for index in 0..content.item_states.len() as u32 {
        bag.add(&content, ItemStack::new(ItemState(index), 5));
    }
    let stone = item(&app, "fixture:stone");
    run_more(&mut app, "wait 3");
    let shown = inventory(&mut app).latest(stone).unwrap().clone();
    open_carried(&mut app, shown.clone());
    run_more(&mut app, "wait 3");
    let before = inventory(&mut app);
    let at = named_at(&mut app, "Trash");
    run_more(&mut app, &click("MouseLeft", at));
    // On an item under the button.
    let keep = named_at(&mut app, "Keep");
    let mut entries = app.world_mut().query::<(&ListEntry, &UiGlobalTransform)>();
    let under = (entries.iter(app.world()))
        .filter(|(entry, _)| entry.source != ListSource::Catalog)
        .map(|(_, place)| place.translation)
        .min_by(|a, b| a.distance(keep).total_cmp(&b.distance(keep)))
        .unwrap();
    assert!((under - keep).abs().max_element() < 30.0, "{under} {keep}");
    let at = keep + (under - keep).clamp(Vec2::new(-28.0, -14.0), Vec2::new(28.0, 14.0));
    let once = click("MouseLeft", at);
    run_more(&mut app, &format!("{once}\n{once}\nwait 3"));
    assert_eq!(trash_prompt(&mut app), None);
    assert_eq!(inventory(&mut app), before);
    let picked = |app: &App| app.world().resource::<PickedItem>().0.clone();
    assert_eq!(picked(&app), Some(shown.clone()));
    run_more(&mut app, &format!("wait 35\n{once}\nwait 3"));
    assert_ne!(picked(&app), Some(shown));
}

/// On a slow connection, with another player there: what arrives while
/// the player's asked, or while the answer's on its way, is kept, two
/// clicks trash once, and the other player loses nothing.
#[test]
fn trashing_on_a_delayed_connection_takes_only_what_was_confirmed() {
    use crate::headless::{Conditions, test_multiplayer_over};
    use defaria_core::content::fixture;

    let conditions = Conditions {
        delay: 6,
        ..default()
    };
    let mut game = test_multiplayer_over(2, conditions);
    game.settle();
    game.run(0, "hold KeyC 1\nwait 16\nhold KeyE 1\nwait 3");
    let stone = item(&game.clients[0], "fixture:stone");
    let had = inventory(&mut game.clients[0]).count(stone);
    let theirs = inventory(&mut game.clients[1]);
    // The survival player's the first client's.
    let give = |game: &mut crate::headless::Multiplayer, count| {
        let world = game.server.world_mut();
        let mut players = world.query::<(&mut Inventory, &GameMode)>();
        let mut players = players.iter_mut(world);
        let (mut bag, _) = players.find(|(_, mode)| !mode.is_creative()).unwrap();
        assert_eq!(bag.add(fixture(), ItemStack::new(stone, count)), None);
    };
    let at = mine_at(&mut game.clients[0], stone);
    game.run(0, &click("MouseLeft", at));
    let at = named_at(&mut game.clients[0], "Trash");
    game.run(0, &click("MouseLeft", at));
    give(&mut game, 3);
    game.run(0, "wait 16");
    let client = &mut game.clients[0];
    assert_eq!(inventory(client).count(stone), had + 3);
    assert_eq!(trash_prompt(client), Some(ItemStack::new(stone, had)));

    let at = trash_at(client, had);
    let once = click("MouseLeft", at);
    game.run(0, &format!("{once}\n{once}"));
    give(&mut game, 2);
    game.run(0, "wait 20");
    let client = &mut game.clients[0];
    assert_eq!(inventory(client).count(stone), 5);
    let world = game.server.world_mut();
    let mut on_server: Vec<u32> = (world.query::<&Inventory>().iter(world))
        .map(|inventory| inventory.count(stone))
        .collect();
    on_server.sort();
    assert_eq!(on_server, [5, theirs.count(stone)]);
    assert_eq!(inventory(&mut game.clients[1]), theirs);
}

/// Where the one button `is` is true of is.
pub(super) fn button_at<B: Component>(app: &mut App, is: impl Fn(&B) -> bool) -> Vec2 {
    let mut buttons = app.world_mut().query::<(&B, &UiGlobalTransform)>();
    let mut found = buttons.iter(app.world()).filter(|(button, _)| is(button));
    found.next().expect("the button").1.translation
}

#[test]
fn weights_read_naturally() {
    assert_eq!(format_weight(0.04), "0");
    assert_eq!(format_weight(0.24), "0.2");
    assert_eq!(format_weight(9.96), "10");
    assert_eq!(format_weight(312.4), "312");
    assert_eq!(weight_text(2.0, Some(500.0)), "2 of 500");
    assert_eq!(weight_text(2.5, None), "2.5");
}

/// Dragging an entry of the inventory out of the screen's panel throws
/// them all into the world (half with the right button); dropped back on
/// the panel, nothing is thrown.
#[test]
fn dragging_out_of_the_panel_throws_items() {
    use defaria_server::dropped_item::DroppedItem;

    let dropped = |app: &mut App| -> Vec<u32> {
        let world = crate::headless::server(app);
        world
            .query::<&DroppedItem>()
            .iter(world)
            .map(|item| item.stack.count)
            .collect()
    };
    let mut app = open_inventory();
    let stone = item(&app, "fixture:stone");
    let had = inventory(&mut app).count(stone);
    assert!(had >= 2, "{had}");
    let mine = mine_at(&mut app, stone);
    let list = my_list_at(&mut app);
    // On the panel: kept.
    run_more(
        &mut app,
        &drag("MouseLeft", mine, list + Vec2::new(0.0, 4.0)),
    );
    assert_eq!(inventory(&mut app).count(stone), had);
    // Off the panel, to the top left corner: half, then the rest.
    let outside = Vec2::new(4.0, 4.0);
    run_more(&mut app, &drag("MouseRight", mine, outside));
    let half = had.div_ceil(2);
    assert_eq!(inventory(&mut app).count(stone), had - half);
    let mine = mine_at(&mut app, stone);
    run_more(&mut app, &drag("MouseLeft", mine, outside));
    assert_eq!(inventory(&mut app).count(stone), 0);
    // Thrown one after the other, the two may land together and merge.
    let mut counts = dropped(&mut app);
    counts.sort();
    let mut apart = vec![half, had - half];
    apart.sort();
    assert!(counts == [had] || counts == apart, "{counts:?}");
}

/// The pickaxe goes straight into the empty hand. Mining with it fills
/// the next gap without selecting it.
#[test]
fn pickup_and_mining_fill_the_hotbar() {
    let script = include_str!("../../../scenarios/auto-fill-hotbar.txt");
    let mut app = test_game(Script::parse(script).unwrap());
    run_more(&mut app, "");
    let bar = hotbar(&mut app);
    assert_eq!(bar.0[1], Some(item(&app, "fixture:pickaxe")));
    assert_eq!(bar.0[3], Some(item(&app, "fixture:cobblestone")));
    assert_eq!(active(&mut app), ActiveSlot(1));
}

#[test]
fn only_survival_gains_fill_the_hotbar() {
    let mut app = test_game(Script::parse("hotbar 1 none\ngive pickaxe 1\nwait 3").unwrap());
    run_more(&mut app, "");
    assert_eq!(hotbar(&mut app).0[0], None);
    run_more(&mut app, "hold KeyC 1\nwait 3\ngive pickaxe 1\nwait 3");
    assert_eq!(hotbar(&mut app).0[0], None);
    run_more(&mut app, "give axe 1\nwait 3");
    assert_eq!(hotbar(&mut app).0[0], Some(item(&app, "fixture:axe")));
}

/// A server pickup crosses a slot clear and a selection on the wire.
/// The client keeps its edits while waiting and both sides end up with all three.
#[test]
fn hotbar_edits_and_a_pickup_cross_on_a_delayed_connection() {
    use crate::headless::{Conditions, test_multiplayer_over};
    use defaria_core::{content::fixture, inventory::ItemStack};

    let mut game = test_multiplayer_over(
        1,
        Conditions {
            delay: 4,
            ..default()
        },
    );
    game.settle();
    game.run(0, "hold KeyC 1\nwait 12\nhold KeyE 1\nwait 3");
    let client = &mut game.clients[0];
    let mut expected = hotbar(client);
    let first = hotbar_slot_at(client, 0);
    let second = hotbar_slot_at(client, 1);
    game.run(0, &click("MouseRight", first));
    game.run(0, "wait 12");
    assert_eq!(hotbar(&mut game.clients[0]).0[0], None);

    let pickaxe = item(&game.clients[0], "fixture:pickaxe");
    let server = game.server.world_mut();
    server
        .query_filtered::<&mut Inventory, With<Player>>()
        .single_mut(server)
        .unwrap()
        .add(fixture(), ItemStack::one(pickaxe));
    game.run(0, &click("MouseRight", second));
    game.run(0, "hold Digit3 1");
    game.run_watching(0, "wait 16", |game| {
        assert_eq!(hotbar(&mut game.clients[0]).0[1], None);
        assert_eq!(active(&mut game.clients[0]), ActiveSlot(2));
    });
    expected.assign(0, Some(pickaxe));
    expected.assign(1, None);
    assert_eq!(hotbar(&mut game.clients[0]).0, expected.0);
    let server = game.server.world_mut();
    let (bar, slot) = server
        .query::<(&Hotbar, &ActiveSlot)>()
        .single(server)
        .unwrap();
    assert_eq!(bar.0, expected.0);
    assert_eq!(*slot, ActiveSlot(2));

    // This time both fill slot 2. Bind stone there just as the server
    // gives an axe and switches tools. Only the binding should win.
    let client = &mut game.clients[0];
    let stone = item(client, "fixture:stone");
    let at = mine_at(client, stone);
    game.run(0, &format!("cursor {} {}\nwait 2", at.x, at.y));
    let server = game.server.world_mut();
    let (mut bag, mut active_slot) = server
        .query::<(&mut Inventory, &mut ActiveSlot)>()
        .single_mut(server)
        .unwrap();
    let axe = fixture().default_item("fixture:axe").unwrap();
    bag.add(fixture(), ItemStack::one(axe));
    *active_slot = ActiveSlot(4);
    game.run(0, "hold Digit2 1\nwait 16");
    expected.assign(1, Some(stone));
    assert_eq!(hotbar(&mut game.clients[0]).0, expected.0);
    assert_eq!(active(&mut game.clients[0]), ActiveSlot(4));
    assert_eq!(inventory(&mut game.clients[0]).count(axe), 1);
}

/// Half trashed twice on a slow connection, the second time while the
/// inventory still shows them all, is half once: that's what both prompts
/// said would be left.
#[test]
fn trashing_half_again_before_the_first_is_done_leaves_half() {
    use crate::headless::{Conditions, test_multiplayer_over};

    let conditions = Conditions {
        delay: 30,
        ..default()
    };
    let mut game = test_multiplayer_over(1, conditions);
    game.settle();
    game.run(0, "hold KeyC 1\nwait 65\nhold KeyE 1\nwait 3");
    let client = &mut game.clients[0];
    let stone = item(client, "fixture:stone");
    let had = inventory(client).count(stone);
    let at = mine_at(client, stone);
    game.run(0, &click("MouseLeft", at));
    let open = click("MouseLeft", named_at(&mut game.clients[0], "Trash"));
    for _ in 0..2 {
        game.run(0, &open);
        let client = &mut game.clients[0];
        assert_eq!(inventory(client).count(stone), had);
        assert_eq!(trash_prompt(client), Some(ItemStack::new(stone, had)));
        let at = trash_at(client, had / 2);
        game.run(0, &close_with(at));
    }
    game.run(0, "wait 65");
    assert_eq!(inventory(&mut game.clients[0]).count(stone), had - had / 2);
}

/// The entry for `item` in the player's list, which shows another kind
/// after `give`: a kind that sorts just before it takes its place.
fn moves_along(app: &mut App, item: ItemState, give: &str) {
    let mut entries = app.world_mut().query::<(Entity, &ListEntry)>();
    let mine = ListSource::Inventory(Owner::LocalPlayer);
    let (entry, _) = entries
        .iter(app.world())
        .find(|(_, entry)| entry.source == mine && entry.stack.item == item)
        .unwrap();
    run_more(app, &format!("give {give}\nwait 3"));
    let now = app.world().get::<ListEntry>(entry).unwrap().stack.item;
    assert_ne!(now, item, "still the same kind");
}

/// Items arriving between pressing on an entry and letting go move the
/// entries along, so another kind is under the pointer: the click does
/// nothing to it. The next one does.
#[test]
fn a_click_on_an_entry_that_changed_kind_does_nothing() {
    let mut app = open_inventory();
    let sand = soil(&app, "fixture:sand");
    let gravel = soil(&app, "fixture:gravel");
    let at = mine_at(&mut app, sand);
    for button in ["MouseLeft", "MouseRight"] {
        let before = inventory(&mut app).count(gravel);
        assert_eq!(before, 0);
        run_more(
            &mut app,
            &format!("cursor {} {}\nwait 1\npress {button}\nwait 1", at.x, at.y),
        );
        moves_along(&mut app, sand, "soil[soil=fixture:gravel] 5");
        let had = inventory(&mut app);
        run_more(&mut app, &format!("release {button}\nwait 3"));
        assert_eq!(inventory(&mut app), had, "{button}");
        assert_eq!(app.world().resource::<PickedItem>().0, None, "{button}");
        // Gone again, so the next press finds the sand there.
        let server = crate::headless::server(&mut app);
        server
            .query_filtered::<&mut Inventory, With<Player>>()
            .single_mut(server)
            .unwrap()
            .remove(gravel, 5);
        run_more(&mut app, "wait 3");
    }
    run_more(&mut app, &click("MouseLeft", at));
    assert_eq!(app.world().resource::<Page>().at, Looking::Carried);
    let picked = app.world().resource::<PickedItem>().0.clone();
    assert_eq!(picked.unwrap().item, sand);
}

/// More of the same kind arriving before letting go doesn't stop a click.
#[test]
fn a_click_counts_when_more_of_its_kind_arrive() {
    let mut app = open_inventory();
    let stone = item(&app, "fixture:stone");
    let at = mine_at(&mut app, stone);
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 1\npress MouseLeft\nwait 1\ngive stone 5\nwait 3\nrelease MouseLeft\nwait 3",
            at.x, at.y
        ),
    );
    assert_eq!(inventory(&mut app).count(stone), STARTING_COUNT + 5);
    let picked = app.world().resource::<PickedItem>().0.clone();
    assert_eq!(picked.unwrap().item, stone);
}

/// A drag takes what was pressed on, even if items arriving before the
/// pointer moved put another kind there.
#[test]
fn a_drag_takes_the_kind_it_was_pressed_on() {
    let mut app = open_inventory();
    let sand = soil(&app, "fixture:sand");
    let at = mine_at(&mut app, sand);
    let slot = hotbar_slot_at(&mut app, 0);
    run_more(
        &mut app,
        &format!("cursor {} {}\nwait 1\npress MouseLeft\nwait 1", at.x, at.y),
    );
    moves_along(&mut app, sand, "soil[soil=fixture:gravel] 5");
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 1\ncursor {} {}\nwait 1\nrelease MouseLeft\nwait 3",
            (at.x + slot.x) / 2.0,
            (at.y + slot.y) / 2.0,
            slot.x,
            slot.y
        ),
    );
    assert_eq!(hotbar(&mut app).0[0], Some(sand));
}

/// The server gives a slot to a new kind just as the player puts another
/// there: the player's stays, and the new kind goes to the first free slot.
#[test]
fn a_new_kind_moves_over_for_a_shortcut_that_crossed_it() {
    use crate::headless::{Conditions, test_multiplayer_over};
    use defaria_core::{content::fixture, inventory::ItemStack};

    let mut game = test_multiplayer_over(
        1,
        Conditions {
            delay: 4,
            ..default()
        },
    );
    game.settle();
    game.run(0, "hold KeyC 1\nwait 12\nhold KeyE 1\nwait 3");
    for index in [1, 6] {
        let at = hotbar_slot_at(&mut game.clients[0], index);
        game.run(0, &click("MouseRight", at));
    }
    game.run(0, "wait 12");
    let client = &mut game.clients[0];
    let mut expected = hotbar(client);
    assert_eq!((expected.0[1], expected.0[6]), (None, None));

    let lamp = item(client, "fixture:red_lamp");
    let at = mine_at(client, lamp);
    game.run(0, &format!("cursor {} {}\nwait 2", at.x, at.y));
    let axe = fixture().default_item("fixture:axe").unwrap();
    let server = game.server.world_mut();
    server
        .query::<&mut Inventory>()
        .single_mut(server)
        .unwrap()
        .add(fixture(), ItemStack::one(axe));
    game.run(0, "hold Digit2 1\nwait 16");
    expected.assign(1, Some(lamp));
    expected.assign(6, Some(axe));
    assert_eq!(hotbar(&mut game.clients[0]).0, expected.0);
    let server = game.server.world_mut();
    let bar = server.query::<&Hotbar>().single(server).unwrap();
    assert_eq!(bar.0, expected.0);
}

/// Two pickaxes alike: dragged onto a slot, the one the player took hold
/// of goes there, and thrown from the hand it's that one that goes, seen
/// so by the client though the two look the same.
#[test]
fn a_slot_and_a_throw_are_of_the_copy_picked() {
    use defaria_core::content::fixture;

    let mut game = crate::headless::test_multiplayer(1);
    game.settle();
    game.run(0, "hold KeyC 1\nwait 4");
    let pickaxe = item(&game.clients[0], "fixture:pickaxe");
    let server = game.server.world_mut();
    let mut players = server.query_filtered::<(&mut Inventory, &mut Hotbar), With<Player>>();
    let (mut carried, mut bar) = players.single_mut(server).unwrap();
    *bar = Hotbar::default();
    // Only them, so that they're among the rows that show.
    for stack in carried.entries().to_vec() {
        assert!(carried.remove(stack.item, stack.count));
    }
    carried.add(fixture(), ItemStack::new(pickaxe, 2));
    let copies: Vec<u64> = (carried.entries().iter())
        .filter(|stack| stack.item == pickaxe)
        .map(|stack| stack.data.copy.unwrap())
        .collect();
    game.run(0, "wait 4");
    // The new kind took the first slot, with the copy that came last.
    assert_eq!(hotbar(&mut game.clients[0]).copy(0), Some(copies[1]));

    game.run(0, "hold KeyE 1\nwait 3");
    let client = &mut game.clients[0];
    let first = client
        .world_mut()
        .query::<(&ListEntry, &UiGlobalTransform)>()
        .iter(client.world())
        .find(|(entry, _)| entry.stack.data.copy == Some(copies[0]))
        .map(|(_, at)| at.translation)
        .unwrap();
    let game_at = |at: Vec2| format!("cursor {} {}\nwait 2", at.x, at.y);
    game.run(0, &game_at(first));
    game.run(
        0,
        "hold Digit3 1\nwait 4\nhold KeyE 1\nwait 2\nhold Digit3 1\nwait 4",
    );
    let bar = hotbar(&mut game.clients[0]);
    assert_eq!(
        (bar.copy(0), bar.copy(2)),
        (Some(copies[1]), Some(copies[0]))
    );
    assert_eq!(active(&mut game.clients[0]), ActiveSlot(2));

    game.run(0, "hold KeyQ 1\nwait 4");
    let after = [
        inventory(&mut game.clients[0]),
        server_inventory(&mut game.server),
    ];
    for carried in after {
        assert!(carried.copy(copies[0]).is_none());
        assert!(carried.copy(copies[1]).is_some());
    }
}

fn server_inventory(server: &mut App) -> Inventory {
    let world = server.world_mut();
    let mut players = world.query_filtered::<&Inventory, With<Player>>();
    players.single(world).unwrap().clone()
}
