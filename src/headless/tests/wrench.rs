//! The wrench in the game.

use bevy::prelude::*;
use defaria_core::content::Direction;
use defaria_server::{block_entity::BlockEntities, connections::BlockedFaces, network::Networks};

use crate::headless::{SETTLE_TIMEOUT_FRAMES, Script, test_game};

/// The whole game: right click with a wrench in hand, aimed down at the
/// arm between two pipes, blocks that face and splits the network; with
/// a pickaxe it does nothing.
#[test]
fn right_clicking_with_a_wrench_blocks_the_arm_aimed_at() {
    let run = |item: &str| {
        let script = format!(
            "wait 2\n\
             fill 48 20 48 56 24 52 air\n\
             fill 50 20 50 54 20 50 pipe\n\
             camera 52.9 23 50.5 0 -89.4\n\
             hotbar 1 {item}\n\
             wait 1\n\
             hold MouseLeft 1\n\
             wait 1\n\
             hold MouseRight 1\n\
             wait 2\n"
        );
        let mut app = test_game(Script::parse(&script).unwrap());
        for _ in 0..SETTLE_TIMEOUT_FRAMES + 200 {
            app.update();
            if let Some(exit) = app.should_exit() {
                assert_eq!(exit, AppExit::Success);
                let networks = crate::headless::server_world(&app).resource::<Networks>();
                let ids: Vec<_> = (50..=54)
                    .map(|x| networks.at(IVec3::new(x, 20, 50)).map(|id| id.0))
                    .collect();
                return (faces(&app, IVec3::new(52, 20, 50)), ids);
            }
        }
        panic!("script never finished");
    };
    let (blocked, ids) = run("wrench");
    let mut east = BlockedFaces::default();
    east.toggle(E);
    assert_eq!(blocked, Some(east));
    assert_eq!(distinct(&ids), 2, "{ids:?}");
    assert_eq!(ids[2], ids[0]);
    assert_eq!(ids[3], ids[4]);

    let (blocked, ids) = run("pickaxe");
    assert_eq!(blocked, None);
    assert_eq!(distinct(&ids), 1, "{ids:?}");
}

/// Runs `script` in the whole game until it ends, then returns the wire
/// at (52, 20, 49)'s blocked faces and whether a machine screen is open.
fn run_game(script: &str) -> (Option<BlockedFaces>, bool) {
    let mut app = test_game(Script::parse(script).unwrap());
    for _ in 0..SETTLE_TIMEOUT_FRAMES + 200 {
        app.update();
        if let Some(exit) = app.should_exit() {
            assert_eq!(exit, AppExit::Success);
            let mut screens = app
                .world_mut()
                .query::<&defaria_client::machine_screen::MachineScreen>();
            let open = screens.iter(app.world()).count() > 0;
            return (faces(&app, IVec3::new(52, 20, 49)), open);
        }
    }
    panic!("script never finished");
}

/// With a wrench in hand, right click on a machine is the wrench's: it
/// never opens the machine's screen. Aimed at the machine's face where a
/// wire's blocked arm used to be, it opens the wire's face again; where a
/// wire is joined, it blocks the wire's face.
#[test]
fn a_wrench_on_a_machine_turns_the_conduit_joined_to_it() {
    // A furnace facing south, its power port at its back (north), with a
    // wire there.
    let setup = "wait 2\n\
                 fill 48 20 46 56 24 54 air\n\
                 fill 52 20 50 52 20 50 electric_furnace[facing=south]\n\
                 fill 52 20 49 52 20 49 wire\n\
                 hotbar 1 wrench\n\
                 wait 1\n\
                 hold MouseLeft 1\n\
                 wait 1\n";
    // Down at the end of the wire's arm reaching the furnace.
    let block = "camera 52.5 23 49.9 0 -89.4\nwait 1\nhold MouseRight 1\nwait 2\n";
    // Level, at the furnace's back beside the wire, through the wire's
    // voxel but clear of its core.
    let furnace = "camera 52.2 20.8 48.5 180 0\nwait 1\nhold MouseRight 1\nwait 2\n";
    let mut south = BlockedFaces::default();
    south.toggle(Direction::South);
    assert_eq!(run_game(&format!("{setup}{block}")), (Some(south), false));
    assert_eq!(run_game(&format!("{setup}{block}{furnace}")), (None, false));
    // Straight at the furnace, with the wire joined: it blocks the wire's
    // face, and opens no screen; with a pickaxe in hand, its screen.
    assert_eq!(run_game(&format!("{setup}{furnace}")), (Some(south), false));
    let pickaxe = setup.replace("hotbar 1 wrench", "hotbar 1 pickaxe");
    assert_eq!(run_game(&format!("{pickaxe}{furnace}")), (None, true));
}

