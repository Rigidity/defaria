use bevy::{ecs::system::RunSystemOnce, platform::collections::HashMap};

use super::{testing::finish_meshing, *};
use defaria_core::player::tests::local_player_at;
use defaria_core::{
    content::{BlockState, Direction, FULL_FLUID, block, fixture},
    world::{VoxelFluid, Voxels, WorldPlugin, spawn_chunk},
};
use defaria_server::worldgen::{
    Terrain, TerrainSettings,
    testing::{PATCH_SIZE, patch_chunks, spawn_patch},
};

fn terrain() -> Terrain {
    Terrain::new(TerrainSettings::default().seed, fixture().planet().unwrap())
}

/// The world and meshing plugins with the systems they need and the test patch of
/// terrain, meshed, and a record of which chunks changed in each frame.
fn app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(fixture().clone())
        .add_plugins((AssetPlugin::default(), WorldPlugin, MeshingPlugin))
        .init_asset::<Mesh>()
        .insert_resource(BlockMaterial::unloaded(Handle::default()))
        .init_resource::<ChangedChunks>()
        .add_systems(Update, record_changed.in_set(RemeshChunks));
    spawn_patch(app.world_mut());
    finish_meshing(&mut app);
    app
}

#[derive(Resource, Default)]
struct ChangedChunks(Vec<IVec3>);

fn record_changed(chunks: Query<(&ChunkCoord, Ref<Chunk>)>, mut changed: ResMut<ChangedChunks>) {
    changed.0 = chunks
        .iter()
        .filter(|(_, chunk)| chunk.is_changed())
        .map(|(coord, _)| coord.0)
        .collect();
    changed.0.sort_by_key(|c| c.to_array());
}

fn meshes(app: &mut App) -> HashMap<ChunkCoord, Option<AssetId<Mesh>>> {
    let mut chunks = app.world_mut().query::<(&ChunkCoord, Option<&Mesh3d>)>();
    chunks
        .iter(app.world())
        .map(|(coord, mesh)| (*coord, mesh.map(|mesh| mesh.id())))
        .collect()
}

/// Faces between two solid voxels in different chunks are culled, so the
/// whole world's faces equal the faces of the terrain as one solid, trees'
/// trunks included.
#[test]
fn no_faces_hidden_between_chunks() {
    let mut app = app();
    let ids = meshes(&mut app);
    let assets = app.world().resource::<Assets<Mesh>>();
    let total: usize = ids
        .values()
        .flatten()
        .map(|&id| assets.get(id).unwrap().count_vertices() / 4)
        .sum();

    // Count the exposed faces of the opaque blocks (the ground and tree
    // trunks) directly from the generated voxels, with nothing outside the
    // patch.
    let terrain = terrain();
    let content = fixture();
    let chunks: HashMap<_, _> = patch_chunks().map(|c| (c, terrain.chunk(c))).collect();
    let at = |pos: IVec3| {
        let (coord, local) = ChunkCoord::split(pos);
        chunks
            .get(&coord)
            .map_or(BlockState::AIR, |chunk| chunk.at(local))
    };
    let mut expected = 0;
    for x in 0..PATCH_SIZE.x {
        for y in 0..PATCH_SIZE.y {
            for z in 0..PATCH_SIZE.z {
                let pos = IVec3::new(x, y, z);
                let block = at(pos);
                let state = content.state(block);
                if block.is_air() || !state.is_opaque() || state.is_fluid() {
                    continue;
                }
                expected += Direction::ALL
                    .iter()
                    .filter(|&&side| !content.hides(block, at(pos + side.normal()), side))
                    .count();
            }
        }
    }
    assert_eq!(total, expected);
}

#[test]
fn unchanged_chunks_keep_their_meshes() {
    let mut app = app();
    let before = meshes(&mut app);
    app.update();
    assert!(app.world().resource::<ChangedChunks>().0.is_empty());
    assert_eq!(meshes(&mut app), before);
}

