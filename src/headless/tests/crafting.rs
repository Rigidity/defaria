//! Crafting from the inventory screen in survival, through the whole game:
//! clicking a recipe picks it, and its button queues it on the server,
//! which makes its missing ingredients first and the item after; clicking
//! the queue cancels.

use bevy::{prelude::*, ui::UiGlobalTransform};
use defaria_client::inventory_screen::{
    crafting::{CraftQueue, QueueSlot, RecipeEntry, RecipeGrid, ShowButton, ShowRecipes},
    recipe_details::{MakeButton, PickedRecipe, RecipeDetails, VariantButton, WayButton},
};
use defaria_client::ui::{
    Faded, Prominent, UiTheme,
    scroll::{Scrollable, max_scroll},
};
use defaria_core::{
    content::{Content, ItemState},
    hotbar::Hotbar,
    inventory::Inventory,
    player::LocalPlayer,
    testing::test_content,
};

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
    let mut found = buttons.iter(app.world()).filter(|(b, _)| **b == wanted);
    found.next().expect("the button").1.translation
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

/// Clicking a pickaxe only picks it; its button makes the sticks it needs
/// from planks, then the pickaxe, over their recipes' time; the queue shows
/// it meanwhile.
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
    let at = recipe_at(&mut app, PICKAXE);
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 3");
    let picked = app.world().resource::<PickedRecipe>().current.clone();
    assert_eq!(picked.as_deref(), Some(PICKAXE));
    assert_eq!(inventory(&mut app), before, "only picked");
    let at = button_at(&mut app, MakeButton::One);
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 3");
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
    let at = recipe_at(&mut app, PICKAXE);
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 3");
    let other = "fixture:rock_pickaxe[rock=fixture:stone,wood=fixture:spruce]";
    let button = VariantButton(other.into());
    let mut variants = app.world_mut().query::<(&VariantButton, Has<Faded>)>();
    assert!(
        variants
            .iter(app.world())
            .any(|(b, faded)| b == &button && faded)
    );
    let at = button_at(&mut app, button);
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 3");
    assert_eq!(
        app.world().resource::<PickedRecipe>().current.as_deref(),
        Some(other)
    );
    // Both material rows and both ingredients fit at the default size.
    let world = app.world_mut();
    let list = details_list(world);
    assert_eq!(max_scroll(world.get::<ComputedNode>(list).unwrap()), 0.0);
    let mut buttons = app
        .world_mut()
        .query::<(&MakeButton, Has<bevy::ui::InteractionDisabled>)>();
    assert_eq!(
        buttons
            .iter(app.world())
            .filter(|(_, disabled)| *disabled)
            .count(),
        3
    );
    let mut variants = app.world_mut().query::<&VariantButton>();
    assert_eq!(
        variants.iter(app.world()).count(),
        4,
        "two heads and two handles"
    );
    let mut children = app.world_mut().query::<&Children>();
    let world = app.world();
    let icons = children
        .query(world)
        .iter_descendants(list)
        .filter(|&e| world.get::<defaria_client::ui::ItemIcon>(e).is_some())
        .count();
    assert_eq!(icons, 3, "the result and two ingredients");
    run_more(
        &mut app,
        "hold KeyE 1\nwait 3\ngive stick[wood=fixture:spruce] 2\nwait 3\nhold KeyE 1\nwait 4",
    );
    recipe_at(&mut app, other);
    let at = button_at(&mut app, MakeButton::One);
    run_more(&mut app, &click("MouseLeft", at));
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
    let at = recipe_at(&mut app, PICKAXE);
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 3");
    let other = "fixture:rock_pickaxe[rock=fixture:stone,wood=fixture:spruce]";
    // Move off the button before release. The pick stays put but the
    // deferred inventory refresh must still make the other handle bright.
    let at = button_at(&mut app, VariantButton(other.into()));
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 2\npress MouseLeft\nwait 2\ngive stick[wood=fixture:spruce] 2\nwait 5\ncursor 20 20\nwait 2\nrelease MouseLeft\nwait 3",
            at.x, at.y
        ),
    );
    assert_eq!(
        app.world().resource::<PickedRecipe>().current.as_deref(),
        Some(PICKAXE)
    );
    let mut variants = app.world_mut().query::<(&VariantButton, Has<Faded>)>();
    assert!(
        variants
            .iter(app.world())
            .any(|(b, faded)| b.0 == other && !faded)
    );

    // A release over the same button, on the other hand, should pick it.
    let at = button_at(&mut app, VariantButton(other.into()));
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 2\npress MouseLeft\nwait 2\ngive stick[wood=fixture:oak] 2\nwait 5\nrelease MouseLeft\nwait 3",
            at.x, at.y
        ),
    );
    assert_eq!(
        app.world().resource::<PickedRecipe>().current.as_deref(),
        Some(other)
    );
    let mut buttons = app
        .world_mut()
        .query::<(&MakeButton, Has<bevy::ui::InteractionDisabled>)>();
    assert!(
        buttons
            .iter(app.world())
            .any(|(button, disabled)| *button == MakeButton::One && !disabled)
    );
}