const E: Direction = Direction::East;

fn faces(app: &App, pos: IVec3) -> Option<BlockedFaces> {
    let entity = crate::headless::server_world(app)
        .resource::<BlockEntities>()
        .get(pos)?;
    crate::headless::server_world(app)
        .get::<BlockedFaces>(entity)
        .copied()
}

fn distinct(ids: &[Option<u64>]) -> usize {
    let mut ids: Vec<_> = ids.iter().flatten().collect();
    ids.dedup();
    ids.len()
}

#[test]
fn two_players_edit_the_same_sides_and_see_the_tube_join_and_leave() {
    use crate::headless::{Conditions, test_multiplayer_over};
    use bevy::{ecs::system::RunSystemOnce, ui::UiGlobalTransform};
    use defaria_client::{
        machine_screen::sides::{SideButton, SideScreen},
        ui::Prominent,
    };
    use defaria_core::{
        content::{Content, PortRole, block},
        hotbar::{ActiveSlot, Hotbar},
        machine::sides::Side,
        world::Voxels,
    };
    let mut game = test_multiplayer_over(
        2,
        Conditions {
            delay: 2,
            loss: 0.0,
        },
    );
    game.settle();
    let pos = IVec3::new(64, 70, 89);
    let world = game.server.world_mut();
    let wrench = world
        .resource::<Content>()
        .default_item("fixture:wrench")
        .unwrap();
    let kind = world.resource::<Content>().network("fixture:item").unwrap();
    for (mut hotbar, active) in world.query::<(&mut Hotbar, &ActiveSlot)>().iter_mut(world) {
        hotbar.assign(active.0, Some(wrench));
    }
    world
        .run_system_once(move |mut voxels: Voxels| {
            voxels.set(pos, block("crate"));
            voxels.set(pos + IVec3::X, block("tube"));
        })
        .unwrap();
    let open = |app: &mut App| {
        app.world_mut()
            .query::<&SideScreen>()
            .iter(app.world())
            .count()
    };
    for i in 0..2 {
        game.run(i,"camera 64.5 70.5 92.5 0 0\nwait 15\nhold MouseLeft 1\nwait 3\npress ShiftLeft\nhold MouseRight 1\nrelease ShiftLeft\nwait 14");
        assert_eq!(open(&mut game.clients[i]), 1);
    }
    let button = |app: &mut App, change: Option<Side>| {
        let world = app.world_mut();
        let mut buttons = world.query::<(&SideButton, &UiGlobalTransform, Has<Prominent>)>();
        let (_, at, on) = buttons.iter(world).find(|(b, _, _)| b.0 == change).unwrap();
        (at.translation, on)
    };
    let side = Some(Side {
        kind,
        face: Direction::East,
        source: Some((Direction::Up, PortRole::Input)),
    });
    for (who, change, joined) in [(0, side, true), (1, None, false)] {
        let (at, _) = button(&mut game.clients[who], change);
        game.run(
            who,
            &format!(
                "cursor {} {}\nwait 2\nhold MouseLeft 1\nwait 14",
                at.x, at.y
            ),
        );
        for client in &mut game.clients {
            assert_eq!(button(client, side).1, joined);
            let arm = client
                .world_mut()
                .run_system_once(move |voxels: Voxels, content: Res<Content>| {
                    content.joined(voxels.get(pos + IVec3::X).unwrap(), Direction::West)
                })
                .unwrap();
            assert_eq!(arm, joined);
        }
    }
    game.run(0, "hold Escape 1\nwait 6");
    assert_eq!(open(&mut game.clients[0]), 0);
    // A delayed or forged edit from a closed panel cannot change the
    // machine, even while the other player still has it open.
    game.clients[0]
        .world_mut()
        .write_message(defaria_client::net::ToServer(
            defaria_core::net::ClientMessage::SetSide { pos, change: side },
        ));
    game.run(1, "wait 10");
    assert!(!button(&mut game.clients[1], side).1);
    game.server
        .world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            voxels.set(pos, block("combustion_generator"));
        })
        .unwrap();
    game.run(1, "wait 8");
    assert_eq!(open(&mut game.clients[1]), 0);

    // Dismiss the new machine's panel as a rotation is in flight.
    // The late state update must not open another panel.
    game.run(0, "camera 64.5 70.5 92.5 0 0\nwait 10\npress ShiftLeft\nhold MouseRight 1\nrelease ShiftLeft\nwait 12");
    assert_eq!(open(&mut game.clients[0]), 1);
    game.server
        .world_mut()
        .run_system_once(move |mut voxels: Voxels, content: Res<Content>| {
            let east = content
                .block_state("fixture:combustion_generator", &[("facing", "east")])
                .unwrap();
            assert!(voxels.set(pos, east));
        })
        .unwrap();
    game.run(0, "hold Escape 1\nwait 12");
    assert_eq!(open(&mut game.clients[0]), 0);
}

