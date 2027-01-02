//! The recipe book through the whole game: R opens it on the known
//! recipes, and something new arriving adds one, marked new until the
//! book's been opened since.

use bevy::prelude::*;
use defaria_client::recipe_book::{BookRow, RecipeBook};

use crate::headless::{Script, run_more, settle, test_game};

fn rows(app: &mut App) -> Vec<BookRow> {
    let mut rows = app.world_mut().query::<&BookRow>();
    rows.iter(app.world()).cloned().collect()
}

fn open(app: &mut App) -> bool {
    let mut books = app.world_mut().query::<&RecipeBook>();
    books.iter(app.world()).next().is_some()
}

#[test]
fn the_book_shows_what_is_known() {
    let mut app = test_game(Script::parse("camera 64.5 70 92.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    // Survival, with the kit; the book opened once and closed.
    run_more(
        &mut app,
        "hold MouseLeft 1\nwait 1\nhold KeyC 1\nwait 3\nhold KeyR 1\nwait 3",
    );
    assert!(open(&mut app));
    let first = rows(&mut app);
    assert!(
        first
            .iter()
            .any(|row| row.recipe.starts_with("fixture:rock_pickaxe"))
    );
    assert!(
        !first
            .iter()
            .any(|row| row.recipe.starts_with("fixture:wrench"))
    );
    run_more(&mut app, "hold KeyR 1\nwait 2");
    assert!(!open(&mut app));
    // Again: nothing's new.
    run_more(&mut app, "hold KeyR 1\nwait 3");
    assert!(rows(&mut app).iter().all(|row| !row.new));
    run_more(
        &mut app,
        "hold KeyR 1\nwait 2\ngive stone[ore=copper] 1\nwait 3\nhold KeyR 1\nwait 3",
    );
    let after = rows(&mut app);
    let wrench = after
        .iter()
        .find(|row| row.recipe.starts_with("fixture:wrench"));
    assert!(wrench.is_some_and(|row| row.new), "{after:?}");
    assert!(after.iter().filter(|row| row.new).count() < after.len());
    // Opened again, it isn't new any more.
    run_more(&mut app, "hold KeyR 1\nwait 2\nhold KeyR 1\nwait 3");
    assert!(rows(&mut app).iter().all(|row| !row.new));
}

/// Opened in creative (every recipe shown) it marks nothing new, and
/// doesn't count what isn't known as seen: what survival learns after is
/// still new.
#[test]
fn creative_doesnt_spoil_whats_new() {
    let mut app = test_game(Script::parse("camera 64.5 70 92.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    run_more(&mut app, "hold MouseLeft 1\nwait 1\nhold KeyR 1\nwait 3");
    let all = rows(&mut app);
    assert!(
        all.iter()
            .any(|row| row.recipe.starts_with("fixture:wrench")),
        "creative shows all"
    );
    assert!(all.iter().all(|row| !row.new), "{all:?}");
    run_more(
        &mut app,
        "hold KeyR 1\nwait 2\nhold KeyC 1\nwait 3\nhold KeyR 1\nwait 3\nhold KeyR 1\nwait 2\n\
         give stone[ore=copper] 1\nwait 3\nhold KeyR 1\nwait 3",
    );
    let after = rows(&mut app);
    let wrench = after
        .iter()
        .find(|row| row.recipe.starts_with("fixture:wrench"));
    assert!(wrench.is_some_and(|row| row.new), "{after:?}");
}

/// The search box narrows the book, and typing an R in it doesn't close
/// it.
#[test]
fn the_book_searches() {
    let mut app = test_game(Script::parse("camera 64.5 70 92.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    run_more(&mut app, "hold MouseLeft 1\nwait 1\nhold KeyR 1\nwait 3");
    let field = {
        let mut fields = app.world_mut().query_filtered::<
            &bevy::ui::UiGlobalTransform,
            With<defaria_client::inventory_screen::search::SearchBox>,
        >();
        fields.single(app.world()).unwrap().translation
    };
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 1\nhold MouseLeft 1\nwait 2\ntype stick\nwait 3",
            field.x, field.y
        ),
    );
    let shown = rows(&mut app);
    assert!(
        shown
            .iter()
            .any(|row| row.recipe.starts_with("fixture:rock_pickaxe"))
    );
    assert!(
        !shown
            .iter()
            .any(|row| row.recipe.starts_with("fixture:smelt_sand")),
        "{shown:?}"
    );
    run_more(&mut app, "type r\nwait 2");
    assert!(open(&mut app));
}

/// Using the Carpenter's Notes in hand teaches splitting planks (which
/// carrying logs doesn't), which joins the book marked new; using them
/// again says there's nothing new, and they're kept. In creative it
/// teaches nothing.
#[test]
fn analysing_notes_teaches_their_recipes() {
    use defaria_client::{chat::ChatLog, inventory_screen::crafting::KnownByServer};
    let mut app = test_game(
        Script::parse(
            "camera 40.5 122.56 41.5 0 -65.2\nsettle\nfill 40 120 41 40 120 41 stone\nwait 2",
        )
        .unwrap(),
    );
    settle(&mut app);
    let split = "fixture:split_planks[wood=fixture:oak]";
    let known = |app: &App| {
        app.world()
            .resource::<KnownByServer>()
            .0
            .clone()
            .unwrap_or_default()
    };
    run_more(
        &mut app,
        "hold MouseLeft 1\nwait 1\nhold KeyC 1\nwait 3\n\
         give carpenters_notes 1\nhotbar 1 carpenters_notes\nwait 3",
    );
    // The kit has logs: planks are known, splitting them isn't.
    assert!(known(&app).contains("fixture:planks[wood=fixture:oak]"));
    assert!(!known(&app).contains(split), "hidden: logs don't teach it");
    // In creative, nothing.
    run_more(
        &mut app,
        "hold KeyC 1\nwait 2\nhold MouseRight 1\nwait 4\nhold KeyC 1\nwait 3",
    );
    assert!(!known(&app).contains(split));
    run_more(&mut app, "hold MouseRight 1\nwait 4");
    assert!(known(&app).contains(split), "{:?}", known(&app));
    let said = |app: &App| -> Vec<String> {
        let log = app.world().resource::<ChatLog>();
        log.lines
            .iter()
            .map(|(line, _)| line.text.clone())
            .collect()
    };
    assert!(
        said(&app).iter().any(|line| {
            line.starts_with("Analysing the Carpenter's Notes taught you: ")
                && line.ends_with("Planks (and 2 more like it)")
        }),
        "{:?}",
        said(&app)
    );
    run_more(&mut app, "hold MouseRight 1\nwait 4");
    assert!(
        said(&app)
            .iter()
            .any(|line| line == "Nothing new to learn from the Carpenter's Notes")
    );
    // Kept, and the book has it, new, with the other way to make planks.
    let notes = defaria_core::content::fixture()
        .default_item("fixture:carpenters_notes")
        .unwrap();
    let kept = {
        let server = crate::headless::server(&mut app);
        let mut players =
            server.query_filtered::<&defaria_core::inventory::Inventory, With<defaria_core::player::Player>>();
        players.single(server).unwrap().count(notes)
    };
    assert_eq!(kept, 1);
    run_more(&mut app, "hold KeyR 1\nwait 3");
    let book = rows(&mut app);
    let row = book
        .iter()
        .find(|row| row.recipe.starts_with("fixture:planks"));
    assert!(
        row.is_some_and(|row| row.new && row.recipes == 2),
        "{book:?}"
    );
    // Its page has both, each with how many it gives.
    let recipe = row.unwrap().recipe.clone();
    app.insert_resource(defaria_client::recipe_book::PickedEntry(Some(recipe)));
    run_more(&mut app, "wait 3");
    let mut texts = app.world_mut().query::<&Text>();
    let mut gives: Vec<String> = (texts.iter(app.world()))
        .filter_map(|text| text.0.strip_prefix("Gives "))
        .map(|text| text.split(' ').next().unwrap().to_owned())
        .collect();
    gives.sort();
    // Each by hand, and in the assembler, which makes what hands do.
    assert_eq!(gives, ["4", "4", "6", "6"], "sawn, and split");
}
