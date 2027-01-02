//! Remembered conduits: the file, and networks running between two
//! chunk loaders' patches through chunks nobody has loaded, over a
//! restart too.

use std::time::Duration;

use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};

use super::*;
use crate::{
    block_entity::{BlockEntities, BlockEntityPlugin},
    connections::ConnectionsPlugin,
    fluid::FluidPlugin,
    fluid_network::{FluidNetworkPlugin, held_in_pipes},
    loader_block::LoaderBlockPlugin,
    machine::MachinePlugin,
    network::{NetworkClock, NetworkCorePlugin, energy::EnergyPlugin},
    streaming::finish_loads,
    testing::{HOME, move_loader, world_app},
};
use defaria_core::{
    content::{block, fixture},
    machine::MachineActive,
    streaming::SETTLE_TIMEOUT_FRAMES,
    testing::{temp_folder, test_content},
    world::Voxels,
};

#[test]
fn the_file_is_written_and_read_back() {
    let folder = temp_folder("conduits-file");
    let content = fixture();
    let names = StateNames::new(content);
    assert_eq!(read(&folder, content, &names), Ok(SavedConduits::default()));
    let saved = SavedConduits {
        conduits: vec![
            (IVec3::new(-3, 40, 7), block("wire")),
            (IVec3::new(0, -100, 1_000_000), block("pipe")),
            (IVec3::new(1, 2, 3), block("wire")),
        ],
        joined: vec![IVec3::new(4, -1, 0)],
        fluid: vec![(
            IVec3::new(0, -100, 1_000_000),
            [("fixture:water", 1234), ("gone:slime", 56)]
                .map(|(fluid, amount)| FluidAmount {
                    fluid: fluid.into(),
                    amount,
                })
                .into(),
        )],
        gone: vec![(IVec3::new(2, 2, 3), "gone:pipe[metal=gone:tin]".into())],
        spans: vec![(IVec3::new(-3, 40, 7), IVec3::new(1, 2, 3))],
    };
    write(&WorldFiles::at_once(), &folder, &saved, &names);
    let mut back = read(&folder, content, &names).unwrap();
    back.conduits.sort_by_key(|(pos, _)| pos.to_array());
    let mut want = saved.clone();
    want.conduits.sort_by_key(|(pos, _)| pos.to_array());
    assert_eq!(back, want);
    for bad in [
        "{ format: 3, states: [], conduits: [] }",
        "{ format: 2, states: [], conduits: [1, 2, 3] }",
        "{ format: 2, states: [], conduits: [1, 2, 3, 0] }",
        "{ format: 2, states: [], conduits: [], spans: [1, 2, 3, 4, 5] }",
        "{ format: 2, states: [\"fixture:wire\"], conduits: [1, 2, 3, 0], joined: [1] }",
        "not json",
    ] {
        std::fs::write(folder.join(CONDUITS_FILE), bad).unwrap();
        assert!(read(&folder, content, &names).is_err(), "{bad}");
    }
    // A state that isn't a conduit any more is left out.
    std::fs::write(
        folder.join(CONDUITS_FILE),
        "{ format: 2, states: [\"fixture:stone\"], conduits: [1, 2, 3, 0] }",
    )
    .unwrap();
    assert_eq!(read(&folder, content, &names), Ok(SavedConduits::default()));
}

/// The west loader block, in the player's world at [`HOME`].
const WEST: IVec3 = IVec3::new(8, 40, 8);
/// The east one, 8 chunks east: the five chunks between the two patches
/// (each a chunk around its loader) are loaded by nothing.
const EAST: IVec3 = IVec3::new(8 + 16 * 8, 40, 8);
/// The line's z, beside the loaders.
const Z: i32 = 10;
/// Far away north, where the player goes so nothing of theirs reaches
/// either patch.
const FAR: Vec3 = Vec3::new(8.0, 40.0, -16.0 * 100.0);

