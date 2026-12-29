use super::*;
use crate::headless::{
    Script,
    test_app::{camera, light_at, play, run_game, run_more, server},
};
use defaria_core::{
    content::{BlockState, Content},
    hotbar::{ActiveSlot, Hotbar},
    machine::{Slots, Tanks},
    streaming::StreamingStatus,
    world::{Chunk, ChunkCoord, ChunkMap, VoxelBlock, Voxels},
};
use defaria_server::{
    block_entity::BlockEntities,
    command::{
        ServerCommand,
        report::{FluidRegion, fluid_report, network_report},
        scene::{fill_block, fill_state, item_state},
    },
    fluid::FluidStats,
};

/// End to end: `fill` builds a sealed room through the game's own edit
/// path, so it's lit like the player's edits: dark inside, with a lamp's
/// light falling off a level per block. `camera` moves the camera.
#[test]
fn fill_and_camera_set_up_a_scene() {
    let (mut app, exit) = run_game(
        "wait 2\n\
         fill 50 20 50 60 30 60 stone\n\
         fill 51 21 51 59 29 59 air\n\
         fill 55 25 55 55 25 55 red_lamp\n\
         camera 55.5 26.5 52 180 -10\n\
         wait 1\n\
         timing\n",
    );
    assert_eq!(exit, AppExit::Success);
    let red = defaria_core::content::fixture()
        .state(defaria_core::content::block("red_lamp"))
        .light;
    for d in 1..4 {
        let light = light_at(&mut app, IVec3::new(55 - d, 25, 55));
        assert_eq!(light.sky(), 0, "the room is sealed");
        assert_eq!(light.block()[0], red[0] - d as u8);
    }
    assert_eq!(light_at(&mut app, IVec3::new(52, 22, 52)).sky(), 0);
    let (camera, transform) = camera(&mut app);
    assert!(
        transform.translation.distance(Vec3::new(55.5, 26.5, 52.0)) < 1e-4,
        "{transform:?}"
    );
    assert!((camera.yaw - std::f32::consts::PI).abs() < 1e-5);
    assert!((camera.pitch + 10f32.to_radians()).abs() < 1e-5);
    // Yaw 180 faces south (+Z), at the lamp.
    assert!(transform.forward().z > 0.9);
}

/// End to end: `fill` with two halves joined by a `+` puts both in each
/// voxel, on the server and in the client's copy it's sent, and counts
/// each voxel whose halves change, even when its state doesn't.
#[test]
fn fill_puts_two_halves_in_a_voxel() {
    let (mut app, exit) = run_game(
        "wait 2\n\
         fill 50 20 50 51 20 50 slab(stone)[half=bottom]+slab(planks)[half=top]\n\
         fill 50 20 50 50 20 50 slab(stone)[half=bottom]+slab(thatch)[half=top]\n\
         wait 2\n",
    );
    assert_eq!(exit, AppExit::Success);
    let content = defaria_core::content::fixture();
    let half = |id: &str, half: &str| content.block_state(id, &[("half", half)]).unwrap();
    let bottom = half("fixture:slab(fixture:stone)", "bottom");
    let planks = half("fixture:slab(fixture:planks)", "top");
    let thatch = half("fixture:slab(fixture:thatch)", "top");
    let block_at = |world: &mut World, pos: IVec3| {
        use bevy::ecs::system::RunSystemOnce;
        world
            .run_system_once(move |voxels: Voxels| voxels.block(pos))
            .unwrap()
    };
    for on_server in [true, false] {
        let world = if on_server {
            server(&mut app)
        } else {
            app.world_mut()
        };
        assert_eq!(
            block_at(world, IVec3::new(50, 20, 50)),
            Some(VoxelBlock::Halves([bottom, thatch]))
        );
        assert_eq!(
            block_at(world, IVec3::new(51, 20, 50)),
            Some(VoxelBlock::Halves([bottom, planks]))
        );
    }
    assert_eq!(app.world().resource::<ScriptRunner>().filled.0, 3);
    assert!(fill_state(content, "combined[axis=y]").is_err());
}

