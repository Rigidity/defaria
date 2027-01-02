//! Crafting from the inventory screen in survival, through the whole game:
//! clicking a recipe opens its page, whose button queues it on the server,
//! which makes its missing ingredients first and the item after; clicking
//! the queue cancels.

use bevy::{prelude::*, ui::UiGlobalTransform};
use defaria_client::inventory_screen::{
    crafting::{CraftQueue, QueueSlot, RecipeEntry, RecipeGrid, ShowButton, ShowRecipes},
    page::{Looking, Page, Tab, draw::PageNodes, view::Act},
};
use defaria_client::ui::{
    Faded, Prominent, UiTheme,
    scroll::{Scrollable, max_scroll},
};
use defaria_core::{
    content::{Content, ItemState},
    game_mode::GameMode,
    hotbar::Hotbar,
    inventory::{Inventory, ItemStack},
    net::ClientMessage,
    player::LocalPlayer,
    testing::test_content,
};

use super::inventory_screen::{act, act_at};
use crate::headless::{Script, run_more, settle, test_game};

const PICKAXE: &str = "fixture:rock_pickaxe[rock=fixture:stone,wood=fixture:oak]";

fn inventory(app: &mut App) -> Inventory {
    let mut players = app
        .world_mut()
        .query_filtered::<&Inventory, With<LocalPlayer>>();
    players.single(app.world()).unwrap().clone()
}

fn item(app: &App, id: &str, values: &[(&str, &str)]) -> ItemState {
    let content = app.world().resource::<Content>();
    content.item(id).unwrap().state(values).unwrap()
}

fn recipe_at(app: &mut App, id: &str) -> Vec2 {
    let mut entries = app
        .world_mut()
        .query::<(&RecipeEntry, &UiGlobalTransform)>();
    entries
        .iter(app.world())
        .find(|(entry, _)| entry.recipe == id)
        .unwrap_or_else(|| panic!("no recipe `{id}` shown"))
        .1
        .translation
}

/// Where the one button that's `wanted` is.
fn button_at<B: Component + PartialEq>(app: &mut App, wanted: B) -> Vec2 {
    let mut buttons = app.world_mut().query::<(&B, &UiGlobalTransform)>();
    (buttons.iter(app.world()))
        .find(|(button, _)| **button == wanted)
        .expect("the button")
        .1
        .translation
}

/// Opens the page of what this recipe's tile makes.
fn open_page(app: &mut App, id: &str) {
    let at = recipe_at(app, id);
    run_more(app, &format!("{}\nwait 3", click("MouseLeft", at)));
}

fn makes(act: &Act) -> bool {
    matches!(act, Act::Make(_))
}

fn goes_to(id: &'static str) -> impl Fn(&Act) -> bool {
    move |act| matches!(act, Act::Recipe(recipe) if recipe == id)
}

fn picked(app: &App) -> Option<String> {
    match &app.world().resource::<Page>().at {
        Looking::Making(id) => Some(id.clone()),
        _ => None,
    }
}

/// Every other variant or way the page leads to, and whether it's dim:
/// there's nothing to make it of.
fn leads_to(app: &mut App) -> Vec<(String, bool)> {
    let mut acts = app.world_mut().query::<(&Act, Has<Faded>)>();
    (acts.iter(app.world()))
        .filter_map(|(act, faded)| match act {
            Act::Recipe(id) => Some((id.clone(), faded)),
            _ => None,
        })
        .collect()
}

/// The page's own scrolling part.
fn page_body(world: &mut World) -> Entity {
    let mut pages = world.query_filtered::<Entity, With<PageNodes>>();
    pages.single(world).unwrap()
}

fn queue_slot_at(app: &mut App) -> Vec2 {
    let mut slots = app.world_mut().query::<(&QueueSlot, &UiGlobalTransform)>();
    let mut found: Vec<(u32, Vec2)> = slots
        .iter(app.world())
        .map(|(slot, at)| (slot.0, at.translation))
        .collect();
    // The screen's, above the hidden copy beside the hotbar.
    found.sort_by(|a, b| a.1.y.total_cmp(&b.1.y).then(a.1.x.total_cmp(&b.1.x)));
    found.first().expect("a queued job's slot").1
}

fn click(button: &str, at: Vec2) -> String {
    format!("cursor {} {}\nwait 1\nhold {button} 1\nwait 1", at.x, at.y)
}

/// A survival game with the inventory open.
fn crafting() -> App {
    // Stay on solid ground while a longer interaction or craft finishes.
    let script = "camera 64.5 70 92.5 0 0\nfill 62 67 90 67 67 95 stone\nwait 2";
    let mut app = test_game(Script::parse(script).unwrap());
    open_crafting(&mut app);
    app
}

/// Goes to survival in `app` once it's loaded, and opens the inventory.
fn open_crafting(app: &mut App) {
    settle(app);
    run_more(
        app,
        "hold MouseLeft 1\nwait 1\nhold KeyC 1\nwait 2\nhold KeyE 1\nwait 3",
    );
}