fn app(folder: Option<&Path>, home: Vec3) -> App {
    app_with(fixture().clone(), folder, home)
}

fn app_with(content: Content, folder: Option<&Path>, home: Vec3) -> App {
    let mut app = world_app(content)
        .plugins((
            BlockEntityPlugin,
            ConnectionsPlugin,
            NetworkCorePlugin,
            MachinePlugin,
            EnergyPlugin,
            FluidPlugin,
            FluidNetworkPlugin,
            LoaderBlockPlugin,
        ))
        .resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            50,
        )))
        .folder(folder)
        .home(home)
        .build();
    app.update();
    app
}

fn set(app: &mut App, voxels: &[(IVec3, BlockState)]) {
    let voxels = voxels.to_vec();
    app.world_mut()
        .run_system_once(move |mut world: Voxels| {
            for &(pos, state) in &voxels {
                assert!(world.set(pos, state), "{pos} isn't loaded");
            }
        })
        .unwrap();
    app.update();
    app.update();
}

/// Sets `voxels`, walking the player along so each is loaded when it's
/// set.
fn build(app: &mut App, voxels: &[(IVec3, BlockState)]) {
    for chunk in voxels.chunk_by(|a, b| a.0.x.div_euclid(32) == b.0.x.div_euclid(32)) {
        let at = chunk[0].0;
        move_loader(app, Vec3::new(at.x as f32, 40.0, at.z as f32));
        set(app, chunk);
    }
}

fn loaded(app: &App, pos: IVec3) -> bool {
    let map = app.world().resource::<ChunkMap>();
    map.get(ChunkCoord::split(pos).0).is_some()
}

fn until(app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    for _ in 0..SETTLE_TIMEOUT_FRAMES {
        if done(app) {
            return;
        }
        finish_loads(app.world_mut());
        app.update();
    }
    panic!("never {what}");
}

fn ticks(app: &mut App, n: u64) {
    let until = app.world().resource::<NetworkClock>().ticks + n;
    while app.world().resource::<NetworkClock>().ticks < until {
        app.update();
    }
    app.update();
}

fn lit(app: &App, pos: IVec3) -> bool {
    let entity = app.world().resource::<BlockEntities>().get(pos).unwrap();
    app.world().get::<MachineActive>(entity).unwrap().0
}

/// The two loaders, a generator by the west one and a lamp by the east
/// one, and a wire between them: the lamp's voxel.
fn build_line(app: &mut App, conduit: BlockState) -> (IVec3, IVec3) {
    let start = IVec3::new(WEST.x - 3, 40, Z);
    let end = IVec3::new(EAST.x + 3, 40, Z);
    let mut voxels = vec![(WEST, block("chunk_loader"))];
    voxels.push((start - IVec3::X, block("creative_generator")));
    for x in start.x..=end.x {
        voxels.push((IVec3::new(x, 40, Z), conduit));
    }
    voxels.push((EAST, block("chunk_loader")));
    let lamp = end + IVec3::Y;
    voxels.push((lamp, block("powered_lamp")));
    voxels.sort_by_key(|(pos, _)| pos.x);
    build(app, &voxels);
    (start, lamp)
}

fn remembered(app: &App) -> &RememberedConduits {
    app.world().resource::<RememberedConduits>()
}