/// End to end: `random-ticks` speeds random ticks up, so mossy stone
/// spreads over a stone wall within a second; right click on the
/// switched lamp turns it on through its script, without placing.
#[test]
fn scripted_blocks_run_in_the_game() {
    let (mut app, exit) = run_game(
        "wait 2\n\
         fill 50 20 50 54 22 50 stone\n\
         fill 50 20 50 50 20 50 mossy_stone\n\
         fill 52 24 52 52 24 52 switch_lamp\n\
         camera 52.5 26.5 52.5 0 -89\n\
         random-ticks 512\n\
         hold MouseLeft 1\n\
         wait 2\n\
         hold MouseRight 1\n\
         wait 60\n",
    );
    assert_eq!(exit, AppExit::Success);
    let base = defaria_core::content::fixture();
    let mut at = |pos: IVec3| -> BlockState {
        use bevy::ecs::system::RunSystemOnce;
        app.world_mut()
            .run_system_once(move |voxels: Voxels| voxels.get(pos))
            .unwrap()
            .unwrap()
    };
    let mossy = defaria_core::content::block("mossy_stone");
    let wall = (50..=54).flat_map(|x| (20..=22).map(move |y| IVec3::new(x, y, 50)));
    let mossy_count = wall.filter(|&pos| at(pos) == mossy).count();
    assert!(mossy_count > 3, "{mossy_count}");
    let lit = base.block_state("fixture:switch_lamp", &[("lit", "true")]);
    assert_eq!(Some(at(IVec3::new(52, 24, 52))), lit);
    assert!(at(IVec3::new(52, 25, 52)).is_air());
}

/// End to end: pipes `fill` sets in the game join the pipes next to
/// them, whatever sides the fill named, and a wire beside them doesn't.
#[test]
fn filled_pipes_join_each_other() {
    let (mut app, exit) = run_game(
        "wait 2\n\
         fill 50 20 50 52 20 50 pipe[up=true]\n\
         fill 51 21 50 51 21 50 pipe\n\
         fill 53 20 50 53 20 50 wire\n\
         wait 1\n",
    );
    assert_eq!(exit, AppExit::Success);
    let content = defaria_core::content::fixture();
    use defaria_core::content::Direction::{self, *};
    let world = app.world_mut();
    let joined = |world: &mut World, pos: IVec3| {
        let (coord, local) = ChunkCoord::split(pos);
        let entity = world.resource::<ChunkMap>().get(coord).unwrap();
        let state = world
            .get::<defaria_core::world::Chunk>(entity)
            .unwrap()
            .at(local);
        Direction::ALL
            .into_iter()
            .filter(|&side| content.joined(state, side))
            .collect::<Vec<_>>()
    };
    assert_eq!(joined(world, IVec3::new(50, 20, 50)), [East]);
    assert_eq!(joined(world, IVec3::new(51, 20, 50)), [Up, East, West]);
    assert_eq!(joined(world, IVec3::new(52, 20, 50)), [West]);
    assert_eq!(joined(world, IVec3::new(51, 21, 50)), [Down]);
    assert_eq!(joined(world, IVec3::new(53, 20, 50)), []);
}

/// `timing` counts the voxels `fill` set since the last one, and
/// starts over.
#[test]
fn timing_counts_filled_voxels() {
    // Eight voxels of sky above the start set to stone, then the same again (changing
    // nothing), then a box in unloaded chunks far below.
    let (app, exit) = run_game(
        "fill 64 70 80 65 71 81 stone\n\
         wait 1\n\
         fill 64 70 80 65 71 81 stone\n\
         fill 0 -100000 0 1 -99999 1 stone\n\
         wait 1\n",
    );
    assert_eq!(exit, AppExit::Success);
    assert_eq!(app.world().resource::<ScriptRunner>().filled.0, 8);
    let (app, exit) = run_game("fill 0 100 0 1 101 1 air\nwait 1\ntiming\nwait 1\n");
    assert_eq!(exit, AppExit::Success);
    assert_eq!(app.world().resource::<ScriptRunner>().filled.0, 0);
}

#[test]
fn fill_names_a_block_and_some_of_its_properties() {
    let content = defaria_core::content::fixture();
    let log = content.block("fixture:log").unwrap();
    assert_eq!(fill_state(content, "log"), Ok(log.default_state()));
    assert_eq!(
        fill_state(content, "fixture:log[wood=fixture:birch,axis=x]"),
        Ok(log
            .state(&[("axis", "x"), ("wood", "fixture:birch")])
            .unwrap())
    );
    for bad in ["log[axis=w]", "log[axis]", "log[axis=x", "nonsense"] {
        assert!(fill_state(content, bad).is_err(), "{bad}");
    }
    // A block a shape made, its mods left out.
    assert_eq!(
        fill_state(content, "stairs(planks)[facing=east]"),
        Ok(content
            .block_state("fixture:stairs(fixture:planks)", &[("facing", "east")])
            .unwrap())
    );
    // Two halves, joined by a `+`; two that don't fit are an error.
    let both = fill_block(content, "slab(stone)[half=bottom]+slab(planks)[half=top]").unwrap();
    assert_eq!(
        both,
        VoxelBlock::Halves([
            content
                .block_state("fixture:slab(fixture:stone)", &[("half", "bottom")])
                .unwrap(),
            content
                .block_state("fixture:slab(fixture:planks)", &[("half", "top")])
                .unwrap(),
        ])
    );
    assert!(
        fill_block(
            content,
            "slab(stone)[half=bottom]+slab(planks)[half=bottom]"
        )
        .is_err()
    );
    assert!(fill_state(content, "slab(stone)[half=bottom]+slab(planks)[half=top]").is_err());
}