/// A list that's scrolled to its end is there still after a page over it,
/// though with the page open there's more room where the list was.
#[test]
fn back_leads_to_the_end_of_a_scrolled_list() {
    // As many as a player comes to know.
    let files: Vec<[(String, String); 2]> = (0..150)
        .map(|n| {
            let item = format!(
                r#"{{ name: "Thing {n}", texture: "fixture:mushroom", hardness: 1, category: "fixture:tools" }}"#
            );
            let recipe = format!(
                r#"{{ tags: "hand", inputs: [{{ item: "fixture:stone" }}],
                      outputs: [{{ item: "thing{n}" }}], time: 1 }}"#
            );
            [
                (format!("items/thing{n}.json5"), item),
                (format!("recipes/thing{n}.json5"), recipe),
            ]
        })
        .collect();
    let files: Vec<(&str, &str)> = (files.iter().flatten())
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let mut app = test_game(Script::parse("camera 64.5 70 92.5 0 0\nwait 2").unwrap());
    app.insert_resource(test_content(&files));
    open_crafting(&mut app);
    let world = app.world_mut();
    let mut lists = world.query_filtered::<Entity, (With<RecipeGrid>, With<Scrollable>)>();
    let list = lists.single(world).unwrap();
    let at = |app: &App| app.world().get::<ScrollPosition>(list).unwrap().y;
    let room = |app: &App| max_scroll(app.world().get::<ComputedNode>(list).unwrap());
    let over = app
        .world()
        .get::<UiGlobalTransform>(list)
        .unwrap()
        .translation;
    run_more(
        &mut app,
        &format!("cursor {} {}\nwait 2\nscroll -60\nwait 4", over.x, over.y),
    );
    let (end, before) = (at(&app), room(&app));
    assert!(end > 50.0 && end == before, "{end} of {before}");
    run_more(&mut app, "click Inventory list: Stone\nwait 4");
    assert_eq!(app.world().resource::<Page>().at, Looking::Carried);
    assert!(room(&app) < before, "{} and {before}", room(&app));
    run_more(&mut app, "click Back\nwait 4");
    assert_eq!(app.world().resource::<Page>().at, Looking::Nothing);
    assert_eq!(at(&app), end);
}

/// Clicking a pickaxe only opens its page; the button there makes the sticks
/// it needs from planks, then the pickaxe, over their recipes' time; the
/// queue shows it meanwhile.
#[test]
fn picking_a_recipe_and_its_button_craft_it() {
    let mut app = crafting();
    run_more(&mut app, "hotbar 1 none\nhotbar 2 none\nwait 2");
    let planks = item(&app, "fixture:planks", &[("wood", "fixture:oak")]);
    let sticks = item(&app, "fixture:stick", &[("wood", "fixture:oak")]);
    let pickaxe = item(
        &app,
        "fixture:pickaxe",
        &[("head", "fixture:stone"), ("handle", "fixture:oak")],
    );
    let before = inventory(&mut app);
    open_page(&mut app, PICKAXE);
    assert_eq!(picked(&app).as_deref(), Some(PICKAXE));
    assert_eq!(inventory(&mut app), before, "only picked");
    act(&mut app, makes);
    // Taken at once: two planks for the sticks.
    assert_eq!(inventory(&mut app).count(planks), before.count(planks) - 2);
    let queue = app.world().resource::<CraftQueue>().0.clone();
    assert_eq!(queue.len(), 1);
    assert_eq!((queue[0].item, queue[0].count), (pickaxe, 1));
    assert_eq!(queue[0].making, sticks);
    // Sticks half a second, the pickaxe a second.
    run_more(&mut app, "wait 100");
    let after = inventory(&mut app);
    assert_eq!(after.count(pickaxe), 1);
    assert_eq!(after.count(sticks), 2, "the sticks left over");
    let world = app.world_mut();
    let bar = world
        .query_filtered::<&Hotbar, With<LocalPlayer>>()
        .single(world)
        .unwrap();
    assert_eq!(bar.0[..2], [Some(pickaxe), Some(sticks)]);
    assert!(app.world().resource::<CraftQueue>().0.is_empty());
}

