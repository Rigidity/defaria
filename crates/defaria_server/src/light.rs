//! Block light and sky light, stored per voxel and spread through the world
//! the way Minecraft does it.
//!
//! Every voxel has four light levels from 0 to [`MAX_LIGHT`]: the sky's, and
//! red, green and blue block light. They're independent: each spreads on its
//! own and the shader mixes them.
//!
//! - **Block light** starts at blocks that give off light (their `light` in
//!   the mod files) and drops by one level per block it travels, around
//!   corners but not through opaque blocks, so a level-15 lamp lights blocks
//!   up to 14 away. Nor does it pass through a side a block covers (its
//!   model's `occludes`), in or out, so a slab lets light in from above and
//!   the sides but not through its bottom. Light sources shine out of every
//!   side.
//! - **Sky light** comes down at full strength into the top of each chunk
//!   with no loaded chunk above it (where [`sky::OutsideSky`] says so: in
//!   a world being played, where nothing above stops it, loaded or not,
//!   which [`surface`] keeps track of), and stays at full strength straight down until it
//!   hits an opaque block or a covered side. From every voxel it reaches it
//!   spreads sideways and into caves like block light, dropping by one per
//!   block. The world
//!   has no top, so what's above the loaded chunks is the one thing the
//!   light can't see; `sky` is where that's decided, and
//!   `docs/decisions.md` says why it's done the way it is.
//!
//! Light is kept up to date incrementally by [`propagate`]'s flood fill:
//! when a chunk loads, its own sources, the sky if nothing's above it, and
//! its loaded neighbours' light spread into it (a chunk that arrives
//! [`Prelit`], lit by itself on a loading task, only has its borders to
//! settle), and it takes the outside sky away from the chunk below; when a
//! voxel changes, the light that came through it is taken back and spread
//! again around it. Apart from the sky, a chunk that isn't loaded lets no
//! light through, and a chunk that loads later fills in, so the result
//! doesn't depend on the order chunks load in. Because light reaches less
//! than a chunk's width, a change only ever touches the chunk it's in and
//! the chunks around it, except that sky light falls straight down through
//! any number of open chunks.
//!
//! Chunk meshes bake the light into their vertices (see `meshing`), so a chunk
//! is remeshed when its light, or the light just across its border,
//! changes. Its `ChunkLight` is marked changed for that.
//!
//! Unloading a chunk takes back the light it spread into the chunks around
//! it, as if it had gone dark, and gives the chunk below it the outside sky
//! again. So the light only ever depends on which chunks are loaded and
//! the outside sky. The chunks that lose light that way are at the edge of
//! what's loaded, which isn't drawn.

mod propagate;
pub mod sky;
pub mod surface;

use std::{collections::BTreeSet, sync::Arc};

use bevy::{
    platform::collections::{HashMap, HashSet},
    prelude::*,
};

use defaria_core::light::{
    CHANNELS, ChunkLight, LightSystems, LightTable, MAX_LIGHT, SKY, SkyLight,
};
use defaria_core::{
    content::BlockState,
    world::{
        Chunk, ChunkCoord, ChunkMap, ChunkReader, FluidChanged, PropertiesUpdated, RemeshChunks,
        VoxelChanged, VoxelFluid,
    },
};
pub use propagate::{ChunkStore, LightQueue, light_alone};
use sky::{Sky, SkyAtLoad};
use surface::{Leaf, SurfaceTracker, TopMoved};

use crate::streaming::ChunkLoader;

pub struct LightPlugin;

impl Plugin for LightPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LightTable>()
            .init_resource::<LightQueue>()
            .init_resource::<UnsettledLight>()
            .init_resource::<SkyLight>()
            .init_resource::<Sky>()
            .init_resource::<LoadedColumns>()
            .add_observer(queue_unloaded_chunk)
            .add_observer(forget_unloaded_chunk)
            .add_message::<SurfaceMoved>()
            .add_systems(
                Update,
                (
                    track_surface,
                    queue_loaded_chunks,
                    queue_changed_voxels,
                    propagate_light,
                )
                    .chain()
                    .in_set(LightSystems)
                    .in_set(RemeshChunks),
            );
    }
}

