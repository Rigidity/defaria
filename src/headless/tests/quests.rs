//! Quests through the whole game: a waystone's script completes the
//! first quest's goal, which opens the next; placing and going below
//! height 0 count towards those, on the server.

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
}