/// A dim handle can be inspected. Supplying the missing material enables
/// Make for exactly that combination, including after reopening the pack.
#[test]
fn selecting_another_handle_makes_that_pickaxe() {
    let mut app = crafting();
    // One stick teaches this handle, but the recipe requires two.
    run_more(
        &mut app,
        "give stick[wood=fixture:spruce] 1\ngive stone[rock=fixture:granite] 1\nwait 5",
    );
    open_page(&mut app, PICKAXE);
    const OTHER: &str = "fixture:rock_pickaxe[rock=fixture:stone,wood=fixture:spruce]";
    let leads = leads_to(&mut app);
    assert_eq!(leads.len(), 4, "two heads and two handles: {leads:?}");
    assert!(leads.contains(&(OTHER.to_owned(), true)), "{leads:?}");
    act(&mut app, goes_to(OTHER));
    assert_eq!(picked(&app).as_deref(), Some(OTHER));
    // Both material rows and both ingredients show without scrolling.
    let world = app.world_mut();
    let body = page_body(world);
    let edges = |node: Entity| {
        let at = world.get::<UiGlobalTransform>(node).unwrap().translation.y;
        let half = world.get::<ComputedNode>(node).unwrap().size.y / 2.0;
        (at - half, at + half)
    };
    let (top, bottom) = edges(body);
    for needed in ["3 Stone", "2 Spruce Stick"] {
        let mut texts = world.try_query::<(Entity, &Text)>().unwrap();
        let (row, _) = (texts.iter(world))
            .find(|(_, text)| text.0 == needed)
            .unwrap();
        let (from, to) = edges(row);
        assert!(top <= from && to <= bottom, "{needed}");
    }
    let mut acts = world.query::<&Act>();
    assert!(
        !acts.iter(world).any(makes),
        "there's nothing to make it of"
    );
    run_more(
        &mut app,
        "hold KeyE 1\nwait 3\ngive stick[wood=fixture:spruce] 2\nwait 3\nhold KeyE 1\nwait 4",
    );
    open_page(&mut app, OTHER);
    act(&mut app, makes);
    run_more(&mut app, "wait 80");
    let result = item(
        &app,
        "fixture:pickaxe",
        &[("head", "fixture:stone"), ("handle", "fixture:spruce")],
    );
    assert_eq!(inventory(&mut app).count(result), 1);
}

/// Picking up materials while holding down a choice must not eat the click.
#[test]
fn a_variant_press_survives_an_inventory_change() {
    let mut app = crafting();
    run_more(&mut app, "give stick[wood=fixture:spruce] 1\nwait 5");
    open_page(&mut app, PICKAXE);
    const OTHER: &str = "fixture:rock_pickaxe[rock=fixture:stone,wood=fixture:spruce]";
    // Move off the button before release. The pick stays put but the
    // deferred inventory refresh must still make the other handle bright.
    let at = act_at(&mut app, goes_to(OTHER));
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 2\npress MouseLeft\nwait 2\ngive stick[wood=fixture:spruce] 2\nwait 5\ncursor 20 20\nwait 2\nrelease MouseLeft\nwait 3",
            at.x, at.y
        ),
    );
    assert_eq!(picked(&app).as_deref(), Some(PICKAXE));
    assert!(leads_to(&mut app).contains(&(OTHER.to_owned(), false)));

    // A release over the same button, on the other hand, should pick it.
    let at = act_at(&mut app, goes_to(OTHER));
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 2\npress MouseLeft\nwait 2\ngive stick[wood=fixture:oak] 2\nwait 5\nrelease MouseLeft\nwait 3",
            at.x, at.y
        ),
    );
    assert_eq!(picked(&app).as_deref(), Some(OTHER));
    act_at(&mut app, makes);
}

/// A wheel event can move a pressed choice away without moving the
/// pointer. The next normal selection must update both the page and Make.
#[test]
fn scrolling_a_pressed_choice_away_does_not_freeze_the_page() {
    let mut app = crafting();
    run_more(&mut app, "give log[wood=fixture:spruce] 1\nwait 5");
    const OAK: &str = "fixture:planks[wood=fixture:oak]";
    const SPRUCE: &str = "fixture:planks[wood=fixture:spruce]";
    open_page(&mut app, OAK);

    // Give the page the overflow of a long mod recipe.
    let body = page_body(app.world_mut());
    app.world_mut().entity_mut(body).with_child(Node {
        height: px(600),
        flex_shrink: 0.0,
        ..default()
    });
    run_more(&mut app, "wait 3");
    let at = act_at(&mut app, goes_to(SPRUCE));
    run_more(
        &mut app,
        &format!("cursor {} {}\nwait 2\npress MouseLeft\nwait 2", at.x, at.y),
    );
    let held = |app: &mut App| {
        let world = app.world_mut();
        let mut held = world.query_filtered::<&Act, With<bevy::ui::Pressed>>();
        held.iter(world).any(goes_to(SPRUCE))
    };
    assert!(held(&mut app));
    run_more(&mut app, "scroll -6\nwait 4\nrelease MouseLeft\nwait 3");
    assert!(app.world().get::<ScrollPosition>(body).unwrap().y > 40.0);
    assert!(!held(&mut app));
    assert_eq!(picked(&app).as_deref(), Some(OAK));

    act(&mut app, |act| *act == Act::Back);
    open_page(&mut app, PICKAXE);
    assert_eq!(picked(&app).as_deref(), Some(PICKAXE));
    assert_eq!(app.world().get::<ScrollPosition>(body).unwrap().y, 0.0);
    let result = item(
        &app,
        "fixture:pickaxe",
        &[("head", "fixture:stone"), ("handle", "fixture:oak")],
    );
    act(&mut app, makes);
    let queue = &app.world().resource::<CraftQueue>().0;
    assert_eq!(queue.len(), 1);
    assert_eq!((queue[0].item, queue[0].count), (result, 1));
    run_more(&mut app, "wait 100");
    assert_eq!(inventory(&mut app).count(result), 1);
}