/// A wheel event can move a pressed choice away without moving the
/// pointer. The next normal selection must update both details and Make.
#[test]
fn scrolling_a_pressed_choice_away_does_not_freeze_details() {
    let mut app = crafting();
    run_more(&mut app, "give log[wood=fixture:spruce] 1\nwait 5");
    let planks = "fixture:planks[wood=fixture:oak]";
    let at = recipe_at(&mut app, planks);
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 3");

    // Give the list the overflow of a long mod recipe.
    let list = details_list(app.world_mut());
    app.world_mut().entity_mut(list).with_child(Node {
        height: px(200),
        flex_shrink: 0.0,
        ..default()
    });
    run_more(&mut app, "wait 3");
    let choice = VariantButton("fixture:planks[wood=fixture:spruce]".into());
    let at = button_at(&mut app, choice);
    run_more(
        &mut app,
        &format!("cursor {} {}\nwait 2\npress MouseLeft\nwait 2", at.x, at.y),
    );
    let world = app.world_mut();
    assert!(
        world
            .query_filtered::<&VariantButton, With<bevy::ui::Pressed>>()
            .iter(world)
            .any(|b| b.0 == "fixture:planks[wood=fixture:spruce]")
    );
    run_more(&mut app, "scroll -6\nwait 4\nrelease MouseLeft\nwait 3");
    assert!(app.world().get::<ScrollPosition>(list).unwrap().y > 40.0);
    let world = app.world_mut();
    assert!(
        world
            .query_filtered::<&VariantButton, With<bevy::ui::Pressed>>()
            .iter(world)
            .next()
            .is_none()
    );
    assert_eq!(
        app.world().resource::<PickedRecipe>().current.as_deref(),
        Some(planks)
    );

    let at = recipe_at(&mut app, PICKAXE);
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 3");
    assert_eq!(
        app.world().resource::<PickedRecipe>().current.as_deref(),
        Some(PICKAXE)
    );
    assert_eq!(app.world().get::<ScrollPosition>(list).unwrap().y, 0.0);
    let result = item(
        &app,
        "fixture:pickaxe",
        &[("head", "fixture:stone"), ("handle", "fixture:oak")],
    );
    let mut children = app.world_mut().query::<&Children>();
    let world = app.world();
    let icon = children
        .query(world)
        .iter_descendants(list)
        .find_map(|e| world.get::<defaria_client::ui::ItemIcon>(e))
        .unwrap();
    assert_eq!(icon.0, Some(result));
    let at = button_at(&mut app, MakeButton::One);
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 3");
    let queue = &app.world().resource::<CraftQueue>().0;
    assert_eq!(queue.len(), 1);
    assert_eq!((queue[0].item, queue[0].count), (result, 1));
    run_more(&mut app, "wait 100");
    assert_eq!(inventory(&mut app).count(result), 1);
}

