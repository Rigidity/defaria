//! Drawing chunks: building their meshes and showing them, plus the
//! world's sky color.
//!
//! Chunks are meshed by [`remesh_changed_chunks`] whenever they or their
//! light change, including when they're spawned, so editing a chunk through
//! [`Voxels`](defaria_core::world::Voxels) is all it takes to update what's drawn. Meshes are built from
//! copies of a chunk's blocks and light and the voxels around it: a chunk's
//! first mesh on the async task pool, over as many frames as it takes, and
//! later ones (after edits, which should show at once) in parallel on the
//! same frame. A chunk marked [`AwaitingNeighbours`] isn't meshed until the
//! mark comes off, since its faces against the missing chunks would be
//! wrong.
//!
//! A mesh is built from a [`Neighborhood`] (see [`build`]), its vertices
//! packed ([`packed`]) and naming their faces in the model face table
//! ([`model_faces`]), which is built again whenever the content changes.
//! Opaque faces
//! are drawn on the chunk's own entity, cut-out and translucent ones on
//! child entities ([`ChunkParts`]), with the translucent faces sorted back
//! to front ([`sort_translucent_faces`]), and so are the meshes
//! ([`draw_order`]).
//!
//! The main world keeps no copy of a chunk's mesh once it's on the GPU
//! ([`RenderAssetUsages::RENDER_WORLD`]): nothing reads a chunk's vertices
//! back after it's drawn, and the copies were the largest memory a loaded
//! chunk cost. The exception is a translucent mesh whose faces need
//! sorting: putting them in order rewrites its indices, and Bevy can only
//! change a mesh's data in the main world, so that mesh keeps its copy.

use std::sync::Arc;

use bevy::{
    asset::RenderAssetUsages,
    platform::collections::HashSet,
    prelude::*,
    tasks::{AsyncComputeTaskPool, ComputeTaskPool, Task, futures::check_ready},
};

use crate::lighting::placed::Tints;
use crate::voxel_material::{BlockMaterial, VoxelMaterial};
use defaria_core::{
    content::Content,
    light::{ChunkLight, LightSystems},
    perlin::splitmix64,
    player::{Eyes, LocalPlayer},
    profile::{self, Area},
    streaming::{StreamingStatus, StreamingStatusSystems},
    world::{CHUNK_SIZE, Chunk, ChunkArray, ChunkCoord, ChunkMap, fluid_fall::SIDES},
};

mod build;
pub mod connect;
pub mod draw_order;
pub(crate) mod lift;
pub mod model_faces;
pub mod packed;
pub mod scroll;

pub use build::DRAWN_FLOW;
use build::{ChunkMeshes, Neighborhood, TranslucentFaces};
pub use defaria_core::world::{AwaitingNeighbours, RemeshChunks};
use draw_order::LandCube;
pub use model_faces::ModelFaces;
pub use packed::{ATTRIBUTE_FLOW, ATTRIBUTE_PACKED};

pub struct MeshingPlugin;

impl Plugin for MeshingPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(draw_order::DrawOrderPlugin)
            .init_resource::<ModelFaces>()
            .init_resource::<Tints>()
            .add_systems(
                PostUpdate,
                unsettle_while_meshing.after(StreamingStatusSystems),
            )
            .add_systems(
                Update,
                (
                    model_faces::update_model_faces,
                    remesh_changed_chunks,
                    apply_finished_meshes,
                    sort_translucent_faces,
                )
                    .chain()
                    .in_set(RemeshChunks)
                    .after(LightSystems),
            );
    }
}

/// A chunk that's been meshed at least once (it may have no mesh, if
/// nothing in it shows).
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct Meshed;

/// A mesh being built on the async task pool. Replacing or removing it
/// cancels the build.
#[derive(Component)]
pub struct MeshTask(Task<ChunkMeshes>);

impl MeshTask {
    /// The mesh is built and waiting to be shown.
    #[cfg(any(test, feature = "test-support"))]
    pub fn is_finished(&self) -> bool {
        self.0.is_finished()
    }
}

/// Only use the uniform representation as proof. A dense layer that
/// happens to be empty can still go through the normal mesh builder.
fn empty_chunk(chunk: &Chunk) -> bool {
    matches!(chunk.voxels(), ChunkArray::Uniform(block) if block.is_air())
        && matches!(chunk.fluid_layer(), ChunkArray::Uniform((kind, _)) if kind.is_air())
}

