use std::time::Duration;

use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};

use defaria_core::{
    content::{Content, block, fixture},
    machine::MachineActive,
    streaming::SETTLE_TIMEOUT_FRAMES,
    testing::{temp_folder, test_content},
    world::{ChunkCoord, ChunkMap, Voxels},
};

use super::*;
use crate::{
    block_entity::{BlockEntities, BlockEntityPlugin},
    burner::BurnerPlugin,
    connections::ConnectionsPlugin,
    machine::MachinePlugin,
    network::{
        NetworkClock, NetworkCorePlugin, Networks,
        energy::{EnergyPlugin, EnergyReport},
    },
    recipe::RecipePlugin,
    simulation::{FrozenChunks, SimulationPlugin},
    streaming::finish_loads,
    testing::{HOME, move_loader, world_app},
};

#[test]
fn a_far_loader_on_the_last_voxel_holds_its_own_chunk() {
    let mut world = World::new();
    for x in [8_388_623, -8_388_625] {
        let pos = IVec3::X * x;
        let entity = spawn_loader(&mut world.commands(), pos, Reach::round(0));
        world.flush();
        let loader = world.get::<ChunkLoader>(entity).unwrap();
        let transform = world.get::<GlobalTransform>(entity).unwrap();
        assert_eq!(
            crate::streaming::loader_chunk(transform, loader),
            ChunkCoord::split(pos).0.0
        );
    }
}

/// Where the tests put a loader: in the player's world, by [`HOME`].
const LOADER: IVec3 = IVec3::new(8, 40, 8);
/// 100 chunks east: far enough that nothing of the player's area reaches
/// the loader's patch.
const FAR: Vec3 = Vec3::new(100.0 * 16.0 + 8.0, 40.0, 8.0);

fn app(folder: Option<&Path>, home: Vec3, settings: LoaderBlockSettings) -> App {
    app_with(fixture().clone(), folder, home, settings)
}