/// A second mouse button can change the selection while a swatch is held.
/// The old swatch must disappear before Make can target the new recipe.
#[test]
fn a_new_selection_supersedes_a_held_choice() {
    let mut app = crafting();
    run_more(&mut app, "give log[wood=fixture:spruce] 1\nwait 5");
    let at = recipe_at(&mut app, "fixture:planks[wood=fixture:oak]");
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 3");
    let choice = VariantButton("fixture:planks[wood=fixture:spruce]".into());
    let at = button_at(&mut app, choice);
    run_more(
        &mut app,
        &format!("cursor {} {}\nwait 2\npress MouseRight\nwait 2", at.x, at.y),
    );
    let at = recipe_at(&mut app, PICKAXE);
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 3");
    assert_eq!(
        app.world().resource::<PickedRecipe>().current.as_deref(),
        Some(PICKAXE)
    );
    let world = app.world_mut();
    assert!(
        world
            .query::<&Text>()
            .iter(world)
            .any(|text| text.0 == "Stone Pickaxe (Handle: Oak)")
    );
    run_more(&mut app, "release MouseRight\nwait 2");
}

/// Clicking the picked recipe again makes one, and a button over the grid
/// chooses to see only what can be made.
#[test]
fn clicking_again_crafts_and_the_buttons_choose_what_shows() {
    let mut app = crafting();
    let at = recipe_at(&mut app, PICKAXE);
    let queued = |app: &App| -> Vec<u32> {
        let queue = app.world().resource::<CraftQueue>();
        queue.0.iter().map(|view| view.count).collect()
    };
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 3");
    assert!(queued(&app).is_empty(), "only picked");
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 3");
    assert_eq!(queued(&app), [1]);
    let at = button_at(&mut app, ShowButton(ShowRecipes::CanMake));
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 3");
    let shows = *app.world().resource::<ShowRecipes>();
    assert_eq!(shows, ShowRecipes::CanMake);
}

