//! Chunk loaders through the whole game: a patch the `loader` command
//! keeps loaded far from the camera is loaded on the server but never
//! sent to the client to draw, until the camera comes to it.

use bevy::prelude::*;
use defaria_client::meshing::Meshed;
use defaria_core::world::{ChunkCoord, ChunkMap};

/// Just short of the next chunk in doubles, inside it in floats.
#[test]
fn a_loader_just_inside_a_far_chunk_loads_that_chunk() {
    let mut app = crate::headless::test_game(crate::headless::Script::parse("settle\n").unwrap());
    crate::headless::settle(&mut app);
    crate::headless::run_more(&mut app, "loader 999999.999 56 8 0\nwait 1\n");
    for _ in 0..2000 {
        let map = crate::headless::server_world(&app).resource::<ChunkMap>();
        if map.get(ChunkCoord(IVec3::new(62499, 3, 0))).is_some() {
            return;
        }
        app.update();
    }
    panic!("the loader missed the last voxel of chunk 62499");
}

/// The middle of the patch: 2000 blocks east, 125 chunks.
const PATCH: IVec3 = IVec3::new(125, 3, 0);

fn on_server(app: &App) -> bool {
    let world = crate::headless::server_world(app);
    world
        .resource::<ChunkMap>()
        .get(ChunkCoord(PATCH))
        .is_some()
}

fn meshed_on_client(app: &App) -> bool {
    let map = app.world().resource::<ChunkMap>();
    map.get(ChunkCoord(PATCH))
        .is_some_and(|entity| app.world().get::<Meshed>(entity).is_some())
}

/// The patch loads with nothing of it drawn; the camera flying there
/// draws it, and flying off again leaves it loaded but undrawn.
#[test]
fn a_loader_keeps_a_far_patch_loaded_but_undrawn() {
    let mut app = crate::headless::test_game(crate::headless::Script::parse("settle\n").unwrap());
    crate::headless::settle(&mut app);
    crate::headless::run_more(&mut app, "loader 2008 56 8 1\nwait 1\n");
    let mut frames = 0;
    while !on_server(&app) {
        app.update();
        frames += 1;
        assert!(frames < 2000, "the patch never loaded");
    }
    crate::headless::run_more(&mut app, "wait 10\n");
    assert!(
        app.world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(PATCH))
            .is_none()
    );

    crate::headless::run_more(&mut app, "camera 2008 56 8 0 0\nsettle\n");
    assert!(meshed_on_client(&app), "the camera's come: drawn");

    crate::headless::run_more(&mut app, "camera 8 56 8 0 0\nsettle\nwait 10\n");
    assert!(!meshed_on_client(&app), "the camera's gone: not drawn");
    assert!(
        app.world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(PATCH))
            .is_none(),
        "nor kept on the client"
    );
    assert!(on_server(&app), "but still loaded");
}
