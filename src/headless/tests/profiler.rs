//! The frame profiler through the whole game.

use defaria_core::profile::{self, Area, Frame};

use crate::headless::{Script, run_more, test_game};

fn took(frame: &Frame, area: Area) -> bool {
    frame.areas().iter().any(|&(of, _)| of == area)
}

/// F9 records the game's own frames and the server's, each with where its
/// time went, and stops them; the recording has no path in it.
#[test]
fn f9_records_frames_and_the_servers_ticks() {
    let mut app = test_game(Script::parse("mods test-mods\nwait 2\n").unwrap());
    run_more(&mut app, "wait 2");
    assert!(!profile::is_on());
    run_more(&mut app, "hold F9 1\nwait 30\n");
    assert!(profile::is_on());
    profile::catch_up();
    let history = profile::history().clone();
    assert!(history.frames.len() >= 25, "{}", history.frames.len());
    assert!(history.ticks.len() >= 25, "{}", history.ticks.len());
    for frame in history.frames.iter().chain(&history.ticks) {
        let whole: f32 = frame.areas().iter().map(|(_, ms)| ms).sum();
        assert!((whole - frame.ms).abs() < 0.05, "{frame:?}");
    }
    // Stepped with the client's frames here, the server's are part of them.
    assert!(history.frames.iter().any(|f| took(f, Area::Server)));
    assert!(history.frames.iter().any(|f| took(f, Area::Interface)));
    assert!(history.ticks.iter().any(|f| took(f, Area::Messages)));
    let saved = profile::recording(&history, &Vec::new());
    let bad = saved.split("\"").find(|word| word.contains('/'));
    assert_eq!(bad, None);

    run_more(&mut app, "hold F9 1\nwait 2\n");
    assert!(!profile::is_on());
}
