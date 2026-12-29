//! Dropped items over a small streamed world: falling, merging, being
//! picked up by using them, going after their lifetime, and being saved
//! with their chunk.

use std::{collections::BTreeMap, time::Duration};

use bevy::{app::Plugins, ecs::system::RunSystemOnce, math::DVec3, time::TimeUpdateStrategy};

use super::*;
use crate::{
    inventory::InventoryPlugin,
    streaming::SaveNow,
    testing::{HOME, finish_saving, move_loader, world_app},
};
use defaria_core::{
    content::{ItemState, block, fixture},
    identity::PlayerId,
    inventory::model::ItemData,
    physics::{PhysicsPlugin, STEP},
    testing::{chunk_app, insert_chunk, temp_folder},
    world::{ChunkMap, Voxels},
};

/// The world around [`HOME`] with dropped items, a stone floor at y 44
/// over x and z 0 to 15, and clear air above it.
fn app(folder: Option<&std::path::Path>) -> App {
    app_with(DroppedItemPlugin, folder)
}

fn app_with<M>(plugins: impl Plugins<M>, folder: Option<&std::path::Path>) -> App {
    let mut app = world_app(fixture().clone())
        .plugins(plugins)
        .folder(folder)
        .build();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        50,
    )));
    // The world settled in real time, which leaves part of a physics step
    // over, a different part each run. Dropping it makes the same frames
    // run the same steps every time.
    app.world_mut()
        .resource_mut::<Time<Fixed>>()
        .discard_overstep(Duration::MAX);
    app.world_mut()
        .run_system_once(|mut voxels: Voxels| {
            for x in 0..16 {
                for z in 0..16 {
                    assert!(voxels.set(IVec3::new(x, 44, z), block("stone")));
                    for y in 45..52 {
                        voxels.set(IVec3::new(x, y, z), BlockState::AIR);
                    }
                }
            }
        })
        .unwrap();
    app.update();
    app
}

use defaria_core::content::BlockState;

fn lamp() -> ItemState {
    fixture().default_item("fixture:lamp").unwrap()
}

fn stone() -> ItemState {
    fixture().default_item("fixture:stone").unwrap()
}

fn drop(app: &mut App, stack: ItemStack, at: DVec3) -> Entity {
    let entity = app
        .world_mut()
        .run_system_once(move |mut commands: Commands| {
            drop_item(&mut commands, stack.clone(), at, DVec3::ZERO)
        })
        .unwrap();
    app.update();
    entity
}

fn frames(app: &mut App, n: usize) {
    for _ in 0..n {
        app.update();
    }
}

/// Every dropped item: where it is and what it holds.
fn items(app: &mut App) -> Vec<(DVec3, ItemStack)> {
    let world = app.world_mut();
    let mut items: Vec<(DVec3, ItemStack)> = world
        .query::<(&Body, &DroppedItem)>()
        .iter(world)
        .map(|(body, item)| (body.position, item.stack.clone()))
        .collect();
    items.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    items
}

/// One dropped in the air falls and comes to rest on the floor.
#[test]
fn an_item_falls_and_rests_on_the_ground() {
    let mut app = app(None);
    drop(
        &mut app,
        ItemStack::new(lamp(), 3),
        DVec3::new(4.5, 50.0, 4.5),
    );
    frames(&mut app, 40);
    let [(at, stack)] = &items(&mut app)[..] else {
        panic!("one item")
    };
    assert!((at.y - 45.0).abs() < 1e-3, "resting on the floor: {at}");
    assert_eq!(*stack, ItemStack::new(lamp(), 3));
}

/// The planet's gravity pulls on it too.
#[test]
fn an_item_falls_slower_where_gravity_is_weak() {
    let fallen = |gravity: f32| {
        let mut app = app(None);
        for planet in &mut app.world_mut().resource_mut::<Content>().planets {
            planet.gravity = gravity;
        }
        let from = DVec3::new(4.5, 50.0, 4.5);
        drop(&mut app, ItemStack::new(lamp(), 1), from);
        frames(&mut app, 5);
        from.y - items(&mut app)[0].0.y
    };
    let (weak, usual) = (fallen(0.5), fallen(1.0));
    assert!(usual > 0.5, "{usual}");
    assert!((weak / usual - 0.5).abs() < 1e-3, "{weak} of {usual}");
}