/// A second mouse button can change the selection while a choice is held.
/// The old choice must disappear before Make can target the new recipe.
#[test]
fn a_new_selection_supersedes_a_held_choice() {
    let mut app = crafting();
    run_more(&mut app, "give log[wood=fixture:spruce] 1\nwait 5");
    open_page(&mut app, "fixture:planks[wood=fixture:oak]");
    let spruce = "fixture:planks[wood=fixture:spruce]";
    let at = act_at(&mut app, goes_to(spruce));
    run_more(
        &mut app,
        &format!("cursor {} {}\nwait 2\npress MouseRight\nwait 2", at.x, at.y),
    );
    act(&mut app, |act| *act == Act::Back);
    open_page(&mut app, PICKAXE);
    assert_eq!(picked(&app).as_deref(), Some(PICKAXE));
    assert!(!leads_to(&mut app).iter().any(|(id, _)| id == spruce));
    let world = app.world_mut();
    assert!(
        world
            .query::<&Text>()
            .iter(world)
            .any(|text| text.0 == "Stone Pickaxe (Handle: Oak)")
    );
    run_more(&mut app, "release MouseRight\nwait 2");
}

/// Back goes from a page to the list, where a button chooses to see only
/// what can be made.
#[test]
fn back_leads_to_the_list_and_its_buttons_choose_what_shows() {
    let mut app = crafting();
    let at = recipe_at(&mut app, PICKAXE);
    open_page(&mut app, PICKAXE);
    act(&mut app, |act| *act == Act::Back);
    assert_eq!(app.world().resource::<Page>().at, Looking::Nothing);
    assert_eq!(recipe_at(&mut app, PICKAXE), at);
    assert!(app.world().resource::<CraftQueue>().0.is_empty());
    let at = button_at(&mut app, ShowButton(ShowRecipes::CanMake));
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 3");
    let shows = *app.world().resource::<ShowRecipes>();
    assert_eq!(shows, ShowRecipes::CanMake);
}

/// Six planks are wanted, whatever they're of; what the player sets aside by
/// clicking it isn't used, by the server either, though it's what the recipe
/// would otherwise take.
#[test]
fn an_ingredient_set_aside_is_left_alone() {
    let content = test_content(&[(
        "recipes/thing.json5",
        r#"{ tags: "hand", inputs: [{ item: ["fixture:stone", "fixture:lamp"] }],
             outputs: [{ item: "fixture:glass" }], time: 0.1 }"#,
    )]);
    let mut app = test_game(Script::parse("camera 64.5 70 92.5 0 0\nwait 2").unwrap());
    app.insert_resource(content);
    open_crafting(&mut app);
    let (stone, lamp) = (
        item(&app, "fixture:stone", &[]),
        item(&app, "fixture:lamp", &[]),
    );
    let glass = item(&app, "fixture:glass", &[]);
    run_more(&mut app, "give lamp 3\nwait 3");
    let before = inventory(&mut app);
    open_page(&mut app, "test:thing");
    let used = |app: &mut App| -> Vec<ItemState> {
        let mut acts = app.world_mut().query::<&Act>();
        let acts = acts.iter(app.world());
        acts.filter_map(|act| match act {
            Act::Keep(item) => Some(*item),
            _ => None,
        })
        .collect()
    };
    let first = used(&mut app);
    assert_eq!(first.len(), 1);
    let other = if first[0] == stone { lamp } else { stone };
    act(&mut app, |act| *act == Act::Keep(first[0]));
    act(&mut app, makes);
    run_more(&mut app, "wait 30");
    let after = inventory(&mut app);
    assert_eq!(after.count(glass), before.count(glass) + 1);
    assert_eq!(after.count(first[0]), before.count(first[0]), "set aside");
    assert_eq!(after.count(other), before.count(other) - 1);
}

/// Right click queues five without opening the page; clicking the queue
/// cancels the last, and right clicking it the rest, giving back what they
/// took.
#[test]
fn the_queue_cancels() {
    let mut app = crafting();
    let stone = item(&app, "fixture:stone", &[]);
    let before = inventory(&mut app).count(stone);
    let at = recipe_at(&mut app, PICKAXE);
    run_more(&mut app, &click("MouseRight", at));
    run_more(&mut app, "wait 2");
    assert_eq!(app.world().resource::<Page>().at, Looking::Nothing);
    assert_eq!(inventory(&mut app).count(stone), before - 15);
    assert_eq!(app.world().resource::<CraftQueue>().0[0].count, 5);
    let at = queue_slot_at(&mut app);
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 2");
    assert_eq!(app.world().resource::<CraftQueue>().0[0].count, 4);
    assert_eq!(inventory(&mut app).count(stone), before - 12);
    run_more(&mut app, &click("MouseRight", at));
    run_more(&mut app, "wait 2");
    assert!(app.world().resource::<CraftQueue>().0.is_empty());
    assert_eq!(inventory(&mut app).count(stone), before);
}

