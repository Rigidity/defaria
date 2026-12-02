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

    // The player comes near: it thaws, and the generator catches up at
    // once on the five seconds it was frozen (a log burns at 1 kW), more
    // than the few frames since could give it.
    run_more(
        &mut app,
        &format!(
            "camera {} 75 {} 0 0\nwait 6\n",
            water.x as f32 + 0.5,
            water.z as f32 - 8.5
        ),
    );
    assert!(!frozen(&app, generator));
    let caught_up = stored(&mut app, generator);
    assert!(caught_up >= 4000, "it caught up: {caught_up} J");
    // And the water runs off the ledge.
    run_more(&mut app, "settle\nwait 120\n");
    assert!(!frozen(&app, water));
    assert!(
        fluid_at(&app, water) < defaria_core::content::FULL_FLUID,
        "the water flowed on"
    );
}

/// The block at `pos` on the server.
fn block_at(app: &App, pos: IVec3) -> defaria_core::content::BlockState {
    let world = server_world(app);
    let (coord, local) = ChunkCoord::split(pos);
    let entity = world.resource::<ChunkMap>().get(coord).unwrap();
    world.get::<Chunk>(entity).unwrap().at(local)
}

/// How many items the machine at `pos` holds.
fn items(app: &mut App, pos: IVec3) -> u64 {
    let world = server(app);
    let entity = world.resource::<BlockEntities>().get(pos).unwrap();
    world
        .get::<defaria_core::machine::Slots>(entity)
        .unwrap()
        .0
        .iter()
        .map(|group| group.total())
        .sum()
}

/// Networks that reach from where the player is into frozen chunks
/// don't give to or take from the machines there, and a sapling there
/// doesn't grow, until the player comes near.
#[test]
fn networks_and_growth_stop_at_the_simulation_distance() {
    let mut app = test_game(Script::parse("wait 1\n").unwrap());
    app.insert_resource(StreamingSettings {
        simulation: 2,
        ..StreamingSettings::out_to(6)
    });
    // A creative generator and an item source a chunk from the player,
    // wired and tubed four chunks east to a battery and a crate, in a
    // closed room as the energy scenario builds; and on its roof there, a
    // sapling.
    let battery = IVec3::new(72, 69, 25);
    let crate_at = IVec3::new(72, 69, 20);
    let sapling = IVec3::new(74, 80, 18);
    run_more(
        &mut app,
        "camera 8.5 75 8.5 0 0\nsettle\n\
         random-ticks 4096\n\
         fill 17 68 15 77 78 29 stone\n\
         fill 18 69 16 76 77 28 air\n\
         fill 19 69 24 19 69 24 creative_generator[facing=south]\n\
         fill 20 69 24 72 69 24 wire\n\
         fill 72 69 25 72 69 25 battery\n\
         fill 20 71 20 20 71 20 item_source\n\
         fill 20 70 20 72 70 20 tube\n\
         fill 72 69 20 72 69 20 crate\n\
         fill 74 79 18 74 79 18 soil\n\
         fill 74 80 18 74 80 18 sapling\n\
         wait 300\n",
    );
    assert!(frozen(&app, battery) && frozen(&app, sapling));
    assert!(!frozen(&app, IVec3::new(20, 69, 24)));
    assert_eq!(
        stored(&mut app, battery),
        0,
        "no energy into a frozen battery"
    );
    assert_eq!(
        items(&mut app, crate_at),
        0,
        "nor items into a frozen crate"
    );
    let sapling_block = block_at(&app, sapling);

    run_more(&mut app, "camera 60.5 80 22.5 0 0\nwait 900\n");
    assert!(!frozen(&app, battery));
    assert!(stored(&mut app, battery) > 0, "the battery charges");
    assert!(items(&mut app, crate_at) > 0, "the crate fills");
    assert_ne!(block_at(&app, sapling), sapling_block, "the sapling grew");
}
