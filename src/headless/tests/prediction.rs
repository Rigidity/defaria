//! A client moves its player and places blocks at once, and the server
//! checks: through a slow connection that loses messages, the two agree;
//! when the server moves the player itself the client follows, gliding;
//! and a block the server won't place goes again.

use bevy::{ecs::system::RunSystemOnce, math::DVec3, prelude::*};
use defaria_client::{edit_prediction::PredictedEdits, prediction::Prediction};
use defaria_core::{
    content::{BlockState, Content, block, fixture},
    inventory::ItemStack,
    physics::Body,
    player::LocalPlayer,
    stats::Stats,
    world::Voxels,
};
use defaria_server::{
    command::Operators, dropped_item::drop_item, food::Eating, server::PlayerInputs,
};

use crate::headless::{
    Conditions, Multiplayer, test_multiplayer, test_multiplayer_over, test_player_id,
};

/// Client `index`'s player's body as the client has it.
fn client_body(game: &mut Multiplayer, index: usize) -> Body {
    let world = game.clients[index].world_mut();
    let mut bodies = world.query_filtered::<&Body, With<LocalPlayer>>();
    bodies.single(world).unwrap().clone()
}

/// The (only) player's body as the server has it.
fn server_body(game: &mut Multiplayer) -> Body {
    let world = game.server.world_mut();
    let mut bodies = world.query_filtered::<&Body, With<PlayerInputs>>();
    bodies.single(world).unwrap().clone()
}

fn corrections(game: &Multiplayer) -> u32 {
    game.clients[0].world().resource::<Prediction>().corrections
}

/// Flying down to land, walking and jumping over a connection a tenth of a
/// second each way that loses a quarter of what may be lost: the client
/// moves at once, the server steps the same inputs, and they end in the
/// same place without the client having to be put right.
#[test]
fn the_player_moves_at_once_and_agrees_with_the_server() {
    let mut game = test_multiplayer_over(
        1,
        Conditions {
            delay: 6,
            loss: 0.25,
        },
    );
    game.settle();
    game.run(0, "camera 64.5 66 88.5 0 0\nwait 2\nsettle");
    let before = corrections(&game);
    game.run(
        0,
        "hold ShiftLeft 300\nhold KeyW 60\nhold Space 10\nhold KeyD 40\nwait 60",
    );
    let client = client_body(&mut game, 0);
    let server = server_body(&mut game);
    assert!(client.on_ground, "it landed");
    // (The server is a few inputs behind, as it's sent them late, and the
    // player still slides a little: what's checked exactly is each step
    // the server confirms, by the corrections.)
    assert!(
        client.position.distance(server.position) < 1e-3,
        "client {} server {}",
        client.position,
        server.position
    );
    assert_eq!(corrections(&game), before, "the client was put right");
}

/// On a planet that pulls less, over the same connection, a jump and the
/// long way down agree just as well.
#[test]
fn the_player_agrees_with_the_server_under_weaker_gravity() {
    let mut game = test_multiplayer_over(
        1,
        Conditions {
            delay: 6,
            loss: 0.25,
        },
    );
    let apps = game.clients.iter_mut().chain([&mut game.server]);
    for app in apps {
        for planet in &mut app.world_mut().resource_mut::<Content>().planets {
            planet.gravity = 0.4;
        }
    }
    game.settle();
    game.run(
        0,
        "camera 64.5 66 88.5 0 0\nwait 2\nsettle\nhold ShiftLeft 300\nwait 60",
    );
    let ground = client_body(&mut game, 0);
    assert!(ground.on_ground, "it landed");
    let before = corrections(&game);
    let mut peak = 0.0_f64;
    game.run_watching(0, "hold Space 2\nwait 150", |game| {
        let up = client_body(game, 0).position.y - ground.position.y;
        peak = peak.max(up);
    });
    assert!(peak > 2.0, "it jumped {peak}");
    assert_eq!(corrections(&game), before, "the client was put right");
    let (client, server) = (client_body(&mut game, 0), server_body(&mut game));
    assert!(client.on_ground, "it landed again");
    assert!(client.position.distance(server.position) < 1e-3);
}

