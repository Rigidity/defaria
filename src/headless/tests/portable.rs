//! Blocks taken up with what they hold, through the real game: broken,
//! carried, saved, thrown and put down again, by a player at the mouse.

use bevy::prelude::*;
use defaria_client::mining_hint::MiningHint;
use defaria_core::{
    content::{BlockState, block, fixture},
    game_mode::GameMode,
    inventory::{Inventory, ItemStack},
    machine::Slots,
    player::{LocalPlayer, Player},
    save::{DataFolder, WorldFolder},
    testing::temp_folder,
    world::Voxels,
};
use defaria_server::block_entity::BlockEntities;

use crate::headless::{
    Script, finish_saving, run_more, server, server_world, settle, test_game, test_multiplayer,
};

/// Where the crate goes: three blocks in front of the camera, on stone.
const CRATE: IVec3 = IVec3::new(64, 70, 89);
/// A clear space with a floor, the crate in it, and the cursor locked to play.
const SCENE: &str = "camera 64.5 70.7 92.5 0 0\nfill 60 66 84 68 74 94 air\nfill 60 68 84 68 68 94 stone\n\
    fill 64 70 88 64 70 88 stone\nfill 64 70 89 64 70 89 crate\nwait 2\n\
    hold MouseLeft 1\nwait 1";

fn voxel(app: &mut App, pos: IVec3) -> BlockState {
    app.world_mut()
        .run_system_cached_with(|pos: In<IVec3>, voxels: Voxels| voxels.get(*pos), pos)
        .unwrap()
        .unwrap()
}

/// What's in the crate at [`CRATE`], on a server.
fn in_crate(world: &World) -> Vec<ItemStack> {
    let entity = world.resource::<BlockEntities>().get(CRATE).unwrap();
    let slots = world.get::<Slots>(entity).unwrap();
    slots.0[0].slots.iter().flatten().cloned().collect()
}

/// What the (only, or first) player on a server carries.
fn carried(world: &mut World) -> Inventory {
    let mut players = world.query_filtered::<&Inventory, With<Player>>();
    players.iter(world).next().unwrap().clone()
}

fn own_copy(client: &mut App) -> Inventory {
    let mut players = (client.world_mut()).query_filtered::<&Inventory, With<LocalPlayer>>();
    players.single(client.world()).unwrap().clone()
}

/// The loaded crate among what's carried.
fn loaded(inventory: &Inventory) -> Vec<ItemStack> {
    let stacks = inventory.entries().iter();
    stacks
        .filter(|stack| stack.data.packed.is_some())
        .cloned()
        .collect()
}

fn count(stacks: &[ItemStack], id: &str) -> u32 {
    let item = fixture().default_item(id).unwrap();
    let alike = stacks.iter().filter(|stack| stack.item == item);
    alike.map(|stack| stack.count).sum()
}

/// A crate with things in it, broken in survival, comes along with them,
/// is still so once the world's been saved and played again, and has them
/// when it's put down, which are then nowhere else.
#[test]
fn a_crate_is_moved_with_whats_in_it_across_a_save() {
    let folder = temp_folder("portable-crate");
    let data = temp_folder("portable-crate-data");
    let game = |script: &str| {
        let mut app = test_game(Script::parse("wait 1").unwrap());
        app.insert_resource(WorldFolder(folder.clone()))
            .insert_resource(DataFolder(data.clone()));
        settle(&mut app);
        run_more(&mut app, script);
        app
    };
    let mut app = game(SCENE);
    run_more(
        &mut app,
        "put 64 70 89 items 12 glass\nput 64 70 89 items 1 bucket\nwait 1\n\
         hold KeyC 1\nwait 2\nhold MouseLeft 240\nwait 5",
    );
    assert!(voxel(&mut app, CRATE).is_air(), "it was broken");
    let held = loaded(&carried(server(&mut app)));
    assert_eq!(held.len(), 1);
    let about = &held[0].data.packed.as_ref().unwrap().about;
    assert_eq!((about.count(), about.levels), (13, 0));
    // The client's told what's in it, and isn't given it.
    let shown = loaded(&own_copy(&mut app));
    let packed = shown[0].data.packed.as_ref().unwrap();
    assert_eq!(&packed.about, about);
    assert!(packed.contents.parts.is_empty());
    run_more(&mut app, "command save\nwait 2");
    finish_saving(&mut app);
    drop(app);

    let mut app = game("wait 2");
    assert_eq!(loaded(&carried(server(&mut app))), held);
    // Put down where it was, from the hotbar slot it went in.
    let slot = {
        let world = server(&mut app);
        let mut hotbars = world.query_filtered::<&defaria_core::hotbar::Hotbar, With<Player>>();
        let hotbar = hotbars.single(world).unwrap();
        (hotbar.0.iter())
            .position(|&item| item == Some(held[0].item))
            .expect("it went in the hotbar")
    };
    run_more(
        &mut app,
        &format!(
            "camera 64.5 70.7 92.5 0 0\nwait 2\nhold MouseLeft 1\nwait 1\n\
             hold Digit{} 1\nwait 1\nhold MouseRight 1\nwait 5",
            slot + 1
        ),
    );
    assert_eq!(voxel(&mut app, CRATE), block("crate"));
    let inside = in_crate(server_world(&app));
    assert_eq!(
        (
            count(&inside, "fixture:glass"),
            count(&inside, "fixture:bucket")
        ),
        (12, 1)
    );
    let left = carried(server(&mut app));
    assert!(loaded(&left).is_empty());
    assert_eq!(left.count(held[0].item), 0);
}

