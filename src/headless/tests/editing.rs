//! Breaking and placing with the mouse, in the game.

use bevy::prelude::*;
use defaria_core::{
    content::{BlockState, block, fixture, grass},
    world::{Chunk, ChunkCoord},
};
use defaria_server::worldgen::{Terrain, TerrainSettings};

use crate::headless::{Script, run_more, settle, test_game};

/// Runs `script` (after a `camera` line three blocks above the grass
/// at (40, 40), looking straight down) through the real game and input
/// pipeline, and returns the game, the grass's position and what was
/// under it before.
fn run_over_grass(script: &str) -> (App, IVec3, BlockState) {
    let (x, z) = (40, 40);
    let height =
        Terrain::new(TerrainSettings::default().seed, fixture().planet().unwrap()).height(x, z);
    let camera = Script::parse(&format!(
        "camera {} {} {} 0 -90\nsettle",
        x as f32 + 0.5,
        height as f32 + 3.5,
        z as f32 + 0.5,
    ))
    .unwrap();
    let mut app = test_game(camera);
    settle(&mut app);

    let top = IVec3::new(x, height - 1, z);
    let below = top - IVec3::Y;
    assert_eq!(world_voxel(&mut app, top), grass());
    let below_before = world_voxel(&mut app, below);
    assert!(!below_before.is_air());

    // Only now, so nothing it does is done before the grass is looked at.
    run_more(&mut app, script);
    (app, top, below_before)
}

/// Through the real game: the click that locks the cursor mines
/// nothing, even held for longer than several hits take.
#[test]
fn holding_the_locking_click_mines_nothing() {
    let (mut app, top, _) = run_over_grass(
        "wait 2\n\
         hold MouseLeft 60  # lock the cursor, and keep holding\n\
         wait 2\n",
    );
    assert_eq!(world_voxel(&mut app, top), grass());
}

/// Through the real game: the click that locks the cursor edits
/// nothing, the next breaks the block under the crosshair at once (the
/// test game plays in creative), and a right click puts the active block
/// (stone) back.
#[test]
fn locking_click_edits_nothing_then_clicks_break_and_place() {
    // Held for less than the delay before the next block, so the block
    // under the grass stays.
    let hold = (defaria_core::mining::CREATIVE_REPEAT * 60.0) as u32 / 2;
    let (mut app, top, below_before) = run_over_grass(&format!(
        "wait 2\n\
         hold MouseLeft 1  # lock the cursor\n\
         wait 1\n\
         hold MouseLeft {hold} # break\n\
         wait 1\n\
         hold MouseRight 1  # place\n\
         wait 2\n"
    ));
    // Grass broken once, not twice, and stone placed in its place.
    assert_eq!(world_voxel(&mut app, top), block("stone"));
    assert_eq!(world_voxel(&mut app, top - IVec3::Y), below_before);
}

/// A surface trace leaves the ground in reach. Digging removes both,
/// and building over a fresh one leaves the ground alone.
#[test]
fn dig_and_build_through_surface_details() {
    let (mut app, top, below) = run_over_grass("hold MouseLeft 1\nwait 2");
    let place_trace = |app: &mut App| {
        let y = top.y + 1;
        run_more(app, &format!("fill 40 {y} 40 40 {y} 40 trace\nwait 5"));
        assert_eq!(world_voxel(app, top + IVec3::Y), block("trace"));
    };
    place_trace(&mut app);
    run_more(&mut app, "hold MouseLeft 1\nwait 6");
    assert!(world_voxel(&mut app, top + IVec3::Y).is_air());
    assert!(world_voxel(&mut app, top).is_air());
    assert_eq!(world_voxel(&mut app, top - IVec3::Y), below);
    run_more(&mut app, "hold MouseRight 1\nwait 15");
    place_trace(&mut app);
    run_more(&mut app, "hold MouseRight 1\nwait 6");
    assert_eq!(world_voxel(&mut app, top + IVec3::Y), block("stone"));
    assert_eq!(world_voxel(&mut app, top), block("stone"));
}

fn world_voxel(app: &mut App, pos: IVec3) -> BlockState {
    let (coord, local) = ChunkCoord::split(pos);
    let mut chunks = app.world_mut().query::<(&ChunkCoord, &Chunk)>();
    chunks
        .iter(app.world())
        .find(|(c, _)| **c == coord)
        .map_or(BlockState::AIR, |(_, chunk)| chunk.at(local))
}
