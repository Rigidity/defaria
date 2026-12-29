use bevy::{
    app::SubApp,
    asset::AssetId,
    math::DVec3,
    mesh::{BaseMeshPipelineKey, MeshVertexBufferLayouts},
    pbr::{
        MeshTransforms, RenderMeshInstanceCpu, RenderMeshInstanceGpu,
        RenderMeshInstanceSharedFlatBlob, RenderMeshInstancesCpu, RenderMeshInstancesGpu,
    },
    render::{
        MainWorld,
        mesh::RenderMeshBufferInfo,
        render_phase::{
            Draw, DrawError, DrawFunctionId, DrawFunctions, PhaseItemExtraIndex, TrackedRenderPass,
        },
        render_resource::{CachedRenderPipelineId, TextureFormat},
        sync_world::MainEntity,
        view::RetainedViewEntity,
    },
};

use super::*;
use crate::origin::draw_around;
use defaria_core::perlin::splitmix64;

/// Evenly from 0 to 1, the same every run.
fn random(state: &mut u64) -> f32 {
    (splitmix64(state) >> 40) as f32 / (1 << 24) as f32
}

/// A direction, now and then level or along an axis, as views often are.
fn direction(state: &mut u64) -> Vec3 {
    loop {
        let to = Vec3::from_array(std::array::from_fn(|_| {
            let along = random(state) * 2.0 - 1.0;
            if random(state) < 0.15 { 0.0 } else { along }
        }));
        if (0.01..=1.0).contains(&to.length_squared()) {
            return to.normalize();
        }
    }
}

fn blocks(cube: LandCube) -> f64 {
    (CHUNK_SIZE << cube.level) as f64
}

/// The cubes a line of sight goes through, nearest first, where `split`
/// says which are made of smaller ones.
fn seen_along(
    eye: DVec3,
    to: DVec3,
    length: f64,
    split: impl Fn(LandCube) -> bool,
) -> Vec<LandCube> {
    let mut cubes = Vec::new();
    let mut gone = 0.0;
    while gone < length {
        let at = eye + to * (gone + 0.01);
        let cube = (0..=MAX_LEVELS)
            .rev()
            .map(|level| LandCube {
                level,
                coord: (at / (CHUNK_SIZE << level) as f64).floor().as_ivec3(),
            })
            .find(|&cube| cube.level == 0 || !split(cube))
            .unwrap();
        if cubes.last() != Some(&cube) {
            cubes.push(cube);
        }
        let leaves = (0..3)
            .filter(|&axis| to[axis] != 0.0)
            .map(|axis| {
                let side = f64::from(cube.coord[axis] + (to[axis] > 0.0) as i32) * blocks(cube);
                (side - eye[axis]) / to[axis]
            })
            .fold(f64::INFINITY, f64::min);
        gone = leaves.max(gone + 0.01);
    }
    cubes
}

/// Along any line of sight, a cube is always drawn after the ones behind
/// it, whatever the mix of sizes: chunks alone, and distant land. Far out
/// too, drawn around an origin near the eyes, which needn't be on a border
/// of the bigger cubes.
#[test]
fn a_cube_is_nearer_than_every_cube_behind_it() {
    let state = &mut 81;
    let mut depth_wrong = 0;
    for ray in 0..2_000 {
        let origin = [IVec3::ZERO, IVec3::new(1_000_096, -64, -9_999_968)][ray / 2 % 2];
        let local = Vec3::from_array(std::array::from_fn(|_| random(state) * 400.0 - 200.0));
        let eye = origin.as_dvec3() + local.as_dvec3();
        let near = |cube: LandCube| nearness(local, origin, cube);
        let to = direction(state).as_dvec3().normalize();
        // Bigger further out, as distant land's are, or chunks alone.
        let far = ray % 2 == 0;
        let split = |cube: LandCube| {
            let min = cube.coord.as_dvec3() * blocks(cube);
            let gap = eye.distance(eye.clamp(min, min + blocks(cube)));
            !far || gap < 2.0 * blocks(cube)
        };
        let cubes = seen_along(eye, to, if far { 2_000.0 } else { 200.0 }, split);
        assert!(cubes.len() > 5);
        // A view with the line of sight somewhere in it, and a mesh
        // somewhere in each cube.
        let view = (to + direction(state).as_dvec3() * 0.7).normalize();
        let depths: Vec<f64> = (cubes.iter())
            .map(|&cube| {
                let within = DVec3::from_array(std::array::from_fn(|_| random(state).into()));
                view.dot((cube.coord.as_dvec3() + within) * blocks(cube) - eye)
            })
            .collect();
        for (i, pair) in cubes.windows(2).enumerate() {
            assert!(
                near(pair[0]) > near(pair[1]),
                "{pair:?} along {to} from {eye}"
            );
            depth_wrong += (depths[i] >= depths[i + 1]) as usize;
        }
    }
    // Bevy's order, by the depth of each mesh's middle, gets many wrong,
    // so these lines of sight would show a wrong order.
    assert!(depth_wrong > 500, "only {depth_wrong}");
}