/// A generator in one loader's patch lights a lamp in another's, down a
/// wire across chunks that nothing loads, and the same once the world
/// restarts, before anyone has gone near the middle.
#[test]
fn a_wire_runs_between_two_patches_through_unloaded_chunks() {
    let folder = temp_folder("remembered-wire");
    let mut app = app(Some(&folder), HOME);
    let (start, lamp) = build_line(&mut app, block("wire"));
    move_loader(&mut app, FAR);
    let middle = IVec3::new((WEST.x + EAST.x) / 2, 40, Z);
    assert!(!loaded(&app, middle));
    assert!(remembered(&app).has(middle));
    let id = app.world().resource::<Networks>().at(start).unwrap();
    assert_eq!(app.world().resource::<Networks>().at(middle), Some(id));
    let network = app.world().resource::<Networks>().get(id).unwrap();
    assert!(!network.is_frozen());
    ticks(&mut app, 20);
    assert!(lit(&app, lamp));
    app.world_mut().write_message(AppExit::Success);
    app.update();
    drop(app);

    let mut app = self::app(Some(&folder), FAR);
    until(&mut app, "loaded both patches", |app| {
        loaded(app, start) && loaded(app, lamp)
    });
    assert!(!loaded(&app, middle));
    let networks = app.world().resource::<Networks>();
    let id = networks.at(start).unwrap();
    assert_eq!(networks.at(lamp - IVec3::Y), Some(id));
    assert!(!networks.get(id).unwrap().is_frozen());
    ticks(&mut app, 20);
    assert!(lit(&app, lamp));
}

/// A pipe line between two patches keeps all its water while its middle
/// is unloaded, when it loads again, and over a restart.
#[test]
fn a_pipe_line_keeps_its_volume_through_its_middle_unloading() {
    let folder = temp_folder("remembered-pipe");
    let mut app = app(Some(&folder), HOME);
    let (start, _) = build_line(&mut app, block("pipe"));
    let id = app.world().resource::<Networks>().at(start).unwrap();
    app.world_mut()
        .resource_mut::<crate::network::NetworkMap<crate::fluid_network::FluidNet>>()
        .get_mut(id)
        .add("fixture:water", 99_999);
    let water = |app: &mut App| held_in_pipes(app.world_mut()).get("fixture:water").copied();
    move_loader(&mut app, FAR);
    let middle = IVec3::new((WEST.x + EAST.x) / 2, 40, Z);
    assert!(!loaded(&app, middle));
    ticks(&mut app, 10);
    assert_eq!(water(&mut app), Some(99_999));
    // Back by the middle: loaded again, the same network, the same water.
    move_loader(&mut app, middle.as_vec3());
    ticks(&mut app, 10);
    assert_eq!(app.world().resource::<Networks>().at(middle), Some(id));
    assert_eq!(water(&mut app), Some(99_999));
    move_loader(&mut app, FAR);
    app.world_mut().write_message(AppExit::Success);
    app.update();
    drop(app);

    let mut app = self::app(Some(&folder), FAR);
    until(&mut app, "gave the water back", |app| {
        app.world()
            .resource::<RememberedConduits>()
            .fluid
            .is_empty()
    });
    ticks(&mut app, 10);
    assert_eq!(water(&mut app), Some(99_999));
    // And loading the middle doesn't add its pipes' copies again.
    move_loader(&mut app, middle.as_vec3());
    ticks(&mut app, 10);
    assert_eq!(water(&mut app), Some(99_999));
}

/// Pipes of a mod that's gone for a while are remembered all the same:
/// with it back, their network holds what it held, not that and their own
/// copies of it too. One that something was built over isn't.
#[test]
fn pipes_no_mod_defines_come_back_with_their_water() {
    missing_pipes_come_back("remembered-gone", "wire", 12);
}

/// The same with a block that's no conduit where one was.
#[test]
fn a_wall_built_over_a_missing_pipe_takes_its_place() {
    missing_pipes_come_back("remembered-gone-wall", "stone", 11);
}

/// A pipe built where a missing one was doesn't get what its network
/// held.
#[test]
fn a_pipe_built_over_a_missing_one_leaves_its_water() {
    missing_pipes_come_back("remembered-gone-pipe", "pipe", 12);
}