/// A block or item with no mod is the first mod's, in load order, that has
/// one so named, and a material with no mod is the block's own mod's.
#[test]
fn names_with_no_mod_are_the_first_mod_with_one() {
    let content = defaria_core::testing::test_content(&[(
        "blocks/stone.json5",
        r#"{ model: "fixture:cube", textures: { all: "fixture:glass" } }"#,
    )]);
    // `fixture` loads first, so its stone wins over `test`'s.
    let stone = fill_state(&content, "stone").unwrap();
    assert_eq!(
        content.blocks[content.state(stone).block].id,
        "fixture:stone"
    );
    let theirs = fill_state(&content, "test:stone").unwrap();
    assert_eq!(content.blocks[content.state(theirs).block].id, "test:stone");
    // `lamp` is only the fixture's.
    assert_eq!(
        item_state(&content, "lamp"),
        Ok(content.default_item("fixture:lamp").unwrap())
    );
    let birch = [("wood", "fixture:birch")];
    assert_eq!(
        fill_state(&content, "log[wood=birch]"),
        Ok(content.block_state("fixture:log", &birch).unwrap())
    );
    assert_eq!(
        item_state(&content, "log[wood=birch]"),
        content
            .item("fixture:log")
            .unwrap()
            .state(&birch)
            .ok_or(String::new())
    );
    assert!(fill_state(&content, "nothing").is_err());
}

/// Every scenario in `scenarios/` parses, and every block it fills
/// with (and item it holds) exists in the content it plays (the base
/// game's, or the folder its `mods` line names), so a renamed block fails
/// `cargo test` and not just the scenario run in CI.
#[test]
fn every_scenario_parses_and_fills_with_real_blocks() {
    let mut loaded = std::collections::HashMap::new();
    let mut scenarios = 0;
    for entry in std::fs::read_dir("scenarios").unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "txt") {
            continue;
        }
        scenarios += 1;
        let text = std::fs::read_to_string(&path).unwrap();
        let script = Script::parse(&text).unwrap_or_else(|e| panic!("{path:?}: {e}"));
        let folder = script.mods.clone();
        let folder = folder.unwrap_or_else(|| defaria_core::content::MODS_DIR.into());
        let content = loaded.entry(folder.clone()).or_insert_with(|| {
            let content = defaria_core::content::Content::load(&folder);
            assert!(content.errors.is_empty(), "{folder}: {:#?}", content.errors);
            content
        });
        let content = &*content;
        if let Some(planet) = &script.planet {
            assert!(
                content.planets.iter().any(|p| &p.id == planet),
                "{path:?}: no planet `{planet}` in {folder}"
            );
        }
        for command in script.commands {
            let Command::Server { command, .. } = command else {
                continue;
            };
            let check = |result: Result<_, String>| {
                result.unwrap_or_else(|e| panic!("{path:?}: {e}"));
            };
            match command {
                ServerCommand::Fill { block, .. } if block != defaria_core::content::AIR => {
                    check(fill_block(content, &block).map(drop))
                }
                ServerCommand::Pour { fluid, .. } => check(fill_state(content, &fluid).map(drop)),
                ServerCommand::Hotbar { item, .. } if item != "none" => {
                    check(item_state(content, &item).map(drop))
                }
                ServerCommand::Give { item, fluid, .. } => {
                    check(item_state(content, &item).map(drop));
                    if let Some((fluid, _)) = fluid {
                        check(fill_state(content, &fluid).map(drop));
                    }
                }
                _ => {}
            }
        }
    }
    assert!(scenarios > 0, "no scenarios found");
}

