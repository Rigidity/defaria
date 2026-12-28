//! Mining through the real game: damage kept with the world, and seen by
//! everyone in it.

use bevy::{ecs::system::RunSystemOnce, prelude::*};
use defaria_client::settings::PlayerSettings;
use defaria_core::{
    content::{BlockState, block, fixture},
    day::WorldTime,
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    inventory::{Inventory, ItemStack},
    mending::{Damage, Mending},
    mining::{FULL_DAMAGE, damage_share},
    save::{DataFolder, WorldFolder},
    streaming::StreamingSettings,
    testing::temp_folder,
    tool_heat::{ToolHeat, ToolHeats},
    world::Voxels,
};

use crate::headless::{
    Conditions, HeadlessPlugin, Multiplayer, Script, default_plugins, test_multiplayer,
    test_multiplayer_over,
};

/// The block at `pos` and its damage.
fn voxel(app: &mut App, pos: IVec3) -> (Option<BlockState>, Damage) {
    app.world_mut()
        .run_system_once(move |voxels: Voxels| (voxels.get(pos), voxels.damage(pos)))
        .unwrap()
}

/// What `hits` hits with a stone pickaxe leave on a stone.
fn hits(hits: u16) -> Damage {
    let hardness = fixture().state(block("stone")).hardness;
    [hits * damage_share(0.7, hardness), 0]
}

/// A line that puts a stone under the player looking down at it, a
/// stone pickaxe in hand, in survival with the cursor locked.
fn over_a_stone(at: IVec3) -> String {
    let IVec3 { x, y, z } = at;
    format!(
        "camera {}.5 {} {}.5 0 -90\nsettle\nfill {x} {y} {z} {x} {y} {z} stone\n\
         give pickaxe[head=stone] 1\nhotbar 1 pickaxe[head=stone]\nwait 2\n\
         hold MouseLeft 1\nwait 1\nhold KeyC 1\nwait 40",
        x,
        y + 3,
        z,
    )
}

/// One hit's damage is there after the world's saved and loaded again:
/// the two of three hits it had left break the block.
#[test]
fn damage_is_saved_with_the_world() {
    let folder = temp_folder("mining-damage");
    let data = temp_folder("mining-damage-data");
    let run = |script: &str| {
        let mut app = App::new();
        app.insert_resource(WorldFolder(folder.clone()))
            .insert_resource(DataFolder(data.clone()))
            .insert_resource(defaria_core::content::ModsFolder::test())
            .add_plugins((
                default_plugins(false).disable::<bevy::log::LogPlugin>(),
                crate::GamePlugin,
                HeadlessPlugin {
                    script: Script::parse(script).unwrap(),
                    rendering: false,
                },
            ));
        app.insert_resource(StreamingSettings::out_to(2));
        app.finish();
        app.cleanup();
        for _ in 0..crate::headless::SETTLE_TIMEOUT_FRAMES {
            app.update();
            if app.should_exit().is_some() {
                break;
            }
        }
        app
    };
    let stone = IVec3::new(40, 120, 40);
    let mut app = run(&format!(
        "{}\nhold MouseLeft 1\nwait 30",
        over_a_stone(stone)
    ));
    assert_eq!(voxel(&mut app, stone), (Some(block("stone")), hits(1)));
    drop(app);
    let click = "hold MouseLeft 1\nwait 30";
    let mut app = run(&format!("settle\nwait 2\n{click}\n{click}\n{click}"));
    assert_eq!(voxel(&mut app, stone), (Some(BlockState::AIR), [0; 2]));
}

