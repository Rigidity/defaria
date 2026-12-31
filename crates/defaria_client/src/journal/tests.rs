use super::*;
use crate::notice::{Notice, NoticeQueue, show_notices, spawn_notices};
use defaria_core::content::fixture;

fn log(found: &[&str]) -> ClueLog {
    ClueLog(found.iter().map(|id| id.to_string()).collect())
}

fn app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(100),
        ))
        .insert_resource(fixture().clone())
        .init_resource::<UiTheme>()
        .init_resource::<Clues>()
        .init_resource::<JournalSeen>()
        .init_resource::<PickedClue>()
        .init_resource::<NoticeQueue>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_message::<FromServer>()
        .add_systems(Startup, spawn_notices)
        .add_systems(
            Update,
            (
                take_clues,
                open_at_read,
                toggle_journal,
                fill_list,
                (show_rows, show_details, show_notices),
            )
                .chain(),
        );
    app.update();
    app
}

fn send(app: &mut App, message: ServerMessage) {
    app.world_mut().write_message(FromServer(message));
    app.update();
}

fn notices(app: &mut App) -> usize {
    let mut notices = app.world_mut().query::<&Notice>();
    notices.iter(app.world()).count()
}

fn press_l(app: &mut App) {
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.press(KeyCode::KeyL);
    app.update();
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.release(KeyCode::KeyL);
    keys.clear();
}

fn journals(app: &mut App) -> usize {
    let mut journals = app.world_mut().query::<&Journal>();
    journals.iter(app.world()).count()
}

/// Every text on screen, in no order.
fn texts(app: &mut App) -> Vec<String> {
    let mut texts = app.world_mut().query::<&Text>();
    texts.iter(app.world()).map(|text| text.0.clone()).collect()
}

/// The rows, as (title, marked new), in list order.
fn rows(app: &mut App) -> Vec<(String, bool)> {
    let content = fixture();
    let new = {
        let mut journals = app.world_mut().query::<&Journal>();
        journals.single(app.world()).unwrap().new.clone()
    };
    let mut rows = app.world_mut().query::<&ClueRow>();
    let mut rows: Vec<usize> = rows.iter(app.world()).map(|row| row.0).collect();
    rows.sort();
    rows.into_iter()
        .map(|i| {
            let clue = &content.clues[i];
            (clue.title.clone(), new.contains(&clue.id))
        })
        .collect()
}

#[test]
fn threads_group_the_clues_found() {
    let content = fixture();
    let found = log(&["fixture:waystone", "fixture:plaque", "fixture:fragment"]);
    let grouped: Vec<(&str, Vec<&str>)> = (threads(&found, content).into_iter())
        .map(|(thread, clues)| {
            let ids = clues.into_iter().map(|i| content.clues[i].id.as_str());
            (thread, ids.collect())
        })
        .collect();
    assert_eq!(
        grouped,
        [
            ("Test Site", vec!["fixture:fragment", "fixture:plaque"]),
            ("Test Thread", vec!["fixture:waystone"]),
        ]
    );
    // A clue no mod defines isn't listed.
    assert!(threads(&log(&["other:gone"]), content).is_empty());
}

/// The first log is what the player had: no notice. A clue found in a
/// later one shows one.
#[test]
fn a_clue_found_shows_a_notice() {
    let mut app = app();
    send(&mut app, ServerMessage::Clues(log(&["fixture:plaque"])));
    assert_eq!(notices(&mut app), 0);
    send(
        &mut app,
        ServerMessage::Clues(log(&["fixture:plaque", "fixture:fragment"])),
    );
    assert_eq!(notices(&mut app), 1);
    let shown = texts(&mut app);
    for text in [NOTICE_HEADING, "The Fragment"] {
        assert!(shown.iter().any(|t| t == text), "{text}: {shown:?}");
    }
}

#[test]
fn empty_journal_hints_at_item_clues_with_the_bound_control() {
    use crate::settings::PlayerSettings;
    use defaria_core::settings::Binding;

    let mut app = app();
    let mut settings = PlayerSettings::default();
    settings
        .0
        .bindings
        .set(Action::Use, Binding::Key(KeyCode::KeyK));
    app.insert_resource(settings);
    press_l(&mut app);
    let hint = |text: &String| text.contains("Some items reveal clues");
    assert!(texts(&mut app).iter().any(|t| hint(t) && t.contains("(K)")));

    send(&mut app, ServerMessage::Clues(log(&["fixture:plaque"])));
    assert!(!texts(&mut app).iter().any(hint));

    app.world_mut()
        .resource_mut::<Content>()
        .clues_analysed
        .clear();
    send(&mut app, ServerMessage::Clues(log(&[])));
    assert!(texts(&mut app).iter().any(|t| t == "Nothing found yet"));
    assert!(!texts(&mut app).iter().any(hint));
}