/// `hotbar` puts an item in a slot and makes it the one in hand,
/// with the properties it's given, or empties it.
#[test]
fn hotbar_puts_an_item_in_hand() {
    assert_eq!(
        Script::parse("hotbar 3 wrench[head=fixture:copper]")
            .unwrap()
            .commands,
        [Command::Server {
            line: "hotbar 3 wrench[head=fixture:copper]".into(),
            command: ServerCommand::Hotbar {
                slot: 2,
                item: "wrench[head=fixture:copper]".into()
            }
        }]
    );
    let (mut app, exit) = run_game("wait 2\nhotbar 3 wrench[head=fixture:copper]\nwait 1\n");
    assert!(!exit.is_error());
    let content = app.world().resource::<Content>();
    let copper = content
        .item("fixture:wrench")
        .unwrap()
        .state(&[("head", "fixture:copper")])
        .unwrap();
    let (hotbar, active) = app
        .world_mut()
        .query_filtered::<(&Hotbar, &ActiveSlot), With<LocalPlayer>>()
        .single(app.world())
        .unwrap();
    assert_eq!(*active, ActiveSlot(2));
    assert_eq!(hotbar.item(*active), Some(copper));

    // `none` empties the hand.
    let (mut app, exit) = run_game("wait 2\nhotbar 4 none\nwait 1\n");
    assert!(!exit.is_error());
    let (hotbar, active) = app
        .world_mut()
        .query_filtered::<(&Hotbar, &ActiveSlot), With<LocalPlayer>>()
        .single(app.world())
        .unwrap();
    assert_eq!((*active, hotbar.item(*active)), (ActiveSlot(3), None));

    let (_, exit) = run_game("wait 2\nhotbar 1 nonsense\nwait 1\n");
    assert!(exit.is_error());
}

#[test]
fn filling_with_an_unknown_block_fails_the_run() {
    let (_, exit) = run_game("wait 2\nfill 1 1 1 2 2 2 nonsense\nwait 1\n");
    assert!(exit.is_error());
}

/// The amount of fluid in the voxel at `pos`.
fn fluid_at(app: &App, pos: IVec3) -> u16 {
    let (coord, local) = ChunkCoord::split(pos);
    let entity = app.world().resource::<ChunkMap>().get(coord).unwrap();
    let chunk = app.world().get::<Chunk>(entity).unwrap();
    chunk.fluid_amount_at(local)
}

/// `pour` puts fluid in a voxel through the game's own edit path, and
/// it flows from there: a block of water poured in a sealed trench
/// spreads along it, all of it still there.
#[test]
fn poured_water_spreads_and_keeps_all_of_itself() {
    let (app, exit) = run_game(
        "wait 2\n\
         fill 50 20 50 60 22 52 stone\n\
         fill 51 21 51 59 22 51 air\n\
         pour 55 21 51 water 1\n\
         wait 120\n\
         fluids\n",
    );
    assert_eq!(exit, AppExit::Success);
    let row: Vec<u16> = (51..=59)
        .map(|x| fluid_at(&app, IVec3::new(x, 21, 51)))
        .collect();
    assert_eq!(row.iter().map(|&a| a as u32).sum::<u32>(), 1000, "{row:?}");
    assert!(row.iter().filter(|&&a| a > 0).count() >= 7, "{row:?}");
}

/// The `network` report: pipes `fill` puts down form one network, a
/// wire beside them another, and a voxel with no conduit has none.
#[test]
fn the_network_report_describes_the_conduits_network() {
    let (app, exit) = run_game(
        "wait 2\n\
         fill 50 20 50 54 20 50 pipe\n\
         fill 52 21 50 52 22 50 pipe\n\
         fill 50 20 51 53 20 51 wire\n\
         wait 1\n\
         network 52 22 50\n",
    );
    assert_eq!(exit, AppExit::Success);
    let world = crate::headless::server_world(&app);
    let pipes = network_report(world, IVec3::new(50, 20, 50));
    assert!(pipes.starts_with("network at 50 20 50: #"), "{pipes}");
    assert!(
        pipes.contains(" fixture:fluid (Fluid), 7 conduits, 1 chunk, capacity 3.5, running"),
        "{pipes}"
    );
    let wires = network_report(world, IVec3::new(53, 20, 51));
    assert!(
        wires.contains(" fixture:electric (Energy), 4 conduits"),
        "{wires}"
    );
    assert_eq!(
        network_report(world, IVec3::new(50, 21, 50)),
        "network at 50 21 50: none, the voxel holds air"
    );
    assert_eq!(
        network_report(world, IVec3::new(9000, 21, 50)),
        "network at 9000 21 50: none, its chunk isn't loaded"
    );
}

/// On an energy network, `network` adds what it stored, produced and
/// consumed: a generator lighting a lamp over a wire.
#[test]
fn the_network_report_says_what_energy_moved() {
    let (app, exit) = run_game(
        "wait 2\n\
         fill 49 20 50 49 20 50 creative_generator\n\
         fill 50 20 50 53 20 50 wire\n\
         fill 52 21 50 52 21 50 powered_lamp\n\
         wait 90\n",
    );
    assert_eq!(exit, AppExit::Success);
    let line = network_report(crate::headless::server_world(&app), IVec3::new(51, 20, 50));
    assert!(
        line.ends_with(
            "; energy: stored 0 of 0 J, produced 20 J and consumed 20 J in the last second, throughput 1000 W"
        ),
        "{line}"
    );
}