/// The server moves the player itself (as a push would): the client takes
/// where the server has it, and draws the difference fading out.
#[test]
fn the_client_follows_where_the_server_puts_its_player() {
    let mut game = test_multiplayer(1);
    game.settle();
    game.run(0, "camera 64.5 66 88.5 0 0\nwait 2");
    let before = corrections(&game);
    {
        let world = game.server.world_mut();
        let mut bodies = world.query_filtered::<&mut Body, With<PlayerInputs>>();
        bodies.single_mut(world).unwrap().position.x += 3.0;
    }
    game.run(0, "wait 3");
    assert_eq!(corrections(&game), before + 1);
    let client = client_body(&mut game, 0);
    let server = server_body(&mut game);
    assert!(
        client.position.distance(server.position) < 1e-6,
        "client {} server {}",
        client.position,
        server.position
    );
    let glide = |game: &mut Multiplayer| {
        let world = game.clients[0].world_mut();
        let mut players =
            world.query_filtered::<(&Body, &defaria_core::player::DrawnFeet), With<LocalPlayer>>();
        let (body, drawn) = players.single(world).unwrap();
        drawn.0 - body.position
    };
    let first = glide(&mut game);
    assert!(first.x < -1.0, "drawn where it was, at first: {first}");
    game.run(0, "wait 30");
    let last = glide(&mut game);
    assert!(last.length() < 0.01, "and then where it is: {last}");
}

fn voxel(app: &mut App, pos: IVec3) -> Option<BlockState> {
    app.world_mut()
        .run_system_once(move |voxels: Voxels| voxels.get(pos))
        .unwrap()
}

fn edits(game: &Multiplayer, client: usize) -> (usize, u32) {
    let edits = game.clients[client].world().resource::<PredictedEdits>();
    (edits.pending(), edits.rolled_back)
}

/// Two players a tenth of a second from the server, a stone in the air,
/// and the first player over it looking down, cursor locked.
fn over_a_stone() -> (Multiplayer, IVec3) {
    let mut game = test_multiplayer_over(
        2,
        Conditions {
            delay: 6,
            loss: 0.0,
        },
    );
    game.settle();
    let below = IVec3::new(64, 60, 88);
    game.server
        .world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            voxels.set(below, block("stone"));
        })
        .unwrap();
    game.run(0, "camera 64.5 66 88.5 0 -90\nwait 2\nsettle");
    game.run(1, "camera 70.5 66 88.5 0 0\nwait 2");
    game.run(0, "hold MouseLeft 1\nwait 30");
    (game, below + IVec3::Y)
}

/// A block placed shows at once, long before the server has it, and the
/// server's answer leaves it there.
#[test]
fn a_placed_block_shows_at_once() {
    let (mut game, placed) = over_a_stone();
    game.run(0, "hold MouseRight 1\nwait 1");
    assert_eq!(voxel(&mut game.clients[0], placed), Some(block("stone")));
    assert_eq!(voxel(&mut game.server, placed), Some(BlockState::AIR));
    assert_eq!(edits(&game, 0).0, 1, "waiting for the server");
    game.run(0, "wait 30");
    assert_eq!(voxel(&mut game.server, placed), Some(block("stone")));
    assert_eq!(voxel(&mut game.clients[0], placed), Some(block("stone")));
    assert_eq!(edits(&game, 0), (0, 0));
}