fn missing_pipes_come_back(name: &str, built_over: &str, conduits: usize) {
    let folder = temp_folder(name);
    let with = test_content(&[(
        "blocks/pipe.json5",
        r#"{
            name: "Pipe", model: "fixture:cube", textures: { all: "fixture:crate_side" },
            properties: { connect: { connections: true } },
            conduit: { network: "fixture:fluid", capacity: 0.5, throughput: 1 },
        }"#,
    )]);
    let pipe = with.default_state("test:pipe").unwrap();
    let line = |x: i32| IVec3::new(x, 40, Z);
    let water = |app: &mut App| held_in_pipes(app.world_mut()).get("fixture:water").copied();
    let exit = |mut app: App| {
        app.world_mut().write_message(AppExit::Success);
        app.update();
    };
    let mut app = app_with(with.clone(), Some(&folder), HOME);
    let mut voxels: Vec<_> = (2..=13).map(|x| (line(x), pipe)).collect();
    voxels.extend((2..=13).map(|x| (line(x) - IVec3::Y, block("stone"))));
    set(&mut app, &voxels);
    let id = app.world().resource::<Networks>().at(line(2)).unwrap();
    app.world_mut()
        .resource_mut::<crate::network::NetworkMap<crate::fluid_network::FluidNet>>()
        .get_mut(id)
        .add("fixture:water", 5000);
    exit(app);

    // Without them, with their chunk changed so it's saved again, then
    // without it ever loading.
    let mut app = self::app(Some(&folder), HOME);
    assert_eq!(app.world().resource::<Networks>().at(line(2)), None);
    set(&mut app, &[(IVec3::new(5, 42, Z), block("stone"))]);
    ticks(&mut app, 5);
    exit(app);
    let mut app = self::app(Some(&folder), FAR);
    assert!(!loaded(&app, line(2)));
    ticks(&mut app, 5);
    exit(app);
    // One built over: that their water is saved at, on another network now.
    let mut app = self::app(Some(&folder), HOME);
    set(&mut app, &[(line(2), block(built_over))]);
    ticks(&mut app, 5);
    let nets =
        (app.world()).resource::<crate::network::NetworkMap<crate::fluid_network::FluidNet>>();
    assert!(nets.iter().all(|(_, net)| net.total() == 0));
    assert_eq!(water(&mut app), Some(5000), "still remembered");
    exit(app);
    let saved = read(
        &crate::testing::planet_folder(&folder),
        &with,
        &StateNames::new(&with),
    )
    .unwrap();

    let mut app = app_with(with, Some(&folder), HOME);
    ticks(&mut app, 10);
    let network = app.world().resource::<Networks>().at(line(3)).unwrap();
    let nets = app
        .world()
        .resource::<crate::network::NetworkMap<crate::fluid_network::FluidNet>>();
    assert_eq!(nets.get(network).unwrap().total(), 5000);
    assert!(remembered(&app).fluid.is_empty());
    assert_eq!(water(&mut app), Some(5000), "and nowhere else");
    assert_eq!(saved.conduits.len(), conduits);
}

/// What a network of a missing mod's conduits held moves off one that's
/// built over: to the nearest left of the same block, or else to one that
/// may have been on the network with it, and it's lost only with the last.
#[test]
fn what_missing_conduits_held_moves_off_those_built_over() {
    let line = |x: i32| IVec3::new(x, 40, Z);
    let held = vec![FluidAmount {
        fluid: "fixture:water".into(),
        amount: 5000,
    }];
    let gone: Vec<(IVec3, String)> = [
        (0, "gone:pipe[up=true]"),
        (1, "gone:pipe"),
        (2, "gone:wire"),
        (3, "gone:pipe"),
        // Of another line.
        (9, "gone:pipe"),
    ]
    .map(|(x, name)| (line(x), name.to_owned()))
    .into();
    let after = |built_over: &[i32], pipe: Option<i32>| {
        let mut remembered = RememberedConduits {
            gone: gone.clone(),
            fluid: vec![(line(0), held.clone())],
            ..default()
        };
        remembered.drop_gone(
            |pos| !built_over.contains(&pos.x),
            |pos| Some(pos.x) == pipe,
        );
        assert_eq!(remembered.gone.len(), gone.len() - built_over.len());
        remembered.fluid.first().map(|(pos, now)| {
            assert_eq!(*now, held);
            pos.x
        })
    };
    assert_eq!(after(&[], None), Some(0));
    assert_eq!(after(&[3], None), Some(0));
    assert_eq!(after(&[0], None), Some(1));
    assert_eq!(after(&[0, 1], None), Some(2), "whatever's left beside it");
    assert_eq!(after(&[0, 1, 2], None), Some(3));
    assert_eq!(after(&[0, 1, 2, 3], None), None, "not another line's");
    assert_eq!(after(&[0, 1, 2, 3], Some(4)), Some(4), "a pipe of now's");
}