fn app_with(
    content: Content,
    folder: Option<&Path>,
    home: Vec3,
    settings: LoaderBlockSettings,
) -> App {
    let mut app = world_app(content)
        .plugins((
            BlockEntityPlugin,
            ConnectionsPlugin,
            NetworkCorePlugin,
            MachinePlugin,
            EnergyPlugin,
            BurnerPlugin,
            RecipePlugin,
            SimulationPlugin,
            LoaderBlockPlugin,
        ))
        .resource(settings)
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

fn loaded(app: &App, pos: IVec3) -> bool {
    let map = app.world().resource::<ChunkMap>();
    map.get(ChunkCoord::split(pos).0).is_some()
}

/// Whether the chunk with `pos` is loaded and simulated: one just out of
/// reach may stay loaded a while, frozen.
fn running(app: &App, pos: IVec3) -> bool {
    let frozen = app.world().resource::<FrozenChunks>();
    loaded(app, pos) && !frozen.contains(ChunkCoord::split(pos).0.0)
}

/// Steps `app` until `done`, finishing chunk loads as it goes.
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

fn loader_entities(app: &mut App) -> Vec<IVec3> {
    let mut query = app.world_mut().query::<(&LoaderBlock, &ChunkLoader)>();
    let mut found: Vec<_> = query.iter(app.world()).map(|(l, _)| l.pos).collect();
    found.sort_by_key(|pos| pos.to_array());
    found
}

/// A generator, a wire and a lamp on its end, beside the loader: the
/// lamp's voxel.
fn build_machines(app: &mut App) -> IVec3 {
    let generator = LOADER + IVec3::new(-3, 0, 2);
    let end = generator + IVec3::new(5, 0, 0);
    let mut voxels = vec![(generator, block("creative_generator"))];
    let mut pos = generator;
    while pos != end {
        pos += IVec3::X;
        voxels.push((pos, block("wire")));
    }
    let lamp = end + IVec3::Y;
    voxels.push((lamp, block("powered_lamp")));
    set(app, &voxels);
    lamp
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

/// What the lamp's network (of the wire under it) used last tick.
fn consumed(app: &App, lamp: IVec3) -> u64 {
    let id = app
        .world()
        .resource::<Networks>()
        .at(lamp - IVec3::Y)
        .unwrap();
    app.world().resource::<EnergyReport>().networks[&id].consumed()
}

/// A loader placed by the player keeps its patch loaded once they've gone,
/// and its machines working.
#[test]
fn a_placed_loader_keeps_its_patch_running() {
    let mut app = app(None, HOME, default());
    set(&mut app, &[(LOADER, block("chunk_loader"))]);
    assert_eq!(loader_entities(&mut app), [LOADER]);
    assert!(app.world().resource::<LoaderBlocks>().contains(LOADER));
    let lamp = build_machines(&mut app);
    ticks(&mut app, 10);
    assert!(lit(&app, lamp));

    move_loader(&mut app, FAR);
    // The player's area is far away, and the patch still loaded.
    assert!(!loaded(&app, LOADER + IVec3::new(16 * 3, 0, 0)));
    for offset in [IVec3::ZERO, IVec3::X * 16, IVec3::NEG_Z * 16, IVec3::Y * 16] {
        assert!(loaded(&app, LOADER + offset), "{offset}");
    }
    // Its network still runs: the lamp draws its power every tick.
    let before = app.world().resource::<NetworkClock>().ticks;
    ticks(&mut app, 20);
    assert!(app.world().resource::<NetworkClock>().ticks >= before + 20);
    assert!(lit(&app, lamp));
    assert_eq!(consumed(&app, lamp), 20);
}

/// Breaking a loader takes its loader away, and its patch unloads once
/// nothing else reaches it.
#[test]
fn breaking_a_loader_lets_its_patch_unload() {
    let mut app = app(None, HOME, default());
    set(&mut app, &[(LOADER, block("chunk_loader"))]);
    move_loader(&mut app, FAR);
    assert!(loaded(&app, LOADER));
    set(&mut app, &[(LOADER, BlockState::AIR)]);
    assert!(loader_entities(&mut app).is_empty());
    assert!(app.world().resource::<LoaderBlocks>().is_empty());
    until(&mut app, "unloaded", |app| !loaded(app, LOADER));
}

/// A world on disk remembers its loaders: opened again with the player
/// far away, the patch loads anyway, before anyone goes near.
#[test]
fn a_loader_loads_its_patch_when_the_world_opens() {
    let folder = temp_folder("loader-restart");
    let mut app = app(Some(&folder), HOME, default());
    set(&mut app, &[(LOADER, block("chunk_loader"))]);
    let lamp = build_machines(&mut app);
    assert_eq!(
        read(&crate::testing::planet_folder(&folder)),
        Ok(vec![(LOADER, Reach::round(1))])
    );
    app.world_mut().write_message(AppExit::Success);
    app.update();
    drop(app);

    let mut app = app_far(&folder);
    until(&mut app, "loaded the patch", |app| {
        loaded(app, LOADER) && loaded(app, lamp)
    });
    assert_eq!(loader_entities(&mut app), [LOADER]);
    // Its block entity's there, and the network runs.
    ticks(&mut app, 20);
    assert!(lit(&app, lamp));
    assert_eq!(consumed(&app, lamp), 20);
}

fn app_far(folder: &Path) -> App {
    app(Some(folder), FAR, default())
}

/// A remembered loader whose block isn't there when its chunk loads is
/// forgotten, and the file written without it.
#[test]
fn a_loader_whose_block_is_gone_is_forgotten() {
    let folder = temp_folder("loader-gone");
    write(
        &WorldFiles::at_once(),
        &crate::testing::planet_folder(&folder),
        &[(LOADER, Reach::round(1))],
    );
    // Its chunk is in the player's area: generated, with no loader.
    let mut app = app(Some(&folder), HOME, default());
    until(&mut app, "forgot it", |app| {
        app.world().resource::<LoaderBlocks>().is_empty()
    });
    app.update();
    assert!(loader_entities(&mut app).is_empty());
    assert_eq!(
        read(&crate::testing::planet_folder(&folder)),
        Ok(Vec::new())
    );
}

/// A loader of a mod that's gone stops loading, but is remembered, and
/// loads again as soon as the world opens with the mod back. One that
/// something's built over is forgotten.
#[test]
fn a_loader_no_mod_defines_is_remembered() {
    let folder = temp_folder("loader-missing");
    let with = test_content(&[(
        "blocks/loader.json5",
        r#"{ name: "Loader", model: "fixture:cube", textures: { all: "fixture:crate_side" },
            loads_chunks: { radius: 1 } }"#,
    )]);
    let loader = with.default_state("test:loader").unwrap();
    let other = LOADER + IVec3::X * 2;
    let file = || {
        let mut loaders = read(&crate::testing::planet_folder(&folder)).unwrap();
        loaders.sort_by_key(|(pos, _)| pos.x);
        loaders.into_iter().map(|(pos, _)| pos).collect::<Vec<_>>()
    };
    let exit = |mut app: App| {
        app.world_mut().write_message(AppExit::Success);
        app.update();
    };
    let mut app = app_with(with.clone(), Some(&folder), HOME, default());
    set(&mut app, &[(LOADER, loader), (other, loader)]);
    assert_eq!(file(), [LOADER, other]);
    exit(app);

    let mut app = self::app(Some(&folder), HOME, default());
    until(&mut app, "stopped them", |app| {
        app.world().resource::<LoaderBlocks>().is_empty()
    });
    app.update();
    assert!(loader_entities(&mut app).is_empty());
    // Written with one that loads, over the other.
    set(&mut app, &[(other, block("chunk_loader"))]);
    assert_eq!(loader_entities(&mut app), [other]);
    assert_eq!(file(), [LOADER, other]);
    set(&mut app, &[(other, block("stone"))]);
    assert_eq!(file(), [LOADER]);
    exit(app);

    let mut app = app_with(with, Some(&folder), FAR, default());
    until(&mut app, "loaded its patch", |app| running(app, LOADER));
    assert_eq!(loader_entities(&mut app), [LOADER]);
}

/// Past the cap, a loader block is placed but doesn't load.
#[test]
fn loaders_past_the_cap_dont_load() {
    let folder = temp_folder("loader-cap");
    let mut app = app(Some(&folder), HOME, LoaderBlockSettings { max: 1 });
    let second = LOADER + IVec3::X;
    set(
        &mut app,
        &[
            (LOADER, block("chunk_loader")),
            (second, block("chunk_loader")),
        ],
    );
    assert_eq!(app.world().resource::<LoaderBlocks>().len(), 1);
    assert_eq!(loader_entities(&mut app).len(), 1);
    assert_eq!(
        read(&crate::testing::planet_folder(&folder)).unwrap().len(),
        1
    );
    // The block's there all the same.
    let state = app
        .world_mut()
        .run_system_once(move |world: Voxels| world.get(second))
        .unwrap();
    assert_eq!(state, Some(block("chunk_loader")));
}

/// One no loaded mod defines counts towards the cap, or the world would
/// have more than it may once its mod is back.
#[test]
fn a_missing_loader_counts_towards_the_cap() {
    let folder = temp_folder("loader-missing-cap");
    let mut app = app(Some(&folder), HOME, LoaderBlockSettings { max: 1 });
    app.world_mut()
        .resource_mut::<LoaderBlocks>()
        .missing
        .insert(LOADER + IVec3::X, Reach::round(1));
    set(&mut app, &[(LOADER, block("chunk_loader"))]);
    assert!(loader_entities(&mut app).is_empty());
    // Built where the missing one was, it takes its place.
    set(&mut app, &[(LOADER + IVec3::X, block("chunk_loader"))]);
    assert_eq!(loader_entities(&mut app), [LOADER + IVec3::X]);
}

/// A remembered loader whose block now reaches otherwise (its mod
/// changed) takes the block's reach, in the file too.
#[test]
fn a_remembered_loader_takes_its_blocks_reach() {
    let folder = temp_folder("loader-reach");
    let file = crate::testing::planet_folder(&folder);
    let mut app = app(Some(&folder), HOME, default());
    set(&mut app, &[(LOADER, block("chunk_loader"))]);
    app.world_mut().write_message(AppExit::Success);
    app.update();
    drop(app);
    // 0 is what an idle one that loaded `while_active` had.
    for remembered in [2, 0] {
        let files = WorldFiles::at_once();
        write(&files, &file, &[(LOADER, Reach::round(remembered))]);
        let mut app = self::app(Some(&folder), HOME, default());
        until(&mut app, "took the block's reach", |_| {
            read(&file) == Ok(vec![(LOADER, Reach::round(1))])
        });
        app.update();
        let mut query = app.world_mut().query::<(&LoaderBlock, &ChunkLoader)>();
        let reaches: Vec<_> = query.iter(app.world()).map(|(_, l)| l.reach).collect();
        assert_eq!(reaches, [Some(Reach::round(1))]);
    }
}

/// A world that remembers more loaders than it may have loads only as
/// many as it may.
#[test]
fn a_world_opens_with_no_more_loaders_than_the_cap() {
    let folder = temp_folder("loader-cap-open");
    let second = LOADER + IVec3::X;
    let mut app = app(Some(&folder), HOME, LoaderBlockSettings { max: 2 });
    set(
        &mut app,
        &[
            (LOADER, block("chunk_loader")),
            (second, block("chunk_loader")),
        ],
    );
    assert_eq!(
        read(&crate::testing::planet_folder(&folder)).unwrap().len(),
        2
    );
    app.world_mut().write_message(AppExit::Success);
    app.update();
    drop(app);
    let mut app = self::app(Some(&folder), HOME, LoaderBlockSettings { max: 1 });
    assert_eq!(loader_entities(&mut app), [LOADER]);
    assert_eq!(app.world().resource::<LoaderBlocks>().len(), 1);
}

#[test]
fn the_file_is_written_and_read_back() {
    let folder = temp_folder("loaders-file");
    assert_eq!(read(&folder), Ok(Vec::new()));
    let loaders = vec![
        (IVec3::new(-5, 3, 1_000), Reach::round(1)),
        (IVec3::new(0, -64, 7), Reach::round(2)),
    ];
    write(&WorldFiles::at_once(), &folder, &loaders);
    assert_eq!(read(&folder), Ok(loaders));
    for bad in [
        "{ format: 2, loaders: [] }",
        "{ format: 1 }",
        "{ format: 1, loaders: [{ at: [1, 2], radius: 1 }] }",
        "{ format: 1, loaders: [{ at: [1, 2, 3], radius: 100000 }] }",
        "{ format: 1, loaders: [{ at: [1, 2, 3], radius: -1 }] }",
        "not json",
    ] {
        std::fs::write(folder.join(LOADERS_FILE), bad).unwrap();
        assert!(read(&folder).is_err(), "{bad}");
    }
}

/// A loader that loads only while its machine works: idle, its own chunk
/// and no more; fed, its patch; out of power for a while, its own chunk
/// again, where it can be fed again. The world opens with what it loaded
/// last.
#[test]
fn a_loader_that_loads_while_active() {
    let folder = temp_folder("loader-active");
    let mut app = app(Some(&folder), HOME, default());
    let above = LOADER + IVec3::Y * 16;
    let file = crate::testing::planet_folder(&folder);
    let (wire, generator) = (LOADER + IVec3::X, LOADER + IVec3::X * 2);
    set(
        &mut app,
        &[
            (LOADER, block("beacon")),
            (generator, block("creative_generator")),
        ],
    );
    move_loader(&mut app, FAR);
    until(&mut app, "stopped", |app| !running(app, above));
    assert!(running(&app, LOADER));
    assert_eq!(read(&file), Ok(vec![(LOADER, Reach::round(0))]));

    set(&mut app, &[(wire, block("wire"))]);
    until(&mut app, "ran its patch", |app| running(app, above));
    assert!(lit(&app, LOADER));
    assert_eq!(read(&file), Ok(vec![(LOADER, Reach::round(1))]));

    set(&mut app, &[(wire, BlockState::AIR)]);
    until(&mut app, "ran out", |app| !lit(app, LOADER));
    // Not at once: it may only have stopped for a moment.
    ticks(&mut app, 100);
    assert_eq!(read(&file), Ok(vec![(LOADER, Reach::round(1))]));
    assert!(running(&app, above));
    until(&mut app, "stopped again", |app| !running(app, above));
    assert!(running(&app, LOADER));
    assert_eq!(read(&file), Ok(vec![(LOADER, Reach::round(0))]));

    set(&mut app, &[(wire, block("wire"))]);
    until(&mut app, "ran again", |app| running(app, above));
    app.world_mut().write_message(AppExit::Success);
    app.update();
    drop(app);
    let mut app = app_far(&folder);
    until(&mut app, "loaded the patch", |app| {
        running(app, LOADER) && running(app, above)
    });
    ticks(&mut app, 20);
    assert!(lit(&app, LOADER));
    assert_eq!(loader_entities(&mut app), [LOADER]);
}

/// An idle loader opens idle: its patch doesn't load, nor does what the
/// file says of one that reached further when it was written.
#[test]
fn an_idle_loader_opens_idle() {
    let folder = temp_folder("loader-idle");
    let file = crate::testing::planet_folder(&folder);
    let mut app = app(Some(&folder), HOME, default());
    set(&mut app, &[(LOADER, block("beacon"))]);
    app.world_mut().write_message(AppExit::Success);
    app.update();
    drop(app);
    assert_eq!(read(&file), Ok(vec![(LOADER, Reach::round(0))]));
    let above = LOADER + IVec3::Y * 16;
    let mut app = app_far(&folder);
    until(&mut app, "opened", |app| running(app, LOADER));
    for _ in 0..40 {
        finish_loads(app.world_mut());
        app.update();
        assert!(!loaded(&app, above));
    }
    assert_eq!(read(&file), Ok(vec![(LOADER, Reach::round(0))]));
    drop(app);
    // Its mod made it reach less since: at most what it reaches now.
    write(&WorldFiles::at_once(), &file, &[(LOADER, Reach::round(2))]);
    let mut app = app_far(&folder);
    until(&mut app, "took the block's reach", |_| {
        read(&file) == Ok(vec![(LOADER, Reach::round(1))])
    });
    until(&mut app, "went idle", |_| {
        read(&file) == Ok(vec![(LOADER, Reach::round(0))])
    });
}

/// Time a loader works counts against the time it's idle, so power that
/// flickers keeps it, and a trickle that works it now and then doesn't.
#[test]
fn a_trickle_of_power_doesnt_keep_a_loader_loading() {
    let full = Reach::round(2);
    let run = |loading: &mut Loading, every: usize, working: usize| {
        for tick in 0..2000 {
            loading.count(tick % every < working, 0.05, full);
        }
        loading.reach
    };
    let mut loading = Loading::new(Reach::round(0), Entity::PLACEHOLDER);
    // At once, the first time.
    assert!(loading.count(true, 0.05, full));
    assert_eq!(loading.reach, full);
    assert_eq!(run(&mut loading, 10, 8), full, "a flicker");
    assert_eq!(run(&mut loading, 100, 1), Reach::round(0), "a trickle");
    assert!(!loading.count(true, 0.05, full), "still too little");
    assert_eq!(run(&mut loading, 1, 1), full, "fed again");
}

/// A loader can burn fuel: what it burns pays for what it uses, and it
/// goes idle once it's out.
#[test]
fn a_loader_can_burn_fuel() {
    use defaria_core::machine::Slots;
    let content = defaria_core::testing::test_content(&[(
        "blocks/brazier.json5",
        r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" },
             properties: { lit: ["false", "true"] },
             loads_chunks: { radius: 1, while_active: true },
             machine: { slots: { fuel: 1 }, energy: { capacity: 500, use: 250 },
                        burns: { stat: "fuel", power: 250 },
                        active_state: { lit: "true" } } }"#,
    )]);
    let brazier = content.default_state("test:brazier").unwrap();
    let log = content.default_item("fixture:log").unwrap();
    let logs = defaria_core::inventory::ItemStack::new(log, 1);
    let mut app = app_with(content.clone(), None, HOME, default());
    set(&mut app, &[(LOADER, brazier)]);
    let entity = (app.world().resource::<BlockEntities>().get(LOADER)).unwrap();
    let mut slots = app.world_mut().get_mut::<Slots>(entity).unwrap();
    assert!(slots.0[0].insert(&content, logs).is_none());
    let reach = |app: &App| app.world().resource::<LoaderBlocks>().loaders[&LOADER].reach;
    // Past the ten seconds an idle one waits: a log burns for fifteen.
    ticks(&mut app, 280);
    assert!(lit(&app, LOADER));
    assert_eq!(reach(&app), Reach::round(1));
    ticks(&mut app, 300);
    assert!(!lit(&app, LOADER));
    assert_eq!(reach(&app), Reach::round(0));
}