/// The slots of the machine at `pos`.
fn machine_slots(app: &App, pos: IVec3) -> Slots {
    let entity = crate::headless::server_world(app)
        .resource::<BlockEntities>()
        .get(pos)
        .unwrap();
    crate::headless::server_world(app)
        .get::<Slots>(entity)
        .unwrap()
        .clone()
}

/// `put` fills a machine's slots and tanks as a tube or pipe would: a
/// powered furnace given an ore smelts it, and a generator's tank takes
/// lava.
#[test]
fn put_fills_machines_and_a_powered_furnace_smelts() {
    let (app, exit) = run_game(
        "wait 2\n\
         fill 50 20 50 50 20 50 creative_generator\n\
         fill 50 20 51 50 20 51 wire\n\
         fill 50 20 52 50 20 52 electric_furnace[facing=south]\n\
         fill 52 20 52 52 20 52 combustion_generator\n\
         wait 1\n\
         put 50 20 52 input 1 stone[rock=fixture:granite,ore=fixture:gold]\n\
         put 52 20 52 fuel 0.5 lava\n\
         wait 360\n",
    );
    assert_eq!(exit, AppExit::Success);
    let content = app.world().resource::<Content>();
    let gold = content
        .item("fixture:ingot")
        .unwrap()
        .state(&[("metal", "fixture:gold")])
        .unwrap();
    let output = machine_slots(&app, IVec3::new(50, 20, 52));
    assert_eq!(
        output.group("output").unwrap().slots[0],
        Some(defaria_core::inventory::ItemStack::new(gold, 1))
    );
    let entity = crate::headless::server_world(&app)
        .resource::<BlockEntities>()
        .get(IVec3::new(52, 20, 52))
        .unwrap();
    // Its first tenth is burning.
    assert_eq!(
        crate::headless::server_world(&app)
            .get::<Tanks>(entity)
            .unwrap()
            .0[0]
            .amount,
        400
    );
}

/// `put` fails the run where there's no machine, no such slot group or
/// tank, or not room for it all.
#[test]
fn putting_what_doesnt_fit_fails_the_run() {
    for line in [
        "put 50 20 50 input 1 stone",
        "fill 50 20 50 50 20 50 electric_furnace\nput 50 20 50 fuel 1 stone",
        "fill 50 20 50 50 20 50 electric_furnace\nput 50 20 50 input 65 stone",
        "fill 50 20 50 50 20 50 electric_furnace\nput 50 20 50 input 1 nothing",
        "fill 50 20 50 50 20 50 combustion_generator\nput 50 20 50 fuel 5 lava",
        "fill 50 20 50 50 20 50 combustion_generator\nput 50 20 50 fuel 1 water",
    ] {
        let (_, exit) = run_game(&format!(
            "wait 2\nfill 50 20 50 50 20 50 air\n{line}\nwait 1\n"
        ));
        assert!(exit.is_error(), "{line}");
    }
}

/// `fill` and `pour` work on a voxel's fluid beside its block: `air`
/// clears both, a fluid fills the room a block leaves (a slab's half)
/// or takes the place of one that leaves none, and `pour` holds no more
/// than the room. Deep underground, each in its own pocket in the
/// stone, so nothing flows.
#[test]
fn fill_and_pour_keep_fluid_to_a_blocks_room() {
    let (app, exit) = run_game(
        "camera 5000.5 -1000.5 5000.5 0 0\n\
         settle\n\
         fill 5000 -1003 5000 5000 -1003 5000 water\n\
         fill 5002 -1003 5000 5002 -1003 5000 water\n\
         fill 5002 -1003 5000 5002 -1003 5000 air\n\
         fill 5004 -1003 5000 5004 -1003 5000 slab(stone)\n\
         fill 5004 -1003 5000 5004 -1003 5000 water\n\
         fill 5006 -1003 5000 5006 -1003 5000 slab(stone)\n\
         pour 5006 -1003 5000 water 1\n\
         pour 5008 -1003 5000 lava 0.25\n\
         pour 5010 -1003 5000 water 0.375\n\
         fill 5010 -1003 5000 5010 -1003 5000 gravestone\n\
         fill 5012 -1003 5000 5012 -1003 5000 gravestone\n\
         fill 5014 -1003 5000 5014 -1003 5000 gravestone\n\
         fill 5014 -1003 5000 5014 -1003 5000 water\n\
         wait 1\n",
    );
    assert_eq!(exit, AppExit::Success);
    let at = |x: i32| IVec3::new(x, -1003, 5000);
    let block = |x: i32| {
        let (coord, local) = ChunkCoord::split(at(x));
        let entity = app.world().resource::<ChunkMap>().get(coord).unwrap();
        app.world().get::<Chunk>(entity).unwrap().at(local)
    };
    assert_eq!(
        (block(5000), fluid_at(&app, at(5000))),
        (BlockState::AIR, 1000)
    );
    assert_eq!(
        (block(5002), fluid_at(&app, at(5002))),
        (BlockState::AIR, 0)
    );
    let slab = defaria_core::content::block("slab(stone)");
    assert_eq!((block(5004), fluid_at(&app, at(5004))), (slab, 500));
    assert_eq!((block(5006), fluid_at(&app, at(5006))), (slab, 500));
    assert_eq!(
        (block(5008), fluid_at(&app, at(5008))),
        (BlockState::AIR, 250)
    );
    let grave = defaria_core::content::block("gravestone");
    assert_eq!((block(5010), fluid_at(&app, at(5010))), (grave, 375));
    assert_eq!((block(5012), fluid_at(&app, at(5012))), (grave, 0));
    assert_eq!((block(5014), fluid_at(&app, at(5014))), (grave, 1000));
}