/// An edit changes its chunk and every chunk across the edges and
/// corners it touches (their faces' corners can be shaded by it), and
/// only those are remeshed. Setting a voxel to what it already is
/// changes nothing.
#[test]
fn edits_on_a_border_remesh_the_chunks_across_it() {
    let mut app = app();
    let set = |app: &mut App, pos: IVec3, state: BlockState| {
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                assert!(voxels.set(pos, state));
            })
            .unwrap();
        app.update();
        app.world().resource::<ChangedChunks>().0.clone()
    };
    let around = |chunk: IVec3, steps: IVec3| {
        let mut chunks = Vec::new();
        for x in [0, steps.x] {
            for y in [0, steps.y] {
                for z in [0, steps.z] {
                    chunks.push(chunk + IVec3::new(x, y, z));
                }
            }
        }
        chunks.sort_by_key(|c| c.to_array());
        chunks.dedup();
        chunks
    };
    let planks = block("planks");
    let chunk = IVec3::new(2, 1, 2);
    let origin = ChunkCoord(chunk).origin();
    let before = meshes(&mut app);
    let corner = origin + IVec3::new(0, 15, 15);
    let changed = set(&mut app, corner, planks);
    let expected = around(chunk, IVec3::new(-1, 1, 1));
    assert_eq!(changed.len(), 8);
    assert_eq!(changed, expected);
    // Every other chunk kept its mesh.
    let after = meshes(&mut app);
    for (coord, mesh) in &before {
        if !expected.contains(&coord.0) {
            assert_eq!(after[coord], *mesh, "{coord:?}");
        }
    }

    let changed = set(&mut app, origin + IVec3::new(15, 0, 0), planks);
    assert_eq!(changed, around(chunk, IVec3::new(1, -1, -1)));
    let changed = set(&mut app, origin + IVec3::new(0, 5, 7), planks);
    assert_eq!(changed, around(chunk, IVec3::new(-1, 0, 0)));
    let changed = set(&mut app, origin + IVec3::new(4, 5, 7), planks);
    assert_eq!(changed, [chunk]);
    assert!(set(&mut app, corner, planks).is_empty(), "already planks");
}

/// A chunk awaiting its neighbours keeps whatever mesh it has through
/// edits, and is meshed once the mark comes off.
#[test]
fn chunks_awaiting_neighbours_wait_to_be_meshed() {
    let mut app = app();
    let coord = ChunkCoord(IVec3::new(3, 0, 3));
    let entity = app.world().resource::<ChunkMap>().get(coord).unwrap();
    let before = meshes(&mut app)[&coord];
    app.world_mut()
        .entity_mut(entity)
        .insert(AwaitingNeighbours);
    let pos = coord.origin() + IVec3::new(8, 15, 8);
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            assert!(voxels.set(pos, block("planks")));
        })
        .unwrap();
    finish_meshing(&mut app);
    assert_eq!(meshes(&mut app)[&coord], before, "meshed while awaiting");
    app.world_mut()
        .entity_mut(entity)
        .remove::<AwaitingNeighbours>();
    app.update();
    // Built in the background: still being built, or (if the task pool
    // got through it before the frame's end, as it can on a slow or
    // busy machine) already shown. Either way not left alone.
    let building = app.world().get::<MeshTask>(entity).is_some();
    let shown = meshes(&mut app)[&coord] != before;
    assert!(building || shown, "neither building nor rebuilt");
    finish_meshing(&mut app);
    assert_ne!(meshes(&mut app)[&coord], before);
}

