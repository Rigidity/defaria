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
//! depth. Bevy works a mesh's middle out when it's first seen or its mesh
//! changes, but not when it moves, so what moves is followed here
//! ([`follow_moving_meshes`]). Everything does when the view's origin
//! shifts (`crate::origin`). Cubes are places in the world, so the origin is
//! taken off theirs to compare them with what's drawn around it.
//! Rain goes before or after the land in its cube instead ([`LandSide`]).
//! A ship lifting off is in cubes of its own that move with it, so they're
//! in order among themselves, and it goes among the land as one
//! ([`MovingCube`]).
//! What's in hand is still drawn last.
//!
//! The faces inside each land mesh are put in order by
//! [`sort_translucent_faces`](super::sort_translucent_faces).

use bevy::{
    core_pipeline::core_3d::{Transparent3d, TransparentSortingInfo3d},
    ecs::entity::EntityHashMap,
    math::{Affine3, Affine3Ext, FloatOrd},
    pbr::{MeshInputUniform, MeshUniform, RenderMeshInstances},
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
        batching::gpu_preprocessing::BatchedInstanceBuffers,
        mesh::RenderMesh,
        render_asset::RenderAssets,
        render_phase::{ViewSortedRenderPhases, sort_phase_system},
        sync_world::MainEntity,
        view::ExtractedView,
    },
};

use crate::{hand::material::DRAWN_LAST, origin::Origin};
use defaria_core::{
    far::{Child, MAX_LEVELS, Tile},
    world::{CHUNK_SIZE, ChunkCoord},
};

pub struct DrawOrderPlugin;

impl Plugin for DrawOrderPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<LandCube>()
            .register_type::<LandSide>()
            .register_type::<MovingCube>();
        let Some(render) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render
            .init_resource::<Extracted<LandCube>>()
            .init_resource::<Extracted<LandSide>>()
            .init_resource::<Extracted<MovingCube>>()
            .init_resource::<DrawnAround>()
            .add_systems(
                ExtractSchedule,
                (
                    extract::<LandCube>,
                    extract::<LandSide>,
                    extract::<MovingCube>,
                    extract_origin,
                ),
            )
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

/// Which side of the land in the cube it's in a mesh is drawn on, whichever
/// is nearer. One without this is drawn by its depth among that land.
///
/// For raindrops, which would otherwise be drawn under a pond whose middle
/// is nearer than they are.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub enum LandSide {
    /// Drawn before the land, which blends over it.
    Behind,
    /// Drawn after the land, over it.
    InFront,
}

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

/// The cube the size of a chunk that a mesh of something moving, such as a
/// ship lifting off, is in. What it's part of is drawn all together, after
/// the land in the chunk its middle is in. That's wrong for see-through land
/// in that chunk that's in front of it, such as a low pane between a ship
/// and the view of it, until it has all risen out of the chunk. Where it
/// reaches into another chunk, it can be on the wrong side of the land there.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub struct MovingCube {
    /// The middle of the cube, where it's drawn this frame.
    pub middle: Vec3,
    /// The middle of all that moves with it.
    pub whole: Vec3,
}

/// How many sizes of cube there are.
const LEVELS: usize = MAX_LEVELS as usize + 1;