/// Two stacks of a kind close together become one; another kind, or the
/// same kind further off, stays apart.
#[test]
fn nearby_stacks_of_a_kind_merge() {
    let mut app = app(None);
    drop(
        &mut app,
        ItemStack::new(lamp(), 2),
        DVec3::new(4.5, 45.0, 4.5),
    );
    drop(
        &mut app,
        ItemStack::new(lamp(), 5),
        DVec3::new(5.0, 45.0, 4.5),
    );
    drop(
        &mut app,
        ItemStack::new(stone(), 1),
        DVec3::new(4.8, 45.0, 4.5),
    );
    drop(
        &mut app,
        ItemStack::new(lamp(), 1),
        DVec3::new(10.5, 45.0, 4.5),
    );
    frames(&mut app, 3);
    let items = items(&mut app);
    let counts: Vec<(ItemState, u32)> = items
        .iter()
        .map(|(_, stack)| (stack.item, stack.count))
        .collect();
    assert_eq!(counts.len(), 3, "{counts:?}");
    assert!(counts.contains(&(lamp(), 7)), "{counts:?}");
    assert!(counts.contains(&(stone(), 1)));
    assert!(counts.contains(&(lamp(), 1)));
    // The bigger stack stayed where it was.
    assert!(
        items
            .iter()
            .any(|(at, s)| s.count == 7 && (at.x - 5.0).abs() < 1e-6)
    );
}

/// A use this frame by `player`, its eyes at `eyes` looking at `at`,
/// with the block under its crosshair as a client finds it.
fn use_at(app: &mut App, player: Entity, eyes: Vec3, at: Vec3) {
    let eyes = Transform::from_translation(eyes)
        .looking_at(at, Vec3::Y)
        .into();
    let target = app
        .world_mut()
        .run_system_once(move |content: Res<Content>, voxels: Voxels| {
            defaria_core::block_edit::crosshair_target(&eyes, &content, &voxels)
        })
        .unwrap();
    app.world_mut().get_mut::<UseAction>(player).unwrap().0 = Some(defaria_core::use_action::Use {
        eyes,
        target,
        sneak: false,
        on_item: false,
    });
}

/// A player standing at `feet` carrying `inventory`.
fn player_at(app: &mut App, feet: DVec3, inventory: Inventory) -> Entity {
    app.world_mut()
        .spawn((
            Player::default(),
            Body::new(feet, defaria_core::player::SIZE, 0.6),
            Transform::from_translation(feet.as_vec3()),
            inventory,
        ))
        .id()
}

/// A player using an item it looks at takes as much as it can carry,
/// and the use is the pickup's; the rest stays lying there, and using it
/// again with room takes the rest.
#[test]
fn using_an_item_picks_up_what_it_can_carry() {
    let mut app = app(None);
    let stack_weight = ItemStack::new(lamp(), 1).weight(fixture());
    let feet = DVec3::new(4.5, 45.0, 4.5);
    let player = player_at(
        &mut app,
        feet,
        Inventory::new().with_max_weight(stack_weight * 3.5),
    );
    let item = drop(
        &mut app,
        ItemStack::new(lamp(), 5),
        DVec3::new(4.5, 45.0, 2.5),
    );
    frames(&mut app, 5);
    let held = |app: &App| app.world().get::<Inventory>(player).unwrap().count(lamp());
    assert_eq!(held(&app), 0, "lying near isn't picking up");
    let eyes = Vec3::new(4.5, 46.62, 4.5);
    let on_it = Vec3::new(4.5, 45.1, 2.5);
    use_at(&mut app, player, eyes, on_it);
    app.update();
    assert_eq!(held(&app), 3, "as many as it can carry");
    assert_eq!(app.world().get::<DroppedItem>(item).unwrap().stack.count, 2);
    assert_eq!(
        app.world().get::<UseAction>(player).unwrap().0,
        None,
        "claimed"
    );
    // With room, the rest.
    app.world_mut()
        .get_mut::<Inventory>(player)
        .unwrap()
        .max_weight = None;
    use_at(&mut app, player, eyes, on_it);
    app.update();
    assert_eq!(held(&app), 5);
    assert!(app.world().get_entity(item).is_err(), "all taken: gone");
}

/// An item lying in a tuft (a plant, which bodies pass through) is
/// found through it and picked up, and the tuft stays.
#[test]
fn an_item_in_a_plant_is_picked_up_through_it() {
    let mut app = app(None);
    let tuft = fixture().default_state("fixture:tuft").unwrap();
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            assert!(voxels.set(IVec3::new(4, 45, 2), tuft));
        })
        .unwrap();
    let player = player_at(&mut app, DVec3::new(4.5, 45.0, 4.5), Inventory::new());
    drop(
        &mut app,
        ItemStack::new(lamp(), 1),
        DVec3::new(4.5, 45.0, 2.5),
    );
    frames(&mut app, 5);
    use_at(
        &mut app,
        player,
        Vec3::new(4.5, 46.62, 4.5),
        Vec3::new(4.5, 45.1, 2.5),
    );
    app.update();
    assert_eq!(
        app.world().get::<Inventory>(player).unwrap().count(lamp()),
        1
    );
    let kept = app
        .world_mut()
        .run_system_once(|voxels: Voxels| voxels.get(IVec3::new(4, 45, 2)))
        .unwrap();
    assert_eq!(kept, Some(tuft));
}