/// A chunk that was spawned with its own light already worked out by
/// [`light_alone`], so only its borders with the chunks around it are left
/// to settle.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct Prelit;

/// The world's surface tracker, when it has one (streaming inserts it
/// with the world, as the [`Sky`] too): told of the loaded chunks and
/// their changes by [`track_surface`].
#[derive(Resource, Clone)]
pub struct Surface(pub Arc<SurfaceTracker>);

/// A chunk's surface leaf, worked out on its loading task, so
/// [`track_surface`] needn't on the main thread. Taken off once it's read.
#[derive(Component, Debug, Clone)]
pub struct LeafAtLoad(pub Leaf);

/// The heights of the loaded chunks in each chunk column, for finding
/// those under a column whose surface moved.
#[derive(Resource, Debug, Default)]
struct LoadedColumns(HashMap<IVec2, BTreeSet<i32>>);

fn forget_unloaded_chunk(
    remove: On<Remove<Chunk>>,
    chunks: Query<&ChunkCoord>,
    mut columns: ResMut<LoadedColumns>,
) {
    let Ok(coord) = chunks.get(remove.entity) else {
        return;
    };
    let column = coord.0.xz();
    if let Some(ys) = columns.0.get_mut(&column) {
        ys.remove(&coord.0.y);
        if ys.is_empty() {
            columns.0.remove(&column);
        }
    }
}

/// The highest voxel that stops the sky moved in some column of this chunk
/// column (see [`surface::TopMoved`]): where the land is in it, which
/// streaming loads by, may have changed.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceMoved(pub IVec2);

/// Keeps the [`Surface`] up to date with the loaded chunks, as they spawn
/// and their voxels change in ways light sees, and queues the light where
/// the sky from outside starts or stops shining into a loaded chunk as a
/// result: one whose top layer takes it (no chunk loaded above) under a
/// column whose highest stop moved past it.
fn track_surface(
    mut commands: Commands,
    surface: Option<Res<Surface>>,
    added: Query<(Entity, &ChunkCoord, &Chunk, Option<&LeafAtLoad>), Added<Chunk>>,
    mut changes: MessageReader<VoxelChanged>,
    mut updates: MessageReader<PropertiesUpdated>,
    mut fluid_changes: MessageReader<FluidChanged>,
    table: Res<LightTable>,
    map: Res<ChunkMap>,
    chunks: Query<&'static Chunk>,
    mut columns: ResMut<LoadedColumns>,
    mut queue: ResMut<LightQueue>,
    mut surface_moved: MessageWriter<SurfaceMoved>,
) {
    for (_, coord, ..) in &added {
        let column = columns.0.entry(coord.0.xz()).or_default();
        column.insert(coord.0.y);
    }
    let Some(surface) = surface else {
        changes.clear();
        updates.clear();
        fluid_changes.clear();
        return;
    };
    let mut moved = Vec::new();
    for (entity, coord, chunk, leaf) in &added {
        let leaf = match leaf {
            Some(leaf) => {
                commands.entity(entity).remove::<LeafAtLoad>();
                leaf.0.clone()
            }
            None => Leaf::of(chunk, &table),
        };
        moved.extend(surface.0.set_leaf(coord.0, leaf));
    }
    let reader = ChunkReader::new(&map, &chunks);
    let positions = relit(
        &mut changes,
        &mut updates,
        &mut fluid_changes,
        &table,
        &reader,
    );
    let columns_changed: HashSet<(IVec3, i32, i32)> = positions
        .into_iter()
        .map(|pos| {
            let (coord, local) = ChunkCoord::split(pos);
            (coord.0, local.x, local.z)
        })
        .collect();
    for (coord, x, z) in columns_changed {
        let Some(chunk) = map.get(ChunkCoord(coord)).and_then(|e| chunks.get(e).ok()) else {
            continue;
        };
        let height = Leaf::column(chunk, x, z, &table);
        moved.extend(surface.0.set_column(coord, x, z, height));
    }
    let mut moved_columns: Vec<IVec2> = moved.iter().map(|moved| moved.column).collect();
    moved_columns.sort_by_key(|column| column.to_array());
    moved_columns.dedup();
    surface_moved.write_batch(moved_columns.into_iter().map(SurfaceMoved));
    for moved in moved {
        let loaded = columns.0.get(&moved.column);
        queue_moved_top(moved, loaded, &*surface.0, &mut queue);
    }
}