/// Light changes normally reach one voxel into a neighbouring mesh.
/// A wall facing an opaque pool also sees openings one step beyond
/// the fluid in front. Check just that border.
fn lights_pool_wall(content: &Content, pool: &Chunk, wall: &Chunk, side: IVec3) -> bool {
    if matches!(pool.fluid_layer(), ChunkArray::Uniform((kind, _)) if kind.is_air())
        || empty_chunk(wall)
    {
        return false;
    }
    let size = CHUNK_SIZE as i32;
    let across = IVec3::new(side.z.abs(), 0, side.x.abs());
    let edge = side.max(IVec3::ZERO) * (size - 1);
    for y in 0..size {
        for along in 0..size {
            let at = edge + IVec3::Y * y + across * along;
            let Some(fluid) = pool.fluid_at(at) else {
                continue;
            };
            let state = content.state(fluid.kind);
            if !state.is_opaque() || state.emits_light() {
                continue;
            }
            let other = at - side * (size - 1);
            // The border can also run between the film and a thin fall
            // that takes its light from one cell further out.
            if !wall.at(other).is_air()
                || wall.fluid_at(other).is_some_and(|f| {
                    let state = content.state(f.kind);
                    state.is_opaque() && !state.emits_light()
                })
            {
                return true;
            }
        }
    }
    false
}