/// Breaking a remembered stretch, once its chunk has loaded, splits the
/// network: the lamp goes dark.
#[test]
fn breaking_a_remembered_stretch_splits_the_network() {
    let mut app = app(None, HOME);
    let (start, lamp) = build_line(&mut app, block("wire"));
    move_loader(&mut app, FAR);
    ticks(&mut app, 20);
    assert!(lit(&app, lamp));
    let middle = IVec3::new((WEST.x + EAST.x) / 2, 40, Z);
    move_loader(&mut app, middle.as_vec3() + Vec3::Y * 2.0);
    set(&mut app, &[(middle, BlockState::AIR)]);
    move_loader(&mut app, FAR);
    let networks = app.world().resource::<Networks>();
    assert_ne!(networks.at(start), networks.at(lamp - IVec3::Y));
    ticks(&mut app, 40);
    assert!(!lit(&app, lamp));
}

/// Pipes the networks' file doesn't list (it was lost, or they were
/// placed after it was written) give their block entities' copies back
/// to their network as their chunk loads: nothing lost, nothing doubled.
#[test]
fn pipes_the_file_doesnt_list_give_their_copies_back() {
    let folder = temp_folder("remembered-lost-file");
    let mut app = app(Some(&folder), HOME);
    let line = |x: i32| IVec3::new(x, 40, Z);
    let mut voxels: Vec<_> = (2..=13).map(|x| (line(x), block("pipe"))).collect();
    voxels.extend((2..=13).map(|x| (line(x) - IVec3::Y, block("stone"))));
    set(&mut app, &voxels);
    let id = app.world().resource::<Networks>().at(line(2)).unwrap();
    app.world_mut()
        .resource_mut::<crate::network::NetworkMap<crate::fluid_network::FluidNet>>()
        .get_mut(id)
        .add("fixture:water", 5999);
    app.world_mut().write_message(AppExit::Success);
    app.update();
    drop(app);
    std::fs::remove_file(crate::testing::planet_folder(&folder).join(CONDUITS_FILE)).unwrap();

    let mut app = self::app(Some(&folder), HOME);
    ticks(&mut app, 10);
    assert!(remembered(&app).is_empty());
    let water = held_in_pipes(app.world_mut()).get("fixture:water").copied();
    assert_eq!(water, Some(5999));
}