/// Queues the light for the loaded chunks under a column whose highest
/// stop moved (the heights of those loaded in its chunk column, `loaded`)
/// that take the sky from outside there (with no chunk loaded above them)
/// and whose answer changed with it.
pub(crate) fn queue_moved_top(
    moved: TopMoved,
    loaded: Option<&BTreeSet<i32>>,
    sky: &dyn sky::OutsideSky,
    queue: &mut LightQueue,
) {
    let size = defaria_core::world::CHUNK_SIZE as i32;
    let (low, high) = (moved.before.min(moved.after), moved.before.max(moved.after));
    // The chunks whose top layer is under one of the two and not the
    // other: those with their next chunk up starting between them.
    let (from, to) = (low.div_euclid(size), high.div_euclid(size) - 1);
    let Some(ys) = loaded.filter(|_| from <= to) else {
        return;
    };
    for &y in ys.range(from..=to) {
        if ys.contains(&(y + 1)) {
            continue;
        }
        let coord = IVec3::new(moved.column.x, y, moved.column.y);
        let shone = moved.before < (y + 1) * size;
        let shines = sky.shines_into(coord, moved.x, moved.z);
        if shone != shines {
            queue.outside_sky_changed(coord, moved.x, moved.z, shines);
        }
    }
}

/// Queues the light for chunks that just loaded: their own sources, the sky
/// if nothing's loaded above them, and their loaded neighbours' light, or
/// for [`Prelit`] chunks only the light across their borders, and the
/// sky from outside where it's changed since they were lit.
fn queue_loaded_chunks(
    chunks: Query<
        (
            &ChunkCoord,
            &Chunk,
            &ChunkLight,
            Has<Prelit>,
            Option<&SkyAtLoad>,
        ),
        Added<Chunk>,
    >,
    lights: Query<(&Chunk, &ChunkLight)>,
    map: Res<ChunkMap>,
    table: Res<LightTable>,
    sky: Res<Sky>,
    mut queue: ResMut<LightQueue>,
) {
    for (coord, chunk, light, prelit, at_load) in &chunks {
        let neighbour = |c| lights.get(map.get(ChunkCoord(c))?).ok();
        if let Some(SkyAtLoad(mask)) = at_load
            && neighbour(coord.0 + IVec3::Y).is_none()
        {
            for z in 0..16 {
                for x in 0..16 {
                    let shines = sky.shines_into(coord.0, x, z);
                    if shines != mask.shines_into(x, z) {
                        queue.outside_sky_changed(coord.0, x, z, shines);
                    }
                }
            }
        }
        if prelit {
            // Its light has the sky it was lit with, which `cover` takes
            // away if a chunk above is loaded, even where that's changed.
            let snapshot = at_load.map(|SkyAtLoad(mask)| sky::Snapshot {
                chunk: coord.0,
                mask: *mask,
                sky: &**sky,
            });
            let lit_with: &dyn sky::OutsideSky = match &snapshot {
                Some(snapshot) => snapshot,
                None => &**sky,
            };
            queue.lit_chunk_loaded(coord.0, chunk, light, &table, lit_with, neighbour);
        } else {
            queue.chunk_loaded(coord.0, chunk, &table, &**sky, neighbour);
        }
    }
}

/// Takes away the light an unloaded chunk gave the chunks around it, and
/// gives the chunk below it the outside sky again.
fn queue_unloaded_chunk(
    remove: On<Remove<Chunk>>,
    chunks: Query<(&ChunkCoord, &ChunkLight)>,
    map: Res<ChunkMap>,
    sky: Res<Sky>,
    mut queue: ResMut<LightQueue>,
) {
    if let Ok((coord, light)) = chunks.get(remove.entity) {
        let loaded = |c| map.get(ChunkCoord(c)).is_some_and(|e| e != remove.entity);
        queue.chunk_unloaded(coord.0, light, &**sky, loaded);
    }
}

