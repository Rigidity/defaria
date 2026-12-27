//! Blocks taken up with what they hold, through the real game: broken,
//! carried, saved, thrown and put down again, by a player at the mouse.

use bevy::prelude::*;
use defaria_client::mining_hint::MiningHint;
use defaria_core::{
    content::{BlockState, block, fixture},
    game_mode::GameMode,
    hotbar::Hotbar,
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
    stacks.filter(|stack| stack.is_loaded()).cloned().collect()
}

/// Has the player carrying a loaded crate put it on their first hotbar slot,
/// as dragging it there does: the kit fills the bar.
fn on_first_slot(server: &mut World) {
    let mut players = server.query_filtered::<(&Inventory, &mut Hotbar), With<Player>>();
    let mut players = players.iter_mut(server);
    let (inventory, mut hotbar) = players
        .find(|(inventory, _)| !loaded(inventory).is_empty())
        .expect("a player has it");
    hotbar.bind(0, &loaded(inventory)[0]);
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
    // The client's told what's in it. (Over a network it isn't given it:
    // see `inventory::packed`.)
    let shown = loaded(&own_copy(&mut app));
    let packed = shown[0].data.packed.as_ref().unwrap();
    assert_eq!(&packed.about, about);
    on_first_slot(server(&mut app));
    run_more(&mut app, "wait 1\ncommand save\nwait 2");
    finish_saving(&mut app);
    drop(app);

    let mut app = game("wait 2");
    assert_eq!(loaded(&carried(server(&mut app))), held);
    // Put down where it was, from the slot it's still on.
    run_more(
        &mut app,
        "camera 64.5 70.7 92.5 0 0\nwait 2\nhold MouseLeft 1\nwait 1\n\
         hold Digit1 1\nwait 1\nhold MouseRight 1\nwait 5",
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
/// everything in it, and throws it with that still in it.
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

    // Whoever has it throws it: it's in the world, or with the other, who's
    // near enough to pick it up, with everything still in it.
    let crate_ = all[0].clone();
    let has = |client: &mut App| !loaded(&own_copy(client)).is_empty();
    let winner = (0..2)
        .find(|&client| has(&mut game.clients[client]))
        .unwrap();
    on_first_slot(game.server.world_mut());
    game.run(winner, "wait 5\nhold Digit1 1\nwait 2\nhold KeyQ 1\nwait 5");
    assert!(!has(&mut game.clients[winner]));
    let world = game.server.world_mut();
    let mut players = world.query_filtered::<&Inventory, With<Player>>();
    let mut there: Vec<_> = players.iter(world).flat_map(loaded).collect();
    let mut lying = world.query::<&defaria_server::dropped_item::DroppedItem>();
    there.extend(lying.iter(world).map(|item| item.stack.clone()));
    assert_eq!(there, [crate_]);
}

/// In creative, where placing uses nothing up, one with things in it is
/// still taken up when it's broken, and gone from the inventory once it's
/// placed: there's never a second.
#[test]
fn a_crate_with_things_in_it_is_the_only_one_in_creative() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    settle(&mut app);
    run_more(&mut app, SCENE);
    run_more(
        &mut app,
        "put 64 70 89 items 12 glass\nwait 1\nhold MouseLeft 1\nwait 5",
    );
    assert!(voxel(&mut app, CRATE).is_air(), "it was broken");
    let world = server(&mut app);
    let mut players = world.query_filtered::<(&Inventory, &GameMode), With<Player>>();
    let (inventory, mode) = players.single(world).unwrap();
    assert!(mode.is_creative());
    assert_eq!(loaded(inventory).len(), 1);
    on_first_slot(world);
    run_more(
        &mut app,
        "wait 3\nhold Digit1 1\nwait 2\nhold MouseRight 1\nwait 5",
    );
    assert_eq!(voxel(&mut app, CRATE), block("crate"));
    let inside = in_crate(server_world(&app));
    assert_eq!(count(&inside, "fixture:glass"), 12);
    assert!(loaded(&carried(server(&mut app))).is_empty());
    assert!(loaded(&own_copy(&mut app)).is_empty());
}

/// Trashing a crate with things in it lists them all first, those in the
/// crate inside it too. Keeping it loses nothing; saying yes has it gone,
/// with everything in it, nothing left lying and the plain crate still
/// there.
#[test]
fn trashing_a_loaded_crate_lists_whats_in_it_first() {
    use super::inventory_screen::{click, close_with, named_at, trash_at, trash_prompt};
    use defaria_client::inventory_screen::carried::PickedItem;
    use defaria_core::testing::crate_of;
    use defaria_server::dropped_item::DroppedItem;

    let mut game = test_multiplayer(1);
    game.settle();
    let content = fixture();
    let of = |id: &str, count| ItemStack::new(content.default_item(id).unwrap(), count);
    let inner = crate_of(content, &[of("fixture:glass", 12)]);
    let outer = crate_of(content, &[inner, of("fixture:planks", 9)]);
    let world = game.server.world_mut();
    let mut players = world.query_filtered::<&mut Inventory, With<Player>>();
    let mut inventory = players.single_mut(world).unwrap();
    let plain = inventory.count(outer.item);
    inventory.add(content, of("fixture:crate", 1));
    inventory.add(content, outer.clone());
    game.run(0, "hold KeyC 1\nwait 2\nhold KeyE 1\nwait 5");
    let client = &mut game.clients[0];
    let shown = loaded(&own_copy(client)).remove(0);
    assert!(
        shown
            .data
            .packed
            .as_ref()
            .unwrap()
            .contents
            .parts
            .is_empty()
    );
    // Picked without a click, as it may be scrolled out of sight.
    client.insert_resource(PickedItem(Some(shown.clone())));
    game.run(0, "wait 2");
    let open = click("MouseLeft", named_at(&mut game.clients[0], "Trash"));
    game.run(0, &open);
    let client = &mut game.clients[0];
    assert!(trash_prompt(client).unwrap().identical(&shown));
    let mut texts = client.world_mut().query::<&Text>();
    let said: Vec<String> = (texts.iter(client.world()).map(|text| text.0.clone())).collect();
    let name = |id: &str| content.item_full_name(of(id, 1).item).unwrap();
    for line in [
        format!("  12 {}", name("fixture:glass")),
        format!("  9 {}", name("fixture:planks")),
        format!("  1 {}", name("fixture:crate")),
        "Trash it and all in it".to_owned(),
    ] {
        assert!(said.contains(&line), "{line}: {said:?}");
    }
    let keep = named_at(&mut game.clients[0], "Keep");
    game.run(0, &close_with(keep));
    assert_eq!(loaded(&carried(game.server.world_mut())), [outer.clone()]);

    game.run(0, &open);
    let yes = trash_at(&mut game.clients[0], 1);
    game.run(0, &close_with(yes));
    let left = carried(game.server.world_mut());
    assert!(loaded(&left).is_empty());
    assert_eq!(left.count(outer.item), plain + 1);
    let world = game.server.world_mut();
    assert_eq!(world.query::<&DroppedItem>().iter(world).count(), 0);
}