/// What one player hits, the other sees damaged and can finish: damage is
/// the block's, not the player's.
#[test]
fn players_share_a_blocks_damage() {
    let mut game = test_multiplayer(2);
    game.settle();
    // (Only an operator could with commands.) A stone in the air, and a
    // stone pickaxe for each player, in survival.
    let stone = IVec3::new(64, 100, 88);
    let content = fixture();
    let pickaxe = content.item("fixture:pickaxe").unwrap();
    let pickaxe = pickaxe.state(&[("head", "fixture:stone")]).unwrap();
    let server = game.server.world_mut();
    server
        .run_system_once(move |mut voxels: Voxels| voxels.set(stone, block("stone")))
        .unwrap();
    let mut players = server.query::<(&mut Inventory, &mut Hotbar, &mut GameMode)>();
    for (mut inventory, mut hotbar, mut mode) in players.iter_mut(server) {
        inventory.add(content, ItemStack::one(pickaxe));
        hotbar.assign(0, Some(pickaxe));
        *mode = GameMode::Survival;
    }
    // Each standing on the stone in turn, looking down at it.
    let stand = "camera 64.5 102.56 88.5 0 -90\nwait 30\nhold MouseLeft 1\nwait 1";
    game.run(0, stand);
    game.settle();
    game.run(0, "hold MouseLeft 1\nwait 30");
    // A pickup elsewhere filled their pack between hits. Neither client
    // should see any more damage until room is available again.
    let server = game.server.world_mut();
    for (mut inventory, _, _) in players.iter_mut(server) {
        inventory.max_weight = Some(inventory.weight(content));
    }
    game.run(0, "hold MouseLeft 1\nwait 20");
    for app in [&mut game.server, &mut game.clients[1]] {
        assert_eq!(voxel(app, stone), (Some(block("stone")), hits(1)));
    }
    for (mut inventory, _, _) in players.iter_mut(game.server.world_mut()) {
        inventory.max_weight = None;
    }
    game.run(0, "hold MouseLeft 1\nwait 30");
    let damaged = (Some(block("stone")), hits(2));
    assert_eq!(voxel(&mut game.server, stone), damaged);
    assert_eq!(voxel(&mut game.clients[0], stone), damaged);
    assert_eq!(voxel(&mut game.clients[1], stone), damaged);
    game.run(0, "camera 72.5 110 88.5 90 -30\nwait 2");
    game.run(1, stand);
    game.run(1, "hold MouseLeft 1\nwait 30");
    let gone = (Some(BlockState::AIR), [0; 2]);
    assert_eq!(voxel(&mut game.server, stone), gone);
    assert_eq!(voxel(&mut game.clients[0], stone), gone);
    assert_eq!(voxel(&mut game.clients[1], stone), gone);
}

/// A block nobody hits mends, the same for everyone: the server says
/// nothing after the last hit, and the clients work it out.
#[test]
fn players_see_a_block_mend() {
    let mut game = test_multiplayer(2);
    game.settle();
    // A client's first script starts only once its fog has opened, however
    // many frames that takes: get it over with before the block's hit, as
    // they'd be part of what it mends for.
    game.run(0, "wait 1");
    let stone = IVec3::new(64, 100, 88);
    let share = 60_000;
    let Mending { delay, time } = fixture().mending().unwrap();
    let mends_from = game
        .server
        .world_mut()
        .run_system_once(move |mut voxels: Voxels, time: Res<WorldTime>| {
            voxels.set(stone, block("stone"));
            voxels.set_damage(stone, [share, 0]);
            time.ticks + delay
        })
        .unwrap();
    // How far into its mending it is, in ticks, and what's left of it.
    let mut after = |seconds: u64| {
        let mut time_now = game.server.world_mut().resource_mut::<WorldTime>();
        time_now.ticks += seconds * 20;
        // The clients hear the time each second.
        game.run(0, "wait 65");
        let now = game.server.world().resource::<WorldTime>().ticks;
        let mending = now.saturating_sub(mends_from);
        let mended = mending.min(time) * u64::from(FULL_DAMAGE) / time;
        let [on_server, ..] = voxel(&mut game.server, stone).1;
        assert_eq!(on_server, share.saturating_sub(mended as u16));
        for client in &mut game.clients {
            let [on_client, ..] = voxel(client, stone).1;
            // They're a few ticks apart, of 55 each.
            assert!(
                on_client.abs_diff(on_server) < 500,
                "{on_client} {on_server}"
            );
        }
        (mending, on_server)
    };
    assert_eq!(after(5), (0, share));
    let (mending, left) = after(25);
    assert!((1..time).contains(&mending) && left > 0, "{mending} {left}");
    assert_eq!(after(45).1, 0);
}

