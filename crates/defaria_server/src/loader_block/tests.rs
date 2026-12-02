use std::time::Duration;

use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};

use defaria_core::{
    content::{Content, block, fixture},
    machine::MachineActive,
    streaming::SETTLE_TIMEOUT_FRAMES,
    testing::temp_folder,
    world::{ChunkCoord, ChunkMap, Voxels},
};

use super::*;
use crate::{
    block_entity::{BlockEntities, BlockEntityPlugin},
    connections::ConnectionsPlugin,
    machine::MachinePlugin,
    network::{
        NetworkClock, NetworkCorePlugin, Networks,
        energy::{EnergyPlugin, EnergyReport},
    },
    streaming::finish_loads,
    testing::{HOME, move_loader, world_app},
};

/// Where the tests put a loader: in the player's world, by [`HOME`].
const LOADER: IVec3 = IVec3::new(8, 40, 8);
/// 100 chunks east: far enough that nothing of the player's area reaches
/// the loader's patch.
const FAR: Vec3 = Vec3::new(100.0 * 16.0 + 8.0, 40.0, 8.0);

fn app(folder: Option<&Path>, home: Vec3, settings: LoaderBlockSettings) -> App {
    let mut app = world_app(fixture().clone())
        .plugins((
            BlockEntityPlugin,
            ConnectionsPlugin,
            NetworkCorePlugin,
            MachinePlugin,
            EnergyPlugin,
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
        &crate::testing::planet_folder(&folder),
        &[(LOADER, Reach::round(1))],
    )
    .unwrap();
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

/// A remembered loader whose block now reaches otherwise (its mod
/// changed) takes the block's reach, in the file too.
#[test]
fn a_remembered_loader_takes_its_blocks_reach() {
    let folder = temp_folder("loader-reach");
    let mut app = app(Some(&folder), HOME, default());
    set(&mut app, &[(LOADER, block("chunk_loader"))]);
    app.world_mut().write_message(AppExit::Success);
    app.update();
    drop(app);
    write(
        &crate::testing::planet_folder(&folder),
        &[(LOADER, Reach::round(2))],
    )
    .unwrap();
    let mut app = self::app(Some(&folder), HOME, default());
    until(&mut app, "took the block's reach", |_| {
        read(&crate::testing::planet_folder(&folder)) == Ok(vec![(LOADER, Reach::round(1))])
    });
    app.update();
    let mut query = app.world_mut().query::<(&LoaderBlock, &ChunkLoader)>();
    let reaches: Vec<_> = query.iter(app.world()).map(|(_, l)| l.reach).collect();
    assert_eq!(reaches, [Some(Reach::round(1))]);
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
    write(&folder, &loaders).unwrap();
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

/// The block's `loads_chunks` is baked into what it reaches, and only
/// loader blocks have it.
#[test]
fn loader_blocks_say_what_they_reach() {
    let content: &Content = fixture();
    assert_eq!(
        content.loads_chunks(block("chunk_loader")),
        Some(Reach::round(1))
    );
    assert!(content.block_of(block("chunk_loader")).has_block_entity());
    assert_eq!(content.loads_chunks(block("stone")), None);
}
