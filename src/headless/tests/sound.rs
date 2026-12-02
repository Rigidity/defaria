//! Sounds in the game: there's no audio in tests, so they read what
//! would have played (`defaria_client::sound::SoundLog`).

use bevy::prelude::*;
use defaria_client::sound::SoundLog;
use defaria_core::{content::BlockState, world::Voxels};

use crate::headless::{Script, run_more, settle, test_game};

fn played(app: &App, id: &str) -> usize {
    app.world().resource::<SoundLog>().count(id)
}

/// Through the real game: mining glass strikes it, each blow with
/// stone's sound (glass's `all`), and breaking it sounds like glass; the
/// server shows both to the client, which plays them.
#[test]
fn mining_a_block_sounds() {
    // Glass in the air, and a stone beside it to stand on, looking down
    // at the glass.
    let script = Script::parse("camera 40.5 122.56 41.5 0 -58\nwait 2").unwrap();
    let mut app = test_game(script);
    settle(&mut app);
    run_more(
        &mut app,
        "fill 40 120 40 40 120 40 glass\nfill 40 120 41 40 120 41 stone\nwait 2",
    );
    // In survival, which mines for a time (creative breaks at once).
    run_more(
        &mut app,
        "hold MouseLeft 1  # lock the cursor\nwait 1\nhold KeyC 1\nwait 30",
    );
    let before = played(&app, "fixture:stone");
    // A sixth of a second of mining (glass breaks in under a quarter):
    // the first blow.
    run_more(&mut app, "press MouseLeft\nwait 10");
    assert_eq!(played(&app, "fixture:stone") - before, 1);
    assert_eq!(played(&app, "fixture:glass"), 0);
    // Held until it breaks: the glass sound, once, and no more blows with
    // nothing left to strike.
    run_more(&mut app, "wait 60\nrelease MouseLeft\nwait 2");
    assert_eq!(played(&app, "fixture:glass"), 1);
    assert_eq!(played(&app, "fixture:stone") - before, 1);
    // The client's copy: the glass is gone.
    let gone = app
        .world_mut()
        .run_system_cached_with(
            |In(pos): In<IVec3>, voxels: Voxels| voxels.get(pos),
            IVec3::new(40, 120, 40),
        )
        .unwrap();
    assert_eq!(gone, Some(BlockState::AIR));
}

/// Walking on the ground steps: the player stops flying (Space twice),
/// lands on a stone floor and walks forward for a second.
#[test]
fn walking_steps() {
    let script = Script::parse("camera 40.5 123 40.5 0 0\nwait 2").unwrap();
    let mut app = test_game(script);
    settle(&mut app);
    run_more(&mut app, "fill 30 120 30 50 120 50 stone\nwait 2");
    run_more(
        &mut app,
        "hold MouseLeft 1  # lock the cursor\n\
         press Space\nwait 1\nrelease Space\nwait 1\n\
         press Space\nwait 1\nrelease Space\nwait 30",
    );
    let before = played(&app, "fixture:stone");
    run_more(&mut app, "hold KeyW 60\nwait 2");
    let steps = played(&app, "fixture:stone") - before;
    assert!((1..=4).contains(&steps), "{steps} steps");
}