/// Mining switches to a tool that works for the player on the client too,
/// however late messages come and whatever they pick meanwhile; not once
/// they've turned that off.
#[test]
fn the_client_and_server_agree_on_the_tool_switched_to() {
    let late = Conditions {
        delay: 4,
        ..default()
    };
    let mut game = test_multiplayer_over(1, late);
    game.settle();
    let stone = IVec3::new(64, 100, 88);
    let content = fixture();
    let server = game.server.world_mut();
    server
        .run_system_once(move |mut voxels: Voxels| {
            // Gravestones to stand on, which never break.
            voxels.set(stone, content.grave().unwrap());
            voxels.set(stone, block("stone"))
        })
        .unwrap();
    let mut players = server.query::<(&mut Inventory, &mut Hotbar, &mut GameMode)>();
    for (mut inventory, mut hotbar, mut mode) in players.iter_mut(server) {
        for (slot, id) in ["fixture:axe", "fixture:pickaxe"].into_iter().enumerate() {
            let item = content.default_item(id).unwrap();
            inventory.add(content, ItemStack::one(item));
            hotbar.assign(slot, Some(item));
        }
        *mode = GameMode::Survival;
    }
    fn slots(game: &mut Multiplayer) -> (usize, usize) {
        let on = |app: &mut App| {
            let mut slots = app.world_mut().query::<&ActiveSlot>();
            slots.iter(app.world()).next().unwrap().0
        };
        (on(&mut game.server), on(&mut game.clients[0]))
    }
    game.run(
        0,
        "camera 64.5 102.56 88.5 0 -90\nwait 30\nhold MouseLeft 1\nwait 1\nhold Digit1 1\nwait 12",
    );
    assert_eq!(slots(&mut game), (0, 0));
    // Hits it, picks the axe again at once, and hits it again.
    game.run(
        0,
        "hold MouseLeft 1\nhold Digit1 1\nhold MouseLeft 20\nwait 20",
    );
    assert_eq!(slots(&mut game), (1, 1));
    game.run(0, "hold Digit1 1\nwait 20");
    assert_eq!(slots(&mut game), (0, 0));
    game.clients[0]
        .world_mut()
        .resource_mut::<PlayerSettings>()
        .0
        .switch_tools = defaria_core::settings::ToolSwitch::Never;
    game.run(0, "wait 2\nhold MouseLeft 1\nwait 20");
    assert_eq!(slots(&mut game), (0, 0));
}