/// The `fluids` report counts each fluid in the camera's window: deep
/// underground, where there's no other water, just what was poured.
#[test]
fn the_fluids_report_counts_what_was_poured() {
    let (mut app, exit) = run_game(
        "camera 5000.5 -1000.5 5000.5 0 0\n\
         settle\n\
         fill 4990 -1001 4990 5010 -1000 5010 air\n\
         pour 5000 -1000 5000 water 0.75\n\
         wait 1\n",
    );
    assert_eq!(exit, AppExit::Success);
    let report = fluid_report(crate::headless::server(&mut app), FluidRegion::Window(None));
    // At radius 4: 49 chunks a layer, 9 layers (the box; the land is beyond).
    assert!(
        report.starts_with("fluids in the camera's window (441 chunks, 0 not loaded): "),
        "{report}"
    );
    assert!(report.ends_with(" active, fixture:water 750"), "{report}");
}

/// A box counts only the voxels in it, and says how many of its chunks
/// weren't loaded.
#[test]
fn the_fluids_report_counts_a_box() {
    let (mut app, exit) = run_game(
        "camera 5000.5 -1000.5 5000.5 0 0\n\
         settle\n\
         fill 4990 -1001 4990 5010 -1000 5010 air\n\
         pour 5000 -1000 5000 water 0.75\n\
         pour 5005 -1000 5000 water 0.5\n\
         wait 1\n",
    );
    assert_eq!(exit, AppExit::Success);
    let mut count = |min: IVec3, max: IVec3| {
        fluid_report(
            crate::headless::server(&mut app),
            FluidRegion::Box { min, max },
        )
    };
    let both = count(IVec3::new(4995, -1001, 4995), IVec3::new(5010, -1000, 5005));
    assert!(
        both.starts_with(
            "fluids in box 4995 -1001 4995 to 5010 -1000 5005 (2 chunks, 0 not loaded): "
        ),
        "{both}"
    );
    assert!(both.ends_with(" active, fixture:water 1250"), "{both}");
    // One of them; the other is a voxel outside, in the same chunk.
    let one = count(IVec3::new(4995, -1001, 4995), IVec3::new(5004, -1000, 5005));
    assert!(one.ends_with(" active, fixture:water 750"), "{one}");
    // Reaching from there into chunks too far off to be loaded.
    let far = count(
        IVec3::new(4992, -1000, 5000),
        IVec3::new(4992 + 16 * 10 - 1, -1000, 5000),
    );
    assert!(far.contains("(10 chunks, 5 not loaded)"), "{far}");
    assert!(far.ends_with(" active, fixture:water 1250"), "{far}");
}

/// Counting the camera's window gives the same answer before and after
/// a trip, though the chunks loaded differ: right after the first jump
/// the margin around the starting position, with some of the sea in it,
/// is still loaded, and after coming back only the window is. The
/// window holds only a block of water poured in a sealed box in the sky.
#[test]
fn the_fluids_window_compares_across_a_trip() {
    // Its first script run by `run_more`, so its end doesn't exit the
    // game: the test goes on in the world.
    let script = "camera 30 210 45 0 -30\n\
                  settle\n\
                  fill 28 196 43 32 198 47 stone\n\
                  fill 29 197 44 31 197 46 air\n\
                  pour 30 197 45 water 1\n\
                  wait 5\n";
    let mut app = crate::headless::test_game(Script::parse(script).unwrap());
    run_more(&mut app, "");
    // Sea in chunks outside the window, below it, kept by the margin.
    let sea = FluidRegion::Box {
        min: IVec3::new(0, -32, 112),
        max: IVec3::new(47, 15, 127),
    };
    let margin = fluid_report(crate::headless::server(&mut app), sea);
    assert!(margin.contains("fixture:water"), "{margin}");
    let before = fluid_report(crate::headless::server(&mut app), FluidRegion::Window(None));
    let loaded_before = app.world().resource::<StreamingStatus>().loaded_chunks;
    run_more(
        &mut app,
        "camera 3000 210 29 0 -30\n\
         settle\n\
         wait 60\n\
         camera 30 210 45 0 -30\n\
         settle\n\
         wait 5\n",
    );
    let after = fluid_report(crate::headless::server(&mut app), FluidRegion::Window(None));
    let loaded_after = app.world().resource::<StreamingStatus>().loaded_chunks;
    assert!(
        loaded_before > loaded_after,
        "the start's margin was loaded: {loaded_before} then {loaded_after}"
    );
    for report in [&before, &after] {
        assert!(report.contains("(441 chunks, 0 not loaded)"), "{report}");
        assert!(report.ends_with(" active, fixture:water 1000"), "{report}");
    }
}