/// A block goes where a dropped item lies, at once and on the server,
/// and the item comes out on top of it.
#[test]
fn a_block_is_placed_over_an_item() {
    let (mut game, placed) = over_a_stone();
    // Beside where the player's looking, so it isn't the item that's used.
    let at = placed.as_dvec3() + DVec3::new(0.2, 0.0, 0.5);
    let lamp = ItemStack::one(fixture().default_item("fixture:lamp").unwrap());
    let world = game.server.world_mut();
    let item = drop_item(&mut world.commands(), lamp, at, DVec3::ZERO);
    world.flush();
    game.run(0, "wait 30");
    let lies = |game: &Multiplayer| game.server.world().get::<Body>(item).unwrap().position;
    assert!(lies(&game).distance(at) < 1e-3, "{}", lies(&game));
    game.run(0, "hold MouseRight 1\nwait 1");
    assert_eq!(voxel(&mut game.clients[0], placed), Some(block("stone")));
    assert_eq!(voxel(&mut game.server, placed), Some(BlockState::AIR));
    assert_eq!(edits(&game, 0).0, 1, "waiting for the server");
    game.run(0, "wait 30");
    assert_eq!(voxel(&mut game.server, placed), Some(block("stone")));
    assert_eq!(voxel(&mut game.clients[0], placed), Some(block("stone")));
    assert_eq!(edits(&game, 0), (0, 0), "not rolled back");
    let on_top = at + DVec3::Y;
    assert!(lies(&game).distance(on_top) < 1e-3, "{}", lies(&game));
}

/// A block placed where the server won't have it (another player stands
/// there, which the client doesn't check) shows at once, and goes when the
/// server answers.
#[test]
fn a_refused_edit_is_rolled_back() {
    let (mut game, placed) = over_a_stone();
    // The second player in the voxel the stone would go in.
    game.run(1, "camera 64.5 62.56 88.5 0 0\nwait 30");
    game.run(0, "hold MouseRight 1\nwait 1");
    assert_eq!(voxel(&mut game.clients[0], placed), Some(block("stone")));
    game.run(0, "wait 30");
    assert_eq!(voxel(&mut game.server, placed), Some(BlockState::AIR));
    assert_eq!(voxel(&mut game.clients[0], placed), Some(BlockState::AIR));
    assert_eq!(edits(&game, 0), (0, 1));
}

/// A block that's food too, as the base game's Milkcap is: a hungry player's
/// click eats it, so the client never shows it placed, not even until the
/// server answers, nor when it hasn't heard yet that they're hungry. A full
/// player's places it, once the server says so. With Shift it's placed at
/// once.
#[test]
fn food_that_places_a_block_isnt_shown_placed_while_its_eaten() {
    let (mut game, _) = over_a_stone();
    // Stone to stand on, and to click ahead of the player.
    game.server
        .world_mut()
        .run_system_once(|mut voxels: Voxels| {
            for (x, z) in (62..67).flat_map(|x| (84..91).map(move |z| (x, z))) {
                voxels.set(IVec3::new(x, 60, z), block("stone"));
            }
        })
        .unwrap();
    let ration = fixture().default_item("fixture:ration").unwrap();
    let food = fixture().item_of(ration).unwrap().food.clone();
    let stone = fixture().default_item("fixture:stone").unwrap();
    let apps = game.clients.iter_mut().chain([&mut game.server]);
    for app in apps {
        let mut content = app.world_mut().resource_mut::<Content>();
        let item = content.item_state(stone).unwrap().item;
        content.items[item].food = food.clone();
        // Hunger only changes as the test says.
        for stat in &mut content.stats {
            stat.rate = 0.0;
        }
    }
    game.server
        .world_mut()
        .insert_resource(Operators([test_player_id(0)].into()));
    // Looking down at the floor a little ahead: the same block standing and
    // crouched.
    game.run(
        0,
        "camera 64.5 62.56 88.9 0 -45\nwait 2\nhold KeyC 1\nwait 30",
    );
    game.run(0, "give stone 3\nwait 30");
    let ahead = IVec3::new(64, 61, 87);
    let eating = |game: &mut Multiplayer| {
        let world = game.server.world_mut();
        world.query::<&Eating>().iter(world).count()
    };

    // Full: placed, but not before the server says.
    game.run(0, "hold MouseRight 1\nwait 1");
    assert_eq!(voxel(&mut game.clients[0], ahead), Some(BlockState::AIR));
    game.run(0, "wait 30");
    assert_eq!(voxel(&mut game.server, ahead), Some(block("stone")));
    assert_eq!(voxel(&mut game.clients[0], ahead), Some(block("stone")));
    game.server
        .world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            voxels.set(ahead, BlockState::AIR);
        })
        .unwrap();
    game.run(0, "wait 30");

    // Just hungry, which the client hasn't been told.
    const HUNGER: &str = "fixture:hunger";
    let world = game.server.world_mut();
    for mut stats in world.query::<&mut Stats>().iter_mut(world) {
        let hunger = stats.bypass_change_detection().get_mut(HUNGER);
        hunger.unwrap().change(-0.02);
    }
    let mut ate = false;
    game.run_watching(0, "hold MouseRight 30\nwait 30", |game| {
        assert_eq!(voxel(&mut game.clients[0], ahead), Some(BlockState::AIR));
        assert_eq!(edits(game, 0), (0, 0), "nothing predicted");
        ate |= eating(game) == 1;
    });
    assert!(ate, "the click ate");
    let world = game.clients[0].world_mut();
    let mut players = world.query_filtered::<&Stats, With<LocalPlayer>>();
    let hunger = players.single(world).unwrap().get(HUNGER).unwrap();
    assert_eq!(hunger.fraction(), 1.0, "as far as the client knew");
    assert_eq!(voxel(&mut game.server, ahead), Some(BlockState::AIR));

    game.run(0, "press ShiftLeft\nwait 1\nhold MouseRight 1\nwait 1");
    assert_eq!(voxel(&mut game.clients[0], ahead), Some(block("stone")));
    assert_eq!(voxel(&mut game.server, ahead), Some(BlockState::AIR));
    game.run(0, "wait 30\nrelease ShiftLeft");
    assert_eq!(voxel(&mut game.server, ahead), Some(block("stone")));
    assert_eq!(voxel(&mut game.clients[0], ahead), Some(block("stone")));
    assert_eq!(edits(&game, 0), (0, 0), "not rolled back");
}