/// A chunk's falls go by where they began, chunks further up: down an
/// overhang the lowest one still draws a sheet under its ledge.
#[test]
fn falls_are_followed_up_through_the_chunks() {
    let size = CHUNK_SIZE as i32;
    let ledge = 2 * size + 5;
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(fixture().clone())
        .add_plugins((AssetPlugin::default(), WorldPlugin, MeshingPlugin))
        .init_asset::<Mesh>()
        .insert_resource(BlockMaterial::unloaded(Handle::default()));
    for coord in (-1..=0).flat_map(|x| (0..3).map(move |y| IVec3::new(x, y, 0))) {
        let mut chunk = Chunk::default();
        for (x, y, z) in Chunk::positions() {
            let local = IVec3::new(x as i32, y as i32, z as i32);
            let pos = coord * size + local;
            if pos.x < 0 && pos.y == ledge - 1 {
                chunk.set(x, y, z, block("stone"));
            }
            if pos.z == 8 && (pos.x < 0 && pos.y == ledge || pos.x == 0 && pos.y <= ledge) {
                let water = VoxelFluid::of(block("water"), FULL_FLUID / 4);
                chunk.set_fluid_at(local, water, FULL_FLUID);
            }
        }
        app.world_mut()
            .run_system_once(move |mut commands: Commands, mut map: ResMut<ChunkMap>| {
                let coord = ChunkCoord(coord);
                spawn_chunk(&mut commands, &mut map, coord, chunk.clone(), ());
            })
            .unwrap();
    }
    finish_meshing(&mut app);
    let lowest = app
        .world()
        .resource::<ChunkMap>()
        .get(ChunkCoord(IVec3::ZERO));
    let parts = app.world().get::<ChunkParts>(lowest.unwrap()).unwrap();
    let mesh = &app.world().get::<Mesh3d>(parts.translucent).unwrap().0;
    let mesh = app.world().resource::<Assets<Mesh>>().get(mesh).unwrap();
    let positions = testing::positions(&app, mesh);
    assert!(!positions.is_empty());
    for pos in positions {
        assert!((0.0..=0.25).contains(&pos.x), "at {pos}");
    }
}

#[test]
fn chunks_are_spawned_at_their_origin() {
    let mut app = app();

    let mut chunks = app
        .world_mut()
        .query::<(&ChunkCoord, &Transform, Option<&Mesh3d>)>();
    let mut meshed = 0;
    let mut seen: Vec<_> = chunks
        .iter(app.world())
        .map(|(coord, transform, mesh)| {
            meshed += mesh.is_some() as usize;
            assert_eq!(transform.translation, coord.origin().as_vec3());
            coord.0.to_array()
        })
        .collect();
    seen.sort();
    let mut expected: Vec<_> = patch_chunks().map(|c| c.0.to_array()).collect();
    expected.sort();
    assert_eq!(seen, expected);
    // Every bottom chunk has ground in it; empty upper ones get no mesh.
    assert!((64..=256).contains(&meshed), "{meshed} chunks have meshes");
}