/// What's in a cube bigger than a chunk goes before the finer land that
/// covers a part of it.
#[test]
fn finer_land_is_drawn_over_the_coarser_it_replaces() {
    let tile = Tile {
        level: 2,
        coord: IVec3::ZERO,
    };
    let eye = Vec3::new(-50.0, 20.0, 10.0);
    let near = |cube: LandCube| nearness(eye, IVec3::ZERO, cube);
    for piece in 0..8 {
        let eighth = tile.child(piece);
        assert!(near(tile.into()) < near(eighth.into()));
    }
}

struct DrawsNothing;

impl Draw<Transparent3d> for DrawsNothing {
    fn draw<'w>(
        &mut self,
        _: &'w World,
        _: &mut TrackedRenderPass<'w>,
        _: Entity,
        _: &Transparent3d,
    ) -> Result<(), DrawError> {
        Ok(())
    }
}

/// Runs `extract` in the `render` world with the `main` world lent to it, as
/// Bevy does.
fn extract_from(main: &mut World, render: &mut World, extract: impl FnOnce(&mut World)) {
    render.init_resource::<MainWorld>();
    std::mem::swap(main, &mut **render.resource_mut::<MainWorld>());
    extract(render);
    std::mem::swap(main, &mut **render.resource_mut::<MainWorld>());
    main.clear_trackers();
}

/// Sorts meshes as the render world does each frame: Bevy, then by cube,
/// seen from `eye` looking north. Each is where Bevy sorts it by, and its
/// cube if it's land's. Which are drawn first to last, by their places in
/// `meshes`.
fn drawn_order(eye: Vec3, meshes: &[(TransparentSortingInfo3d, Option<LandCube>)]) -> Vec<usize> {
    drawn_order_with(eye, meshes, &[], &[], &[])
}

/// As [`drawn_order`], with some of `meshes`, by their places in it, on a
/// side of the land, and some `moved` since Bevy first saw them, so that
/// their middles are there now, or in cubes that are `moving`. The same whichever way Bevy keeps where
/// meshes are, for the GPU to work out what to draw from or not, and
/// wherever in the world the view is drawn around.
fn drawn_order_with(
    eye: Vec3,
    meshes: &[(TransparentSortingInfo3d, Option<LandCube>)],
    sides: &[(usize, LandSide)],
    moved: &[(usize, Vec3)],
    moving: &[(usize, MovingCube)],
) -> Vec<usize> {
    let here = draw(eye, meshes, sides, (moved, moving), true, IVec3::ZERO);
    let far_out = IVec3::new(1_000_096, -64, -9_999_968);
    for (gpu, origin) in [(false, IVec3::ZERO), (true, far_out), (false, far_out)] {
        assert_eq!(here, draw(eye, meshes, sides, (moved, moving), gpu, origin));
    }
    here
}