/// Queues the light around every voxel that changed, and every one whose
/// properties or fluid changed in a way light sees.
fn queue_changed_voxels(
    mut changes: MessageReader<VoxelChanged>,
    mut updates: MessageReader<PropertiesUpdated>,
    mut fluid_changes: MessageReader<FluidChanged>,
    table: Res<LightTable>,
    map: Res<ChunkMap>,
    chunks: Query<&'static Chunk>,
    mut queue: ResMut<LightQueue>,
) {
    let reader = ChunkReader::new(&map, &chunks);
    for pos in relit(
        &mut changes,
        &mut updates,
        &mut fluid_changes,
        &table,
        &reader,
    ) {
        queue.voxel_changed(pos);
    }
}

/// Where voxels changed in a way light sees: every one whose block
/// changed, and every one whose properties or fluid changed so.
fn relit(
    changes: &mut MessageReader<VoxelChanged>,
    updates: &mut MessageReader<PropertiesUpdated>,
    fluid_changes: &mut MessageReader<FluidChanged>,
    table: &LightTable,
    reader: &ChunkReader,
) -> Vec<IVec3> {
    // A property update keeps the block, so its `fluid_room`, which is
    // the block's and the same in every state: whether fluid fills the
    // voxel can't change with it. If room ever varies by state, compare
    // `same_fluid_light` for the voxel's fluid here too.
    let updated = updates
        .read()
        .filter(|update| !table.same_light(update.before, update.after))
        .map(|update| update.pos);
    // Only another fluid matters to light, or the fluid filling its voxel
    // or no longer filling it, not every unit more or less of one.
    let block = |pos: IVec3| reader.get(pos).unwrap_or(BlockState::AIR);
    let amount = |fluid: Option<VoxelFluid>| fluid.map(|fluid| (fluid.kind, fluid.amount));
    let fluids = fluid_changes
        .read()
        .filter(|change| {
            !table.same_fluid_light(
                block(change.pos),
                amount(change.before),
                amount(change.after),
            )
        })
        .map(|change| change.pos);
    changes
        .read()
        .map(|change| change.pos)
        .chain(updated)
        .chain(fluids)
        .collect()
}

/// The chunks, for the flood fill: change detection is left alone, and the
/// chunks whose light changed are marked afterwards.
struct EcsChunks<'a, 'w, 's> {
    map: &'a ChunkMap,
    chunks: &'a mut Query<'w, 's, (&'static Chunk, &'static mut ChunkLight)>,
}

impl ChunkStore for EcsChunks<'_, '_, '_> {
    fn with_chunk(&mut self, coord: IVec3, f: impl FnOnce(&Chunk, &mut ChunkLight)) -> bool {
        let Some(entity) = self.map.get(ChunkCoord(coord)) else {
            return false;
        };
        let Ok((chunk, mut light)) = self.chunks.get_mut(entity) else {
            return false;
        };
        f(chunk, light.bypass_change_detection());
        true
    }

    fn is_loaded(&self, coord: IVec3) -> bool {
        self.map.get(ChunkCoord(coord)).is_some()
    }
}

/// About how many voxels the flood fill looks at in a frame (see
/// [`LightQueue::run_for`]): a few milliseconds' work. A big edit (a
/// `fill`, an explosion) is relit over the frames after it, nearest the
/// players first, rather than all in its own frame.
pub const LIGHT_STEPS_PER_FRAME: usize = 250_000;

/// The chunks whose light changed but may change again, as work queued
/// near them is still to be done; their clients are told once it's done.
#[derive(Resource, Debug, Default)]
pub struct UnsettledLight(HashSet<IVec3>);