/// A wire joined to a machine in a chunk with no conduits, which nothing
/// keeps loaded, stays joined to it over a restart: the chunk is saved as
/// known, so the network isn't frozen.
#[test]
fn a_chunk_known_for_a_port_alone_stays_known_over_a_restart() {
    let folder = temp_folder("remembered-port-chunk");
    let mut app = app(Some(&folder), HOME);
    // The west loader's patch reaches x = 31, and stays loaded two chunks
    // further once loaded (the unload margin); the battery is past that.
    let battery = IVec3::new(64, 40, Z);
    let mut voxels = vec![(WEST, block("chunk_loader"))];
    voxels.extend((20..=63).map(|x| (IVec3::new(x, 40, Z), block("wire"))));
    voxels.extend((20..=64).map(|x| (IVec3::new(x, 39, Z), block("stone"))));
    let facing_west = fixture()
        .block_state("fixture:battery", &[("facing", "west")])
        .unwrap();
    voxels.push((battery, facing_west));
    voxels.sort_by_key(|(pos, _)| pos.x);
    build(&mut app, &voxels);
    let wire = IVec3::new(25, 40, Z);
    let ports = |app: &App| {
        let networks = app.world().resource::<Networks>();
        let network = networks.get(networks.at(wire).unwrap()).unwrap();
        (network.ports().len(), network.is_frozen())
    };
    assert_eq!(ports(&app), (1, false));
    move_loader(&mut app, FAR);
    assert!(!loaded(&app, battery));
    assert!(loaded(&app, wire));
    assert!(remembered(&app).knows(ChunkCoord::split(battery).0.0));
    assert_eq!(ports(&app), (1, false));
    app.world_mut().write_message(AppExit::Success);
    app.update();
    drop(app);

    let mut app = self::app(Some(&folder), FAR);
    until(&mut app, "loaded the patch", |app| loaded(app, wire));
    app.update();
    assert!(!loaded(&app, battery));
    assert_eq!(ports(&app), (1, false));
}