/// Using with the crosshair off the item, or beyond reach, or when dead,
/// takes nothing, and leaves the use for the steps after.
#[test]
fn only_using_the_item_itself_picks_it_up() {
    let mut app = app(None);
    let player = player_at(&mut app, DVec3::new(4.5, 45.0, 4.5), Inventory::new());
    drop(
        &mut app,
        ItemStack::new(lamp(), 1),
        DVec3::new(4.5, 45.0, 2.5),
    );
    let eyes = Vec3::new(4.5, 46.62, 4.5);
    let held = |app: &App| app.world().get::<Inventory>(player).unwrap().count(lamp());
    // Looking the other way.
    use_at(&mut app, player, eyes, Vec3::new(4.5, 45.1, 8.5));
    app.update();
    assert_eq!(held(&app), 0);
    assert!(app.world().get::<UseAction>(player).unwrap().0.is_some());
    // Out of reach.
    use_at(
        &mut app,
        player,
        Vec3::new(4.5, 46.62, 14.5),
        Vec3::new(4.5, 45.1, 2.5),
    );
    app.update();
    assert_eq!(held(&app), 0);
    // From eyes the client says are in reach, but the server has far.
    app.world_mut()
        .get_mut::<Transform>(player)
        .unwrap()
        .translation
        .z = 14.5;
    use_at(&mut app, player, eyes, Vec3::new(4.5, 45.1, 2.5));
    app.update();
    assert_eq!(held(&app), 0, "out of the server's reach");
    app.world_mut()
        .get_mut::<Transform>(player)
        .unwrap()
        .translation
        .z = 4.5;
    // Dead.
    app.world_mut()
        .entity_mut(player)
        .insert(Dead("test".into()));
    use_at(&mut app, player, eyes, Vec3::new(4.5, 45.1, 2.5));
    app.update();
    assert_eq!(held(&app), 0);
}

/// How far off the server lets a player pick something up is their reach,
/// and a little: one with a longer reach than the fixture's takes an item
/// from where [`only_using_the_item_itself_picks_it_up`] can't.
#[test]
fn picking_up_goes_by_the_players_reach() {
    let mut app = app(None);
    let mut content = app.world_mut().resource_mut::<Content>();
    content.players.get_mut("fixture:human").unwrap().reach = 12.0;
    let player = player_at(&mut app, DVec3::new(4.5, 45.0, 14.5), Inventory::new());
    drop(
        &mut app,
        ItemStack::new(lamp(), 1),
        DVec3::new(4.5, 45.0, 2.5),
    );
    let on_it = Vec3::new(4.5, 45.1, 2.5);
    use_at(&mut app, player, Vec3::new(4.5, 46.62, 4.5), on_it);
    app.update();
    let held = app.world().get::<Inventory>(player).unwrap().count(lamp());
    assert_eq!(held, 1);
}

/// One left lying long enough is gone.
#[test]
fn items_go_after_their_lifetime() {
    let mut app = app(None);
    let item = drop(
        &mut app,
        ItemStack::new(lamp(), 1),
        DVec3::new(4.5, 45.0, 4.5),
    );
    app.world_mut().get_mut::<DroppedItem>(item).unwrap().age = LIFETIME - 0.06;
    app.update();
    assert!(app.world().get_entity(item).is_ok(), "not yet");
    frames(&mut app, 2);
    assert!(app.world().get_entity(item).is_err());
}

/// Not one with things in it, which would go with it.
#[test]
fn a_crate_with_things_in_it_stays() {
    let mut app = app(None);
    let full = defaria_core::testing::crate_of(fixture(), &[ItemStack::new(lamp(), 3)]);
    let item = drop(&mut app, full.clone(), DVec3::new(4.5, 45.0, 4.5));
    app.world_mut().get_mut::<DroppedItem>(item).unwrap().age = LIFETIME * 2.0;
    frames(&mut app, 3);
    assert_eq!(
        app.world().get::<DroppedItem>(item).unwrap().stack,
        full,
        "still there"
    );
}