/// Runs the flood fill for a frame's share of what's queued
/// ([`LIGHT_STEPS_PER_FRAME`], nearest the players first), then marks the
/// chunks whose meshes show light that changed, once there's nothing left
/// queued around them: a chunk whose light is half done (taken away and
/// not spread back yet) isn't sent or remeshed, which would flicker.
pub fn propagate_light(
    mut queue: ResMut<LightQueue>,
    mut unsettled: ResMut<UnsettledLight>,
    table: Res<LightTable>,
    sky: Res<Sky>,
    map: Res<ChunkMap>,
    loaders: Query<&GlobalTransform, With<ChunkLoader>>,
    mut chunks: Query<(&'static Chunk, &'static mut ChunkLight)>,
) {
    if queue.is_empty() && unsettled.0.is_empty() {
        return;
    }
    let near: Vec<IVec3> = loaders
        .iter()
        .map(|transform| {
            ChunkCoord::split(transform.translation().floor().as_ivec3())
                .0
                .0
        })
        .collect();
    let remesh = queue.run_for(
        &mut EcsChunks {
            map: &map,
            chunks: &mut chunks,
        },
        &table,
        &**sky,
        LIGHT_STEPS_PER_FRAME,
        &near,
    );
    unsettled.0.extend(remesh);
    for coord in settled(&unsettled.0, &queue.busy()) {
        unsettled.0.remove(&coord);
        if let Some(entity) = map.get(ChunkCoord(coord))
            && let Ok((_, mut light)) = chunks.get_mut(entity)
        {
            light.set_changed();
        }
    }
}

/// The chunks of `unsettled` whose light is done: no work in `busy` is
/// queued near them, nor near any unsettled chunk around them. A chunk's
/// mesh reads the light across its borders, so a chunk goes with all those
/// around it whose light changed, not before them: drawn against a
/// neighbour's light that hasn't been sent yet, its edge would show a
/// seam.
fn settled(unsettled: &HashSet<IVec3>, busy: &HashSet<IVec3>) -> Vec<IVec3> {
    let mut ready: HashSet<IVec3> = unsettled
        .iter()
        .copied()
        .filter(|&coord| !propagate::work_near(busy, coord))
        .collect();
    loop {
        let held: Vec<IVec3> = ready
            .iter()
            .copied()
            .filter(|&coord| {
                around(coord).any(|next| unsettled.contains(&next) && !ready.contains(&next))
            })
            .collect();
        if held.is_empty() {
            return ready.into_iter().collect();
        }
        for coord in held {
            ready.remove(&coord);
        }
    }
}

