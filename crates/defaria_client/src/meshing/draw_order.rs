//! The order see-through meshes are drawn in, farthest first, so that
//! each blends over what's behind it.
//!
//! Bevy orders them by how deep the middle of each mesh is in the view,
//! which goes wrong between chunks: where a chunk's faces are in it moves
//! its middle, so a chunk can be drawn over the one in front of it. Land
//! is in cubes that never overlap ([`LandCube`]), though, and for those
//! there's an order that's always right, whatever is in them. Follow any
//! line of sight from one cube into another of the same size: along each
//! axis it only ever gets further from the eyes, so the second cube is no
//! nearer than the first along any axis, and further along one. So its
//! middle is further away.
//!
//! Distant land's cubes are bigger the further out they are, each made of
//! eight of the size below. Two of different sizes are compared at the
//! biggest size at which they're in different cubes ([`nearness`]).
//!
//! What isn't land (raindrops, cracks, items) goes with the cube its
//! middle is in, and everything in one cube is left in Bevy's order, by
//! depth. Bevy only works a mesh's middle out when it's first seen,
//! though, so what moves is followed here ([`follow_moving_meshes`]).
//! Rain asks to go after the land in its cube, or before ([`OVER_LAND`]). What's in
//! hand is still drawn last.
//!
//! The faces inside each land mesh are put in order by
//! [`sort_translucent_faces`](super::sort_translucent_faces).

use bevy::{
    core_pipeline::core_3d::{Transparent3d, TransparentSortingInfo3d},
    ecs::entity::EntityHashMap,
    math::FloatOrd,
    pbr::{MeshInputUniform, MeshUniform, RenderMeshInstances, get_mesh_instance_world_from_local},
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
        batching::gpu_preprocessing::BatchedInstanceBuffers,
        mesh::RenderMesh,
        render_asset::RenderAssets,
        render_phase::{ViewSortedRenderPhases, sort_phase_system},
        view::ExtractedView,
    },
};

use crate::hand::material::DRAWN_LAST;
use defaria_core::{
    far::{Child, MAX_LEVELS, Tile},
    world::{CHUNK_SIZE, ChunkCoord},
};

pub struct DrawOrderPlugin;

impl Plugin for DrawOrderPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<LandCube>();
        let Some(render) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render
            .init_resource::<LandCubes>()
            .add_systems(ExtractSchedule, extract_land_cubes)
            .add_systems(
                Render,
                (
                    follow_moving_meshes.before(sort_phase_system::<Transparent3d>),
                    order_by_cube.after(sort_phase_system::<Transparent3d>),
                )
                    .in_set(RenderSystems::PhaseSort),
            );
    }
}

/// The `depth_bias` of a material whose meshes are drawn after the land in
/// the cubes they're in, whichever is nearer; less than none of it, and
/// they're drawn before that land. For raindrops, which would otherwise be
/// drawn under a pond whose middle is nearer: they stop at water and roofs,
/// so in the open they're mostly in front of what's see-through, and all
/// beyond it from indoors or under water.
/// More than the depth between any two places in a chunk.
pub const OVER_LAND: f32 = 2.0 * CHUNK_SIZE as f32;

/// The cube of the world that a mesh of land's see-through faces are in:
/// a chunk, a tile of distant land, or an eighth of one.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct LandCube {
    /// It's `2^level` chunks along each side.
    level: u8,
    /// Its place, in cubes of its size.
    coord: IVec3,
}

impl From<ChunkCoord> for LandCube {
    fn from(chunk: ChunkCoord) -> Self {
        Self {
            level: 0,
            coord: chunk.0,
        }
    }
}

impl From<Tile> for LandCube {
    fn from(tile: Tile) -> Self {
        Self {
            level: tile.level,
            coord: tile.coord,
        }
    }
}

impl From<Child> for LandCube {
    fn from(child: Child) -> Self {
        match child {
            Child::Chunk(chunk) => chunk.into(),
            Child::Tile(tile) => tile.into(),
        }
    }
}

/// How many sizes of cube there are.
const LEVELS: usize = MAX_LEVELS as usize + 1;