/// Items are saved with their chunk: they go when it unloads and come
/// back, where they were and as they were, when it loads, from memory and
/// after a restart from disk; one picked up isn't saved.
#[test]
fn items_are_saved_with_their_chunk() {
    let folder = temp_folder("dropped-items");
    let away = Vec3::new(8.0, 40.0, 8.0 + 40.0 * 16.0);
    let mut fluid = ItemStack::new(fixture().default_item("fixture:bucket").unwrap(), 1);
    fluid.data = ItemData::holding("fixture:water", 500);
    let mut worn = ItemStack::one(fixture().default_item("fixture:pickaxe").unwrap());
    worn.data.wear = 12;
    // A unique item's own data, as a script (or `player:give`) left it.
    let sword = fixture().default_item("fixture:sword").unwrap();
    let mut written = ItemStack::one(sword);
    let table = BTreeMap::from([("title".to_string(), Value::Text("First".into()))]);
    written.data.set_table(fixture(), sword, table);
    assert!(written.data.table.is_some());
    {
        let mut app = app(Some(&folder));
        drop(
            &mut app,
            ItemStack::new(lamp(), 4),
            DVec3::new(4.5, 47.0, 4.5),
        );
        drop(&mut app, fluid.clone(), DVec3::new(10.5, 45.0, 10.5));
        drop(&mut app, worn.clone(), DVec3::new(12.5, 45.0, 4.5));
        drop(&mut app, written.clone(), DVec3::new(6.5, 45.0, 10.5));
        frames(&mut app, 30);
        let before = items(&mut app);
        assert_eq!(before.len(), 4);
        move_loader(&mut app, away);
        assert!(items(&mut app).is_empty(), "gone with the chunk");
        move_loader(&mut app, HOME);
        assert_eq!(items(&mut app), before, "back as they were");
        // Stopping saves them.
        app.world_mut().write_message(AppExit::Success);
        app.update();
    }
    let mut app = world_app(fixture().clone())
        .plugins(DroppedItemPlugin)
        .folder(Some(&folder))
        .build();
    let after = items(&mut app);
    assert_eq!(after.len(), 4, "after a restart");
    assert!(after.iter().any(|(_, stack)| *stack == fluid));
    assert!(
        after.iter().any(|(_, stack)| *stack == worn),
        "its wear kept"
    );
    assert!(
        after.iter().any(|(_, stack)| *stack == written),
        "its data kept"
    );
    assert!(
        after
            .iter()
            .any(|(at, stack)| *stack == ItemStack::new(lamp(), 4) && (at.y - 45.0).abs() < 1e-3)
    );
}

/// One a block is placed over rises out of it, onto it.
#[test]
fn an_item_inside_a_block_rises_out() {
    let mut app = app(None);
    drop(
        &mut app,
        ItemStack::new(lamp(), 1),
        DVec3::new(4.5, 45.0, 4.5),
    );
    frames(&mut app, 3);
    app.world_mut()
        .run_system_once(|mut voxels: Voxels| {
            assert!(voxels.set(IVec3::new(4, 45, 4), block("stone")));
        })
        .unwrap();
    frames(&mut app, 10);
    let [(at, _)] = &items(&mut app)[..] else {
        panic!("one item")
    };
    assert!((at.y - 46.0).abs() < 1e-3, "on the new block: {at}");
}

/// Creative throws items it doesn't have, but not one no mod defines:
/// only what's carried of it can be.
#[test]
fn a_missing_item_is_thrown_only_if_carried() {
    use crate::server::Connection;

    let mut app = app(None);
    let mut missing = ItemStack::new(ItemState::MISSING, 5);
    missing.data.missing = Some("gone:gem".into());
    let (_link, server) = defaria_core::net::link();
    let feet = DVec3::new(8.5, 45.0, 8.5);
    let player = app
        .world_mut()
        .spawn((
            Player::default(),
            GameMode::Creative,
            Transform::from_translation(feet.as_vec3()),
            Body::new(feet, defaria_core::player::SIZE, 0.6),
            Inventory::new(),
            Connection::new(server),
        ))
        .id();
    let throw = |app: &mut App| {
        let mut connection = app.world_mut().get_mut::<Connection>(player).unwrap();
        connection.set_inbox(vec![ClientMessage::Drop(missing.clone())]);
        app.update();
        let mut connection = app.world_mut().get_mut::<Connection>(player).unwrap();
        connection.set_inbox(vec![]);
        app.update();
    };
    throw(&mut app);
    assert!(items(&mut app).is_empty());
    let carried = ItemStack {
        count: 2,
        ..missing.clone()
    };
    let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
    inventory.add(fixture(), carried.clone());
    throw(&mut app);
    let thrown: Vec<_> = items(&mut app)
        .into_iter()
        .map(|(_, stack)| stack)
        .collect();
    assert_eq!(thrown, [carried]);
}

/// What's thrown in the frame the world's saved is saved once: with the
/// player or in the world, not both or neither.
#[test]
fn an_item_thrown_as_the_world_is_saved_is_saved_once() {
    use crate::server::Connection;

    let folder = temp_folder("dropped-item-thrown");
    let mut app = world_app(fixture().clone())
        .plugins((DroppedItemPlugin, InventoryPlugin))
        .folder(Some(&folder))
        .build();
    let (_link, server) = defaria_core::net::link();
    let id = PlayerId([4; 32]);
    let feet = DVec3::new(8.5, 45.0, 8.5);
    let player = app
        .world_mut()
        .spawn((id, defaria_core::player::player(feet, default())))
        .id();
    let mut inventory = Inventory::new();
    inventory.add(fixture(), ItemStack::new(lamp(), 3));
    let mut connection = Connection::new(server);
    connection.set_inbox(vec![ClientMessage::Drop(ItemStack::new(lamp(), 2))]);
    app.world_mut()
        .entity_mut(player)
        .insert((inventory, connection));
    *app.world_mut().resource_mut::<SaveNow>() = SaveNow::Now;
    app.update();
    let mut connection = app.world_mut().get_mut::<Connection>(player).unwrap();
    connection.set_inbox(vec![]);
    finish_saving(&mut app);
    assert_eq!(saved_lamps(&folder, id), (1, 2));
}