/// One with things in it stays with the player who couldn't place it, with
/// all of them.
#[test]
fn a_crate_that_isnt_placed_keeps_whats_in_it() {
    use defaria_core::{
        hotbar::{ActiveSlot, Hotbar},
        inventory::Inventory,
        testing::crate_of,
    };
    let (mut game, placed) = over_a_stone();
    game.run(1, "camera 64.5 62.56 88.5 0 0\nwait 30");
    let glass = fixture().default_item("fixture:glass").unwrap();
    let full = crate_of(fixture(), &[ItemStack::new(glass, 12)]);
    let world = game.server.world_mut();
    let mut players = world
        .query_filtered::<(&mut Inventory, &mut Hotbar, &ActiveSlot, &Body), With<PlayerInputs>>();
    // The first: the one above, still flying, in creative. There's only the
    // one crate there too.
    let (mut inventory, mut hotbar, active, _) = players
        .iter_mut(world)
        .max_by(|a, b| a.3.position.y.total_cmp(&b.3.position.y))
        .unwrap();
    inventory.add(fixture(), full.clone());
    hotbar.bind(active.0, inventory.entries().last().unwrap());
    game.run(0, "wait 30\nhold MouseRight 1\nwait 1");
    assert_eq!(voxel(&mut game.clients[0], placed), Some(block("crate")));
    game.run(0, "wait 30");
    assert_eq!(voxel(&mut game.server, placed), Some(BlockState::AIR));
    assert_eq!(voxel(&mut game.clients[0], placed), Some(BlockState::AIR));
    let world = game.server.world_mut();
    let mut players = world.query::<&Inventory>();
    let all = players
        .iter(world)
        .flat_map(|inventory| inventory.entries());
    let crates: Vec<_> = all.filter(|stack| stack.is_loaded()).cloned().collect();
    assert_eq!(crates, [full]);
    let mut lying = world.query::<&defaria_server::dropped_item::DroppedItem>();
    assert_eq!(lying.iter(world).count(), 0);
}