/// How near `cube` is to `eye`, to compare with others: what's behind
/// comes before what's in front of it. By the middles of the cubes it's in
/// (or is), from the biggest size down; past its own size, before
/// anything smaller in it (the finer land that's replacing it).
fn nearness(eye: Vec3, cube: LandCube) -> [FloatOrd; LEVELS] {
    std::array::from_fn(|i| {
        let level = MAX_LEVELS - i as u8;
        FloatOrd(match level.checked_sub(cube.level) {
            Some(up) => {
                let size = (CHUNK_SIZE << level) as f32;
                let middle = ((cube.coord >> up as i32).as_vec3() + 0.5) * size;
                -middle.distance_squared(eye)
            }
            None => f32::NEG_INFINITY,
        })
    })
}

/// When a see-through mesh is drawn: the first of these first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Turn {
    /// Bevy's gizmos, which it draws before the rest.
    First,
    /// What's in the world, by its cube.
    InWorld([FloatOrd; LEVELS]),
    /// What's in hand, whose place isn't in the world.
    Last,
}

impl Turn {
    /// The turn of a mesh Bevy sorts by `info`, of land if it's in `cube`.
    fn of(eye: Vec3, info: &TransparentSortingInfo3d, cube: Option<LandCube>) -> Self {
        match *info {
            TransparentSortingInfo3d::AlwaysOnTop => Self::First,
            TransparentSortingInfo3d::Sorted { depth_bias, .. } if depth_bias >= DRAWN_LAST => {
                Self::Last
            }
            TransparentSortingInfo3d::Sorted { mesh_center, .. } => {
                let cube = cube
                    .unwrap_or_else(|| ChunkCoord::split(mesh_center.floor().as_ivec3()).0.into());
                Self::InWorld(nearness(eye, cube))
            }
        }
    }
}

/// Every [`LandCube`] in the main world, by its entity there.
#[derive(Resource, Default)]
struct LandCubes(EntityHashMap<LandCube>);

fn extract_land_cubes(
    mut cubes: ResMut<LandCubes>,
    changed: Extract<Query<(Entity, &LandCube), Changed<LandCube>>>,
    mut removed: Extract<RemovedComponents<LandCube>>,
) {
    for entity in removed.read() {
        cubes.0.remove(&entity);
    }
    cubes.0.extend(changed.iter().map(|(e, cube)| (e, *cube)));
}

/// Puts the middle of every mesh but land's, which stays where it is,
/// where it is this frame: Bevy keeps the one from when it was first seen,
/// so a raindrop would be sorted from where it started falling.
fn follow_moving_meshes(
    mut phases: ResMut<ViewSortedRenderPhases<Transparent3d>>,
    cubes: Res<LandCubes>,
    instances: Res<RenderMeshInstances>,
    buffers: Option<Res<BatchedInstanceBuffers<MeshUniform, MeshInputUniform>>>,
    meshes: Res<RenderAssets<RenderMesh>>,
) {
    for (&(_, entity), item) in phases.values_mut().flat_map(|phase| &mut phase.items) {
        let TransparentSortingInfo3d::Sorted { mesh_center, .. } = &mut item.sorting_info else {
            continue;
        };
        if !cubes.0.contains_key(&*entity)
            && let Some(instance) = instances.render_mesh_queue_data(entity)
            && let Some(mesh) = meshes.get(instance.mesh_asset_id())
        {
            *mesh_center = get_mesh_instance_world_from_local(
                entity,
                instance.current_uniform_index,
                &instances,
                buffers.as_deref(),
            )
            .transform_point3(mesh.aabb_center);
        }
    }
}

/// Puts each view's see-through meshes in the order of their cubes, those
/// in the same one staying in the order Bevy has just put them in.
fn order_by_cube(
    views: Query<&ExtractedView>,
    mut phases: ResMut<ViewSortedRenderPhases<Transparent3d>>,
    cubes: Res<LandCubes>,
) {
    for view in &views {
        let Some(phase) = phases.get_mut(&view.retained_view_entity) else {
            continue;
        };
        let eye = view.world_from_view.translation();
        phase.items.sort_by_cached_key(|(_, entity), item| {
            Turn::of(eye, &item.sorting_info, cubes.0.get(&**entity).copied())
        });
    }
}

#[cfg(test)]
mod tests;