/// How many lamps the world in `folder` has with player `id` and lying
/// about, as the game would find it had it been killed now.
fn saved_lamps(folder: &std::path::Path, id: PlayerId) -> (u32, u32) {
    let saved = crate::save::player::read(folder, id).unwrap().unwrap();
    let (saved, ..) = crate::inventory::player::load(&saved, fixture());
    let mut app = app(Some(folder));
    let lying = items(&mut app).iter().map(|(_, stack)| stack.count).sum();
    (saved.count(lamp()), lying)
}

/// A player standing against a wall throws into it: the item stays on
/// the player's side, however hard it's thrown.
#[test]
fn a_thrown_item_stays_this_side_of_a_wall() {
    use crate::server::Connection;

    let mut app = app(None);
    // A wall at z 4, its face toward the player at z 5.
    app.world_mut()
        .run_system_once(|mut voxels: Voxels| {
            for x in 0..16 {
                for y in 45..48 {
                    assert!(voxels.set(IVec3::new(x, y, 4), block("stone")));
                }
            }
        })
        .unwrap();
    // Facing north (-z), flush against it.
    let feet = DVec3::new(8.5, 45.0, 5.0 + 0.3 + 1e-3);
    let (link, server) = defaria_core::net::link();
    let player = app
        .world_mut()
        .spawn((
            Player::default(),
            Transform::from_translation(feet.as_vec3()),
            Body::new(feet, defaria_core::player::SIZE, 0.6),
            Inventory::new(),
            Connection::new(server),
        ))
        .id();
    app.world_mut()
        .get_mut::<Connection>(player)
        .unwrap()
        .set_inbox(vec![ClientMessage::Drop(ItemStack::new(lamp(), 1))]);
    app.update();
    app.world_mut()
        .get_mut::<Connection>(player)
        .unwrap()
        .set_inbox(vec![]);
    // Landed.
    frames(&mut app, 30);
    std::mem::drop(link);
    let [(at, _)] = &items(&mut app)[..] else {
        panic!("one item: {:?}", items(&mut app))
    };
    assert!(at.z > 5.0, "this side of the wall: {at}");
}

/// A chunk of air over stone up to y 4.
fn floor() -> Chunk {
    let mut chunk = Chunk::default();
    for x in 0..16 {
        for y in 0..4 {
            for z in 0..16 {
                chunk.put(IVec3::new(x, y, z), block("stone"));
            }
        }
    }
    chunk
}

/// Only the chunk at the origin loaded, [`floor`], with items falling a
/// physics step a frame, and one lamp at `at`.
fn one_chunk(at: DVec3) -> App {
    let mut app = chunk_app(fixture().clone(), STEP);
    app.add_plugins(PhysicsPlugin)
        .add_systems(FixedUpdate, fall);
    insert_chunk(&mut app, IVec3::ZERO, floor());
    drop(&mut app, ItemStack::one(lamp()), at);
    app
}

/// One lying across the border of a chunk that isn't loaded stays where
/// it is, rather than rising as out of a block, and after it loads.
#[test]
fn an_item_beside_an_unloaded_chunk_holds_still() {
    for (at, beside) in [
        (DVec3::new(15.95, 4.0, 8.5), IVec3::X),
        (DVec3::new(8.5, 4.0, 0.05), IVec3::NEG_Z),
    ] {
        let mut app = one_chunk(at);
        frames(&mut app, 60);
        assert_eq!(items(&mut app)[0].0, at, "held beside {beside}");
        insert_chunk(&mut app, beside, floor());
        frames(&mut app, 60);
        let now = items(&mut app)[0].0;
        assert!(now.distance(at) < 1e-3, "lying there still: {now}");
    }
}

/// One in the air there waits for the chunk, then falls.
#[test]
fn an_item_in_the_air_waits_for_the_chunk_beside_it() {
    let at = DVec3::new(15.95, 10.0, 8.5);
    let mut app = one_chunk(at);
    frames(&mut app, 30);
    assert_eq!(items(&mut app)[0].0, at);
    insert_chunk(&mut app, IVec3::X, floor());
    frames(&mut app, 60);
    let now = items(&mut app)[0].0;
    assert!((now.y - 4.0).abs() < 1e-3, "on the floor: {now}");
}

