//! Respawn points through the whole game: a player who uses a bedroll
//! comes back to it when they die, even when they died far enough away
//! that its chunk had unloaded, and to the start once it's gone.

use bevy::prelude::*;
use defaria_client::death::RespawnButton;
use defaria_core::{
    physics::Body,
    player::{Player, start_pose},
};
use defaria_server::{respawn_point::RespawnPoint, stats::Dead};

use crate::headless::{Script, run_more, server, settle, test_game};

/// The bedroll's voxel, on a stone platform.
const BED: IVec3 = IVec3::new(41, 101, 41);

fn player(app: &mut App) -> (Vec3, Option<IVec3>, bool) {
    let world = server(app);
    let mut players =
        world.query_filtered::<(&Body, Option<&RespawnPoint>, Has<Dead>), With<Player>>();
    let (body, point, dead) = players.single(world).unwrap();
    (body.position.as_vec3(), point.map(|point| point.0), dead)
}

fn die_and_respawn(app: &mut App) {
    run_more(app, "health 0\nwait 5");
    assert!(player(app).2, "dead");
    let at = {
        let mut buttons = app
            .world_mut()
            .query_filtered::<&UiGlobalTransform, With<RespawnButton>>();
        buttons.single(app.world()).unwrap().translation
    };
    run_more(
        app,
        &format!(
            "cursor {} {}\nwait 1\nhold MouseLeft 1\nwait 240",
            at.x, at.y
        ),
    );
    assert!(!player(app).2, "respawned");
}

#[test]
fn a_player_respawns_at_their_bedroll_while_it_stands() {
    let mut app = test_game(Script::parse("camera 41.5 102.56 43.5 0 -35\nwait 2").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 36 100 36 46 100 46 stone\nfill 36 101 36 46 110 46 air\n\
         fill 41 101 41 41 101 41 bedroll\nwait 2\n\
         hold MouseLeft 1  # lock the cursor\nwait 1\nhold KeyC 1\nwait 30\n\
         hold MouseRight 1  # use the bedroll\nwait 5",
    );
    assert_eq!(player(&mut app).1, Some(BED), "set");

    // Far away, so the bedroll's chunk unloads, then die there.
    run_more(&mut app, "camera 2041.5 150 41.5 0 0\nsettle\nwait 30");
    die_and_respawn(&mut app);
    let (feet, point, _) = player(&mut app);
    assert_eq!(point, Some(BED));
    assert!(
        feet.distance(Vec3::new(41.5, 101.1875, 41.5)) < 0.01,
        "{feet} isn't on the bedroll"
    );

    // Gone: back to the start, and forgotten.
    run_more(&mut app, "fill 41 101 41 41 101 41 air\nwait 2");
    die_and_respawn(&mut app);
    let (feet, point, _) = player(&mut app);
    assert_eq!(point, None);
    let (start, _) = start_pose();
    assert!(
        feet.xz().distance(start.as_vec3().xz()) < 1.0,
        "{feet} isn't where players start"
    );
}