/// The `fluids` report says what reactions used up, and only that when
/// nothing was displaced: water poured beside a pocket of lava turns it
/// to stone, and the water left and what reacted add up to the two blocks
/// there were.
#[test]
fn the_fluids_report_counts_what_reacted() {
    let (mut app, exit) = run_game(
        "camera 5000.5 -1000.5 5000.5 0 0\n\
         settle\n\
         fill 4996 -1004 4996 5004 -999 5004 stone\n\
         fill 4999 -1001 5000 5001 -1001 5000 air\n\
         fill 5000 -1002 5000 5000 -1002 5000 lava\n\
         pour 4999 -1001 5000 water 1\n\
         wait 120\n",
    );
    assert_eq!(exit, AppExit::Success);
    let report = fluid_report(crate::headless::server(&mut app), FluidRegion::Window(None));
    let (fluids, lost) = report.split_once("; lost: reacted ").expect(&report);
    let reacted: u64 = lost.parse().expect(&report);
    let water: u64 = fluids
        .rsplit_once("fixture:water ")
        .and_then(|(_, n)| n.parse().ok())
        .expect(&report);
    assert!(!fluids.contains("fixture:lava"), "{report}");
    assert_eq!(water + reacted, 2000, "{report}");
}

/// A film of water on a platform high in the open air evaporates, and
/// the `fluids` report counts it: what's left and what evaporated add up
/// to what was poured. `evaporation` speeds it up: at the game's rate it
/// would take about 8 seconds, four visits.
#[test]
fn the_fluids_report_counts_what_evaporated() {
    let (mut app, exit) = run_game(
        "camera 5000.5 302.5 5000.5 0 -89\n\
         settle\n\
         evaporation 10\n\
         fill 4995 299 4995 5005 299 5005 stone\n\
         pour 5000 300 5000 water 0.002\n\
         wait 180\n",
    );
    assert_eq!(exit, AppExit::Success);
    let report = fluid_report(crate::headless::server(&mut app), FluidRegion::Window(None));
    assert!(report.ends_with("; lost: evaporated 2"), "{report}");
    assert!(!report.contains("fixture:water"), "all gone: {report}");
}

/// The `fluids` report counts what's in machines' tanks too, and says
/// where it is: a pump has drawn the poured water into a tank. The
/// `network` report gives the pump and tank's roles.
#[test]
fn the_fluids_report_counts_tanks_and_pipes() {
    let (mut app, exit) = run_game(
        "camera 5000.5 -1000.5 5000.5 0 0\n\
         settle\n\
         fill 4996 -1002 4998 5004 -999 5002 stone\n\
         fill 4999 -1001 5000 5003 -1001 5000 air\n\
         pour 5002 -1001 5000 water 1\n\
         fill 4999 -1001 5000 4999 -1001 5000 pump[facing=east]\n\
         fill 4998 -1001 5000 4998 -1001 5000 pipe\n\
         fill 4998 -1000 5000 4998 -1000 5000 tank\n\
         wait 180\n",
    );
    assert_eq!(exit, AppExit::Success);
    let report = fluid_report(crate::headless::server(&mut app), FluidRegion::Window(None));
    assert!(
        report.ends_with(" active, fixture:water 1000 (world 0, pipes 0, machines 1000)"),
        "{report}"
    );
    // A box beside them leaves the tank and the pipes' network out.
    let beside = FluidRegion::Box {
        min: IVec3::new(4990, -1002, 4990),
        max: IVec3::new(4995, -999, 4995),
    };
    let report = fluid_report(crate::headless::server(&mut app), beside);
    assert!(report.ends_with(" active"), "{report}");
    let network = network_report(
        crate::headless::server_world(&app),
        IVec3::new(4998, -1001, 5000),
    );
    assert!(
        network.contains("4999 -1001 5000 west (output)")
            && network.contains("4998 -1000 5000 down (store)"),
        "{network}"
    );
}

