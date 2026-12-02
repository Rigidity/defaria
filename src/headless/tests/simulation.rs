//! The simulation distance through the whole game: water and a machine
//! just outside it are loaded but frozen, and run again, caught up, once
//! the player comes near.

use bevy::prelude::*;
use defaria_core::{
    machine::EnergyBuffer,
    streaming::StreamingSettings,
    world::{Chunk, ChunkCoord, ChunkMap},
};
use defaria_server::{block_entity::BlockEntities, simulation::Frozen};

use crate::headless::{Script, run_more, server, server_world, test_game};

/// Four chunks east of the start: loaded, but past a simulation distance
/// of two.
const OUT_THERE: IVec3 = IVec3::new(72, 70, 8);

/// How much fluid the voxel at `pos` holds on the server.
fn fluid_at(app: &App, pos: IVec3) -> u16 {
    let world = server_world(app);
    let (coord, local) = ChunkCoord::split(pos);
    let entity = world.resource::<ChunkMap>().get(coord).unwrap();
    world
        .get::<Chunk>(entity)
        .unwrap()
        .fluid_at(local)
        .map_or(0, |fluid| fluid.amount)
}

fn frozen(app: &App, pos: IVec3) -> bool {
    let world = server_world(app);
    let entity = world
        .resource::<ChunkMap>()
        .get(ChunkCoord::split(pos).0)
        .unwrap();
    world.get::<Frozen>(entity).is_some()
}

/// The energy the generator at `pos` holds.
fn stored(app: &mut App, pos: IVec3) -> u64 {
    let world = server(app);
    let entity = world.resource::<BlockEntities>().get(pos).unwrap();
    world.get::<EnergyBuffer>(entity).unwrap().stored
}

#[test]
fn past_the_simulation_distance_the_world_waits_for_the_player() {
    let mut app = test_game(Script::parse("wait 1\n").unwrap());
    app.insert_resource(StreamingSettings {
        simulation: 2,
        ..StreamingSettings::out_to(6)
    });
    run_more(&mut app, "camera 8.5 70 8.5 0 0\nsettle\n");
    let water = OUT_THERE + IVec3::Y;
    let generator = OUT_THERE + IVec3::new(4, 1, 0);
    run_more(
        &mut app,
        &format!(
            "fill {x0} {y} {z} {x1} {y} {z} stone\n\
             fill {gx} {gy} {gz} {gx} {gy} {gz} combustion_generator\n\
             wait 2\n\
             pour {wx} {wy} {wz} water 1\n\
             put {gx} {gy} {gz} fuel 2 log\n\
             wait 300\n",
            x0 = OUT_THERE.x,
            x1 = generator.x,
            y = OUT_THERE.y,
            z = OUT_THERE.z,
            gx = generator.x,
            gy = generator.y,
            gz = generator.z,
            wx = water.x,
            wy = water.y,
            wz = water.z,
        ),
    );
    assert!(frozen(&app, water), "four chunks out, past two");
    // Five seconds on: the water hasn't spread off its block, nor the
    // generator burnt anything.
    assert_eq!(fluid_at(&app, water), defaria_core::content::FULL_FLUID);
    assert_eq!(stored(&mut app, generator), 0);

    // The player comes near: it thaws, the water runs off the ledge and
    // the generator catches up on the time it was frozen.
    run_more(
        &mut app,
        &format!(
            "camera {} 75 {} 0 0\nsettle\nwait 120\n",
            water.x as f32 + 0.5,
            water.z as f32 - 8.5
        ),
    );
    assert!(!frozen(&app, water));
    assert!(
        fluid_at(&app, water) < defaria_core::content::FULL_FLUID,
        "the water flowed on"
    );
    assert!(stored(&mut app, generator) > 0, "it burnt its fuel");
}
