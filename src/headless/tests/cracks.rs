//! The cracks on a damaged block, in the game.

use bevy::prelude::*;
use defaria_client::{cracks::Cracks, mining_hint::MiningHint};

use crate::headless::{Script, run_more, settle, test_game};

/// Through the real game and input pipeline: each click with a pickaxe on
/// a block cracks it further, the cracks stay after letting go, and they
/// go with the block.
#[test]
fn clicks_crack_a_block_until_it_breaks() {
    // A stone in the air, the camera two blocks over it looking down.
    let script = Script::parse("camera 40.5 123 40.5 0 -90\nwait 2").unwrap();
    let mut app = test_game(script);
    settle(&mut app);
    // In survival, where hits take their time (creative breaks at once):
    // the player falls onto the stone and looks down at it.
    run_more(
        &mut app,
        "fill 40 120 40 40 120 40 stone\ngive pickaxe[head=stone] 1\n\
         hotbar 1 pickaxe[head=stone]\nwait 2\n\
         hold MouseLeft 1  # lock the cursor\nwait 1\nhold KeyC 1\nwait 40",
    );
    assert_eq!(cracks(&mut app), None);
    // 0.7 of its hardness of 1.5 each.
    run_more(&mut app, "hold MouseLeft 1\nwait 60");
    assert_eq!(cracks(&mut app), Some((IVec3::new(40, 120, 40), 4)));
    run_more(&mut app, "hold MouseLeft 1\nwait 60");
    assert_eq!(cracks(&mut app), Some((IVec3::new(40, 120, 40), 9)));
    run_more(&mut app, "hold MouseLeft 1\nwait 5");
    assert_eq!(cracks(&mut app), None);
}

/// A hit that can't damage the block says what it needs, under the
/// crosshair, and leaves no cracks.
#[test]
fn a_block_says_what_tool_it_needs() {
    let script = Script::parse("camera 40.5 123 40.5 0 -90\nwait 2").unwrap();
    let mut app = test_game(script);
    settle(&mut app);
    run_more(
        &mut app,
        "fill 40 120 40 40 120 40 stone\ngive axe 1\nhotbar 1 axe\nwait 2\n\
         hold MouseLeft 1  # lock the cursor\nwait 1\nhold KeyC 1\nwait 40",
    );
    let hint = |app: &mut App| {
        let mut hints = app.world_mut().query::<(&MiningHint, &Text)>();
        let (hint, text) = hints.single(app.world()).unwrap();
        (hint.left > 0.0).then(|| text.0.clone())
    };
    assert_eq!(hint(&mut app), None);
    run_more(&mut app, "hold MouseLeft 1\nwait 5");
    assert_eq!(hint(&mut app).as_deref(), Some("Needs a pickaxe"));
    assert_eq!(cracks(&mut app), None);
    run_more(&mut app, "wait 120");
    assert_eq!(hint(&mut app), None);
}

/// Where the only overlay is, and its stage.
fn cracks(app: &mut App) -> Option<(IVec3, usize)> {
    let mut query = app.world_mut().query::<(&Cracks, &Mesh3d)>();
    let mut cracks = query.iter(app.world());
    let (first, _) = cracks.next()?;
    assert!(cracks.next().is_none());
    Some((first.pos, first.stage))
}
