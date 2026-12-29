//! A machine that mines the world and exports exactly what it removed.
//! Let it stall first, then connect the output by tube and let it resume.

use bevy::{ecs::system::RunSystemOnce, prelude::*};
use defaria_core::{
    content::{BlockState, block, fixture},
    game_mode::item_for_block,
    inventory::ItemStack,
    machine::{MachineStatus, Slots},
    world::Voxels,
};
use defaria_server::block_entity::BlockEntities;

use crate::headless::{Script, run_more, server, server_world, settle, test_game};

fn held(app: &App, pos: IVec3) -> Vec<ItemStack> {
    let world = server_world(app);
    let entity = world.resource::<BlockEntities>().get(pos).unwrap();
    let slots = world.get::<Slots>(entity).unwrap();
    slots.0[0].slots.iter().flatten().cloned().collect()
}

fn voxel(app: &mut App, pos: IVec3) -> BlockState {
    server(app)
        .run_system_once(move |voxels: Voxels| voxels.get(pos).unwrap())
        .unwrap()
}

#[test]
fn mining_waits_for_a_tube_and_sends_the_ore_and_rock_to_a_crate_once() {
    let mut app = test_game(Script::default());
    settle(&mut app);
    run_more(
        &mut app,
        "\
        camera 64.5 71 92.5 0 0\n\
        fill 59 65 84 69 74 94 air\n\
        fill 64 68 89 64 68 89 stone\n\
        fill 64 69 89 64 69 89 stone[ore=iron]\n\
        fill 64 70 89 64 70 89 borer\n\
        fill 62 70 89 62 70 89 creative_generator\n\
        fill 63 70 89 63 70 89 wire[on=east]\n\
        fill 67 70 89 67 70 89 crate\nwait 120",
    );
    let at = IVec3::new(64, 70, 89);
    let chest = at + IVec3::X * 3;
    let ore = fixture()
        .block_state("fixture:stone", &[("ore", "fixture:iron")])
        .unwrap();
    let output = |state| ItemStack::one(item_for_block(fixture(), state).unwrap());
    assert_eq!(voxel(&mut app, at - IVec3::Y), BlockState::AIR);
    assert_eq!(voxel(&mut app, at - IVec3::Y * 2), block("stone"));
    assert_eq!(held(&app, at), [output(ore)]);
    assert!(held(&app, chest).is_empty());

    run_more(&mut app, "fill 64 71 89 67 71 89 tube\nwait 300");
    assert_eq!(voxel(&mut app, at - IVec3::Y * 2), BlockState::AIR);
    assert!(held(&app, at).is_empty());
    let stored = held(&app, chest);
    assert_eq!(stored.len(), 2);
    assert!(stored.contains(&output(ore)));
    assert!(stored.contains(&output(block("stone"))));
    let world = server_world(&app);
    let e = world.resource::<BlockEntities>().get(at).unwrap();
    assert_eq!(world.get::<MachineStatus>(e).unwrap().0, "empty");
}