/// A chunk with see-through blocks draws them on two child entities,
/// cut-out and translucent, each with its own material; most chunks
/// have none. The translucent faces are sorted farthest first from the
/// eyes, and again when they move far enough.
#[test]
fn see_through_faces_draw_on_their_own_parts_sorted() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(fixture().clone())
        .add_plugins((AssetPlugin::default(), WorldPlugin, MeshingPlugin))
        .init_asset::<Mesh>()
        .init_asset::<VoxelMaterial>();
    // Which puts these meshes in order in the render world.
    assert!(app.is_plugin_added::<draw_order::DrawOrderPlugin>());
    let reserve = || {
        app.world()
            .resource::<Assets<VoxelMaterial>>()
            .reserve_handle()
    };
    let materials = BlockMaterial {
        cutout: reserve(),
        translucent: reserve(),
        ..BlockMaterial::unloaded(reserve())
    };
    app.insert_resource(materials.clone());
    let mut chunk = Chunk::default();
    chunk.set(2, 2, 2, block("stone"));
    chunk.set(4, 2, 2, block("leaves"));
    chunk.set(6, 2, 2, block("glass"));
    chunk.set(6, 2, 12, block("glass"));
    // Away from the origin, so sorting from the world-space eye would
    // put the panes in the other order.
    let coord = ChunkCoord(IVec3::new(2, 0, -2));
    let origin = coord.origin();
    let player = app
        .world_mut()
        .spawn(local_player_at(Transform::from_translation(
            origin.as_vec3() + Vec3::new(6.5, 2.5, 30.0),
        )))
        .id();
    // A pond walled in with stone: its faces are all in one plane.
    let mut pond = Chunk::default();
    for (x, y, z) in Chunk::positions() {
        let edge = x == 0 || x == 15 || z == 0 || z == 15;
        match y {
            1 => pond.set(x, y, z, block("stone")),
            2 if edge => pond.set(x, y, z, block("stone")),
            2 => pond.set(x, y, z, block("water")),
            _ => {}
        }
    }
    let (plain, see_through, water) = app
        .world_mut()
        .run_system_once(move |mut commands: Commands, mut map: ResMut<ChunkMap>| {
            let mut plain = Chunk::default();
            plain.set(1, 1, 1, block("stone"));
            let mut spawn = |at: IVec3, chunk: Chunk| {
                spawn_chunk(&mut commands, &mut map, ChunkCoord(at), chunk, ())
            };
            (
                spawn(IVec3::ZERO, plain),
                spawn(coord.0, chunk.clone()),
                spawn(IVec3::new(2, 0, 1), pond.clone()),
            )
        })
        .unwrap();
    finish_meshing(&mut app);
    app.update();

    assert!(app.world().get::<ChunkParts>(plain).is_none());
    let parts = *app.world().get::<ChunkParts>(see_through).unwrap();
    let world = app.world();
    let material = |entity| {
        world
            .get::<MeshMaterial3d<VoxelMaterial>>(entity)
            .unwrap()
            .0
            .clone()
    };
    let faces = |entity| {
        let mesh = world.get::<Mesh3d>(entity).unwrap();
        world
            .resource::<Assets<Mesh>>()
            .get(mesh)
            .unwrap()
            .count_vertices()
            / 4
    };
    assert_eq!(faces(see_through), 6);
    assert_eq!(faces(parts.cutout), 6);
    // Two panes of glass.
    assert_eq!(faces(parts.translucent), 12);
    // What each part sent the GPU: its packed vertices and 16-bit indices.
    for part in [see_through, parts.cutout, parts.translucent] {
        let size = world.get::<MeshSize>(part).unwrap();
        let faces = faces(part);
        assert_eq!(size.vertices, faces * 4);
        assert_eq!(size.vertex_bytes, faces * 4 * packed::VERTEX_BYTES);
        assert_eq!(size.index_bytes, faces * 6 * 2);
    }
    assert_eq!(material(see_through), materials.material);
    assert_eq!(material(parts.cutout), materials.cutout);
    assert_eq!(material(parts.translucent), materials.translucent);
    // Drawn in its chunk's turn.
    assert_eq!(
        world.get::<LandCube>(parts.translucent),
        Some(&coord.into())
    );
    for part in [parts.cutout, parts.translucent] {
        assert_eq!(world.get::<ChildOf>(part).unwrap().parent(), see_through);
    }
    // Only the mesh that's sorted keeps a copy in the main world once it's
    // drawn: sorting rewrites its indices there.
    let usage = |entity| {
        let mesh = world.get::<Mesh3d>(entity).unwrap();
        world
            .resource::<Assets<Mesh>>()
            .get(mesh)
            .unwrap()
            .asset_usage
    };
    assert_eq!(usage(see_through), RenderAssetUsages::RENDER_WORLD);
    assert_eq!(usage(parts.cutout), RenderAssetUsages::RENDER_WORLD);
    assert_eq!(usage(parts.translucent), RenderAssetUsages::all());
    let pond = world.get::<ChunkParts>(water).unwrap().translucent;
    assert_eq!(usage(pond), RenderAssetUsages::RENDER_WORLD);

    // Seen from the south (+Z), the north pane's faces come first.
    let first_face_z = |app: &App| {
        let mesh = app.world().get::<Mesh3d>(parts.translucent).unwrap();
        let mesh = app.world().resource::<Assets<Mesh>>().get(mesh).unwrap();
        let first = mesh.indices().unwrap().iter().next().unwrap();
        testing::positions(app, mesh)[first].z
    };
    assert!(first_face_z(&app) < 4.0);
    defaria_core::player::tests::put_eyes(
        app.world_mut(),
        player,
        Transform::from_translation(origin.as_vec3() + Vec3::new(6.5, 2.5, -20.0)),
    );
    app.update();
    assert!(first_face_z(&app) > 10.0);

    let set = |app: &mut App, pos: IVec3, state: BlockState| {
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                voxels.set(pos, state);
            })
            .unwrap();
        finish_meshing(app);
        app.update();
    };
    // An edit rebuilds the mesh in the order it's built in, south pane
    // (z = 2) first; it's sorted again without the eyes moving.
    set(&mut app, origin + IVec3::new(6, 2, 7), block("glass"));
    assert!(first_face_z(&app) > 10.0, "not sorted after an edit");

    // A move within the same block doesn't sort it again.
    let sorted = *app.world().get::<SortedFrom>(parts.translucent).unwrap();
    let mesh = app.world().get::<Mesh3d>(parts.translucent).unwrap().id();
    let mut events = app
        .world()
        .resource::<Messages<AssetEvent<Mesh>>>()
        .get_cursor_current();
    defaria_core::player::tests::put_eyes(
        app.world_mut(),
        player,
        Transform::from_translation(origin.as_vec3() + Vec3::new(6.5, 2.5, -19.7)),
    );
    app.update();
    app.update();
    assert_eq!(
        *app.world().get::<SortedFrom>(parts.translucent).unwrap(),
        sorted
    );
    let messages = app.world().resource::<Messages<AssetEvent<Mesh>>>();
    assert!(
        !events.read(messages).any(|e| e.is_modified(mesh)),
        "re-sorted after a small move"
    );

    // Without glass, the translucent part draws nothing.
    // The pond's surface never needed sorting, however the eyes moved.
    let pond = app.world().get::<ChunkParts>(water).unwrap().translucent;
    assert!(app.world().get::<Mesh3d>(pond).is_some());
    assert_eq!(app.world().get::<SortedFrom>(pond), Some(&SortedFrom(None)));

    for z in [2, 7, 12] {
        set(&mut app, origin + IVec3::new(6, 2, z), BlockState::AIR);
    }
    assert!(app.world().get::<Mesh3d>(parts.translucent).is_none());
    assert!(app.world().get::<Mesh3d>(parts.cutout).is_some());
}