/// A batch shows the possible range until each craft finishes, including
/// after cancelling one. The inventory only receives the actual rolls.
#[test]
fn random_batch_shows_the_range_in_both_queue_rows() {
    use defaria_client::ui::{ItemSlot, Tooltip};

    let content = test_content(&[(
        "recipes/split.json5",
        r#"{ tags: "hand", inputs: [{ item: "fixture:stone" }],
             outputs: [{ item: "fixture:glass", count: [1, 2] }], time: 1 }"#,
    )]);
    let mut app = test_game(Script::parse("camera 64.5 70 92.5 0 0\nwait 2").unwrap());
    app.insert_resource(content);
    open_crafting(&mut app);
    let stone = item(&app, "fixture:stone", &[]);
    let glass = item(&app, "fixture:glass", &[]);
    let before = inventory(&mut app).count(stone);
    let at = recipe_at(&mut app, "test:split");
    run_more(&mut app, &click("MouseRight", at));
    let check = |app: &mut App, units: u32| {
        let world = app.world_mut();
        let mut slots = world.query_filtered::<(&ItemSlot, &Tooltip), With<QueueSlot>>();
        assert_eq!(slots.iter(world).count(), 2);
        for (slot, tooltip) in slots.iter(world) {
            assert_eq!((slot.item, slot.count), (Some(glass), units));
            assert!(
                tooltip
                    .0
                    .starts_with(&format!("{units}-{} Glass to come", 2 * units)),
                "{}",
                tooltip.0
            );
        }
    };
    run_more(&mut app, "wait 3");
    check(&mut app, 5);
    let at = queue_slot_at(&mut app);
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 3");
    check(&mut app, 4);
    assert_eq!(inventory(&mut app).count(glass), 0);
    run_more(&mut app, "wait 60");
    check(&mut app, 3);
    let delivered = inventory(&mut app).count(glass);
    assert!((1..=2).contains(&delivered));
    run_more(&mut app, &click("MouseRight", at));
    run_more(&mut app, "wait 3");
    assert!(app.world().resource::<CraftQueue>().0.is_empty());
    assert_eq!(inventory(&mut app).count(glass), delivered);
    assert_eq!(inventory(&mut app).count(stone), before - 1);
}

/// The first output might give nothing. Even then, the wait is for
/// two glass and the stone together, and grows by each refunded lamp.
#[test]
fn a_waiting_batch_shows_the_next_delivery_shortfall() {
    use defaria_client::{inventory_screen::crafting::TimeLeft, ui::Tooltip};

    let content = test_content(&[(
        "recipes/split.json5",
        r#"{ tags: "hand", inputs: [{ item: "fixture:lamp" }],
             outputs: [{ item: "fixture:glass", count: 2, chance: 0.5 },
                       { item: "fixture:stone" }], time: 1 }"#,
    )]);
    let mut app = test_game(Script::parse("camera 64.5 70 92.5 0 0\nwait 2").unwrap());
    app.insert_resource(content);
    open_crafting(&mut app);
    let at = recipe_at(&mut app, "test:split");
    run_more(&mut app, &click("MouseRight", at));
    run_more(&mut app, "give lamp 500\nwait 70");
    let check = |app: &mut App, units: u32, weight: u32| {
        let world = app.world_mut();
        let status = format!("Free {weight} more weight");
        let label = world
            .query_filtered::<&Text, With<TimeLeft>>()
            .single(world)
            .unwrap();
        assert_eq!(label.0, status);
        let mut slots = world.query_filtered::<&Tooltip, With<QueueSlot>>();
        assert_eq!(slots.iter(world).count(), 2);
        for hint in slots.iter(world) {
            assert!(
                hint.0.starts_with(&format!(
                    "0-{} Glass to come\n{status} for the next delivery",
                    units * 2
                )),
                "{}",
                hint.0
            );
            assert!(!hint.0.contains(" s left"));
        }
    };
    check(&mut app, 5, 6);
    let at = queue_slot_at(&mut app);
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 6");
    check(&mut app, 4, 7);
    run_more(&mut app, &click("MouseRight", at));
    run_more(&mut app, "wait 3");
    assert!(app.world().resource::<CraftQueue>().0.is_empty());
}

/// Creative has no crafting: the server queues nothing a creative player
/// asks for, and takes nothing.
#[test]
fn creative_crafts_nothing() {
    use defaria_client::inventory_screen::crafting::KnownByServer;
    let mut app = crafting();
    // It could be made in survival: only the mode is in the way.
    let known = app.world().resource::<KnownByServer>().0.clone().unwrap();
    assert!(known.contains(PICKAXE));
    run_more(
        &mut app,
        "hold KeyE 1\nwait 2\nhold KeyC 1\nwait 3\nhold KeyE 1\nwait 3",
    );
    let world = app.world_mut();
    let mut mode = world.query_filtered::<&GameMode, With<LocalPlayer>>();
    assert!(mode.single(world).unwrap().is_creative());
    let before = inventory(&mut app);
    app.world_mut().write_message(defaria_client::net::ToServer(
        defaria_core::net::ClientMessage::Craft {
            recipe: PICKAXE.into(),
            count: 1,
            keep: Vec::new(),
        },
    ));
    run_more(&mut app, "wait 5");
    assert!(app.world().resource::<CraftQueue>().0.is_empty());
    assert_eq!(inventory(&mut app), before);
}