/// Rebuilds the mesh of every chunk that was spawned or changed, or whose
/// light changed, since the last run, and of the chunks around each one that
/// was spawned (their faces against it are culled and shaded differently
/// now). Chunks [`AwaitingNeighbours`] are left for when they aren't.
///
/// A chunk that's been meshed before is remeshed right away, all of them in
/// parallel, so edits show on the frame they're made. A chunk's first mesh
/// (or its first since its neighbours came back) is built on the async task
/// pool instead, so loading a lot of chunks doesn't hold up the frame;
/// [`apply_finished_meshes`] picks the results up.
pub(crate) fn remesh_changed_chunks(
    mut tints: ResMut<Tints>,
    mut commands: Commands,
    chunks: Query<(
        Entity,
        &ChunkCoord,
        Ref<Chunk>,
        Ref<ChunkLight>,
        Has<Meshed>,
        Has<AwaitingNeighbours>,
        Has<Mesh3d>,
        Has<MeshTask>,
    )>,
    mut completed: RemovedComponents<AwaitingNeighbours>,
    map: Res<ChunkMap>,
    parts: Query<&ChunkParts>,
    mut meshes: ResMut<Assets<Mesh>>,
    material: Res<BlockMaterial>,
    content: Res<Content>,
    faces: Res<ModelFaces>,
    mut shared: Local<Option<Arc<Content>>>,
) {
    // Other content (a server's mods): background meshing takes it anew.
    if content.is_changed() {
        *shared = None;
    }
    let mut dirty = HashSet::new();
    // Chunks to mesh in the background even though they've been meshed.
    let mut background = HashSet::new();
    for entity in completed.read() {
        if let Ok((_, coord, ..)) = chunks.get(entity) {
            dirty.insert(*coord);
            background.insert(*coord);
        }
    }
    let mut changed = HashSet::new();
    for (_, coord, chunk, light, ..) in &chunks {
        if content.is_changed() || chunk.is_changed() {
            changed.insert(*coord);
        }
        if content.is_changed() || chunk.is_changed() || light.is_changed() {
            dirty.insert(*coord);
        }
        if chunk.is_added() {
            dirty.extend(coord.neighbours().filter(|n| map.get(*n).is_some()));
        } else if (chunk.is_changed() || light.is_changed())
            && !matches!(chunk.fluid_layer(), ChunkArray::Uniform((kind, _)) if kind.is_air())
        {
            for side in SIDES {
                let next = ChunkCoord(coord.0 + side);
                if let Some(entity) = map.get(next)
                    && let Ok((_, _, wall, other_light, ..)) = chunks.get(entity)
                    && !wall.is_changed()
                    && !other_light.is_changed()
                    && lights_pool_wall(&content, &chunk, &wall, side)
                {
                    dirty.insert(next);
                    // A thin fall can light a film across this border
                    // whose wall is across the perpendicular border.
                    // Follow just that extra step, never a chain of pools.
                    let across = IVec3::new(side.z.abs(), 0, side.x.abs());
                    for turn in [across, -across] {
                        let corner = ChunkCoord(next.0 + turn);
                        if !dirty.contains(&corner)
                            && let Some(entity) = map.get(corner)
                            && let Ok((_, _, diagonal, ..)) = chunks.get(entity)
                            && lights_pool_wall(&content, &wall, &diagonal, turn)
                        {
                            dirty.insert(corner);
                        }
                    }
                }
            }
        }
    }
    if content.is_changed() || !changed.is_empty() || map.is_changed() {
        tints.refresh(
            &content,
            content.is_changed(),
            changed,
            |coord| map.get(coord).is_some_and(|entity| chunks.contains(entity)),
            |coord| Some(chunks.get(map.get(coord)?).ok()?.2.into_inner()),
            &mut dirty,
        );
    }
    if dirty.is_empty() {
        return;
    }
    let mut now = Vec::new();
    let mut later = Vec::new();
    // Gather the padded block and fractional light samples on the same
    // workers that mesh edits. First meshes still take an owned copy
    // before their task can outlive this frame.
    let gather = |coord: ChunkCoord| {
        let around = |offset| {
            let (_, _, chunk, light, ..) =
                chunks.get(map.get(ChunkCoord(coord.0 + offset))?).ok()?;
            Some((chunk.into_inner(), light.into_inner()))
        };
        let colors = |offset| tints.get(ChunkCoord(coord.0 + offset));
        let mut neighborhood = Neighborhood::gather_tinted(around, colors);
        neighborhood.gather_tinted_falls(&content, around, colors);
        neighborhood
    };
    for coord in dirty {
        let Some(entity) = map.get(coord) else {
            continue;
        };
        let Ok((_, _, chunk, _, meshed, awaiting, drawn, building)) = chunks.get(entity) else {
            continue;
        };
        if awaiting {
            continue;
        }
        // Neighbours and tints still depend on this chunk. Only skip its
        // own work, and leave clearing any old geometry to show_meshes.
        if empty_chunk(&chunk) && !drawn && !parts.contains(entity) {
            if building {
                commands.entity(entity).remove::<MeshTask>();
            }
            if !meshed {
                commands.entity(entity).insert(Meshed);
            }
            continue;
        }
        if meshed && !background.contains(&coord) {
            now.push((entity, coord));
        } else {
            later.push((entity, gather(coord)));
        }
    }

    if !later.is_empty() {
        let shared = shared.get_or_insert_with(|| Arc::new(content.clone()));
        let pool = AsyncComputeTaskPool::get();
        for (entity, neighborhood) in later {
            let content = shared.clone();
            let faces = faces.index.clone();
            let task = pool.spawn(async move {
                let _time = profile::task("meshing a chunk", Area::Meshing);
                neighborhood.build(&content, &faces)
            });
            commands.entity(entity).insert(MeshTask(task));
        }
    }

    let built = ComputeTaskPool::get().scope(|scope| {
        for (entity, coord) in now {
            let gather = &gather;
            let (content, faces) = (&content, &faces.index);
            scope.spawn(async move {
                let _time = profile::part("meshing a changed chunk", Area::Meshing);
                (entity, coord, gather(coord).build(content, faces))
            });
        }
    });
    for (entity, coord, built) in built {
        commands.entity(entity).remove::<MeshTask>();
        let parts = parts.get(entity).ok();
        show_meshes(
            &mut commands,
            (entity, Some(coord.into())),
            built,
            parts,
            &mut meshes,
            &material,
        );
    }
}

/// Shows the meshes finished on the async task pool.
pub fn apply_finished_meshes(
    mut commands: Commands,
    mut tasks: Query<(Entity, &ChunkCoord, &mut MeshTask, Option<&ChunkParts>)>,
    mut meshes: ResMut<Assets<Mesh>>,
    material: Res<BlockMaterial>,
) {
    for (entity, coord, mut task, parts) in &mut tasks {
        if let Some(built) = check_ready(&mut task.0) {
            commands.entity(entity).remove::<MeshTask>();
            show_meshes(
                &mut commands,
                (entity, Some((*coord).into())),
                built,
                parts,
                &mut meshes,
                &material,
            );
        }
    }
}

/// The child entities that draw a chunk's see-through faces: its own
/// entity draws the opaque ones. Spawned the first time the chunk has any.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct ChunkParts {
    pub cutout: Entity,
    pub translucent: Entity,
}

/// Where the eyes were, in its chunk-local [`TranslucentFaces`] sort's
/// steps, when a translucent mesh's faces were last put in order. `None`
/// until they first are.
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq)]
#[reflect(Component)]
pub struct SortedFrom(Option<IVec3>);