/// Nearby, a translucent mesh is sorted again each block the eyes
/// move. Far away, each chunk every 16 blocks, but not all at the same
/// place, so crossing a line doesn't sort every far chunk on one frame.
#[test]
fn far_chunks_sort_at_staggered_places() {
    let near = ChunkCoord(IVec3::ZERO);
    for x in 0..20 {
        let eye = Vec3::new(x as f32 + 0.5, 8.0, 8.0);
        assert_eq!(sort_position(eye, near), eye.floor().as_ivec3());
    }
    // Flying 32 blocks along X, 100 blocks from each of 64 chunks: each
    // sorts twice, at its own places.
    let mut places = HashSet::new();
    for i in 0..64 {
        let coord = ChunkCoord(IVec3::new(i % 8, i / 8, 3));
        let eye = |x: i32| Vec3::new(x as f32 + 0.5, 8.0, 108.0);
        let changes: Vec<i32> = (1..=32)
            .filter(|&x| sort_position(eye(x), coord) != sort_position(eye(x - 1), coord))
            .collect();
        assert_eq!(changes.len(), 2, "{coord:?}: {changes:?}");
        assert_eq!(changes[1] - changes[0], 16);
        places.insert(changes[0]);
    }
    assert!(places.len() >= 8, "only {} different places", places.len());
}

/// Drawing on top of core's test apps: meshes, and the material they use.
fn with_meshing(app: &mut App) {
    app.add_plugins(MeshingPlugin)
        .init_asset::<Mesh>()
        .insert_resource(BlockMaterial::unloaded(Handle::default()));
}

/// The chunk's mesh.
fn mesh_of(app: &App, coord: IVec3) -> Option<AssetId<Mesh>> {
    let entity = app.world().resource::<ChunkMap>().get(ChunkCoord(coord))?;
    app.world().get::<Mesh3d>(entity).map(|mesh| mesh.id())
}