/// Through the game: the client is told what the player knows, from what
/// they carry; something new arriving opens its recipes.
#[test]
fn the_client_learns_what_the_player_knows() {
    use defaria_client::inventory_screen::crafting::KnownByServer;
    let mut app = crafting();
    let known = |app: &App| app.world().resource::<KnownByServer>().0.clone().unwrap();
    // The kit's logs and stone: sticks and the pickaxe.
    assert!(known(&app).contains(PICKAXE));
    let iron_bars = "fixture:smelt_ore[ore=fixture:iron]";
    assert!(!known(&app).contains(iron_bars));
    run_more(&mut app, "give stone[ore=iron] 1\nwait 3");
    assert!(known(&app).contains(iron_bars), "{:?}", known(&app));
}

/// Planks sawn or split are one tile. Buttons on its page choose which way
/// goes first, which is then what's made.
#[test]
fn a_button_picks_another_way_to_make_it() {
    const SAW: &str = "fixture:planks[wood=fixture:oak]";
    const SPLIT: &str = "fixture:split_planks[wood=fixture:oak]";
    let mut app = test_game(
        Script::parse(
            "camera 40.5 122.56 41.5 0 -65.2\nsettle\nfill 40 120 41 40 120 41 stone\nwait 2",
        )
        .unwrap(),
    );
    settle(&mut app);
    // Survival, with the notes that teach splitting read.
    run_more(
        &mut app,
        "hold MouseLeft 1\nwait 1\nhold KeyC 1\nwait 3\n\
         give carpenters_notes 1\ngive log[wood=fixture:oak] 3\n\
         hotbar 1 carpenters_notes\nwait 3\n\
         hold MouseRight 1\nwait 4\nhold KeyE 1\nwait 3",
    );
    let tiles = |app: &mut App| -> Vec<(String, usize)> {
        let mut entries = app.world_mut().query::<&RecipeEntry>();
        (entries.iter(app.world()))
            .filter(|entry| [SAW, SPLIT].contains(&entry.recipe.as_str()))
            .map(|entry| (entry.recipe.clone(), entry.ways))
            .collect()
    };
    // Each way there's a button for, and whether it goes first.
    let ways = |app: &mut App| -> Vec<(String, bool)> {
        let mut acts = (app.world_mut()).query::<(&Act, Has<Prominent>)>();
        let mut ways: Vec<_> = (acts.iter(app.world()))
            .filter_map(|(act, first)| match act {
                Act::Recipe(id) if [SAW, SPLIT].contains(&id.as_str()) => Some((id.clone(), first)),
                _ => None,
            })
            .collect();
        ways.sort();
        // The one that's picked is the button of its own wood too.
        ways.dedup();
        ways
    };
    assert_eq!(tiles(&mut app), [(SAW.to_owned(), 2)]);
    open_page(&mut app, SAW);
    assert_eq!(
        ways(&mut app),
        [(SAW.to_owned(), true), (SPLIT.to_owned(), false)]
    );
    act(&mut app, goes_to(SPLIT));
    assert_eq!(picked(&app).as_deref(), Some(SPLIT));
    assert_eq!(
        ways(&mut app),
        [(SAW.to_owned(), false), (SPLIT.to_owned(), true)]
    );
    let planks = item(&app, "fixture:planks", &[("wood", "fixture:oak")]);
    let before = inventory(&mut app).count(planks);
    act(&mut app, makes);
    run_more(&mut app, "wait 90");
    let made = inventory(&mut app).count(planks) - before;
    assert_eq!(made, 6, "split, not sawn");
    // With nothing left for any, they're dim and may still be looked at.
    let server = crate::headless::server(&mut app);
    let mut players = server.query_filtered::<&mut Inventory, With<defaria_core::player::Player>>();
    *players.single_mut(server).unwrap() = Inventory::new();
    run_more(&mut app, "wait 5");
    for id in [SAW, SPLIT] {
        act(&mut app, goes_to(id));
        assert_eq!(picked(&app).as_deref(), Some(id));
        assert!(leads_to(&mut app).iter().all(|(_, faded)| *faded));
    }
    act(&mut app, |act| *act == Act::Back);
    assert_eq!(tiles(&mut app), [(SPLIT.to_owned(), 2)]);
}

/// Four rows of recipes show whole, over the queue.
#[test]
fn four_rows_of_recipes_show() {
    let mut app = crafting();
    let theme = UiTheme::default();
    let world = app.world_mut();
    let mut grids = world.query_filtered::<&ComputedNode, With<RecipeGrid>>();
    let grid = grids.single(world).unwrap();
    let shown = grid.size.y * grid.inverse_scale_factor;
    let rows = 4.0 * (theme.slot_size + theme.slot_gap) - theme.slot_gap;
    assert!(shown >= rows, "{shown} of {rows}");
}