fn draw(
    eye: Vec3,
    meshes: &[(TransparentSortingInfo3d, Option<LandCube>)],
    sides: &[(usize, LandSide)],
    (moved, moving): (&[(usize, Vec3)], &[(usize, MovingCube)]),
    gpu: bool,
    origin: IVec3,
) -> Vec<usize> {
    let mut render = SubApp::new();
    render.add_schedule(Render::base_schedule()).add_systems(
        Render,
        sort_phase_system::<Transparent3d>.in_set(RenderSystems::PhaseSort),
    );
    let mut app = App::new();
    app.insert_sub_app(RenderApp, render);
    app.add_plugins(DrawOrderPlugin);
    draw_around(app.world_mut(), origin, IVec3::ZERO);
    let entities: Vec<Entity> = (meshes.iter())
        .map(|&(_, cube)| {
            let mut mesh = app.world_mut().spawn_empty();
            if let Some(mut cube) = cube {
                cube.coord += origin / (CHUNK_SIZE << cube.level) as i32;
                mesh.insert(cube);
            }
            mesh.id()
        })
        .collect();
    for &(i, side) in sides {
        app.world_mut().entity_mut(entities[i]).insert(side);
    }
    for &(i, cube) in moving {
        app.world_mut().entity_mut(entities[i]).insert(cube);
    }
    let mut main = std::mem::take(app.world_mut());
    let world = app.sub_app_mut(RenderApp).world_mut();
    extract_from(&mut main, world, |world| {
        world.run_schedule(ExtractSchedule);
    });
    let camera = world.spawn_empty().id();
    let id = RetainedViewEntity::new(camera.into(), None, 0);
    world.spawn(ExtractedView {
        retained_view_entity: id,
        clip_from_view: Mat4::IDENTITY,
        world_from_view: Transform::from_translation(eye).into(),
        clip_from_world: None,
        target_format: TextureFormat::Rgba8UnormSrgb,
        viewport: UVec4::ZERO,
        color_grading: default(),
        invert_culling: false,
    });
    let functions = DrawFunctions::<Transparent3d>::default();
    let draw_function: DrawFunctionId = functions.write().add(DrawsNothing);
    let mut phases = ViewSortedRenderPhases::<Transparent3d>::default();
    phases.prepare_for_new_frame(id);
    let phase = phases.get_mut(&id).unwrap();
    for (&(sorting_info, _), &entity) in meshes.iter().zip(&entities) {
        phase.add_retained(Transparent3d {
            sorting_info,
            distance: 0.0,
            pipeline: CachedRenderPipelineId::INVALID,
            entity: (Entity::PLACEHOLDER, MainEntity::from(entity)),
            draw_function,
            batch_range: 0..1,
            extra_index: PhaseItemExtraIndex::None,
            indexed: true,
        });
    }
    let moved = moved.iter().map(|&(i, to)| (entities[i], to));
    let (instances, buffers, assets) = moved_meshes(moved, gpu);
    world.insert_resource(phases);
    world.insert_resource(instances);
    world.insert_resource(buffers);
    world.insert_resource(assets);
    world.run_schedule(Render);
    let phases = world.resource::<ViewSortedRenderPhases<Transparent3d>>();
    (phases[&id].items.keys())
        .map(|(_, drawn)| entities.iter().position(|e| *e == **drawn).unwrap())
        .collect()
}

/// What the render world has of the mesh of each of `moved`, where its
/// middle is now.
fn moved_meshes(
    moved: impl Iterator<Item = (Entity, Vec3)>,
    gpu: bool,
) -> (
    RenderMeshInstances,
    BatchedInstanceBuffers<MeshUniform, MeshInputUniform>,
    RenderAssets<RenderMesh>,
) {
    // Off the mesh's own origin, as a mesh's middle can be.
    let middle = Vec3::new(0.0, 3.0, 0.0);
    let mesh = Mesh::from(Cuboid::default());
    let id = AssetId::<Mesh>::default();
    let mut assets = RenderAssets::<RenderMesh>::default();
    assets.insert(
        id,
        RenderMesh {
            vertex_count: mesh.count_vertices() as u32,
            aabb_center: middle,
            buffer_info: RenderMeshBufferInfo::NonIndexed,
            key_bits: BaseMeshPipelineKey::empty(),
            layout: mesh.get_mesh_vertex_buffer_layout(&mut MeshVertexBufferLayouts::default()),
        },
    );
    let mut buffers = BatchedInstanceBuffers::<MeshUniform, MeshInputUniform>::default();
    let mut on_cpu = RenderMeshInstancesCpu::default();
    let mut on_gpu = RenderMeshInstancesGpu::default();
    for (entity, to) in moved {
        let shared = RenderMeshInstanceSharedFlatBlob::default();
        shared.set_mesh_asset_id(id);
        let place = Affine3::from(Transform::from_translation(to - middle).compute_affine());
        if gpu {
            let instance = RenderMeshInstanceGpu {
                shared,
                gpu_specific: default(),
                render_layers: None,
            };
            let index = buffers.current_input_buffer.add(MeshInputUniform {
                world_from_local: place.to_transpose(),
                ..default()
            });
            instance.gpu_specific.set_current_uniform_index(index);
            on_gpu.insert(entity.into(), instance);
        } else {
            let transforms = MeshTransforms {
                world_from_local: place,
                previous_world_from_local: place,
                flags: 0,
            };
            let instance = RenderMeshInstanceCpu {
                shared,
                transforms,
                render_layers: None,
            };
            on_cpu.insert(entity.into(), instance);
        }
    }
    let instances = if gpu {
        RenderMeshInstances::GpuBuilding(on_gpu)
    } else {
        RenderMeshInstances::CpuBuilding(on_cpu)
    };
    (instances, buffers, assets)
}

