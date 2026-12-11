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

/// Music through the real game: the test planet's short silences, so a
/// tune plays within a few seconds of arriving, out in the open, and
/// another after it.
#[test]
fn music_plays_now_and_then() {
    let script = Script::parse("camera 40.5 123 40.5 0 0\nwait 2").unwrap();
    let mut app = test_game(script);
    settle(&mut app);
    let tunes = |app: &App| {
        [
            "fixture:day_tune",
            "fixture:night_tune",
            "fixture:deep_tune",
        ]
        .iter()
        .map(|id| played(app, id))
        .sum::<usize>()
    };
    run_more(&mut app, "wait 600");
    let heard = tunes(&app);
    assert!((2..=6).contains(&heard), "{heard} tunes in ten seconds");
}

/// Through the real game, the looped sounds: a generator burning a log
/// hums, water poured into the air falls with its flowing sound, and rain
/// in the open plays its own, each counted once as it starts
/// (`defaria_client::ambience`).
#[test]
fn machines_flowing_water_and_rain_loop() {
    let script = Script::parse("camera 40.5 122.62 41.5 0 -30\nwait 2").unwrap();
    let mut app = test_game(script);
    settle(&mut app);
    assert_eq!(played(&app, "fixture:hum"), 0);
    run_more(
        &mut app,
        "fill 44 118 40 44 118 40 combustion_generator\nwait 2\n\
         put 44 118 40 fuel 1 log[wood=oak]\nwait 30",
    );
    assert_eq!(played(&app, "fixture:hum"), 1, "the generator hums");
    run_more(&mut app, "pour 38 126 42 water 1\nwait 30");
    assert!(played(&app, "fixture:flow") >= 1, "falling water flows");
    run_more(&mut app, "weather rain 1\nwait 60");
    assert_eq!(played(&app, "fixture:rain"), 1, "it rains");
    assert_eq!(played(&app, "fixture:hum"), 1, "still the one hum");
}
