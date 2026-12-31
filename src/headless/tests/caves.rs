//! Caves seen from the land, through the whole game: a tunnel under the
//! land, far beyond the box around the player, is loaded and drawn behind
//! its mouth, rather than showing the sky through it.

use bevy::prelude::*;
use defaria_client::meshing::Meshed;
use defaria_core::{
    streaming::StreamingSettings,
    world::{ChunkCoord, ChunkMap},
};

use crate::headless::{Script, run_more, test_game};

/// A pit, its floor at y -41 (well under the land the generator made),
/// with a tunnel into its east wall (y -40 to -36), under the ground
/// beyond. The band of the pit's edge reaches in under the ground two
/// chunk columns; the tunnel's chunks beyond are under the land.
const PIT: &str = "\
fill 104 -64 -40 191 31 39 stone
fill 64 -64 -40 103 -41 39 stone
fill 64 -40 -40 103 127 39 air
fill 104 -40 -2 175 -36 2 air
";

/// Whether the client draws chunk `chunk`.
fn drawn(app: &App, chunk: IVec3) -> bool {
    let world = app.world();
    world
        .resource::<ChunkMap>()
        .get(ChunkCoord(chunk))
        .is_some_and(|entity| world.entity(entity).contains::<Meshed>())
}

/// Built and lit from beside it, then seen from far off: the tunnel's
/// chunk in the pit edge's band (lit from the mouth) and the one beyond
/// it, under the land, are both drawn.
#[test]
fn a_tunnel_under_the_land_is_drawn_from_far_off() {
    let mut app = test_game(Script::parse("wait 1\n").unwrap());
    let settings = StreamingSettings {
        far: 0,
        ..StreamingSettings::out_to(12)
    };
    app.insert_resource(settings.clone());
    run_more(&mut app, "camera 84 -20 0 -90 0\nsettle\n");
    run_more(&mut app, &format!("{PIT}wait 120\n"));
    let tunnel = [IVec3::new(7, -3, 0), IVec3::new(8, -3, 0)];
    run_more(
        &mut app,
        "camera -24.5 100 0.5 -90 -20\nsettle\nwait 120\nsettle\n",
    );
    // Out of the box around the player: there with the land, or not at all.
    assert!(
        tunnel
            .iter()
            .all(|chunk| ChunkCoord::split(IVec3::Y * 100).0.0.y - chunk.y
                > settings.below + settings.unload_margin)
    );
    for chunk in tunnel {
        assert!(drawn(&app, chunk), "{chunk} isn't drawn");
    }
}

#[test]
fn opening_and_closing_a_shaft_updates_already_loaded_walls() {
    use defaria_client::net::UnderTheLand;
    let mut app = test_game(Script::parse("wait 1\n").unwrap());
    app.insert_resource(StreamingSettings::out_to(6));
    run_more(
        &mut app,
        "camera 8 -16 8 0 85\nsettle\nfill 0 -72 0 15 40 15 stone\nwait 30\nsettle\n",
    );
    let wall = app
        .world()
        .resource::<ChunkMap>()
        .get(ChunkCoord(IVec3::new(0, -3, 0)))
        .unwrap();
    assert!(app.world().entity(wall).contains::<UnderTheLand>());
    run_more(&mut app, "fill 4 -71 4 12 100 12 air\nwait 30\nsettle\n");
    assert_eq!(
        crate::headless::server_world(&app)
            .resource::<defaria_server::streaming::Chunks>()
            .under_the_land(IVec3::new(0, -3, 0)),
        Some(false)
    );
    assert!(!app.world().entity(wall).contains::<UnderTheLand>());
    run_more(&mut app, "fill 4 40 4 12 40 12 stone\nwait 30\nsettle\n");
    assert!(app.world().entity(wall).contains::<UnderTheLand>());
}