fn set_voxel(app: &mut App, pos: IVec3, state: BlockState) {
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            assert!(voxels.set(pos, state));
        })
        .unwrap();
    app.update();
    finish_meshing(app);
}

/// Run the scheduling step alone so even a finished task cannot be
/// applied before the chunk changes again.
#[test]
fn empty_chunks_finish_without_a_task_and_cancel_old_work() {
    use defaria_core::testing::{chunk_app, insert_chunk};

    let mut app = chunk_app(fixture().clone(), std::time::Duration::from_millis(16));
    app.add_plugins(AssetPlugin::default());
    with_meshing(&mut app);
    let mut stone = Chunk::default();
    stone.set(1, 2, 3, block("stone"));
    let entity = insert_chunk(&mut app, IVec3::ZERO, stone.clone());
    let world = app.world_mut();
    world
        .run_system_once(model_faces::update_model_faces)
        .unwrap();
    world.run_system_once(remesh_changed_chunks).unwrap();
    assert!(world.get::<MeshTask>(entity).is_some());

    world.entity_mut(entity).insert(Chunk::default());
    world.run_system_once(remesh_changed_chunks).unwrap();
    assert!(world.get::<Meshed>(entity).is_some());
    assert!(world.get::<MeshTask>(entity).is_none());
    assert!(world.get::<Mesh3d>(entity).is_none());

    // The next edit must draw immediately and clear its opaque mesh again.
    world.entity_mut(entity).insert(stone);
    world.run_system_once(remesh_changed_chunks).unwrap();
    assert!(world.get::<Mesh3d>(entity).is_some());
    world.entity_mut(entity).insert(Chunk::default());
    world.run_system_once(remesh_changed_chunks).unwrap();
    assert!(world.get::<Mesh3d>(entity).is_none());

    // Air with fluid still has faces, and removing it must clear them.
    let mut water = Chunk::default();
    water.set_fluid_at(
        IVec3::ONE,
        VoxelFluid::of(block("water"), FULL_FLUID),
        FULL_FLUID,
    );
    world.entity_mut(entity).insert(water);
    world.run_system_once(remesh_changed_chunks).unwrap();
    let part = world.get::<ChunkParts>(entity).unwrap().translucent;
    assert!(world.get::<Mesh3d>(part).is_some());
    world.entity_mut(entity).insert(Chunk::default());
    world.run_system_once(remesh_changed_chunks).unwrap();
    assert!(world.get::<Mesh3d>(part).is_none());
}

/// A lamp's light reaching into a chunk its edit didn't touch remeshes
/// that chunk too, from the light changing alone; chunks out of reach
/// keep their meshes.
#[test]
fn light_changes_remesh_the_chunks_they_reach() {
    let mut app = defaria_server::testing::patch_app(fixture().clone());
    with_meshing(&mut app);
    finish_meshing(&mut app);
    // High in the air, where the terrain doesn't reach: a stone in the
    // middle of one chunk, and a lamp 3 voxels into the next.
    let (lit, lamp_chunk) = (IVec3::new(1, 3, 2), IVec3::new(2, 3, 2));
    let origin = |coord: IVec3| coord * CHUNK_SIZE as i32;
    set_voxel(&mut app, origin(lit) + IVec3::splat(8), block("stone"));
    let before = mesh_of(&app, lit).expect("the stone has a mesh");
    let far = IVec3::new(7, 0, 7);
    let far_before = mesh_of(&app, far);
    assert!(far_before.is_some());

    set_voxel(
        &mut app,
        origin(lamp_chunk) + IVec3::new(3, 8, 8),
        block("red_lamp"),
    );
    assert_ne!(
        mesh_of(&app, lit),
        Some(before),
        "lit chunk wasn't remeshed"
    );
    assert_eq!(mesh_of(&app, far), far_before, "far chunk was remeshed");
}