#[test]
fn a_survival_player_needs_a_real_wrench_for_every_edit() {
    use super::menus::count;
    use crate::headless::{run_more, server, settle};
    use defaria_client::{machine_screen::sides::SideScreen, net::ToServer, pause::PauseMenu};
    use defaria_core::{
        block_edit::Hit,
        content::fixture,
        game_mode::GameMode,
        inventory::{Inventory, ItemStack},
        machine::sides::{Side, Sides},
        net::ClientMessage,
        use_action::Use,
    };
    let mut app = test_game(Script::parse("").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "camera 64.5 71.56 92.5 180 0\nsettle\nfill 61 69 88 67 69 94 stone\nfill 64 70 89 64 70 89 combustion_generator[facing=south]\nhotbar 1 wrench\nwait 8",
    );
    let pos = IVec3::new(64, 70, 89);
    let wrench = fixture().default_item("fixture:wrench").unwrap();
    let pack = |app: &mut App, give: bool| {
        let world = server(app);
        let mut players = world.query::<(&mut Inventory, &mut GameMode)>();
        let (mut inventory, mut mode) = players.single_mut(world).unwrap();
        *mode = GameMode::Survival;
        let count = inventory.count(wrench);
        if count > 0 {
            assert!(inventory.remove(wrench, count));
        }
        if give {
            assert!(inventory.add(fixture(), ItemStack::one(wrench)).is_none());
        }
    };
    let open = |app: &mut App| {
        app.world_mut()
            .query::<&SideScreen>()
            .iter(app.world())
            .count()
    };
    // Click facing north between movement inputs that face south. The
    // click's direction is authoritative, but its supplied origin isn't.
    let click = |app: &mut App| {
        let eyes = Transform::from_xyz(64.5, 71.56, 92.5)
            .looking_at(pos.as_vec3() + Vec3::splat(0.5), Vec3::Y);
        app.world_mut().write_message(ToServer(ClientMessage::Use {
            using: Use {
                eyes: eyes.into(),
                target: Some(Hit {
                    block: pos,
                    normal: IVec3::Z,
                    shape_box: 0,
                    at: Vec3::new(0.5, 0.5, 1.0),
                }),
                sneak: true,
                on_item: false,
            },
            tick: 0,
            edit: None,
        }));
        run_more(app, "wait 5");
    };
    pack(&mut app, false);
    click(&mut app);
    assert_eq!(open(&mut app), 0);
    pack(&mut app, true);
    run_more(&mut app, "fill 64 70 90 64 72 90 stone\nwait 4");
    click(&mut app);
    assert_eq!(open(&mut app), 0);
    run_more(&mut app, "fill 64 70 90 64 72 90 air\nwait 4");
    click(&mut app);
    assert_eq!(open(&mut app), 1);
    let has_label = |app: &mut App, label: &str| {
        let mut texts = app.world_mut().query::<&Text>();
        texts.iter(app.world()).any(|text| text.0 == label)
    };
    let check_columns = |app: &mut App, fluid_in: bool| {
        use defaria_client::{machine_screen::sides::SideButton, ui::Prominent};
        for (id, face, input) in [
            ("fixture:item", Direction::Up, true),
            ("fixture:fluid", Direction::West, fluid_in),
        ] {
            let kind = fixture().network(id).unwrap();
            assert!(has_label(app, &fixture().networks[kind].name));
            let mut buttons = app
                .world_mut()
                .query_filtered::<&SideButton, With<Prominent>>();
            let selected: Vec<_> = buttons
                .iter(app.world())
                .filter_map(|button| button.0)
                .filter(|s| s.kind == kind && s.face == face)
                .map(|s| s.source.is_some())
                .collect();
            assert_eq!(selected, [input]);
        }
    };
    check_columns(&mut app, true);
    app.world_mut()
        .write_message(ToServer(ClientMessage::SetSide {
            pos,
            change: Some(Side {
                kind: fixture().network("fixture:fluid").unwrap(),
                face: Direction::West,
                source: None,
            }),
        }));
    run_more(&mut app, "wait 5");
    check_columns(&mut app, false);
    assert!(has_label(&mut app, "Front (S)"));
    run_more(
        &mut app,
        "fill 64 70 89 64 70 89 combustion_generator[facing=east]\nwait 6",
    );
    check_columns(&mut app, false);
    assert!(has_label(&mut app, "Front (E)"));
    assert!(!has_label(&mut app, "Front (S)"));
    app.world_mut()
        .write_message(ToServer(ClientMessage::SetSide { pos, change: None }));
    run_more(&mut app, "wait 5");
    check_columns(&mut app, true);
    app.world_mut()
        .write_message(ToServer(ClientMessage::SetSide {
            pos,
            change: Some(Side {
                kind: fixture().network("fixture:item").unwrap(),
                face: Direction::Up,
                source: None,
            }),
        }));
    pack(&mut app, false);
    run_more(&mut app, "wait 5");
    assert_eq!(open(&mut app), 0);
    let world = server(&mut app);
    let e = world.resource::<BlockEntities>().get(pos).unwrap();
    assert_eq!(world.get::<Sides>(e), Some(&Sides::default()));

    // Escape and a refresh arriving in the very same frame must leave
    // no replacement screen behind.
    pack(&mut app, true);
    click(&mut app);
    assert_eq!(open(&mut app), 1);
    app.world_mut()
        .write_message(defaria_client::net::FromServer(
            defaria_core::net::ServerMessage::Sides {
                state: fixture()
                    .block_state("fixture:combustion_generator", &[("facing", "south")])
                    .unwrap(),
                settings: Sides::default(),
            },
        ));
    run_more(&mut app, "hold Escape 1\nwait 4");
    assert_eq!(open(&mut app), 0);
    // This press only dismissed the panel. The next one must still pause.
    assert_eq!(count::<PauseMenu>(&mut app), 0);
    run_more(&mut app, "hold Escape 1\nwait 4");
    assert_eq!(count::<PauseMenu>(&mut app), 1);
}