/// Picking a way there's nothing for doesn't get in the way of one there is:
/// that's what's made.
#[test]
fn a_remembered_way_leaves_the_available_way_in_reach() {
    let content = test_content(&[
        (
            "items/thing.json5",
            r#"{ name: "Thing", texture: "fixture:machine_side" }"#,
        ),
        (
            "recipes/stone.json5",
            r#"{ tags: "hand", inputs: [{ item: "fixture:stone" }],
            outputs: [{ item: "test:thing" }], time: 1 }"#,
        ),
        (
            "recipes/lamp.json5",
            r#"{ tags: "hand", inputs: [{ item: "fixture:lamp", count: 100 }],
            outputs: [{ item: "test:thing" }], time: 1 }"#,
        ),
    ]);
    let mut app = test_game(Script::parse("camera 64.5 70 92.5 0 0\nwait 2").unwrap());
    app.insert_resource(content);
    open_crafting(&mut app);
    (app.world_mut().resource_mut::<Page>()).open(Looking::Making("test:lamp".into()));
    run_more(&mut app, "wait 3");
    let world = app.world_mut();
    let mut acts = world.query::<&Act>();
    let make = acts.iter(world).find(|act| makes(act)).cloned();
    let Some(Act::Make(requests)) = make else {
        panic!("it can be made");
    };
    let asks = ClientMessage::Craft {
        recipe: "test:stone".to_owned(),
        count: 1,
        keep: Vec::new(),
    };
    assert_eq!(requests, [asks]);
}

/// A scenario's `click` does what a click on those words does, in the part of
/// the screen it names.
#[test]
fn a_click_on_words_clicks_whats_there() {
    let mut app = crafting();
    open_page(&mut app, PICKAXE);
    run_more(&mut app, "click Page head: Made by\nwait 3");
    assert_eq!(app.world().resource::<Page>().tab, Tab::Made);
    run_more(&mut app, "click Back\nwait 3");
    assert_eq!(app.world().resource::<Page>().at, Looking::Nothing);
}

/// Three things a recipe takes all show, without scrolling, under what it
/// makes, with a description two lines long.
#[test]
fn what_a_recipe_takes_shows_whole() {
    let content = test_content(&[
        (
            "items/thing.json5",
            r#"{ name: "Thing", texture: "fixture:machine_side",
                 description: "Crushes four matching metal chunks into five of dust" }"#,
        ),
        (
            "recipes/thing.json5",
            r#"{ tags: "hand",
                 inputs: [{ item: "fixture:stone", count: 1 }, { item: "fixture:log", count: 1 },
                          { item: "fixture:planks", count: 1 }],
                 outputs: [{ item: "test:thing" }],
                 time: 1 }"#,
        ),
    ]);
    let mut app = test_game(Script::parse("camera 64.5 70 92.5 0 0\nwait 2").unwrap());
    app.insert_resource(content);
    open_crafting(&mut app);
    open_page(&mut app, "test:thing");
    let world = app.world_mut();
    let uses = (world.query::<&Act>().iter(world))
        .filter(|act| matches!(act, Act::Keep(_)))
        .count();
    assert_eq!(uses, 3);
    let body = page_body(world);
    assert_eq!(max_scroll(world.get::<ComputedNode>(body).unwrap()), 0.0);
}

/// The base game's seed tour is tied to natural harvest sites. Check
/// its survival recipe and the placed block, even with no renderer.
#[test]
fn the_first_walk_crafts_and_places_a_wick_lantern() {
    use crate::headless::server_world;
    use defaria_core::world::{Chunk, ChunkCoord, ChunkMap};
    let text = include_str!("../../../scenarios/wick-lantern.txt");
    let (make, place) = text.split_once("hotbar 9 none").unwrap();
    let mut app = test_game(Script::parse(&format!("mods mods\n{make}")).unwrap());
    run_more(&mut app, "");
    let content = app.world().resource::<Content>();
    let lamp = content.default_item("defaria:wick_lantern").unwrap();
    let block = content.default_state("defaria:wick_lantern").unwrap();
    assert_eq!(inventory(&mut app).count(lamp), 1);
    run_more(&mut app, &format!("hotbar 9 none{place}"));
    assert_eq!(inventory(&mut app).count(lamp), 0);
    let world = server_world(&app);
    let (coord, local) = ChunkCoord::split(IVec3::new(64, 19, 81));
    let entity = world.resource::<ChunkMap>().get(coord).unwrap();
    assert_eq!(world.get::<Chunk>(entity).unwrap().at(local), block);
}