/// Right click queues five; clicking the queue cancels the last, and
/// right clicking it the rest, giving back what they took.
#[test]
fn the_queue_cancels() {
    let mut app = crafting();
    let stone = item(&app, "fixture:stone", &[]);
    let before = inventory(&mut app).count(stone);
    let at = recipe_at(&mut app, PICKAXE);
    run_more(&mut app, &click("MouseRight", at));
    run_more(&mut app, "wait 2");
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
    let mut app = test_game(Script::parse("camera 64.5 70 92.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    let before = inventory(&mut app);
    app.world_mut().write_message(defaria_client::net::ToServer(
        defaria_core::net::ClientMessage::Craft {
            recipe: PICKAXE.into(),
            count: 1,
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

/// Planks sawn or split are one tile, and a button beside it picks the
/// other way, which is then what's made.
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
    let buttons = |app: &mut App| -> Vec<(String, bool)> {
        let mut ways = (app.world_mut()).query::<(&WayButton, Has<Prominent>)>();
        let mut ways: Vec<_> = (ways.iter(app.world()))
            .map(|(way, on)| (way.0.clone(), on))
            .collect();
        ways.sort();
        ways
    };
    assert_eq!(tiles(&mut app), [(SAW.to_owned(), 2)]);
    assert!(buttons(&mut app).is_empty(), "nothing's picked");
    let at = recipe_at(&mut app, SAW);
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 3");
    assert_eq!(
        buttons(&mut app),
        [(SAW.to_owned(), true), (SPLIT.to_owned(), false)]
    );
    let at = button_at(&mut app, WayButton(SPLIT.to_owned()));
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 3");
    let picked = app.world().resource::<PickedRecipe>().current.clone();
    assert_eq!(picked.as_deref(), Some(SPLIT));
    assert_eq!(
        buttons(&mut app),
        [(SAW.to_owned(), false), (SPLIT.to_owned(), true)]
    );
    assert_eq!(tiles(&mut app), [(SPLIT.to_owned(), 2)]);
    let planks = item(&app, "fixture:planks", &[("wood", "fixture:oak")]);
    let before = inventory(&mut app).count(planks);
    let at = button_at(&mut app, MakeButton::One);
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 90");
    let made = inventory(&mut app).count(planks) - before;
    assert_eq!(made, 6, "split, not sawn");
    // A way there's nothing left for is dim, and may still be picked.
    let faded = |app: &mut App| -> Vec<bool> {
        let mut ways = app.world_mut().query::<(&WayButton, Has<Faded>)>();
        ways.iter(app.world()).map(|(_, faded)| faded).collect()
    };
    assert_eq!(faded(&mut app), [false, false]);
    let server = crate::headless::server(&mut app);
    let mut players = server.query_filtered::<&mut Inventory, With<defaria_core::player::Player>>();
    *players.single_mut(server).unwrap() = Inventory::new();
    run_more(&mut app, "wait 5");
    assert_eq!(faded(&mut app), [true, true]);
}

/// Four rows of recipes show whole, over the picked recipe's details and
/// the queue.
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

fn details_list(world: &mut World) -> Entity {
    let mut details = world.query_filtered::<Entity, With<RecipeDetails>>();
    let details = details.single(world).unwrap();
    let mut children = world.query::<&Children>();
    let children = children.query(world);
    (children.iter_descendants(details))
        .find(|&entity| world.get::<Scrollable>(entity).is_some())
        .expect("what it takes")
}

/// Picking an unavailable way keeps it selected, with a visible way back
/// to the one the player can make, even after reopening the inventory.
#[test]
fn a_remembered_way_leaves_the_available_way_in_reach() {
    let content = test_content(&[
        (
            "items/thing.json5",
            r#"{ name: "Thing", texture: "fixture:machine_side",
            description: "A long description that would push the other way to make this item below the bottom of the details." }"#,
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
    let at = recipe_at(&mut app, "test:stone");
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 4");
    let choose = |app: &mut App, id: &str| {
        let at = button_at(app, WayButton(id.into()));
        run_more(app, &click("MouseLeft", at));
        run_more(app, "wait 4");
    };
    choose(&mut app, "test:lamp");
    run_more(&mut app, "hold KeyE 1\nwait 3\nhold KeyE 1\nwait 5");
    let world = app.world_mut();
    assert_eq!(
        world.resource::<PickedRecipe>().current.as_deref(),
        Some("test:lamp")
    );
    let list = details_list(world);
    assert_eq!(max_scroll(world.get::<ComputedNode>(list).unwrap()), 0.0);
    let hint = |world: &mut World| {
        world
            .query::<&Text>()
            .iter(world)
            .any(|t| t.0 == "other way ready")
    };
    assert!(hint(world));
    choose(&mut app, "test:stone");
    assert!(!hint(app.world_mut()));
    assert_eq!(
        app.world().resource::<PickedRecipe>().current.as_deref(),
        Some("test:stone")
    );
}

/// Three things a recipe takes all show, without scrolling, under what it
/// makes with a description two lines long.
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
    app.world_mut().resource_mut::<PickedRecipe>().current = Some("test:thing".into());
    run_more(&mut app, "wait 3");
    let world = app.world_mut();
    let list = details_list(world);
    let mut children = world.query::<&Children>();
    let children = children.query(world);
    let ingredients = children
        .iter_descendants(list)
        .filter_map(|entity| world.get::<Text>(entity))
        .filter(|text| text.0 == "1")
        .count();
    assert_eq!(ingredients, 3);
    assert_eq!(max_scroll(world.get::<ComputedNode>(list).unwrap()), 0.0);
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