/// One in a block at the top of what's loaded isn't put up out of it,
/// where it would be lost; it comes out once the chunk above loads.
#[test]
fn an_item_doesnt_rise_into_an_unloaded_chunk() {
    let at = DVec3::new(8.5, 15.0, 8.5);
    let mut app = one_chunk(at);
    let entity = app
        .world()
        .resource::<ChunkMap>()
        .get(ChunkCoord(IVec3::ZERO));
    (app.world_mut().get_mut::<Chunk>(entity.unwrap()).unwrap())
        .put(IVec3::new(8, 15, 8), block("stone"));
    frames(&mut app, 30);
    let now = items(&mut app)[0].0;
    assert!(now.y < 16.0, "still in the loaded chunk: {now}");
    insert_chunk(&mut app, IVec3::Y, Chunk::default());
    frames(&mut app, 30);
    let now = items(&mut app)[0].0;
    assert!((now.y - 16.0).abs() < 1e-3, "on top of the block: {now}");
}

/// Walls built beside one that reaches a little into them push it aside,
/// rather than up through what's over it; one placed over it puts it on
/// top.
#[test]
fn an_item_only_rises_out_of_a_block_over_its_middle() {
    let set = |app: &mut App, blocks: &[IVec3]| {
        let entity = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(IVec3::ZERO));
        let mut chunk = app.world_mut().get_mut::<Chunk>(entity.unwrap()).unwrap();
        for pos in blocks {
            chunk.put(*pos, block("stone"));
        }
    };
    // In a tunnel two high, over the edges of both blocks beside it.
    let mut app = one_chunk(DVec3::new(8.95, 4.0, 8.05));
    let roof: Vec<IVec3> = (6..16).map(|y| IVec3::new(8, y, 8)).collect();
    set(&mut app, &roof);
    let walls = [(9, 8), (8, 7), (9, 7)].map(|(x, z)| [4, 5].map(|y| IVec3::new(x, y, z)));
    set(&mut app, walls.as_flattened());
    frames(&mut app, 30);
    let now = items(&mut app)[0].0;
    let beside = DVec3::new(9.0 - SIZE / 2.0, 4.0, 8.0 + SIZE / 2.0);
    assert!(now.distance(beside) < 1e-3, "beside the walls: {now}");

    let mut app = one_chunk(DVec3::new(8.95, 4.0, 8.05));
    set(&mut app, &[IVec3::new(8, 4, 8)]);
    frames(&mut app, 30);
    let now = items(&mut app)[0].0;
    let on_top = DVec3::new(8.95, 5.0, 8.05);
    assert!(now.distance(on_top) < 1e-3, "on the block: {now}");
}

/// [`app`], its players collecting what's within a block and a half of
/// their bodies, and what they threw half a second later at the soonest.
fn collecting() -> App {
    let mut app = app(None);
    let_players_collect(&mut app);
    app
}

fn let_players_collect(app: &mut App) {
    let mut content = app.world_mut().resource_mut::<Content>();
    content.players.get_mut("fixture:human").unwrap().pickup =
        Some(defaria_core::content::PickupRules {
            reach: 1.5,
            delay: 0.5,
        });
}

fn held(app: &App, player: Entity) -> u32 {
    let inventory = app.world().get::<Inventory>(player).unwrap();
    inventory.count(lamp()) + inventory.count(stone())
}

fn walk_to(app: &mut App, player: Entity, feet: DVec3) {
    let mut body = app.world_mut().get_mut::<Body>(player).unwrap();
    body.teleport(feet);
    app.update();
}

/// Where the players of these tests stand, and away from there.
const HERE: DVec3 = DVec3::new(8.5, 45.0, 8.5);
const AWAY: DVec3 = DVec3::new(2.5, 45.0, 8.5);

#[test]
fn walking_near_an_item_collects_it() {
    let mut app = collecting();
    let player = player_at(&mut app, AWAY, Inventory::new());
    // From the body's side (0.35 out), 1.4 and 1.6 blocks to each's.
    let near = HERE + DVec3::X * (0.35 + 1.4 + SIZE / 2.0);
    let far = HERE - DVec3::Z * (0.35 + 1.6 + SIZE / 2.0);
    drop(&mut app, ItemStack::new(lamp(), 3), near);
    drop(&mut app, ItemStack::new(stone(), 2), far);
    frames(&mut app, 3);
    assert_eq!(held(&app, player), 0);
    app.world_mut()
        .entity_mut(player)
        .insert(Dead("test".into()));
    walk_to(&mut app, player, HERE);
    assert_eq!(held(&app, player), 0, "the dead collect nothing");
    app.world_mut().entity_mut(player).remove::<Dead>();
    app.update();
    assert_eq!(held(&app, player), 3);
    app.update();
    assert_eq!(items(&mut app).len(), 1, "the one out of reach");
}

/// Of two players in reach, the nearer collects it.
#[test]
fn the_nearest_player_collects_an_item() {
    let mut app = collecting();
    let further = player_at(&mut app, HERE + DVec3::X * 1.4, Inventory::new());
    let nearer = player_at(&mut app, HERE - DVec3::X, Inventory::new());
    drop(&mut app, ItemStack::new(lamp(), 1), HERE);
    app.update();
    assert_eq!((held(&app, further), held(&app, nearer)), (0, 1));
}