/// A mesh whose middle is at `middle`.
fn at(x: f32, y: f32, z: f32) -> TransparentSortingInfo3d {
    TransparentSortingInfo3d::Sorted {
        mesh_center: Vec3::new(x, y, z),
        depth_bias: 0.0,
    }
}

fn chunk(x: i32, y: i32, z: i32) -> Option<LandCube> {
    Some(ChunkCoord(IVec3::new(x, y, z)).into())
}

/// Two chunks side by side, seen from the south at an angle, so that the
/// nearer one's faces are all at its far end and the further one's at its
/// near end: by depth, the further would be drawn over the nearer.
#[test]
fn chunks_are_drawn_by_their_cubes_not_by_whats_in_them() {
    let eye = Vec3::new(10.0, 8.0, 20.0);
    let near = (at(18.0, 8.0, 1.0), chunk(1, 0, 0));
    let far = (at(34.0, 8.0, 15.0), chunk(2, 0, 0));
    assert_eq!(drawn_order(eye, &[near, far]), [1, 0]);
    assert_eq!(drawn_order(eye, &[far, near]), [0, 1]);
}

/// A mesh whose faces all lie on its chunk's far side has its middle
/// right on the border, but still goes with its own chunk.
#[test]
fn land_goes_with_its_own_cube_even_on_the_border() {
    let eye = Vec3::new(8.0, 8.0, 40.0);
    let border = (at(8.0, 16.0, 8.0), chunk(0, 0, 0));
    let above = (at(8.0, 16.0, 8.5), chunk(0, 1, 0));
    assert_eq!(drawn_order(eye, &[border, above]), [1, 0]);
}

/// What isn't land goes with the cube it's in: before the land in front
/// of that, after the land behind it, and by its depth among what's in
/// the same one.
#[test]
fn whats_in_the_world_goes_with_the_cube_its_in() {
    let eye = Vec3::new(8.0, 8.0, 60.0);
    let meshes = [
        // In the middle chunk, behind its land's middle, and in front.
        (at(8.0, 8.0, 17.0), None),
        (at(8.0, 8.0, 31.0), None),
        (at(8.0, 8.0, 24.0), chunk(0, 0, 1)),
        // The land behind that one and in front of it, their middles
        // nearer and further than what's in the middle one.
        (at(8.0, 8.0, 16.0), chunk(0, 0, 0)),
        (at(8.0, 8.0, 32.0), chunk(0, 0, 2)),
        // Far out in the sky.
        (at(0.0, 5_000.0, -8_000.0), None),
    ];
    assert_eq!(drawn_order(eye, &meshes), [5, 3, 0, 2, 1, 4]);
}

/// What moves is drawn by where it is now: Bevy still has where it was
/// when it was first seen. Land moves too, when the origin shifts.
#[test]
fn what_moves_is_drawn_where_it_has_got_to() {
    let eye = Vec3::new(8.0, 8.0, 60.0);
    let meshes = [
        (at(8.0, 8.0, 40.0), None),
        (at(8.0, 8.0, 24.0), chunk(0, 0, 1)),
        (at(8.0, 8.0, 8.0), chunk(0, 0, 0)),
        // Two in one chunk, which swap places.
        (at(8.0, 8.0, -9.0), None),
        (at(8.0, 8.0, -7.0), None),
    ];
    assert_eq!(drawn_order(eye, &meshes), [3, 4, 2, 1, 0]);
    let moved = [
        // (In front of what moves into its chunk, and behind it before.)
        (2, Vec3::new(8.0, 8.0, 12.0)),
        (0, Vec3::new(8.0, 8.0, 10.0)),
        (3, Vec3::new(8.0, 8.0, -7.0)),
        (4, Vec3::new(8.0, 8.0, -9.0)),
    ];
    assert_eq!(
        drawn_order_with(eye, &meshes, &[], &moved, &[]),
        [4, 3, 0, 2, 1]
    );
}

/// A raindrop on the far side of a pond's middle is drawn over the pond,
/// but not over the land in front of its chunk.
#[test]
fn rain_is_drawn_over_the_land_in_its_own_cube() {
    let eye = Vec3::new(8.0, 30.0, 60.0);
    let meshes = [
        (at(0.01, 0.01, 0.01), None),
        (at(15.9, 15.9, 15.9), chunk(0, 0, 0)),
        (at(8.0, 8.0, 17.0), chunk(0, 0, 1)),
        (at(8.0, 8.0, -1.0), chunk(0, 0, -1)),
    ];
    let sides = [(0, LandSide::InFront)];
    assert_eq!(
        drawn_order_with(eye, &meshes, &sides, &[], &[]),
        [3, 1, 0, 2]
    );
}