/// Streamed in, the chunks with every chunk around them loaded are drawn,
/// and only those: the edge of what's loaded waits for its neighbours.
#[test]
fn streamed_chunks_are_drawn_once_their_neighbours_load() {
    let app = defaria_server::testing::world_app(fixture().clone())
        .with(with_meshing)
        .build();
    let mut chunks = app
        .world()
        .try_query::<(&ChunkCoord, Has<Meshed>, Has<AwaitingNeighbours>)>()
        .unwrap();
    let (mut drawn, mut waiting) = (0, 0);
    for (coord, meshed, awaiting) in chunks.iter(app.world()) {
        assert_eq!(meshed, !awaiting, "{coord:?}");
        drawn += meshed as usize;
        waiting += awaiting as usize;
    }
    assert!(drawn > 0 && waiting > 0, "{drawn} drawn, {waiting} waiting");
}

/// A lamp shines through a window onto a dry wall or a wet slab.
/// The opaque film in front of the wall stops propagation, so the
/// server only changes light on the far side of the border.
#[test]
fn a_pool_wall_tracks_the_lamp_beyond_a_window() {
    check_pool_wall(IVec3::new(15, 8, 8), false, None);
    check_pool_wall(IVec3::new(15, 8, 8), true, None);
    // A thin fall on the border takes light from the window,
    // straight ahead or around a chunk corner.
    check_pool_wall(IVec3::new(14, 8, 8), false, Some(IVec3::X));
    check_pool_wall(IVec3::new(15, 8, 15), false, Some(IVec3::Z));
}

fn check_pool_wall(local: IVec3, wet_slab: bool, fall_direction: Option<IVec3>) {
    let mut app = defaria_server::testing::patch_app(fixture().clone());
    with_meshing(&mut app);
    let coord = IVec3::new(1, 3, 2);
    let wall = ChunkCoord(coord).origin() + local;
    let film = wall + IVec3::X;
    let direction = fall_direction.unwrap_or(IVec3::X);
    let window = film + direction * if fall_direction.is_some() { 2 } else { 1 };
    let lamp = window + direction;
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            for x in -1..=5 {
                for y in -2..=1 {
                    for z in -1..=4 {
                        voxels.set(wall + IVec3::new(x, y, z), block("stone"));
                    }
                }
            }
            if wet_slab {
                let slab =
                    defaria_core::content::block_with("vertical_slab(stone)", &[("half", "east")]);
                voxels.set(wall, slab);
                assert!(voxels.pour(wall, block("oil"), FULL_FLUID / 8) > 0);
            }
            voxels.set(film, BlockState::AIR);
            voxels.set(window, block("glass"));
            if let Some(offset) = fall_direction {
                let fall = film + offset;
                voxels.set(fall, BlockState::AIR);
                voxels.set(fall - IVec3::Y, BlockState::AIR);
                assert!(voxels.pour(fall, block("oil"), FULL_FLUID / 8) > 0);
            }
            assert!(voxels.pour(film, block("oil"), FULL_FLUID / 8) > 0);
        })
        .unwrap();
    app.update();
    finish_meshing(&mut app);
    for state in [block("lamp"), block("stone")] {
        let before = mesh_of(&app, coord).unwrap();
        set_voxel(&mut app, lamp, state);
        let after = mesh_of(&app, coord).unwrap();
        assert_ne!(after, before);
        let mesh = app.world().resource::<Assets<Mesh>>().get(after).unwrap();
        let Some(bevy::mesh::VertexAttributeValues::Uint32x4(words)) =
            mesh.attribute(ATTRIBUTE_PACKED)
        else {
            panic!("missing packed vertices");
        };
        let local = ChunkCoord::split(wall).1.as_uvec3();
        let mut seen = 0;
        for v in words.iter().copied().map(packed::Vertex::unpack) {
            // The only outer face exposed to the window.
            if v.voxel == local && v.lit_from_front {
                assert_eq!(v.light[1] > 0, state == block("lamp"));
                seen += 1;
            }
        }
        assert_eq!(seen, 4);
    }
}

