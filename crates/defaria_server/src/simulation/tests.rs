use super::*;
use defaria_core::{testing::insert_chunk, world::ChunkMap};

/// The simulation plugin alone, with a player's loader at chunk (0, 0, 0)
/// simulating 2 chunks around, and the world's time at 1000.
fn app() -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(StreamingSettings {
            simulation: 2,
            ..default()
        })
        .insert_resource(WorldTime { ticks: 1000 })
        .init_resource::<ChunkMap>()
        .add_plugins(SimulationPlugin);
    let loader = app
        .world_mut()
        .spawn((
            ChunkLoader::default(),
            GlobalTransform::from_xyz(8.0, 8.0, 8.0),
        ))
        .id();
    (app, loader)
}

fn frozen(app: &App, chunk: Entity) -> Option<Frozen> {
    app.world().get::<Frozen>(chunk).copied()
}

fn thawed(app: &mut App) -> Vec<IVec3> {
    app.world_mut()
        .resource_mut::<Messages<ChunkThawed>>()
        .drain()
        .map(|thawed| thawed.0.0)
        .collect()
}

/// Chunks within the simulation distance sideways, at any height, run;
/// those past it freeze at the world's time, with their block entities.
#[test]
fn chunks_past_the_simulation_distance_freeze() {
    let (mut app, _) = app();
    let near = insert_chunk(&mut app, IVec3::new(2, -9, 0), Chunk::default());
    let far = insert_chunk(&mut app, IVec3::new(2, 0, 2), Chunk::default());
    let part = app
        .world_mut()
        .spawn((
            BlockEntity {
                pos: IVec3::new(40, 0, 40),
            },
            ChildOf(far),
        ))
        .id();
    app.update();
    assert_eq!(frozen(&app, near), None, "two chunks east, far below");
    assert_eq!(frozen(&app, far), Some(Frozen { since: 1000 }), "√8 out");
    assert_eq!(frozen(&app, part), Some(Frozen { since: 1000 }));
    let chunks = app.world().resource::<FrozenChunks>();
    assert!(chunks.contains(IVec3::new(2, 0, 2)) && !chunks.contains(IVec3::new(2, -9, 0)));

    // One placed there later freezes too.
    let later = app
        .world_mut()
        .spawn((
            BlockEntity {
                pos: IVec3::new(41, 0, 40),
            },
            ChildOf(far),
        ))
        .id();
    app.update();
    assert_eq!(frozen(&app, later), Some(Frozen { since: 1000 }));
}

/// The player coming near thaws a chunk: it's as if it had loaded from
/// the save, simulated until it froze, and said to have thawed.
#[test]
fn the_player_coming_near_thaws_them() {
    let (mut app, loader) = app();
    let far = insert_chunk(&mut app, IVec3::new(4, 0, 0), Chunk::default());
    let part = app
        .world_mut()
        .spawn((
            BlockEntity {
                pos: IVec3::new(64, 0, 0),
            },
            ChildOf(far),
        ))
        .id();
    app.update();
    assert!(frozen(&app, far).is_some());
    assert!(thawed(&mut app).is_empty());

    app.world_mut().resource_mut::<WorldTime>().ticks = 5000;
    *app.world_mut().get_mut::<GlobalTransform>(loader).unwrap() =
        GlobalTransform::from_xyz(40.0, 8.0, 8.0);
    app.update();
    assert_eq!(frozen(&app, far), None);
    assert_eq!(frozen(&app, part), None);
    assert_eq!(
        app.world().get::<SimulatedUntil>(far),
        Some(&SimulatedUntil(1000)),
        "it catches up from when it froze"
    );
    assert_eq!(thawed(&mut app), vec![IVec3::new(4, 0, 0)]);
    assert!(app.world().resource::<FrozenChunks>().is_empty());

    // Going away again freezes it again, from now.
    *app.world_mut().get_mut::<GlobalTransform>(loader).unwrap() =
        GlobalTransform::from_xyz(8.0, 8.0, 8.0);
    app.update();
    assert_eq!(frozen(&app, far), Some(Frozen { since: 5000 }));
}

/// A chunk loader block's patch is simulated in full, however far from
/// the players.
#[test]
fn a_loader_blocks_patch_runs() {
    let (mut app, _) = app();
    let patch = insert_chunk(&mut app, IVec3::new(100, 0, 0), Chunk::default());
    let beside = insert_chunk(&mut app, IVec3::new(102, 0, 0), Chunk::default());
    app.world_mut().spawn((
        ChunkLoader::patch(Reach::round(1)),
        GlobalTransform::from_xyz(1608.0, 8.0, 8.0),
    ));
    app.update();
    assert_eq!(frozen(&app, patch), None);
    assert!(frozen(&app, beside).is_some());
}

/// A frozen chunk is saved as simulated until it froze.
#[test]
fn frozen_chunks_save_as_simulated_until_they_froze() {
    use bevy::ecs::system::RunSystemOnce;
    let (mut app, _) = app();
    app.insert_resource(defaria_core::content::fixture().clone());
    let near = insert_chunk(&mut app, IVec3::ZERO, Chunk::default());
    let far = insert_chunk(&mut app, IVec3::new(9, 0, 0), Chunk::default());
    app.update();
    let until = app
        .world_mut()
        .run_system_once(move |saver: crate::block_entity::ChunkSaver| {
            (
                saver.simulated_until(near, 7000),
                saver.simulated_until(far, 7000),
            )
        })
        .unwrap();
    assert_eq!(until, (7000, 1000));
}

/// A chunk that loads out of reach is frozen as it spawns, before any
/// other system sees it.
#[test]
fn chunks_loading_out_of_reach_are_frozen_at_once() {
    let (mut app, _) = app();
    app.update();
    let far = insert_chunk(&mut app, IVec3::new(5, 0, 0), Chunk::default());
    app.world_mut().flush();
    assert_eq!(frozen(&app, far), Some(Frozen { since: 1000 }));
    assert!(
        app.world()
            .resource::<FrozenChunks>()
            .contains(IVec3::new(5, 0, 0))
    );
}