/// A recipe that's stuck partway doesn't keep a loader loading: out of
/// energy, which darkens its machine, or with no room for what it made,
/// though its machine still shows that one.
#[test]
fn a_stuck_recipe_doesnt_keep_a_loader_loading() {
    // A hundred seconds of work, two of them on what it has; and one,
    // whose output's taken up meanwhile.
    stuck_partway("time: 100", 10000, false);
    stuck_partway("time: 1", 100, true);
}

fn stuck_partway(time: &str, energy: u64, full: bool) {
    use defaria_core::machine::{EnergyBuffer, Slots};
    let recipe = format!(
        r#"{{ tags: "offering", {time},
             inputs: [{{ item: "fixture:log", count: 1 }}, {{ energy: {energy} }}],
             outputs: [{{ item: "fixture:lamp", count: 1 }}] }}"#
    );
    let content = defaria_core::testing::test_content(&[
        (
            "blocks/altar.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" },
                 properties: { lit: ["false", "true"] },
                 loads_chunks: { radius: 1, while_active: true },
                 machine: { slots: { input: 1, output: 1 },
                            ports: [{ faces: ["up"], network: "fixture:electric", role: "consume" }],
                            energy: { capacity: 200, max_in: 200 },
                            recipes: "offering", active_state: { lit: "true" } } }"#,
        ),
        ("recipes/offering.json5", recipe.as_str()),
    ]);
    let altar = content.default_state("test:altar").unwrap();
    let log = content.default_item("fixture:log").unwrap();
    let logs = defaria_core::inventory::ItemStack::new(log, 1);
    let mut app = app_with(content.clone(), None, HOME, default());
    set(&mut app, &[(LOADER, altar)]);
    let entity = (app.world().resource::<BlockEntities>().get(LOADER)).unwrap();
    let mut slots = app.world_mut().get_mut::<Slots>(entity).unwrap();
    assert!(slots.0[0].insert(&content, logs).is_none());
    app.world_mut()
        .get_mut::<EnergyBuffer>(entity)
        .unwrap()
        .stored = 200;
    let reach = |app: &App| app.world().resource::<LoaderBlocks>().loaders[&LOADER].reach;
    ticks(&mut app, 10);
    if full {
        let glass = content.default_item("fixture:glass").unwrap();
        let glass = defaria_core::inventory::ItemStack::new(glass, 1);
        let mut slots = app.world_mut().get_mut::<Slots>(entity).unwrap();
        assert!(slots.0[1].insert(&content, glass).is_none());
    }
    ticks(&mut app, 5);
    assert_eq!(reach(&app), Reach::round(1));
    ticks(&mut app, 300);
    assert_eq!(lit(&app, LOADER), full);
    assert_eq!(reach(&app), Reach::round(0));
}

/// Only a machine that shows it's working can load `while_active`.
#[test]
fn only_a_machine_loads_while_active() {
    for (machine, error) in [
        ("", "only for a block with a `machine`"),
        ("machine: { slots: { items: 1 } },", "an `active_state`"),
    ] {
        let idol = format!(
            r#"{{ model: "fixture:cube", textures: {{ all: "fixture:machine_side" }}, {machine}
                 loads_chunks: {{ radius: 1, while_active: true }} }}"#
        );
        let mods = defaria_core::testing::test_mods(&[("blocks/idol.json5", idol.as_str())]);
        let errors = Content::from_mods(mods).errors;
        assert!(errors.iter().any(|e| e.contains(error)), "{errors:#?}");
    }
}

/// The block's `loads_chunks` is baked into what it reaches, and only
/// loader blocks have it.
#[test]
fn loader_blocks_say_what_they_reach() {
    let content: &Content = fixture();
    assert_eq!(
        content.loads_chunks(block("chunk_loader")),
        Some(content::LoadsChunks {
            reach: Reach::round(1),
            while_active: false
        })
    );
    assert!(content.block_of(block("chunk_loader")).has_block_entity());
    assert_eq!(content.loads_chunks(block("stone")), None);
}