/// The whole game: poles are strung as they're placed, and a wrench takes
/// the cable between two down and strings it again, for a player who has
/// one.
#[test]
fn a_wrench_strings_cables_between_poles() {
    use crate::headless::{run_more, server, server_world, settle};
    use defaria_core::{block_edit::Hit, game_mode::GameMode, net::ClientMessage, use_action::Use};
    let mut app = test_game(Script::parse("").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 60 66 84 74 76 96 air\n\
         fill 64 70 88 64 70 88 power_pole\n\
         fill 70 70 88 70 70 88 power_pole\n\
         camera 64.5 70.5 91 0 0\n\
         hotbar 1 wrench\n\
         hold MouseLeft 1\n\
         wait 20",
    );
    let cables = |app: &App| server_world(app).resource::<Networks>().cables().count();
    let click = |app: &mut App, x: f32| {
        run_more(
            app,
            &format!("camera {x} 70.5 91 0 0\nwait 3\nhold MouseRight 1\nwait 20"),
        );
    };
    assert_eq!(cables(&app), 1, "strung as they were placed");
    // And what the player sees, who's told of them a few times a second.
    let hanging = |app: &mut App| super::menus::count::<defaria_client::cables::Hanging>(app);
    assert_eq!(hanging(&mut app), 1);
    let picked = |app: &App| (app.world().resource::<defaria_client::cables::Strung>()).picked;
    for left in [0, 1] {
        click(&mut app, 64.5);
        assert_eq!(picked(&app), Some(IVec3::new(64, 70, 88)));
        click(&mut app, 70.5);
        assert_eq!(picked(&app), None);
        assert_eq!(cables(&app), left);
        assert_eq!(hanging(&mut app), left);
    }

    // Nor does one a player only says they aim at.
    for x in [64, 70] {
        let away = Transform::from_xyz(64.5, 70.5, 91.0).looking_to(Vec3::Z, Vec3::Y);
        let using = Use {
            eyes: away.into(),
            target: Some(Hit {
                block: IVec3::new(x, 70, 88),
                normal: IVec3::Z,
                shape_box: 0,
                at: Vec3::new(0.5, 0.5, 1.0),
            }),
            sneak: false,
            on_item: false,
        };
        let forged = ClientMessage::Use {
            using,
            tick: 0,
            edit: None,
        };
        (app.world_mut()).write_message(defaria_client::net::ToServer(forged));
        run_more(&mut app, "wait 5");
    }
    assert_eq!(cables(&app), 1);

    // A wrench in the hotbar that a survival player doesn't have.
    let world = server(&mut app);
    for mut mode in world.query::<&mut GameMode>().iter_mut(world) {
        *mode = GameMode::Survival;
    }
    click(&mut app, 64.5);
    click(&mut app, 70.5);
    assert_eq!(cables(&app), 1);
}