/// Pouring something that isn't a fluid, or no amount, fails the run.
#[test]
fn pouring_a_solid_or_nothing_fails_the_run() {
    let (_, exit) = run_game("wait 2\npour 1 1 1 stone 1\nwait 1\n");
    assert!(exit.is_error());
    let (_, exit) = run_game("wait 2\npour 1 1 1 water 0\nwait 1\n");
    assert!(exit.is_error());
}

/// Placing a block into water pushes the water in that voxel aside,
/// up into the trench's air here, and wakes the water around it: water
/// held back by a wall flows on once the wall is gone. None is lost.
#[test]
fn blocks_push_fluid_aside_and_edits_wake_it() {
    let (app, exit) = run_game(
        "wait 2\n\
         fill 50 20 50 60 22 52 stone\n\
         fill 51 21 51 59 22 51 air\n\
         fill 55 21 51 55 21 51 stone\n\
         fill 51 21 51 52 21 51 water\n\
         wait 120\n\
         fill 51 21 51 51 21 51 stone\n\
         fill 55 21 51 55 21 51 air\n\
         wait 240\n",
    );
    assert_eq!(exit, AppExit::Success);
    let row: Vec<u16> = (51..=59)
        .map(|x| fluid_at(&app, IVec3::new(x, 21, 51)))
        .collect();
    assert_eq!(row[0], 0, "the stone took the water's place");
    // What the stone took went aside, and it's all there.
    let stats = crate::headless::server_world(&app).resource::<FluidStats>();
    assert!(stats.pushed_aside > 0 && stats.deleted == 0, "{stats:?}");
    let above: u64 = (51..=59)
        .map(|x| fluid_at(&app, IVec3::new(x, 22, 51)) as u64)
        .sum();
    let total = row.iter().map(|&a| a as u64).sum::<u64>() + above;
    assert_eq!(total, 2000, "{row:?}");
    assert!(row[8] > 0, "flowed past where the wall was: {row:?}");
}

/// `camera` puts the eyes where it says (to within f32 rounding), level, even straight
/// after sneaking along the ground (lower eyes, a swaying view).
#[test]
fn camera_resets_sneaking_eyes_and_the_sway() {
    use defaria_client::view_bob::ViewBob;

    let mut app = play(
        "fill 56 50 84 72 50 100 stone\n\
         camera 64.5 52.7 92.5 0 0\n\
         press ShiftLeft  # down onto the stone, then sneak north\n\
         wait 40\n\
         press KeyW\n\
         wait 40\n\
         camera 64.5 70 92.5 0 0\n\
         release ShiftLeft\n\
         release KeyW\n\
         wait 1\n",
    );
    let (_, eyes) = camera(&mut app);
    assert!((eyes.translation.y - 70.0).abs() < 1e-4, "{eyes:?}");
    let world = app.world_mut();
    let bob = *world.query::<&ViewBob>().single(world).unwrap();
    assert_eq!(bob.amount, 0.0, "{bob:?}");
}

/// Each `camera` turns the view, not only the first: after each, the
/// drawn eye view faces its way, and the server's player looks it.
#[test]
fn each_camera_turns_the_view() {
    use defaria_core::player::{Look, Player};
    let mut app = crate::headless::test_game(Script::parse("wait 2").unwrap());
    crate::headless::settle(&mut app);
    for (yaw, pitch) in [
        (0.0f32, 80.0f32),
        (180.0, -30.0),
        (90.0, 0.0),
        (270.0, 35.0),
    ] {
        run_more(
            &mut app,
            &format!("camera 64 50 92 {yaw} {pitch}\nwait 20\n"),
        );
        let look = Look {
            yaw: yaw.to_radians(),
            pitch: pitch.to_radians(),
        };
        let want = look.yaw_rotation() * look.pitch_rotation() * Vec3::NEG_Z;
        let drawn = {
            let world = app.world_mut();
            let mut views = world.query_filtered::<&GlobalTransform, With<Camera>>();
            views.single(world).unwrap().forward()
        };
        assert!(
            drawn.dot(want) > 0.9999,
            "camera {yaw} {pitch}: drawn facing {drawn}, not {want}"
        );
        let world = server(&mut app);
        let mut looks = world.query_filtered::<&Look, With<Player>>();
        let server_look = *looks.single(world).unwrap();
        assert!(
            (server_look.yaw - look.yaw).abs() < 1e-5
                && (server_look.pitch - look.pitch).abs() < 1e-5,
            "camera {yaw} {pitch}: the server's player looks {server_look:?}"
        );
    }
}