/// Makes the stone in hand a block with no collision, as a torch is, in
/// every app. The world's own stone is the same block, so walk on none.
fn walk_through_stone(game: &mut Multiplayer) {
    let apps = game.clients.iter_mut().chain([&mut game.server]);
    for app in apps {
        let mut content = app.world_mut().resource_mut::<Content>();
        content.states[block("stone").0 as usize].collision.clear();
    }
}

/// A block with no collision goes in the voxel the player's own eyes are
/// in, at once and on the server.
#[test]
fn a_block_you_walk_through_goes_at_your_eyes() {
    let (mut game, placed) = over_a_stone();
    walk_through_stone(&mut game);
    // Eyes in the voxel over the stone, looking down at it.
    game.run(0, "camera 64.5 61.8 88.5 0 -90\nwait 30");
    game.run(0, "hold MouseRight 1\nwait 1");
    assert_eq!(voxel(&mut game.clients[0], placed), Some(block("stone")));
    assert_eq!(voxel(&mut game.server, placed), Some(BlockState::AIR));
    game.run(0, "wait 30");
    assert_eq!(voxel(&mut game.server, placed), Some(block("stone")));
    assert_eq!(voxel(&mut game.clients[0], placed), Some(block("stone")));
    assert_eq!(edits(&game, 0), (0, 0), "not rolled back");
}

/// A block with no collision goes where another player stands, their feet
/// or their eyes in its voxel, where a solid one is refused
/// ([`a_refused_edit_is_rolled_back`]).
#[test]
fn a_block_you_walk_through_goes_where_another_player_stands() {
    for eyes in [62.56, 61.5] {
        let (mut game, placed) = over_a_stone();
        walk_through_stone(&mut game);
        game.run(1, &format!("camera 64.5 {eyes} 88.5 0 0\nwait 30"));
        game.run(0, "hold MouseRight 1\nwait 1");
        assert_eq!(voxel(&mut game.clients[0], placed), Some(block("stone")));
        game.run(0, "wait 30");
        for app in [&mut game.server].into_iter().chain(&mut game.clients) {
            assert_eq!(voxel(app, placed), Some(block("stone")), "eyes at {eyes}");
        }
        assert_eq!(edits(&game, 0), (0, 0), "not rolled back");
    }
}

/// A slab, then its other half, placed one after the other faster than
/// the server answers: the client shows each at once and ends with what
/// the server has, the whole block.
#[test]
fn a_slab_and_its_other_half_placed_at_once() {
    let (mut game, placed) = over_a_stone();
    // The fifth slot holds stone slabs.
    game.run(0, "press Digit5\nwait 1\nrelease Digit5\nwait 1");
    game.run(0, "hold MouseRight 1\nwait 3");
    let half = voxel(&mut game.clients[0], placed).unwrap();
    assert_ne!(half, BlockState::AIR);
    game.run(0, "hold MouseRight 1\nwait 1");
    let whole = voxel(&mut game.clients[0], placed).unwrap();
    assert_ne!(whole, half, "the other half went in at once");
    assert_eq!(edits(&game, 0).0, 1, "one voxel waiting");
    game.run(0, "wait 40");
    assert_eq!(voxel(&mut game.server, placed), Some(whole));
    assert_eq!(voxel(&mut game.clients[0], placed), Some(whole));
    assert_eq!(edits(&game, 0), (0, 0));
}

/// Flying through blocks (N, flying in creative) down through the ground
/// over a slow, lossy connection: the server steps it the same way, so
/// they agree on where the player is, deep in the rock, without the
/// client being put right.
#[test]
fn flying_through_blocks_agrees_with_the_server() {
    use defaria_core::player::Player;
    let mut game = test_multiplayer_over(
        1,
        Conditions {
            delay: 6,
            loss: 0.25,
        },
    );
    game.settle();
    game.run(0, "camera 64.5 66 88.5 0 0\nwait 2\nsettle");
    let before = corrections(&game);
    game.run(0, "hold KeyN 1\nwait 1\nhold ShiftLeft 120\nwait 90");
    let client = client_body(&mut game, 0);
    let server = server_body(&mut game);
    assert!(
        client.position.y < 50.0,
        "under the ground: {}",
        client.position
    );
    assert!(
        client.position.distance(server.position) < 1e-3,
        "client {} server {}",
        client.position,
        server.position
    );
    let world = game.server.world_mut();
    let mut players = world.query_filtered::<&Player, With<PlayerInputs>>();
    assert!(
        players.single(world).unwrap().noclip,
        "the server allowed it"
    );
    assert_eq!(corrections(&game), before, "the client was put right");
}