/// Each client knows how hot its own drill is, as the server does, however
/// late it hears: while it drills, as it cools, and once it's overheated.
#[test]
fn the_client_and_server_agree_on_a_drills_heat() {
    let late = Conditions {
        delay: 4,
        ..default()
    };
    let mut game = test_multiplayer_over(2, late);
    game.settle();
    let content = fixture();
    let drill = content.default_item("fixture:drill").unwrap();
    let top = IVec3::new(64, 100, 88);
    let server = game.server.world_mut();
    server
        .run_system_once(move |mut voxels: Voxels| {
            for down in 0..60 {
                let rock = if down % 20 < 10 { "stone" } else { "soil" };
                voxels.set(top - IVec3::Y * down, block(rock));
            }
        })
        .unwrap();
    let mut players = server.query::<(&mut Inventory, &mut Hotbar, &mut GameMode)>();
    for (mut inventory, mut hotbar, mut mode) in players.iter_mut(server) {
        inventory.add(content, ItemStack::one(drill));
        hotbar.assign(0, Some(drill));
        *mode = GameMode::Survival;
    }
    // The first client's drill, there and on the server, and the other's.
    let heats = |game: &mut Multiplayer| -> [ToolHeat; 3] {
        let on = |app: &mut App| -> Vec<ToolHeat> {
            let mut heats = app.world_mut().query::<&ToolHeats>();
            heats
                .iter(app.world())
                .map(|heats| heats.of(drill))
                .collect()
        };
        let mut server = on(&mut game.server);
        server.sort_by(|a, b| b.heat.total_cmp(&a.heat));
        [
            server[0],
            on(&mut game.clients[0])[0],
            on(&mut game.clients[1])[0],
        ]
    };
    let close = |[server, client, other]: [ToolHeat; 3]| {
        // A message is a few frames on its way.
        assert!(
            (server.heat - client.heat).abs() < 0.12,
            "{server:?} {client:?}"
        );
        assert_eq!(server.venting > 0.0, client.venting > 0.0);
        assert_eq!(other.heat, 0.0);
        server
    };
    game.run(
        0,
        "camera 64.5 102.56 88.5 0 -90\nwait 30\nhold MouseLeft 1\nwait 30",
    );
    game.run(0, "hold MouseLeft 120");
    let hot = close(heats(&mut game));
    assert!(hot.heat > 0.3, "{hot:?}");
    game.run(0, "wait 30");
    assert!(close(heats(&mut game)).heat < hot.heat);
    game.run(0, "hold MouseLeft 270");
    let vents = close(heats(&mut game));
    assert!(vents.venting > 0.0, "{vents:?}");
    game.run(0, "wait 150");
    assert_eq!(close(heats(&mut game)).heat, 0.0);
}

/// A real sapling grows through Luau. The first hit leaves cracks, the
/// rest take down the trunk. The other tree and placed blocks survive.
#[test]
fn felling_a_sapling_tree() {
    use crate::headless::{run_more, server, test_game};
    use defaria_core::world::Chunk;
    let (start, rest) = include_str!("../../../scenarios/tree-felling.txt")
        .split_once("inspect Cracks")
        .unwrap();
    let mut app = test_game(Script::parse(start).unwrap());
    run_more(&mut app, "");
    let root = IVec3::new(28, 46, 28);
    let height = server(&mut app)
        .run_system_once(move |voxels: Voxels| {
            let stem = voxels.trees_at(root).next().unwrap();
            assert_eq!(stem.root, root);
            assert!(voxels.damage(root + IVec3::Y)[0] > 0);
            stem.height
        })
        .unwrap();
    let crown = root + IVec3::Y * height;
    assert_eq!(voxel(&mut app, crown).0, Some(block("leaves")));
    let log = defaria_core::game_mode::item_for_block(fixture(), block("log")).unwrap();
    let logs = |world: &mut World| {
        world
            .query::<&Inventory>()
            .single(world)
            .unwrap()
            .count(log)
    };
    let before = logs(server(&mut app));
    run_more(&mut app, rest);
    assert_eq!(voxel(&mut app, crown).0, Some(BlockState::AIR));
    for y in 0..height {
        assert_eq!(
            voxel(&mut app, root + IVec3::Y * y).0,
            Some(BlockState::AIR)
        );
    }
    assert_eq!(
        voxel(&mut app, IVec3::new(35, 46, 26)).0,
        Some(block("log"))
    );
    assert_eq!(
        voxel(&mut app, IVec3::new(24, 48, 28)).0,
        Some(block("leaves"))
    );
    let world = server(&mut app);
    assert!(
        world
            .query::<&Chunk>()
            .iter(world)
            .all(|chunk| chunk.trees.iter().all(|tree| tree.stem.root != root))
    );
    assert_eq!(logs(world), before + height as u32);
}