/// How near `cube` is to `eye`, which is from `origin`, to compare with
/// others: what's behind comes before what's in front of it. By the
/// middles of the cubes it's in (or is), from the biggest size down; past
/// its own size, before anything smaller in it (the finer land that's
/// replacing it).
fn nearness(eye: Vec3, origin: IVec3, cube: LandCube) -> [FloatOrd; LEVELS] {
    std::array::from_fn(|i| {
        let level = MAX_LEVELS - i as u8;
        FloatOrd(match level.checked_sub(cube.level) {
            Some(up) => {
                let size = (CHUNK_SIZE << level) as i32;
                let middle = (cube.coord >> up as i32) * size + size / 2;
                -(middle - origin).as_vec3().distance_squared(eye)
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
    /// What's in the world, by its cube, then by its side of the land
    /// there (-1 behind it, 1 in front), then, of what moves in cubes of
    /// its own, by those.
    InWorld([FloatOrd; LEVELS], i8, FloatOrd),
    /// What's in hand, whose place isn't in the world.
    Last,
}

impl Turn {
    /// The turn of a mesh Bevy sorts by `info`, of land if it's in `cube`,
    /// and on `side` of the land around it if it says so, or in a cube that's
    /// `moving`.
    fn of(
        eye: Vec3,
        origin: IVec3,
        info: &TransparentSortingInfo3d,
        cube: Option<LandCube>,
        side: Option<LandSide>,
        moving: Option<MovingCube>,
    ) -> Self {
        let chunk_at = |at: Vec3| {
            let voxel = origin.saturating_add(at.floor().as_ivec3());
            ChunkCoord::split(voxel).0.into()
        };
        match *info {
            TransparentSortingInfo3d::AlwaysOnTop => Self::First,
            TransparentSortingInfo3d::Sorted { depth_bias, .. } if depth_bias >= DRAWN_LAST => {
                Self::Last
            }
            TransparentSortingInfo3d::Sorted { mesh_center, .. } => {
                if let Some(MovingCube { middle, whole }) = moving {
                    let near = FloatOrd(-middle.distance_squared(eye));
                    return Self::InWorld(nearness(eye, origin, chunk_at(whole)), 1, near);
                }
                let cube = cube.unwrap_or_else(|| chunk_at(mesh_center));
                let side = match side {
                    Some(LandSide::Behind) => -1,
                    None => 0,
                    Some(LandSide::InFront) => 1,
                };
                Self::InWorld(nearness(eye, origin, cube), side, FloatOrd(0.0))
            }
        }
    }
}

/// Every `T` in the main world, by its entity there. (Bevy's
/// `ExtractInstancesPlugin` does the same, but fills its map again every
/// frame, and these rarely change.)
#[derive(Resource)]
struct Extracted<T>(EntityHashMap<T>);

impl<T> Default for Extracted<T> {
    fn default() -> Self {
        Self(default())
    }
}

fn extract<T: Component + Copy>(
    mut extracted: ResMut<Extracted<T>>,
    changed: Extract<Query<(Entity, &T), Changed<T>>>,
    mut removed: Extract<RemovedComponents<T>>,
) {
    for entity in removed.read() {
        extracted.0.remove(&entity);
    }
    extracted.0.extend(changed.iter().map(|(e, it)| (e, *it)));
}

/// The block the view is drawn around this frame.
#[derive(Resource, Default)]
struct DrawnAround(IVec3);

fn extract_origin(origin: Extract<Origin>, mut around: ResMut<DrawnAround>) {
    around.0 = origin.offset();
}

/// Updates the middle of every mesh to where it is this frame. Bevy doesn't
/// when it moves, so a raindrop would be sorted by where it started
/// falling, and land by where it was before the origin shifted.
fn follow_moving_meshes(
    mut phases: ResMut<ViewSortedRenderPhases<Transparent3d>>,
    instances: Res<RenderMeshInstances>,
    buffers: Option<Res<BatchedInstanceBuffers<MeshUniform, MeshInputUniform>>>,
    meshes: Res<RenderAssets<RenderMesh>>,
) {
    for (&(_, entity), item) in phases.values_mut().flat_map(|phase| &mut phase.items) {
        let TransparentSortingInfo3d::Sorted { mesh_center, .. } = &mut item.sorting_info else {
            continue;
        };
        if let Some((mesh, place)) = mesh_now(entity, &instances, buffers.as_deref())
            && let Some(mesh) = meshes.get(mesh)
        {
            *mesh_center = place.transform_point3(mesh.aabb_center);
        }
    }
}

/// The mesh `entity` is drawn with, and where it is this frame. As Bevy's
/// `get_mesh_instance_world_from_local`, but that looks through every place
/// in the buffer that's been freed, which can be thousands once a lot of
/// land has unloaded, and this is for every see-through mesh.
fn mesh_now(
    entity: MainEntity,
    instances: &RenderMeshInstances,
    buffers: Option<&BatchedInstanceBuffers<MeshUniform, MeshInputUniform>>,
) -> Option<(AssetId<Mesh>, Affine3)> {
    match instances {
        RenderMeshInstances::CpuBuilding(instances) => {
            let instance = instances.get(&entity)?;
            let place = instance.transforms.world_from_local;
            Some((instance.mesh_asset_id(), place))
        }
        RenderMeshInstances::GpuBuilding(instances) => {
            let instance = instances.get(&entity)?;
            let index = instance.gpu_specific.current_uniform_index();
            let inputs = &buffers?.current_input_buffer;
            // (An entity that's still drawn has a place that isn't freed.)
            ((index as usize) < inputs.len()).then(|| {
                let place = inputs.get_unchecked(index).world_from_local;
                (instance.mesh_asset_id(), Affine3::from_transpose(place))
            })
        }
    }
}

/// Puts each view's see-through meshes in the order of their cubes, those
/// in the same one staying in the order Bevy has just put them in.
fn order_by_cube(
    views: Query<&ExtractedView>,
    mut phases: ResMut<ViewSortedRenderPhases<Transparent3d>>,
    cubes: Res<Extracted<LandCube>>,
    sides: Res<Extracted<LandSide>>,
    moving: Res<Extracted<MovingCube>>,
    around: Res<DrawnAround>,
) {
    for view in &views {
        let Some(phase) = phases.get_mut(&view.retained_view_entity) else {
            continue;
        };
        let eye = view.world_from_view.translation();
        phase.items.sort_by_cached_key(|(_, entity), item| {
            Turn::of(
                eye,
                around.0,
                &item.sorting_info,
                cubes.0.get(&**entity).copied(),
                sides.0.get(&**entity).copied(),
                moving.0.get(&**entity).copied(),
            )
        });
    }
}

#[cfg(test)]
mod tests;