/// A machine that takes wires on more sides than when the world was saved
/// is joined by the wires already beside it as the world loads, and runs.
#[test]
fn wires_join_a_machines_new_ports_as_the_world_loads() {
    let folder = temp_folder("remembered-new-ports");
    let with = |faces: &str| {
        let oven = format!(
            r#"{{
                name: "Oven", model: "fixture:cube", textures: {{ all: "fixture:crate_side" }},
                properties: {{ lit: ["false", "true"] }},
                machine: {{
                    ports: [{{ faces: [{faces}], network: "fixture:electric", role: "consume" }}],
                    energy: {{ capacity: 20, max_in: 20, use: 20 }},
                    active_state: {{ lit: "true" }},
                }},
            }}"#
        );
        test_content(&[("blocks/oven.json5", &oven)])
    };
    let before = with(r#""up""#);
    let (oven, wire) = (IVec3::new(7, 40, Z), IVec3::new(6, 40, Z));
    let mut voxels = vec![
        (IVec3::new(2, 40, Z), block("creative_generator")),
        (oven, before.default_state("test:oven").unwrap()),
    ];
    voxels.extend((3..=6).map(|x| (IVec3::new(x, 40, Z), block("wire"))));
    voxels.extend((2..=7).map(|x| (IVec3::new(x, 39, Z), block("stone"))));
    let mut app = app_with(before, Some(&folder), HOME);
    set(&mut app, &voxels);
    ticks(&mut app, 20);
    let ports = |app: &App| {
        let networks = app.world().resource::<Networks>();
        networks
            .get(networks.at(wire).unwrap())
            .unwrap()
            .ports()
            .len()
    };
    assert_eq!((ports(&app), lit(&app, oven)), (1, false));
    app.world_mut().write_message(AppExit::Success);
    app.update();
    drop(app);

    let after = with(r#""up", "down", "north", "south", "east", "west""#);
    let mut app = app_with(after, Some(&folder), HOME);
    ticks(&mut app, 40);
    assert_eq!((ports(&app), lit(&app, oven)), (2, true));
}

/// The game exiting on the very frame a chunk of pipes the file doesn't
/// list loads (they're still waiting to give back their copies, with no
/// network yet) doubles nothing over the next restart: their copies stay
/// in their block entities, and aren't saved with the networks too.
#[test]
fn exiting_as_unlisted_pipes_load_doubles_nothing() {
    #[derive(Resource)]
    struct Exited;

    let folder = temp_folder("remembered-exit-on-load");
    let mut app = app(Some(&folder), HOME);
    let line = |x: i32| IVec3::new(x, 40, Z);
    let mut voxels: Vec<_> = (2..=13).map(|x| (line(x), block("pipe"))).collect();
    voxels.extend((2..=13).map(|x| (line(x) - IVec3::Y, block("stone"))));
    set(&mut app, &voxels);
    let id = app.world().resource::<Networks>().at(line(2)).unwrap();
    app.world_mut()
        .resource_mut::<crate::network::NetworkMap<crate::fluid_network::FluidNet>>()
        .get_mut(id)
        .add("fixture:water", 5999);
    app.world_mut().write_message(AppExit::Success);
    app.update();
    drop(app);
    std::fs::remove_file(crate::testing::planet_folder(&folder).join(CONDUITS_FILE)).unwrap();

    // Opened far away, then home: it exits on the frame the pipes' chunk
    // spawns.
    let mut app = self::app(Some(&folder), FAR);
    assert!(!loaded(&app, line(2)));
    let exit_as_it_loads = move |map: Res<ChunkMap>,
                                 exited: Option<Res<Exited>>,
                                 mut commands: Commands,
                                 mut exit: MessageWriter<AppExit>| {
        if exited.is_none() && map.get(ChunkCoord::split(line(2)).0).is_some() {
            exit.write(AppExit::Success);
            commands.insert_resource(Exited);
        }
    };
    app.add_systems(Last, exit_as_it_loads);
    let mut loaders = app
        .world_mut()
        .query::<(&mut Transform, &crate::streaming::ChunkLoader)>();
    for (mut transform, loader) in loaders.iter_mut(app.world_mut()) {
        if loader.drawn {
            transform.translation = HOME;
        }
    }
    until(&mut app, "loaded the pipes", |app| {
        app.world().get_resource::<Exited>().is_some()
    });
    drop(app);

    let mut app = self::app(Some(&folder), HOME);
    ticks(&mut app, 10);
    let water = held_in_pipes(app.world_mut()).get("fixture:water").copied();
    assert_eq!(water, Some(5999));
}

#[test]
fn repeated_saves_keep_the_latest_conduits() {
    use crate::streaming::{SaveNow, is_saving};

    let folder = temp_folder("conduit-saves");
    let planet = crate::testing::planet_folder(&folder);
    let mut app = app(Some(&folder), HOME);
    let names = StateNames::new(fixture());
    let pos = HOME.as_ivec3();
    set(&mut app, &[(pos, block("pipe"))]);
    for present in [true, true, false] {
        if !present {
            set(&mut app, &[(pos, BlockState::AIR)]);
        }
        app.world_mut().resource_mut::<SaveNow>().ask(SaveNow::Now);
        until(&mut app, "saved", |app| !is_saving(app.world()));
        let saved = read(&planet, fixture(), &names).unwrap();
        let expected = app.world().resource::<Networks>().state(pos);
        assert_eq!(expected.is_some(), present);
        assert!(
            saved
                .conduits
                .into_iter()
                .eq(expected.map(|state| (pos, state)))
        );
        // The next save must write the file even without an edit.
        std::fs::remove_file(planet.join(CONDUITS_FILE)).unwrap();
    }
}

/// Cables are saved with the world, over the stretch nobody has loaded:
/// back in it, they carry power, and the poles they're on are full again.
#[test]
fn cables_come_back_with_the_world() {
    let folder = temp_folder("cables");
    let mut first = app(Some(&folder), HOME);
    let pole = block("power_pole");
    let at = |x: i32| HOME.as_ivec3() + IVec3::X * x;
    let lamp = at(10) + IVec3::X;
    let voxels = [
        (at(0) - IVec3::X, block("creative_generator")),
        (at(0), pole),
        (at(10), pole),
        (lamp, block("powered_lamp")),
    ];
    set(&mut first, &voxels);
    ticks(&mut first, 20);
    let cables = |app: &App| -> Vec<(IVec3, IVec3)> {
        app.world().resource::<Networks>().cables().collect()
    };
    let strung = cables(&first);
    assert_eq!(strung.len(), 1);
    assert!(lit(&first, lamp));
    first.world_mut().write_message(AppExit::Success);
    first.update();
    drop(first);

    let mut again = app(Some(&folder), HOME);
    until(&mut again, "loaded", |app| loaded(app, lamp));
    ticks(&mut again, 20);
    assert_eq!(cables(&again), strung);
    assert!(lit(&again, lamp));
    // Gone for good with its pole.
    set(&mut again, &[(at(10), BlockState::AIR)]);
    assert_eq!(cables(&again), []);
}

/// The cable between two poles of a mod that's gone for a while is there
/// again with it, unless something's built over one.
#[test]
fn poles_no_mod_defines_come_back_with_their_cable() {
    gone_poles_come_back("remembered-gone-poles", false);
}

#[test]
fn a_cable_goes_with_a_missing_pole_thats_built_over() {
    gone_poles_come_back("remembered-built-over-poles", true);
}

fn gone_poles_come_back(name: &str, built_over: bool) {
    let folder = temp_folder(name);
    let with = test_content(&[(
        "blocks/pole.json5",
        r#"{
            name: "Pole", model: "fixture:cube", textures: { all: "fixture:crate_side" },
            properties: { connect: { connections: true } },
            conduit: { network: "fixture:electric", capacity: 0, throughput: 100,
                       spans: { reach: 12, texture: "fixture:crate_side" } },
        }"#,
    )]);
    let pole = with.default_state("test:pole").unwrap();
    let ends = [IVec3::new(2, 40, Z), IVec3::new(10, 40, Z)];
    let cables = |app: &App| -> Vec<_> { app.world().resource::<Networks>().cables().collect() };
    let exit = |mut app: App| {
        app.world_mut().write_message(AppExit::Success);
        app.update();
    };
    let mut app = app_with(with.clone(), Some(&folder), HOME);
    set(&mut app, &ends.map(|pos| (pos - IVec3::Y, block("stone"))));
    set(&mut app, &ends.map(|pos| (pos, pole)));
    ticks(&mut app, 5);
    assert_eq!(cables(&app), [(ends[0], ends[1])]);
    exit(app);

    // Without them, in land that's saved again.
    let mut app = self::app(Some(&folder), HOME);
    assert!(cables(&app).is_empty());
    let over = if built_over {
        ends[1]
    } else {
        IVec3::new(5, 42, Z)
    };
    set(&mut app, &[(over, block("stone"))]);
    ticks(&mut app, 5);
    exit(app);

    let app = self::app(Some(&folder), HOME);
    let left = usize::from(!built_over);
    assert_eq!(remembered(&app).gone_spans.len(), left);
    exit(app);

    let mut app = app_with(with, Some(&folder), HOME);
    ticks(&mut app, 5);
    assert_eq!(cables(&app).len(), left);
}

/// A cable a player took down is still down when the world's opened again.
#[test]
fn a_cable_taken_down_stays_down() {
    let folder = temp_folder("cable-down");
    let mut first = app(Some(&folder), HOME);
    let pole = block("power_pole");
    let at = |x: i32| HOME.as_ivec3() + IVec3::X * x;
    set(&mut first, &[(at(0), pole), (at(10), pole)]);
    ticks(&mut first, 20);
    let cables = |app: &App| app.world().resource::<Networks>().cables().count();
    assert_eq!(cables(&first), 1);
    (first.world_mut().resource_mut::<SpanEdits>()).take_down(at(0), at(10));
    ticks(&mut first, 5);
    assert_eq!(cables(&first), 0);
    first.world_mut().write_message(AppExit::Success);
    first.update();
    drop(first);

    let mut again = app(Some(&folder), HOME);
    until(&mut again, "loaded", |app| loaded(app, at(10)));
    ticks(&mut again, 20);
    assert!(again.world().resource::<Networks>().has(at(10)));
    assert_eq!(cables(&again), 0);
}