/// Two ways to make a thing take lamps, which there aren't enough of for
/// both, and one takes stone too. What the page says it takes and gives is
/// what happens, of every way, and so does a right click on the tile.
#[test]
fn what_every_way_takes_and_gives_is_what_it_said() {
    let recipe = |takes: &str| {
        format!(
            r#"{{ tags: "hand", inputs: [{takes}],
                  outputs: [{{ item: "test:thing", count: 2 }}], time: 0.1 }}"#
        )
    };
    let content = test_content(&[
        (
            "items/thing.json5",
            r#"{ name: "Thing", texture: "fixture:machine_side" }"#,
        ),
        (
            "recipes/a.json5",
            &recipe(r#"{ item: "fixture:lamp", count: 2 }, { item: "fixture:glass" }"#),
        ),
        (
            "recipes/b.json5",
            &recipe(r#"{ item: "fixture:lamp", count: 3 }"#),
        ),
    ]);
    for by_page in [true, false] {
        let mut app = test_game(Script::parse("camera 64.5 70 92.5 0 0\nwait 2").unwrap());
        app.insert_resource(content.clone());
        open_crafting(&mut app);
        let of = |id: &str| content.default_item(id).unwrap();
        let (lamp, thing) = (of("fixture:lamp"), of("test:thing"));
        let server = crate::headless::server(&mut app);
        let mut players =
            server.query_filtered::<&mut Inventory, With<defaria_core::player::Player>>();
        let mut mine = Inventory::new();
        mine.add(&content, ItemStack::new(lamp, 9));
        mine.add(&content, ItemStack::new(of("fixture:glass"), 1));
        *players.single_mut(server).unwrap() = mine;
        run_more(&mut app, "wait 5");
        let tile = recipe_at(&mut app, "test:a");
        if by_page {
            open_page(&mut app, "test:a");
            act(&mut app, |act| matches!(act, Act::AmountTo(_)));
            let says = |app: &mut App, words: &str| {
                let mut texts = app.world_mut().query::<&Text>();
                texts.iter(app.world()).any(|text| text.0 == words)
            };
            for words in ["8 Lamp", "1 Glass", "6 Thing", "Make 6"] {
                assert!(says(&mut app, words), "{words}");
            }
            act(&mut app, makes);
        } else {
            run_more(&mut app, &click("MouseRight", tile));
        }
        run_more(&mut app, "wait 60");
        let after = inventory(&mut app);
        assert_eq!(after.count(thing), 6, "by the page: {by_page}");
        assert_eq!(after.count(lamp), 1);
        assert_eq!(after.count(of("fixture:glass")), 0);
    }
}

/// The second click of a double click on a tile isn't one on what the page
/// that opened has there.
#[test]
fn a_double_click_only_opens_the_page() {
    const PLANKS: &str = "fixture:planks[wood=fixture:oak]";
    let mut app = crafting();
    run_more(&mut app, "give log[wood=fixture:oak] 9\nwait 3");
    open_page(&mut app, PLANKS);
    let state = |app: &App| app.world().resource::<Page>().clone();
    let opened = state(&app);
    let world = app.world_mut();
    let mut acts = world.query::<(&Act, &ComputedNode, &UiGlobalTransform)>();
    let changes = |act: &Act| match act {
        Act::Recipe(id) => id != PLANKS,
        act => matches!(act, Act::Keep(_) | Act::Tab(Tab::Made | Tab::Used)),
    };
    let there: Vec<Rect> = (acts.iter(world))
        .filter(|(act, ..)| changes(act))
        .map(|(_, node, at)| Rect::from_center_size(at.translation, node.size))
        .collect();
    act(&mut app, |act| *act == Act::Back);
    // Its tile, moved under what there is to click on the page.
    let world = app.world_mut();
    let mut tiles = world.query::<(&RecipeEntry, &ComputedNode, &UiGlobalTransform, &mut Node)>();
    let (_, node, at, mut style) = (tiles.iter_mut(world))
        .find(|(entry, ..)| entry.recipe == PLANKS)
        .unwrap();
    let under = (there.iter().map(|rect| rect.center().y))
        .max_by(f32::total_cmp)
        .unwrap();
    style.margin.top = px((under - at.translation.y) / node.inverse_scale_factor.recip());
    run_more(&mut app, "wait 2");
    let at = recipe_at(&mut app, PLANKS);
    assert!(there.iter().any(|rect| rect.contains(at)), "{at} {there:?}");
    let twice = "hold MouseLeft 1\nwait 3\nhold MouseLeft 1\nwait 3";
    run_more(
        &mut app,
        &format!("cursor {} {}\nwait 2\n{twice}", at.x, at.y),
    );
    assert_eq!(state(&app), opened);
    // A while later it's a click on what's there.
    run_more(&mut app, "wait 35\nhold MouseLeft 1\nwait 3");
    assert_ne!(state(&app), opened);
}

/// The button that makes something stays under the pointer as the queue
/// shows, so clicking it again makes another.
#[test]
fn making_again_is_clicking_again() {
    let mut app = crafting();
    run_more(&mut app, "give planks[wood=fixture:oak] 60\nwait 3");
    open_page(&mut app, "fixture:sticks[wood=fixture:oak]");
    let before = act_at(&mut app, makes);
    run_more(
        &mut app,
        &format!("wait 35\n{}", click("MouseLeft", before)),
    );
    run_more(&mut app, "wait 3");
    assert_eq!(app.world().resource::<CraftQueue>().0.len(), 1);
    assert_eq!(act_at(&mut app, makes), before);
    run_more(&mut app, "hold MouseLeft 1\nwait 3");
    assert_eq!(app.world().resource::<CraftQueue>().0.len(), 2);
}
