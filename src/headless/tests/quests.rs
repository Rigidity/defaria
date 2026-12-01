//! Quests through the whole game: a waystone's script completes the
//! first quest's goal, which opens the next; placing and going below
//! height 0 count towards those, on the server, and the client is sent
//! the log.

use bevy::prelude::*;
use defaria_core::{content::Content, player::Player, quest::QuestLog};

use crate::headless::{Script, run_more, server, test_game};

/// The server's player's quest log.
fn log(app: &mut App) -> QuestLog {
    let world = server(app);
    let mut players = world.query_filtered::<&QuestLog, With<Player>>();
    players.single(world).unwrap().clone()
}

/// `scenarios/quests.txt`, run through.
#[test]
fn the_quests_scenario_plays_through() {
    let text = std::fs::read_to_string("scenarios/quests.txt").unwrap();
    let mut app = test_game(Script::parse(&text).unwrap());
    // Runs the scenario through, then waits a little more.
    run_more(&mut app, "wait 2");
    let log = log(&mut app);
    let content = server(&mut app).resource::<Content>().clone();
    assert!(log.done.contains("fixture:waystone"), "{log:?}");
    assert!(log.done.contains("fixture:descend"), "{log:?}");
    let gather = content.quest("fixture:gather").unwrap();
    assert_eq!(log.progress(gather, 1), 1, "one plank placed: {log:?}");
    assert_eq!(log.progress(gather, 0), 0);
    // The client has what the server has, and its HUD shows the first
    // open quest.
    let client = app
        .world()
        .resource::<defaria_client::quest_screen::Quests>();
    assert_eq!(client.0.as_ref(), Some(&log));
}

/// Where on screen the first entity with `T` matching `pick` is.
fn at<T: Component>(app: &mut App, pick: impl Fn(&T) -> bool) -> Vec2 {
    let mut found = app
        .world_mut()
        .query::<(&T, &bevy::ui::UiGlobalTransform)>();
    found
        .iter(app.world())
        .find(|(it, _)| pick(it))
        .expect("not on screen")
        .1
        .translation
}

/// J opens the quest screen; clicking a quest's row picks it, and
/// **Track** puts it on the HUD; J closes it.
#[test]
fn rows_and_track_are_clicked() {
    use defaria_client::quest_screen::{
        PickedQuest, QuestRow, QuestScreen, TrackButton, TrackedQuest,
    };
    let mut app = test_game(Script::parse("mods test-mods\nwait 1").unwrap());
    crate::headless::settle(&mut app);
    run_more(
        &mut app,
        "quest fixture:waystone\nwait 3\nhold MouseLeft 1\nwait 1\nhold KeyJ 1\nwait 3",
    );
    let mut screens = app.world_mut().query::<&QuestScreen>();
    assert_eq!(screens.iter(app.world()).count(), 1);
    let content = app.world().resource::<Content>().clone();
    let gather = content.quest_index("fixture:gather").unwrap();
    let row = at::<QuestRow>(&mut app, |row| row.0 == gather);
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 1\nhold MouseLeft 1\nwait 3",
            row.x, row.y
        ),
    );
    assert_eq!(
        app.world().resource::<PickedQuest>().0.as_deref(),
        Some("fixture:gather")
    );
    let track = at::<TrackButton>(&mut app, |_| true);
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 1\nhold MouseLeft 1\nwait 3",
            track.x, track.y
        ),
    );
    assert_eq!(
        app.world().resource::<TrackedQuest>().0.as_deref(),
        Some("fixture:gather")
    );
    run_more(&mut app, "hold KeyJ 1\nwait 3");
    assert_eq!(screens.iter(app.world()).count(), 0);
}
