//! The cracks on a damaged block, in the game.

use bevy::prelude::*;
use defaria_client::cracks::Cracks;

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

/// Where the only overlay is, and its stage.
fn cracks(app: &mut App) -> Option<(IVec3, usize)> {
    let mut query = app.world_mut().query::<(&Cracks, &Mesh3d)>();
    let mut cracks = query.iter(app.world());
    let (first, _) = cracks.next()?;
    assert!(cracks.next().is_none());
    Some((first.pos, first.stage))
}