/// A correction smaller than the normal prediction tolerance still
/// matters if it moves the player to a different chunk.
#[test]
fn a_tiny_teleport_across_a_chunk_edge_settles() {
    let mut game = test_multiplayer(1);
    game.settle();
    game.run(0, "camera 999999.99998 205 0.5 0 0\nwait 4\nsettle");
    let world = game.server.world_mut();
    let mut players = world.query_filtered::<&mut Body, With<PlayerInputs>>();
    let mut body = players.single_mut(world).unwrap();
    body.position.x = 1_000_000.000_02;
    game.run(0, "wait 10\nsettle");
    let x = client_body(&mut game, 0).position.x;
    assert!((x - 1_000_000.000_02).abs() < 1e-7, "{x}");
    assert_eq!(x, server_body(&mut game).position.x);
}

/// Watch every frame of real flight across a shift, including the frame
/// that crosses the chunk boundary. A one-frame mismatch between the
/// camera, stationary light and chunk would move one by 128 blocks.
#[test]
fn crossing_the_render_origin_keeps_the_scene_together() {
    use defaria_client::{
        fly_camera::EyeView,
        origin::{Anchor, Origin},
    };
    use defaria_core::{player::Eyes, world::ChunkCoord};
    let mut game = test_multiplayer(1);
    game.settle();
    for (base, direction, key) in [(1000000, 1, "KeyD"), (-1000000, -1, "KeyA")] {
        game.run(0, &format!("camera {base} 205 0 0 0\nwait 3\nsettle"));
        let boundary = base + direction * 128;
        let start = f64::from(boundary) - f64::from(direction) * 0.1;
        game.run(
            0,
            &format!(
                "camera {start} 205 0 0 0\nlight {boundary}.125 205 0 15 14 13\nwait 3\nsettle"
            ),
        );
        let mut offsets = Vec::new();
        let mut last = start;
        let mut small_step = false;
        game.run_watching(0, &format!("hold {key} 12\nwait 3"), |game| {
            let (offset, x) = game.clients[0].world_mut().run_system_once(
                |origin: Origin,
                 time: Res<Time<Fixed>>,
                 players: Query<(Eyes, &Body), With<LocalPlayer>>,
                 view: Query<&GlobalTransform, With<EyeView>>,
                 anchors: Query<(&Anchor, &GlobalTransform, Option<&ChunkCoord>)>| {
                    let (eyes, body) = players.single().unwrap();
                    let eye = eyes.transform().translation;
                    let camera = origin.world(view.single().unwrap().translation());
                    let expected = body.interpolated(time.overstep_fraction_f64()).x;
                    assert!((camera.x - expected).abs() < 2e-5, "{camera} {expected}");
                    assert!(camera.distance(eye) < 2e-5, "{camera} {eye}");
                    let mut seen = (false, false);
                    for (anchor, at, chunk) in &anchors {
                        if anchor.0.distance(eye) < 40.0 {
                            assert!(origin.world(at.translation()).distance(anchor.0) < 2e-5);
                            if chunk.is_some() {
                                seen.0 = true;
                            } else {
                                seen.1 = true;
                            }
                        }
                    }
                    assert_eq!(seen, (true, true));
                    (origin.offset().x, camera.x)
                }).unwrap();
            let step = (x - last) * f64::from(direction);
            assert!((-0.00002..0.5).contains(&step), "{step}");
            small_step |= (0.00002..0.0625).contains(&step);
            last = x;
            offsets.push(offset);
        });
        assert!(small_step);
        offsets.dedup();
        assert_eq!(offsets, [base, boundary]);
        game.run(0, "light off\nwait 1");
    }
}