/// What a player drops at their own feet stays there until they've gone
/// away and come back; anyone else collects it at once.
#[test]
fn what_a_player_throws_stays_thrown() {
    let throw_down = |app: &mut App, link: &mut Vec<_>| {
        let (client, server) = defaria_core::net::link();
        link.push(client);
        let mut inventory = Inventory::new();
        inventory.add(fixture(), ItemStack::new(lamp(), 4));
        let player = player_at(app, HERE, inventory);
        let mut connection = crate::server::Connection::new(server);
        connection.set_inbox(vec![ClientMessage::Drop(ItemStack::new(lamp(), 1))]);
        // Straight down.
        let down = defaria_core::player::Look {
            pitch: -defaria_core::player::MAX_PITCH,
            ..default()
        };
        app.world_mut()
            .entity_mut(player)
            .insert((connection, down));
        app.update();
        let mut connection = app.world_mut().get_mut::<Connection>(player).unwrap();
        connection.set_inbox(vec![]);
        player
    };
    let mut links = Vec::new();
    let mut app = collecting();
    let player = throw_down(&mut app, &mut links);
    frames(&mut app, 60);
    assert_eq!(
        held(&app, player),
        3,
        "still at their feet three seconds on"
    );
    walk_to(&mut app, player, AWAY);
    walk_to(&mut app, player, HERE);
    assert_eq!(held(&app, player), 4);

    // Gone and back before the delay is up: once it is.
    let mut app = collecting();
    let player = throw_down(&mut app, &mut links);
    walk_to(&mut app, player, AWAY);
    walk_to(&mut app, player, HERE);
    assert_eq!(held(&app, player), 3);
    frames(&mut app, 20);
    assert_eq!(held(&app, player), 4);

    // Anyone else, at once.
    let mut app = collecting();
    let player = throw_down(&mut app, &mut links);
    let other = player_at(&mut app, HERE + DVec3::X, Inventory::new());
    frames(&mut app, 2);
    assert_eq!((held(&app, player), held(&app, other)), (3, 1));
}

/// A player takes what they can carry and leaves the rest alone: their
/// inventory isn't touched while they stand by it, nor filled up again as
/// they make room, until they've been away.
#[test]
fn what_doesnt_fit_is_left_lying() {
    #[derive(Resource, Default, Clone, Copy, PartialEq, Debug)]
    struct Changes {
        inventories: u32,
        sounds: u32,
    }
    let mut app = collecting();
    app.init_resource::<Changes>().add_systems(
        Last,
        |changed: Query<(), Changed<Inventory>>,
         mut heard: MessageReader<SoundAt>,
         mut changes: ResMut<Changes>| {
            changes.inventories += changed.iter().count() as u32;
            changes.sounds += heard.read().count() as u32;
        },
    );
    let each = ItemStack::new(lamp(), 1).weight(fixture());
    let inventory = Inventory::new().with_max_weight(each * 3.5);
    let player = player_at(&mut app, HERE, inventory);
    let item = drop(&mut app, ItemStack::new(lamp(), 5), HERE + DVec3::X);
    app.update();
    let lying = |app: &App| app.world().get::<DroppedItem>(item).unwrap().stack.count;
    assert_eq!((held(&app, player), lying(&app)), (3, 2));
    let changes = |app: &App| *app.world().resource::<Changes>();
    let before = changes(&app);
    assert_eq!(before.sounds, 1, "collecting sounds");
    frames(&mut app, 20);
    assert_eq!(changes(&app), before);
    // Nor when they come back with no room at all.
    walk_to(&mut app, player, AWAY);
    walk_to(&mut app, player, HERE);
    assert_eq!((held(&app, player), lying(&app)), (3, 2));
    assert_eq!(changes(&app), before);

    // Room for one more.
    let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
    inventory.remove_kind(&ItemStack::new(lamp(), 1), 1);
    frames(&mut app, 20);
    assert_eq!((held(&app, player), lying(&app)), (2, 2));
    walk_to(&mut app, player, AWAY);
    walk_to(&mut app, player, HERE);
    assert_eq!((held(&app, player), lying(&app)), (3, 1));
}