/// L opens the journal on the first clue new since it was last open,
/// those found since the first log marked new; clues found while it's
/// open join the list, new; it opens again with nothing new; L closes
/// it.
#[test]
fn the_journal_lists_and_shows_clues() {
    let mut app = app();
    press_l(&mut app);
    assert_eq!(journals(&mut app), 1);
    assert!(texts(&mut app).iter().any(|t| t == "Nothing found yet"));
    press_l(&mut app);
    assert_eq!(journals(&mut app), 0);

    send(&mut app, ServerMessage::Clues(log(&["fixture:waystone"])));
    send(
        &mut app,
        ServerMessage::Clues(log(&["fixture:waystone", "fixture:plaque"])),
    );
    press_l(&mut app);
    assert_eq!(
        rows(&mut app),
        [("The Plaque".into(), true), ("The Waystone".into(), false)]
    );
    assert_eq!(
        app.world().resource::<PickedClue>().0.as_deref(),
        Some("fixture:plaque"),
        "the new one"
    );
    let shown = texts(&mut app);
    for text in [
        "Test Site",
        "Test Thread",
        "The Plaque",
        "Test clue text: found by reading a plaque. It leads to the fragment.",
        "Linked to",
        "Not found yet",
        "The Waystone",
    ] {
        assert!(shown.iter().any(|t| t == text), "{text}: {shown:?}");
    }

    // Found while it's open: listed, and new.
    send(
        &mut app,
        ServerMessage::Clues(log(&[
            "fixture:waystone",
            "fixture:plaque",
            "fixture:fragment",
        ])),
    );
    assert_eq!(
        rows(&mut app),
        [
            ("The Fragment".into(), true),
            ("The Plaque".into(), true),
            ("The Waystone".into(), false)
        ]
    );
    assert!(texts(&mut app).iter().any(|t| t == "The Fragment"));

    // Picked: another clue shows.
    app.world_mut().resource_mut::<PickedClue>().0 = Some("fixture:waystone".into());
    app.update();
    let shown = texts(&mut app);
    assert!(shown.iter().any(|t| t == "The Plaque"), "{shown:?}");
    assert!(shown.iter().any(|t| t == "Not found yet"), "{shown:?}");

    press_l(&mut app);
    assert_eq!(journals(&mut app), 0);
    press_l(&mut app);
    assert!(rows(&mut app).iter().all(|(_, new)| !new), "all seen");
    assert_eq!(
        app.world().resource::<PickedClue>().0.as_deref(),
        Some("fixture:waystone"),
        "what was picked stays picked"
    );

    // One found since: it opens on that.
    press_l(&mut app);
    send(
        &mut app,
        ServerMessage::Clues(log(&[
            "fixture:waystone",
            "fixture:plaque",
            "fixture:fragment",
            "fixture:unread",
        ])),
    );
    press_l(&mut app);
    assert_eq!(
        app.world().resource::<PickedClue>().0.as_deref(),
        Some("fixture:unread")
    );
}

/// Leaving a world forgets its clues: the next world's first log is what
/// the player had there, so nothing in it is news.
#[test]
fn leaving_forgets_the_clues() {
    let mut app = app();
    app.add_systems(PostUpdate, forget_clues.run_if(resource_exists::<Leave>));
    send(&mut app, ServerMessage::Clues(log(&["fixture:plaque"])));
    app.world_mut().insert_resource(Leave);
    app.update();
    app.world_mut().remove_resource::<Leave>();
    assert_eq!(app.world().resource::<Clues>().0, None);
    assert_eq!(app.world().resource::<JournalSeen>().0, None);
    send(
        &mut app,
        ServerMessage::Clues(log(&["fixture:waystone", "fixture:fragment"])),
    );
    assert_eq!(notices(&mut app), 0);
    press_l(&mut app);
    assert!(rows(&mut app).iter().all(|(_, new)| !new));
}

#[derive(Resource)]
struct Leave;

/// Reading a block opens the journal at its clue; one already open picks
/// it.
#[test]
fn reading_opens_the_journal_at_the_clue() {
    let mut app = app();
    send(&mut app, ServerMessage::Clues(log(&["fixture:waystone"])));
    app.world_mut()
        .write_message(FromServer(ServerMessage::ReadClue("fixture:plaque".into())));
    send(
        &mut app,
        ServerMessage::Clues(log(&["fixture:waystone", "fixture:plaque"])),
    );
    assert_eq!(journals(&mut app), 1);
    assert_eq!(
        app.world().resource::<PickedClue>().0.as_deref(),
        Some("fixture:plaque")
    );
    assert!(texts(&mut app).iter().any(|t| t == "The Plaque"));
    send(&mut app, ServerMessage::ReadClue("fixture:waystone".into()));
    assert_eq!(journals(&mut app), 1);
    assert_eq!(
        app.world().resource::<PickedClue>().0.as_deref(),
        Some("fixture:waystone")
    );
    // A clue no mod defines opens nothing.
    press_l(&mut app);
    send(&mut app, ServerMessage::ReadClue("other:gone".into()));
    assert_eq!(journals(&mut app), 0);
}
