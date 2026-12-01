//! Sounds in the game: there's no audio in tests, so they read what
//! would have played (`defaria_client::sound::SoundLog`).

use bevy::prelude::*;
use defaria_client::sound::SoundLog;
use defaria_core::{content::BlockState, world::Voxels};

use crate::headless::{Script, run_more, settle, test_game};

fn played(app: &App, id: &str) -> usize {
    app.world().resource::<SoundLog>().count(id)
}

/// Through the real game: mining a stone strikes it, each blow with the
/// stone's sound, and breaking it sounds too; the server shows both to
/// the client, which plays them.
#[test]
fn mining_a_block_sounds() {
    // A stone in the air, the camera two blocks over it looking down.
    let script = Script::parse("camera 40.5 123 40.5 0 -90\nwait 2").unwrap();
    let mut app = test_game(script);
    settle(&mut app);
    run_more(&mut app, "fill 40 120 40 40 120 40 stone\nwait 2");
    run_more(&mut app, "hold MouseLeft 1  # lock the cursor\nwait 5");
    let before = played(&app, "fixture:stone");
    // Half a second of mining: a blow at the start and every quarter
    // second after.
    run_more(&mut app, "press MouseLeft\nwait 30");
    let mining = played(&app, "fixture:stone") - before;
    assert!((2..=3).contains(&mining), "{mining} blows");
    // Held until it breaks.
    run_more(&mut app, "wait 240\nrelease MouseLeft\nwait 2");
    let broken = played(&app, "fixture:stone") - before;
    assert!(broken > mining, "{broken} after {mining} blows");
    // The client's copy: the stone's gone.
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