/// The chunks around `coord` (and it).
fn around(coord: IVec3) -> impl Iterator<Item = IVec3> {
    (-1..=1).flat_map(move |x| {
        (-1..=1).flat_map(move |y| (-1..=1).map(move |z| coord + IVec3::new(x, y, z)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::patch_app;
    use bevy::ecs::system::RunSystemOnce;
    use defaria_core::{
        content::{BlockState, Content, block, fixture},
        testing::{ChunkMapPlugin, test_content},
        world::{CHUNK_SIZE, Voxels},
    };

    /// A chunk whose light is done goes once no work is queued near it,
    /// and not before the unsettled chunks around it go too, however far
    /// that reaches; chunks apart from the work go at once.
    #[test]
    fn settled_chunks_go_with_their_unsettled_neighbours() {
        let set = |coords: &[[i32; 3]]| -> HashSet<IVec3> {
            coords.iter().map(|&c| IVec3::from_array(c)).collect()
        };
        let unsettled = set(&[[0, 0, 0], [1, 0, 0], [2, 0, 0], [3, 0, 0], [9, 0, 0]]);
        // Work in chunk 4: chunk 3 is near it, so 2 waits for 3, and 1
        // for 2, and 0 for 1. Chunk 9 is apart.
        let mut ready = settled(&unsettled, &set(&[[4, 0, 0]]));
        ready.sort_by_key(|c| c.to_array());
        assert_eq!(ready, [IVec3::new(9, 0, 0)]);
        // Done: they all go.
        assert_eq!(settled(&unsettled, &HashSet::new()).len(), 5);
        // Work two chunks from 3: only that far waits.
        let unsettled = set(&[[0, 0, 0], [1, 0, 0]]);
        let ready = settled(&unsettled, &set(&[[3, 0, 0]]));
        assert_eq!(ready.len(), 2);
    }

    /// The terrain and its light, with no rendering.
    fn app() -> App {
        patch_app(fixture().clone())
    }

    fn set(app: &mut App, pos: IVec3, state: BlockState) {
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                assert!(voxels.set(pos, state));
            })
            .unwrap();
        app.update();
    }

    /// When the chunk's light last changed, which is what redraws it.
    fn relit(app: &App, coord: IVec3) -> Option<bevy::ecs::change_detection::Tick> {
        let entity = app.world().resource::<ChunkMap>().get(ChunkCoord(coord))?;
        app.world()
            .entity(entity)
            .get_change_ticks::<ChunkLight>()
            .map(|ticks| ticks.changed)
    }

    /// Lava arriving in a voxel's fluid, as flow moves it with no block
    /// changing, lights what's around it, and its light goes when it
    /// drains away.
    #[test]
    fn fluid_coming_and_going_relights() {
        let mut app = app();
        // High in the air, where the terrain doesn't reach.
        let pos = IVec3::new(40, 56, 40);
        let set_fluid = |app: &mut App, fluid: Option<VoxelFluid>| {
            app.world_mut()
                .run_system_once(move |mut voxels: Voxels| {
                    assert!(voxels.flow_fluid(pos, fluid));
                })
                .unwrap();
            app.update();
            let (coord, local) = ChunkCoord::split(pos + IVec3::X);
            let entity = app.world().resource::<ChunkMap>().get(coord).unwrap();
            app.world()
                .get::<ChunkLight>(entity)
                .unwrap()
                .at(local)
                .block()[0]
        };
        let lava = fixture().state(block("lava")).light[0];
        assert_eq!(
            set_fluid(&mut app, VoxelFluid::of(block("lava"), 300)),
            lava - 1
        );
        assert_eq!(set_fluid(&mut app, None), 0);
    }

    /// Only a change of fluid that light sees queues light work: another
    /// fluid, water coming or going, since it dims light (its
    /// `light_filter`), water filling its voxel or no longer filling it,
    /// or part-full water crossing a step of how much it dims the light
    /// it passes on; not every unit more or less of one.
    #[test]
    fn fluid_changes_queue_light_only_for_another_fluid() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(LightTable::new(fixture()))
            .init_resource::<ChunkMap>()
            .init_resource::<Sky>()
            .init_resource::<LightQueue>()
            .init_resource::<UnsettledLight>()
            .add_message::<VoxelChanged>()
            .add_message::<PropertiesUpdated>()
            .add_message::<FluidChanged>()
            .add_systems(Update, queue_changed_voxels);
        let mut send = |before: Option<(&str, u16)>, after: Option<(&str, u16)>| {
            let fluid = |f: Option<(&str, u16)>| f.and_then(|(id, n)| VoxelFluid::of(block(id), n));
            app.world_mut().write_message(FluidChanged {
                pos: IVec3::ZERO,
                cause: defaria_core::world::FluidCause::Flowed,
                before: fluid(before),
                after: fluid(after),
            });
            app.update();
            let queued = !app.world().resource::<LightQueue>().is_empty();
            app.world_mut().insert_resource(LightQueue::default());
            queued
        };
        assert!(send(None, Some(("lava", 300))));
        assert!(send(Some(("lava", 300)), Some(("water", 300))));
        assert!(send(Some(("lava", 300)), None));
        assert!(!send(Some(("lava", 300)), Some(("lava", 900))));
        assert!(
            !send(Some(("water", 300)), Some(("water", 600))),
            "both dim one"
        );
        assert!(
            !send(Some(("water", 100)), Some(("water", 200))),
            "both films"
        );
        assert!(
            send(Some(("water", 300)), Some(("water", 900))),
            "dims one more"
        );
        assert!(send(None, Some(("water", 1000))), "water dims light");
        assert!(send(Some(("water", 900)), Some(("water", 1000))), "filling");
        assert!(
            send(Some(("water", 1000)), Some(("water", 900))),
            "no longer"
        );
        assert!(
            !send(Some(("lava", 300)), Some(("lava", 1000))),
            "lava doesn't dim"
        );
    }

    /// A lamp's light reaching into a chunk its edit didn't touch changes
    /// that chunk's light too (so it's redrawn); chunks out of reach keep
    /// theirs untouched.
    #[test]
    fn light_changes_reach_the_chunks_they_light() {
        let mut app = app();
        // High in the air, where the terrain doesn't reach: a stone in the
        // middle of one chunk, and a lamp 3 voxels into the next.
        let (lit, lamp_chunk) = (IVec3::new(1, 3, 2), IVec3::new(2, 3, 2));
        let origin = |coord: IVec3| coord * CHUNK_SIZE as i32;
        set(&mut app, origin(lit) + IVec3::splat(8), block("stone"));
        let before = relit(&app, lit).expect("the stone's chunk is lit");
        let far = IVec3::new(7, 0, 7);
        let far_before = relit(&app, far);
        assert!(far_before.is_some());

        let lamp = origin(lamp_chunk) + IVec3::new(3, 8, 8);
        set(&mut app, lamp, block("red_lamp"));
        let entity = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(lit))
            .unwrap();
        let light = app.world().get::<ChunkLight>(entity).unwrap();
        assert!(
            light.at(IVec3::new(9, 8, 8)).block()[0] > 0,
            "the light got there"
        );
        assert_ne!(
            relit(&app, lit),
            Some(before),
            "lit chunk's light unchanged"
        );
        assert_eq!(relit(&app, far), far_before, "far chunk's light changed");
    }

    /// The sky shining into nothing from outside the loaded chunks.
    struct NoSky;

    impl sky::OutsideSky for NoSky {
        fn shines_into(&self, _: IVec3, _: i32, _: i32) -> bool {
            false
        }
    }

    /// A chunk lit on a task under open sky that spawns once the sky
    /// above it has gone (built over while it waited) under a chunk
    /// already loaded loses the sky it was lit with: the chunk above
    /// covers what it recorded, not what the sky says now.
    #[test]
    fn a_chunk_lit_under_a_sky_since_gone_loses_it_under_a_loaded_chunk() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .add_plugins((ChunkMapPlugin, LightPlugin))
            .add_message::<VoxelChanged>()
            .add_message::<PropertiesUpdated>()
            .add_message::<FluidChanged>()
            .insert_resource(Sky(std::sync::Arc::new(NoSky)));
        let table = LightTable::new(fixture());
        let (below, above) = (IVec3::ZERO, IVec3::Y);
        let spawn = |app: &mut App,
                     coord: IVec3,
                     chunk: Chunk,
                     extra: Option<(ChunkLight, sky::SkyMask)>| {
            app.world_mut()
                .run_system_once(move |mut commands: Commands, mut map: ResMut<ChunkMap>| {
                    let entity = defaria_core::world::spawn_chunk(
                        &mut commands,
                        &mut map,
                        ChunkCoord(coord),
                        chunk.clone(),
                        (),
                    );
                    if let Some((light, mask)) = extra.clone() {
                        commands
                            .entity(entity)
                            .insert((light, Prelit, SkyAtLoad(mask)));
                    }
                })
                .unwrap();
            app.update();
            crate::testing::settle_light(app);
        };
        spawn(&mut app, above, Chunk::default(), None);
        let open = sky::AssumeOpenSky;
        let chunk = Chunk::default();
        let light = light_alone(&[(below, &chunk)], &table, &open)
            .pop()
            .unwrap();
        assert_eq!(light.at(IVec3::new(3, 15, 3)).sky(), MAX_LIGHT);
        let mask = sky::SkyMask::of(&open, below);
        spawn(&mut app, below, chunk, Some((light, mask)));
        let entity = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(below))
            .unwrap();
        let light = app.world().get::<ChunkLight>(entity).unwrap();
        assert_eq!(light.at(IVec3::new(3, 15, 3)).sky(), 0);
    }

    /// A chunk lit on a task with the sky it saw then spawns at the top of
    /// what's loaded with the sky as it is now: under a roof built while it
    /// waited it's dark at its top, and where a roof went it's lit.
    #[test]
    fn a_chunk_spawning_at_the_top_takes_the_sky_as_it_is_now() {
        let open = sky::AssumeOpenSky;
        for (lit_with, now, expected) in [
            (
                &open as &dyn sky::OutsideSky,
                Sky(std::sync::Arc::new(NoSky)),
                0,
            ),
            (&NoSky as &dyn sky::OutsideSky, Sky::default(), MAX_LIGHT),
        ] {
            let mut app = App::new();
            app.add_plugins(MinimalPlugins)
                .insert_resource(fixture().clone())
                .add_plugins((ChunkMapPlugin, LightPlugin))
                .add_message::<VoxelChanged>()
                .add_message::<PropertiesUpdated>()
                .add_message::<FluidChanged>()
                .insert_resource(now);
            let table = LightTable::new(fixture());
            let chunk = Chunk::default();
            let light = light_alone(&[(IVec3::ZERO, &chunk)], &table, lit_with)
                .pop()
                .unwrap();
            let mask = sky::SkyMask::of(lit_with, IVec3::ZERO);
            app.world_mut()
                .run_system_once(move |mut commands: Commands, mut map: ResMut<ChunkMap>| {
                    let extra = (light.clone(), Prelit, SkyAtLoad(mask));
                    let coord = ChunkCoord(IVec3::ZERO);
                    defaria_core::world::spawn_chunk(
                        &mut commands,
                        &mut map,
                        coord,
                        chunk.clone(),
                        extra,
                    );
                })
                .unwrap();
            app.update();
            crate::testing::settle_light(&mut app);
            let entity = app
                .world()
                .resource::<ChunkMap>()
                .get(ChunkCoord(IVec3::ZERO))
                .unwrap();
            let light = app.world().get::<ChunkLight>(entity).unwrap();
            for y in [15, 0] {
                assert_eq!(light.at(IVec3::new(3, y, 3)).sky(), expected, "y {y}");
            }
        }
    }

    /// The fixture and a lamp lit in one state only.
    fn with_switched_lamp() -> Content {
        test_content(&[(
            "blocks/switched.json5",
            r#"{ properties: { lit: ["false", "true"], tint: ["a", "b"] },
                 model: "fixture:cube", textures: { all: "fixture:red_lamp" },
                 variants: [{ when: { lit: "true" }, light: [15, 15, 15] }] }"#,
        )])
    }

    /// A lamp turned on and off by updating its properties, as the engine
    /// or a script does, lights and darkens the voxels around it.
    #[test]
    fn property_updates_relight() {
        let content = with_switched_lamp();
        let state = |lit| {
            content
                .block_state("test:switched", &[("lit", lit)])
                .unwrap()
        };
        let mut app = patch_app(content.clone());

        // High in the air, inside a chunk, where the terrain doesn't reach.
        let lamp = IVec3::new(1, 3, 2) * CHUNK_SIZE as i32 + IVec3::splat(8);
        set(&mut app, lamp, state("false"));
        let beside = |app: &mut App| {
            let (coord, local) = ChunkCoord::split(lamp + IVec3::X);
            let entity = app.world().resource::<ChunkMap>().get(coord).unwrap();
            app.world()
                .get::<ChunkLight>(entity)
                .unwrap()
                .at(local)
                .block()
        };
        let update = |app: &mut App, to| {
            app.world_mut()
                .run_system_once(move |mut voxels: Voxels| assert!(voxels.update(lamp, to)))
                .unwrap();
            app.update();
        };
        assert_eq!(beside(&mut app), [0; 3]);
        update(&mut app, state("true"));
        assert_eq!(beside(&mut app), [14; 3]);
        update(&mut app, state("false"));
        assert_eq!(beside(&mut app), [0; 3]);
    }

    /// Only updates that change how a voxel lets light through or what it
    /// gives off queue any light work.
    #[test]
    fn updates_light_doesnt_see_queue_nothing() {
        let content = with_switched_lamp();
        let state = |lit, tint| {
            content
                .block_state("test:switched", &[("lit", lit), ("tint", tint)])
                .unwrap()
        };
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(LightTable::new(&content))
            .add_plugins(ChunkMapPlugin)
            .init_resource::<Sky>()
            .init_resource::<LightQueue>()
            .init_resource::<UnsettledLight>()
            .add_message::<VoxelChanged>()
            .add_message::<PropertiesUpdated>()
            .add_message::<FluidChanged>()
            .add_systems(Update, queue_changed_voxels);
        let mut send = |before, after| {
            app.world_mut().write_message(PropertiesUpdated {
                pos: IVec3::ZERO,
                before,
                after,
                displaced: None,
            });
            app.update();
            let queued = !app.world().resource::<LightQueue>().is_empty();
            app.world_mut().insert_resource(LightQueue::default());
            queued
        };
        assert!(!send(state("false", "a"), state("false", "b")));
        assert!(!send(state("true", "a"), state("true", "b")));
        assert!(send(state("false", "a"), state("true", "a")));
    }
}