/// Shift and a wrench on a pole closes the side it's aimed at, as on a wire,
/// and picks no pole.
#[test]
fn shift_and_a_wrench_closes_a_poles_side() {
    use crate::headless::{run_more, server_world, settle};
    use defaria_server::network::spans::PickedPole;
    let mut app = test_game(Script::parse("").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 48 20 46 58 26 54 air\n\
         fill 52 20 50 52 20 50 power_pole\n\
         fill 53 20 50 53 20 50 wire\n\
         camera 52.9 23 50.5 0 -89.4\n\
         hotbar 1 wrench\n\
         hold MouseLeft 1\n\
         wait 3\n\
         press ShiftLeft\n\
         hold MouseRight 1\n\
         release ShiftLeft\n\
         wait 4",
    );
    let mut east = BlockedFaces::default();
    east.toggle(E);
    assert_eq!(faces(&app, IVec3::new(52, 20, 50)), Some(east));
    let networks = server_world(&app).resource::<Networks>();
    let at = |x| networks.at(IVec3::new(x, 20, 50)).unwrap();
    assert_ne!(at(52), at(53));
    let world = crate::headless::server(&mut app);
    let picked = world.query::<&PickedPole>().single(world).unwrap();
    assert_eq!(picked.0, None);
}

/// The whole game: mining the top of a mast hands its cables down.
#[test]
fn mining_the_top_of_a_mast_lowers_its_cables() {
    use crate::headless::{run_more, server_world, settle};
    let mut app = test_game(Script::parse("").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 50 66 84 74 76 96 air\n\
         fill 56 70 88 56 72 88 power_pole\n\
         fill 64 70 88 64 72 88 power_pole\n\
         camera 56.5 72.5 91 0 0\n\
         hold MouseLeft 1\n\
         wait 5",
    );
    let cables = |app: &App| -> Vec<(IVec3, IVec3)> {
        server_world(app).resource::<Networks>().cables().collect()
    };
    let (near, far) = (IVec3::new(56, 72, 88), IVec3::new(64, 72, 88));
    assert_eq!(cables(&app), [(near, far)]);
    run_more(&mut app, "hold MouseLeft 20\nwait 10");
    let voxels = server_world(&app).resource::<Networks>().state(near);
    assert_eq!(voxels, None, "the top's still there");
    assert!(!cables(&app).is_empty(), "the line's cut");
    assert_eq!(cables(&app), [(near - IVec3::Y, far)]);
}