/// One that's too heavy stays put, with what it holds, however long it's
/// mined; the player's told why, and their tool's as it was.
#[test]
fn a_crate_too_heavy_stays_and_says_so() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    settle(&mut app);
    run_more(&mut app, SCENE);
    run_more(
        &mut app,
        "put 64 70 89 items 400 stone\ngive pickaxe 1\nhotbar 1 pickaxe\nwait 1\n\
         hold KeyC 1\nwait 2\nhold MouseLeft 120",
    );
    let mut hints = app.world_mut().query::<(&MiningHint, &Text)>();
    let (_, hint) = hints.single(app.world()).unwrap();
    assert!(hint.0.starts_with("Too heavy to pick up"), "{}", hint.0);
    run_more(&mut app, "wait 3");
    assert_eq!(voxel(&mut app, CRATE), block("crate"));
    assert_eq!(count(&in_crate(server_world(&app)), "fixture:stone"), 400);
    let carried = carried(server(&mut app));
    let pickaxe = fixture().default_item("fixture:pickaxe").unwrap();
    assert_eq!(carried.latest(pickaxe).unwrap().data.wear, 0);
    assert!(loaded(&carried).is_empty());
}

/// Two players mine one crate at once: one of them has it, with
/// everything in it, and thrown it lies in the world for both with that
/// still in it.
#[test]
fn one_of_two_players_gets_the_crate() {
    let mut game = test_multiplayer(2);
    game.settle();
    let state = block("crate");
    let glass = ItemStack::new(fixture().default_item("fixture:glass").unwrap(), 20);
    game.server
        .world_mut()
        .run_system_cached_with(
            |state: In<BlockState>, mut voxels: Voxels| {
                for (z, y) in (84..=94).flat_map(|z| (66..=74).map(move |y| (z, y))) {
                    for x in 60..=68 {
                        // A floor to stand on.
                        let there = if y == 68 {
                            block("stone")
                        } else {
                            BlockState::AIR
                        };
                        voxels.set(IVec3::new(x, y, z), there);
                    }
                }
                voxels.set(CRATE, *state);
            },
            state,
        )
        .unwrap();
    for client in 0..2 {
        let x = 64.2 + 0.6 * client as f32;
        game.run(client, &format!("camera {x} 70.7 91.5 0 0\nwait 2"));
    }
    game.settle();
    let world = game.server.world_mut();
    let entity = world.resource::<BlockEntities>().get(CRATE).unwrap();
    let mut slots = world.get_mut::<Slots>(entity).unwrap();
    assert_eq!(slots.0[0].insert(fixture(), glass), None);
    let mut modes = world.query_filtered::<&mut GameMode, With<Player>>();
    for mut mode in modes.iter_mut(world) {
        *mode = GameMode::Survival;
    }
    // Both hold the button from the same frame.
    for client in 0..2 {
        game.run(client, "hold MouseLeft 1\nwait 1");
    }
    for client in &mut game.clients {
        let script = Script::parse("hold MouseLeft 240").unwrap();
        let mut runner = client
            .world_mut()
            .resource_mut::<crate::headless::runner::ScriptRunner>();
        runner.commands.extend(script.commands);
    }
    for _ in 0..260 {
        game.update();
    }
    let world = game.server.world_mut();
    let mut players = world.query_filtered::<&Inventory, With<Player>>();
    let all: Vec<_> = players.iter(world).flat_map(loaded).collect();
    assert_eq!(all.len(), 1, "one crate, once");
    let about = &all[0].data.packed.as_ref().unwrap().about;
    assert_eq!(about.count(), 20);
    let mut lying = world.query::<&defaria_server::dropped_item::DroppedItem>();
    assert_eq!(lying.iter(world).count(), 0, "and nothing spilled");
    // What each client's told is the same as what the server has.
    let told = (game.clients.iter_mut()).flat_map(|client| loaded(&own_copy(client)));
    let told: Vec<_> = told.collect();
    assert_eq!(told.len(), 1);
    assert_eq!(&told[0].data.packed.as_ref().unwrap().about, about);
}
