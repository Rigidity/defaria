//! Clues through the whole game: a command, reading a plaque and
//! analysing a fragment each find one on the server, the client is sent
//! the log, and reading opens the journal at the plaque's.

use bevy::prelude::*;
use defaria_core::{clue::ClueLog, player::Player};

use crate::headless::{Script, run_more, server, test_game};

/// The server's player's clues.
fn log(app: &mut App) -> ClueLog {
    let world = server(app);
    let mut players = world.query_filtered::<&ClueLog, With<Player>>();
    players.single(world).unwrap().clone()
}

/// `scenarios/journal.txt`, run through.
#[test]
fn the_journal_scenario_plays_through() {
    let text = std::fs::read_to_string("scenarios/journal.txt").unwrap();
    let mut app = test_game(Script::parse(&text).unwrap());
    run_more(&mut app, "wait 2");
    let log = log(&mut app);
    for id in ["fixture:waystone", "fixture:plaque", "fixture:fragment"] {
        assert!(log.knows(id), "{id}: {log:?}");
    }
    assert!(!log.knows("fixture:unread"));
    // The client has what the server has, and the journal is open on
    // the clue picked last.
    let client = app.world().resource::<defaria_client::journal::Clues>();
    assert_eq!(client.0.as_ref(), Some(&log));
    let picked = app
        .world()
        .resource::<defaria_client::journal::PickedClue>();
    assert_eq!(picked.0.as_deref(), Some("fixture:waystone"));
    let mut journals = app.world_mut().query::<&defaria_client::journal::Journal>();
    assert_eq!(journals.iter(app.world()).count(), 1);
}

/// A stone pickaxe is enough to find the way to the first Veyrite.
#[test]
fn survival_pickaxe_finds_veyrite_notes_before_any_ore() {
    let text = include_str!("../../../scenarios/veyrite-notes.txt");
    let (start, analyse) = text.split_once("hold MouseRight").unwrap();
    let mut app = test_game(Script::parse(&format!("mods mods\n{start}")).unwrap());
    run_more(&mut app, "");
    assert!(!log(&mut app).knows("defaria:veyrite"));
    run_more(&mut app, &format!("hold MouseRight{analyse}"));
    assert!(log(&mut app).knows("defaria:veyrite"));
    let picked = app
        .world()
        .resource::<defaria_client::journal::PickedClue>();
    assert_eq!(picked.0.as_deref(), Some("defaria:veyrite"));
}