/// From under a pond, a raindrop above it is drawn before the surface it's
/// seen through, though it's nearer than the surface's middle.
#[test]
fn rain_seen_from_under_water_is_drawn_before_its_surface() {
    let eye = Vec3::new(1.0, 2.0, 30.0);
    let meshes = [
        (at(8.0, 10.0, 8.0), chunk(0, 0, 0)),
        (at(1.0, 12.0, 15.5), None),
        (at(8.0, 8.0, -1.0), chunk(0, 0, -1)),
    ];
    let sides = [(1, LandSide::Behind)];
    assert_eq!(drawn_order_with(eye, &meshes, &sides, &[], &[]), [2, 1, 0]);
}

/// The pieces of a ship lifting off are drawn by their own cubes, wherever
/// those are among the chunks: here the lower piece is in front of the upper
/// one, though its middle is deeper in the view, and in a chunk further
/// from the eyes. The ship goes among the land as one.
#[test]
fn whats_in_moving_cubes_is_drawn_together_by_those() {
    let eye = Vec3::new(8.0, 22.0, 30.0);
    let meshes = [
        (at(8.0, 9.0, 1.0), None),
        (at(8.0, 24.0, 15.0), None),
        // The land beyond the ship's chunk, in it and in front of it, and a
        // raindrop.
        (at(8.0, 24.0, -1.0), chunk(0, 1, -1)),
        (at(8.0, 17.0, 15.9), chunk(0, 1, 0)),
        (at(8.0, 17.0, 17.0), chunk(0, 1, 1)),
        (at(1.0, 30.0, 1.0), None),
    ];
    let cube = |y: f32| MovingCube {
        middle: Vec3::new(8.0, y, 8.0),
        whole: Vec3::new(8.0, 23.0, 8.0),
    };
    let sides = [(5, LandSide::InFront)];
    let moving = [(0, cube(15.0)), (1, cube(31.0))];
    assert_eq!(
        drawn_order_with(eye, &meshes, &sides, &[], &moving),
        [2, 3, 1, 0, 5, 4]
    );
}

/// What's in hand is drawn after everything, wherever the player is, and
/// Bevy's gizmos before, as Bevy has them.
#[test]
fn whats_in_hand_is_still_last_and_gizmos_first() {
    let eye = Vec3::new(20_000.0, 100.0, -30_000.0);
    let hand = TransparentSortingInfo3d::Sorted {
        mesh_center: Vec3::new(0.1, -0.1, -0.3),
        depth_bias: DRAWN_LAST,
    };
    let here = ChunkCoord::split(eye.as_ivec3()).0;
    let meshes = [
        (hand, None),
        (at(eye.x, eye.y, eye.z - 0.5), Some(here.into())),
        (TransparentSortingInfo3d::AlwaysOnTop, None),
        (at(eye.x, eye.y, eye.z - 300.0), None),
    ];
    assert_eq!(drawn_order(eye, &meshes), [2, 3, 1, 0]);
}

/// The render world's list of what's on the main world's entities follows
/// it as they come, change and go.
#[test]
fn whats_extracted_follows_the_main_world() {
    let mut main = World::new();
    let changed = main.spawn(LandSide::InFront).id();
    let gone = main.spawn(LandSide::InFront).id();
    let back = main.spawn(LandSide::Behind).id();
    let mut render = World::new();
    render.init_resource::<Extracted<LandSide>>();
    let mut schedule = Schedule::default();
    schedule.add_systems(super::extract::<LandSide>);
    let mut extracted = |main: &mut World| {
        extract_from(main, &mut render, |render| {
            schedule.run(render);
        });
        render.resource::<Extracted<LandSide>>().0.clone()
    };
    assert_eq!(extracted(&mut main).len(), 3);
    *main.get_mut::<LandSide>(changed).unwrap() = LandSide::Behind;
    main.despawn(gone);
    main.entity_mut(back)
        .remove::<LandSide>()
        .insert(LandSide::InFront);
    let sides = extracted(&mut main);
    assert_eq!(sides.len(), 2);
    assert_eq!(sides[&changed], LandSide::Behind);
    assert_eq!(sides[&back], LandSide::InFront);
}