/// What's collected in the frame the world's saved, all of a stack or as
/// much as fits, is saved once: with the player or in the world, not both
/// or neither, though the last save has it all in the world.
#[test]
fn an_item_collected_as_the_world_is_saved_is_saved_once() {
    for (room, taken) in [(9.5, 5), (3.5, 3)] {
        let folder = temp_folder(&format!("dropped-item-collected-{taken}"));
        let mut app = app_with((DroppedItemPlugin, InventoryPlugin), Some(&folder));
        let_players_collect(&mut app);
        let id = PlayerId([4; 32]);
        let player = app
            .world_mut()
            .spawn((id, defaria_core::player::player(AWAY, default())))
            .id();
        let each = ItemStack::new(lamp(), 1).weight(fixture());
        let inventory = Inventory::new().with_max_weight(each * room);
        app.world_mut().entity_mut(player).insert(inventory);
        drop(&mut app, ItemStack::new(lamp(), 5), HERE + DVec3::X);
        let save = |app: &mut App| {
            *app.world_mut().resource_mut::<SaveNow>() = SaveNow::Now;
            app.update();
            assert_eq!(*app.world().resource::<SaveNow>(), SaveNow::No, "it did");
        };
        save(&mut app);
        finish_saving(&mut app);
        // Sees that it's written, so the next can start.
        app.update();
        assert_eq!(held(&app, player), 0);
        assert_eq!(saved_lamps(&folder, id), (0, 5));

        let mut body = app.world_mut().get_mut::<Body>(player).unwrap();
        body.teleport(HERE);
        save(&mut app);
        assert_eq!(held(&app, player), taken, "collected in that frame");
        finish_saving(&mut app);
        assert_eq!(saved_lamps(&folder, id), (taken, 5 - taken));
    }
}

/// Stacks that merge are left by whoever left either, so throwing some
/// onto a bigger pile doesn't have the thrower collect the pile.
#[test]
fn merging_keeps_who_left_it() {
    let mut app = collecting();
    let player = player_at(&mut app, AWAY, Inventory::new());
    let pile = drop(&mut app, ItemStack::new(lamp(), 5), HERE);
    let thrown = drop(&mut app, ItemStack::new(lamp(), 1), HERE + DVec3::X * 3.0);
    let mut item = app.world_mut().entity_mut(thrown);
    item.insert(LeftBy::thrower(player, 0.0));
    item.get_mut::<Body>().unwrap().teleport(HERE);
    // Beside it as they merge, so it isn't forgotten.
    walk_to(&mut app, player, HERE);
    frames(&mut app, 3);
    assert_eq!(held(&app, player), 0);
    assert_eq!(app.world().get::<DroppedItem>(pile).unwrap().stack.count, 6);
}

/// Items don't come through a wall, but do from below the edge of a ledge.
#[test]
fn items_are_collected_only_in_the_open() {
    let mut app = collecting();
    app.world_mut()
        .run_system_once(|mut voxels: Voxels| {
            for z in 0..16 {
                for y in 45..48 {
                    assert!(voxels.set(IVec3::new(9, y, z), block("stone")));
                }
                // A block to stand on, on this side of the wall.
                voxels.set(IVec3::new(5, 45, z), block("stone"));
            }
        })
        .unwrap();
    let player = player_at(&mut app, HERE, Inventory::new());
    drop(
        &mut app,
        ItemStack::new(lamp(), 1),
        DVec3::new(10.2, 45.0, 8.5),
    );
    frames(&mut app, 3);
    assert_eq!(held(&app, player), 0, "behind the wall");
    walk_to(&mut app, player, AWAY);
    drop(
        &mut app,
        ItemStack::new(stone(), 1),
        DVec3::new(6.6, 45.0, 8.5),
    );
    walk_to(&mut app, player, DVec3::new(5.5, 46.0, 8.5));
    assert_eq!(held(&app, player), 1, "down off the ledge");
}

/// An item in an opening a block high beside the player's feet is
/// collected, though nothing higher up them sees it.
#[test]
fn items_are_collected_from_under_things() {
    let mut app = collecting();
    app.world_mut()
        .run_system_once(|mut voxels: Voxels| {
            for z in 0..16 {
                for y in 46..49 {
                    assert!(voxels.set(IVec3::new(9, y, z), block("stone")));
                }
            }
        })
        .unwrap();
    let player = player_at(&mut app, HERE, Inventory::new());
    let at = DVec3::new(9.6, 45.0, 8.5);
    drop(&mut app, ItemStack::new(lamp(), 1), at);
    frames(&mut app, 3);
    assert_eq!(held(&app, player), 1);
}

/// A use on an item that was collected before the use came is still the
/// pickup's, so the block in hand isn't placed where it lay. One on no
/// item is left for the steps after.
#[test]
fn a_use_on_an_item_just_collected_does_nothing_else() {
    let mut app = collecting();
    let player = player_at(&mut app, HERE, Inventory::new());
    let at = HERE + DVec3::X;
    drop(&mut app, ItemStack::new(lamp(), 1), at);
    frames(&mut app, 3);
    assert_eq!(held(&app, player), 1, "collected");
    for on_item in [true, false] {
        let eyes = HERE.as_vec3() + Vec3::Y * 1.56;
        use_at(&mut app, player, eyes, at.as_vec3());
        let mut action = app.world_mut().get_mut::<UseAction>(player).unwrap();
        action.0.as_mut().unwrap().on_item = on_item;
        app.update();
        let left = app.world().get::<UseAction>(player).unwrap().pending();
        assert_eq!(left.is_none(), on_item);
    }
}