/// Shows a chunk's meshes on `entity`, in the turn of the `cube` they're in,
/// unless it moves.
fn show_meshes(
    commands: &mut Commands,
    (entity, cube): (Entity, Option<LandCube>),
    built: ChunkMeshes,
    parts: Option<&ChunkParts>,
    meshes: &mut Assets<Mesh>,
    material: &BlockMaterial,
) {
    let ChunkMeshes {
        opaque,
        cutout,
        translucent,
        translucent_faces,
    } = built;
    commands.entity(entity).insert(Meshed);
    show_mesh(
        commands,
        entity,
        render_only(opaque),
        meshes,
        &material.material,
    );
    let see_through = cutout.count_vertices() + translucent.count_vertices() > 0;
    let parts = match parts {
        Some(parts) => *parts,
        // Most chunks never need them.
        None if !see_through => return,
        None => {
            let mut part = |name: &str| {
                commands
                    .spawn((
                        Name::new(name.to_string()),
                        Transform::default(),
                        Visibility::default(),
                        ChildOf(entity),
                    ))
                    .id()
            };
            let parts = ChunkParts {
                cutout: part("Cut-out faces"),
                translucent: part("Translucent faces"),
            };
            if let Some(cube) = cube {
                commands.entity(parts.translucent).insert(cube);
            }
            commands.entity(entity).insert(parts);
            parts
        }
    };
    show_mesh(
        commands,
        parts.cutout,
        render_only(cutout),
        meshes,
        &material.cutout,
    );
    // Sorting rewrites the indices in the main world's copy.
    let translucent = if translucent_faces.needs_sorting() {
        translucent
    } else {
        render_only(translucent)
    };
    show_mesh(
        commands,
        parts.translucent,
        translucent,
        meshes,
        &material.translucent,
    );
    commands
        .entity(parts.translucent)
        .insert((translucent_faces, SortedFrom::default()));
}

/// The meshes of a piece of a tile of distant land (see `far`), its
/// `cells` from `min` to `max` (excluded): opaque, cut-out and
/// translucent, as a chunk's are, with its sides near the surface drawn
/// whatever's beside them (skirts, which close the gaps between levels of
/// detail; see [`build::Neighborhood::of_piece`]).
pub fn far_piece_meshes(
    cells: &Chunk,
    min: IVec3,
    max: IVec3,
    sky: impl Fn(IVec3) -> u8,
    beside: impl Fn(IVec3) -> Option<bool>,
    content: &Content,
    faces: &model_faces::FaceIndex,
) -> [Mesh; 3] {
    let built = Neighborhood::of_piece(cells, min, max, sky, beside).build(content, faces);
    [built.opaque, built.cutout, built.translucent].map(render_only)
}

/// `mesh`, with its data handed to the GPU and dropped from the main
/// world once it's drawn. Until then (and always, in an app that doesn't
/// render) it's readable as any mesh.
fn render_only(mut mesh: Mesh) -> Mesh {
    mesh.asset_usage = RenderAssetUsages::RENDER_WORLD;
    mesh
}

/// What a chunk mesh sends the GPU, kept beside it for the headless
/// `memory` command: the main world drops the data itself once it's
/// drawn.
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq)]
#[reflect(Component)]
pub struct MeshSize {
    pub vertices: usize,
    /// Of vertex data, and of indices.
    pub vertex_bytes: usize,
    pub index_bytes: usize,
}

impl MeshSize {
    pub fn of(mesh: &Mesh) -> Self {
        Self {
            vertices: mesh.count_vertices(),
            vertex_bytes: mesh.get_vertex_buffer_size(),
            index_bytes: mesh.get_index_buffer_bytes().map_or(0, <[u8]>::len),
        }
    }
}

/// Draws `mesh` on `entity`, or nothing if it has no faces: chunks with
/// nothing visible (all air, or buried) get no mesh, since the renderer
/// warns about meshes with no vertices.
fn show_mesh(
    commands: &mut Commands,
    entity: Entity,
    mesh: Mesh,
    meshes: &mut Assets<Mesh>,
    material: &Handle<VoxelMaterial>,
) {
    let mut part = commands.entity(entity);
    if mesh.count_vertices() > 0 {
        part.insert((
            MeshSize::of(&mesh),
            Mesh3d(meshes.add(mesh)),
            MeshMaterial3d(material.clone()),
        ));
    } else {
        part.remove::<(Mesh3d, MeshMaterial3d<VoxelMaterial>, MeshSize)>();
    }
}