#[test]
fn tint_filters_reload_even_if_content_changes_while_the_map_is_empty() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(fixture().clone())
        .add_plugins((AssetPlugin::default(), WorldPlugin));
    with_meshing(&mut app);
    let coord = ChunkCoord(IVec3::ZERO);
    let at = IVec3::splat(8);
    let glass = block("glass");
    let load = |app: &mut App, open| {
        let mut chunk = Chunk::filled(block("stone"));
        chunk.put(at, block("red_lamp"));
        chunk.put(at + IVec3::X, glass);
        let entity = app
            .world_mut()
            .spawn((coord, chunk, ChunkLight::default(), AwaitingNeighbours))
            .id();
        app.world_mut()
            .resource_mut::<ChunkMap>()
            .insert(coord, entity);
        app.update();
        let colors = app.world().resource::<Tints>().get(coord);
        let sample = crate::lighting::placed::Sample::at(
            defaria_core::light::Light::DARK,
            colors,
            at + IVec3::X,
        );
        assert_eq!(sample.levels(0)[1] != 0, open);
        entity
    };
    let entity = load(&mut app, true);
    app.world_mut().resource_mut::<ChunkMap>().remove(coord);
    app.world_mut().despawn(entity);
    app.update();
    let mut content = fixture().clone();
    content.states[glass.0 as usize] = content.state(block("stone")).clone();
    app.insert_resource(content);
    app.update();
    load(&mut app, false);
}

#[test]
fn tint_alone_remeshes_a_wall_across_a_border() {
    let mut content = fixture().clone();
    let lamps = [block("red_lamp"), block("blue_lamp")];
    content.states[lamps[0].0 as usize].light = [15, 6, 1];
    content.states[lamps[1].0 as usize].light = [15, 1, 6];
    let mut app = defaria_server::testing::patch_app(content);
    with_meshing(&mut app);
    finish_meshing(&mut app);
    let coord = ChunkCoord(IVec3::new(1, 3, 2));
    let wall = coord.origin() + IVec3::new(12, 8, 8);
    set_voxel(&mut app, wall, block("stone"));
    let sample = |app: &mut App, lamp| {
        set_voxel(app, wall + 10 * IVec3::X, lamp);
        let entity = app.world().resource::<ChunkMap>().get(coord).unwrap();
        let id = mesh_of(app, coord.0).unwrap();
        let mesh = app.world().resource::<Assets<Mesh>>().get(id).unwrap();
        let Some(bevy::mesh::VertexAttributeValues::Uint32x4(words)) =
            mesh.attribute(ATTRIBUTE_PACKED)
        else {
            panic!("missing packed vertices")
        };
        let brightest = words
            .iter()
            .copied()
            .map(packed::Vertex::unpack)
            .map(|v| v.light)
            .max_by_key(|v| v[1])
            .unwrap();
        (
            app.world().get::<ChunkLight>(entity).unwrap().clone(),
            brightest,
        )
    };
    let (before, [_, r, g, b]) = sample(&mut app, lamps[0]);
    let (after, [_, r2, g2, b2]) = sample(&mut app, lamps[1]);
    assert_eq!(before, after);
    assert!(r > g && g > b);
    assert_eq!([r, g, b], [r2, b2, g2]);
}

#[test]
fn unloading_a_lamp_clears_the_tint_across_the_border_in_the_same_frame() {
    use defaria_core::testing::{chunk_app, insert_chunk};

    let mut app = chunk_app(fixture().clone(), std::time::Duration::from_millis(16));
    app.add_plugins(AssetPlugin::default());
    with_meshing(&mut app);
    let mut lamp = Chunk::default();
    lamp.put(IVec3::new(0, 8, 8), block("red_lamp"));
    insert_chunk(&mut app, IVec3::ZERO, Chunk::default());
    insert_chunk(&mut app, IVec3::X, lamp);
    app.update();
    let lit = ChunkCoord(IVec3::ZERO);
    let source = ChunkCoord(IVec3::X);
    assert!(app.world().resource::<Tints>().get(lit).is_some());

    defaria_core::testing::unload_chunk(&mut app, source.0);
    let tints = app.world().resource::<Tints>();
    assert!(tints.get(source).is_none());
    assert!(tints.get(lit).is_none());
}