/// How far, in blocks, the eyes can move before a translucent mesh this
/// far away is sorted again: every block nearby, where the order changes
/// most, and every chunk farther out.
fn sort_step(distance: f32) -> i32 {
    if distance < 2.0 * CHUNK_SIZE as f32 {
        1
    } else {
        CHUNK_SIZE as i32
    }
}

/// Where the eyes are, chunk-local (`eye`), rounded to the steps a
/// translucent mesh is sorted at (see [`sort_step`]). Far chunks' steps are
/// staggered by chunk, so crossing a chunk border doesn't sort every one of
/// them on the same frame.
fn sort_position(eye: Vec3, coord: ChunkCoord) -> IVec3 {
    let middle = Vec3::splat(CHUNK_SIZE as f32 / 2.0);
    let step = sort_step(eye.distance(middle));
    let mut state = coord.0.x as u64 ^ (coord.0.y as u64) << 21 ^ (coord.0.z as u64) << 42;
    let bits = splitmix64(&mut state);
    let offset = IVec3::new(bits as i32, (bits >> 16) as i32, (bits >> 32) as i32)
        .rem_euclid(IVec3::splat(step));
    ((eye.floor().as_ivec3() + offset).div_euclid(IVec3::splat(step)) * step) - offset
}

/// Puts each translucent mesh's faces in order, farthest from the local
/// player's eyes first, when it's new or the eyes have moved far enough
/// (see [`sort_position`]). Only the indices change. A mesh whose faces all
/// lie in one plane (open water) never needs it.
///
/// From the eyes, which are where they are this frame by `Update`, rather
/// than the drawn view, whose transform is a frame old here and sways with
/// each step: swaying across a sort boundary would sort again every step.
fn sort_translucent_faces(
    eyes: Query<Eyes, With<LocalPlayer>>,
    mut parts: Query<(&TranslucentFaces, &Mesh3d, &ChildOf, &mut SortedFrom)>,
    coords: Query<&ChunkCoord>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let Ok(eyes) = eyes.single() else {
        return;
    };
    let eyes = eyes.transform().translation;
    for (faces, mesh, parent, mut sorted) in &mut parts {
        if !faces.needs_sorting() {
            continue;
        }
        let Ok(coord) = coords.get(parent.parent()) else {
            continue;
        };
        let eye = (eyes - coord.origin().as_dvec3()).as_vec3();
        let at = sort_position(eye, *coord);
        if sorted.0 == Some(at) {
            continue;
        }
        sorted.0 = Some(at);
        if let Some(mut mesh) = meshes.get_mut(&mesh.0) {
            mesh.insert_indices(faces.indices_from(eye));
        }
    }
}

/// Streaming isn't settled while a chunk that can be drawn hasn't been.
fn unsettle_while_meshing(
    tasks: Query<(), With<MeshTask>>,
    unmeshed: Query<(), (With<Chunk>, Without<Meshed>, Without<AwaitingNeighbours>)>,
    // Absent where nothing streams, as in tests of meshing alone.
    status: Option<ResMut<StreamingStatus>>,
) {
    if let Some(mut status) = status
        && status.settled
        && !(tasks.is_empty() && unmeshed.is_empty())
    {
        status.settled = false;
    }
}

/// Test helpers: running an app until its meshes are built.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::*;

    /// Blocks until every mesh build started so far has finished, so the
    /// next update picks them all up.
    pub fn finish_mesh_tasks(world: &mut World) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut meshes = world.query::<&MeshTask>();
        while !meshes.iter(world).all(MeshTask::is_finished) {
            assert!(
                std::time::Instant::now() < deadline,
                "meshes never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// Where each of a chunk mesh's vertices is in its chunk, unpacked
    /// with the app's model face table.
    pub fn positions(app: &App, mesh: &Mesh) -> Vec<Vec3> {
        let Some(bevy::mesh::VertexAttributeValues::Uint32x4(words)) =
            mesh.attribute(super::ATTRIBUTE_PACKED)
        else {
            panic!("no packed vertices");
        };
        let faces = &app.world().resource::<ModelFaces>().index;
        words
            .iter()
            .map(|w| faces.position(&super::packed::Vertex::unpack(*w)))
            .collect()
    }

    /// Updates the app until no mesh is being built in the background.
    pub fn finish_meshing(app: &mut App) {
        for _ in 0..1000 {
            app.update();
            let mut tasks = app.world_mut().query::<&MeshTask>();
            if tasks.iter(app.world()).next().is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("meshes never finished");
    }
}

#[cfg(test)]
mod tests;
