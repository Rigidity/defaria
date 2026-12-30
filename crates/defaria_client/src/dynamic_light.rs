//! Lights that move: anything with a [`DynamicLight`] and a transform.
//!
//! Dynamic lights aren't baked into the chunks' light like block light
//! (that would remesh the chunks around a light every time it crossed a
//! block). The shader lights each pixel from them directly, with the same
//! falloff as block light. Distance takes levels from the peak, keeping
//! the tint. The brighter contribution wins per channel after falloff.
//! Each is also spread through the voxels around it
//! by block light's rules, a box of [`Reach`] the shader reads, so it
//! stops at walls (and the covered sides of blocks that aren't whole, such
//! as slabs), is dimmed by water and goes around corners. That's spread
//! again whenever the light moves, its levels change or the chunks around
//! it do. Faces turned away from a light don't get it.
//!
//! A light is a blend of what's spread from the middles of the voxels
//! around it ([`reach`]), each kept while the light's near it. A moving
//! light is spread on a task, so it costs the frame next to nothing: what
//! one frame starts, the next one shows. Only that is a
//! frame old. The light itself is drawn where it is, so it doesn't lag
//! behind its player. What would show for that frame, such as a block
//! broken beside it, is waited for ([`Kept::refresh`]).
//!
//! Only the [`MAX_DYNAMIC_LIGHTS`] nearest the camera are drawn.
//!
//! The item in the local player's hand gives off light: its own `light`,
//! or its block's (a torch, a lamp), while they have one or play in
//! creative ([`light_the_held_item`], a [`HeldItemLight`] at the
//! eyes). [`held_light`] is a light of any levels in the hand, as the
//! headless runner's `player-light` puts there, apart from the item's.

pub(crate) mod reach;

use std::sync::{Arc, OnceLock};

use bevy::{
    asset::RenderAssetUsages,
    math::I64Vec3,
    platform::collections::HashMap,
    prelude::*,
    render::storage::ShaderBuffer,
    tasks::{ComputeTaskPool, Task, block_on},
};

use reach::{FLOOD_MARGIN, Flood, MOVED, PARTS, Reach, in_parts, starts};

use crate::{
    fly_camera::EyeView,
    replication::Replica,
    voxel_material::{BlockMaterial, GpuDynamicLight, Lighting, MAX_DYNAMIC_LIGHTS},
};
use defaria_core::{
    content::Content,
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    inventory::Inventory,
    light::{Crossing, LightTable, Lit, SkyLight},
    player::{EYE_HEIGHT, LocalPlayer, Player, SIZE},
    profile::{self, Area},
    replication::{HandLight, Kind},
    streaming::StreamingSettings,
    world::{CHUNK_SIZE, Chunk, ChunkCoord, ChunkMap},
    worn::{self, Worn},
};

pub struct DynamicLightPlugin;

impl Plugin for DynamicLightPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SkyLight>()
            .add_systems(
                Update,
                (
                    (light_the_held_item, hold_lights_at_the_eyes).chain(),
                    light_the_replicas_hands.after(crate::replication::TakeEntities),
                ),
            )
            .add_systems(
                PostUpdate,
                // After transforms propagate, so lights are drawn where
                // they are this frame.
                update_lighting.after(TransformSystems::Propagate),
            );
    }
}

/// A light that moves with its entity.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub struct DynamicLight {
    /// Red, green and blue levels, 0 to 15, as for a block's `light`: the
    /// brightest gives the reach. Equipment carries its sources separately.
    pub levels: Vec3,
    pub on: bool,
}

/// Marks a light a player holds.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct HeldLight;

/// Marks the light the item in the local player's hand gives off.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct HeldItemLight;

/// The light the local player gives off, by what's in their hand (its item's
/// `light`, or that of the item's block, if they have any of it, or play in
/// creative, where there's always more) and what they wear ([`worn::light`]),
/// as one [`HeldItemLight`] at the eyes. Changed, or taken away, as those
/// do.
fn light_the_held_item(
    mut commands: Commands,
    content: Res<Content>,
    player: Option<
        Single<
            (
                Entity,
                &Hotbar,
                &ActiveSlot,
                Option<&Inventory>,
                Option<&GameMode>,
                Option<&Worn>,
            ),
            With<LocalPlayer>,
        >,
    >,
    mut lights: Query<(Entity, &mut DynamicLight, &mut HandLight), With<HeldItemLight>>,
) {
    let levels = player.as_ref().and_then(|player| {
        let (_, hotbar, active, inventory, mode, worn) = **player;
        let mode = mode.copied().unwrap_or_default();
        let light = worn::light(&content, hotbar, *active, inventory, mode, worn);
        (light != HandLight::default())
            .then(|| (Vec3::from_array(light.emission().map(f32::from)), light))
    });
    let mut current = lights.iter_mut();
    match (levels, current.next()) {
        (Some((levels, hand)), Some((_, mut light, mut sources))) => {
            light.set_if_neq(DynamicLight { levels, on: true });
            sources.set_if_neq(hand);
        }
        (Some((levels, hand)), None) => {
            let (player, ..) = **player.as_ref().expect("a light needs a player");
            commands.spawn((
                Name::new("Held Item Light"),
                HeldItemLight,
                hand,
                DynamicLight { levels, on: true },
                Transform::from_xyz(0.0, EYE_HEIGHT as f32, 0.0),
                ChildOf(player),
            ));
        }
        (None, Some((entity, ..))) => commands.entity(entity).despawn(),
        (None, None) => {}
    }
}

/// Keeps the lights a player holds at its eyes, as high as they're drawn
/// this frame: lower while it sneaks, low while it swims flat, so a light
/// held in a tunnel a block high is in the tunnel, not the rock above.
fn hold_lights_at_the_eyes(
    players: Query<&Player>,
    mut lights: Query<(&ChildOf, &mut Transform), Or<(With<HeldLight>, With<HeldItemLight>)>>,
) {
    for (parent, mut transform) in &mut lights {
        if let Ok(player) = players.get(parent.parent()) {
            let y = player.drawn_eye_height as f32;
            if transform.translation.y != y {
                transform.translation.y = y;
            }
        }
    }
}

/// Marks the light another player's hand gives off: a child of its
/// replica, at its eyes.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct ReplicaHandLight;

/// Lights the world around other players from what their hands give off
/// ([`HandLight`], as the server says), and around items put down: a
/// [`ReplicaHandLight`] at a replica's eyes, or just over the item, while
/// it's any, changed with it.
fn light_the_replicas_hands(
    mut commands: Commands,
    hands: Query<(Entity, &Replica, &HandLight, Option<&Children>), Changed<HandLight>>,
    mut lights: Query<
        (&mut DynamicLight, &mut HandLight),
        (With<ReplicaHandLight>, Without<Replica>),
    >,
) {
    for (replica, shown, hand, children) in &hands {
        let current = children
            .into_iter()
            .flatten()
            .copied()
            .find(|child| lights.contains(*child));
        let levels = Vec3::from_array(hand.emission().map(f32::from));
        match (levels != Vec3::ZERO, current) {
            (true, Some(light)) => {
                if let Ok((mut light, mut sources)) = lights.get_mut(light) {
                    *sources = *hand;
                    light.levels = levels;
                }
            }
            (true, None) => {
                let height = match shown.kind {
                    // The middle of the voxel it lies in.
                    Kind::Laid(_) => 0.5,
                    // From the figure's middle, where it's drawn.
                    _ => (EYE_HEIGHT - SIZE.y / 2.0) as f32,
                };
                commands.spawn((
                    Name::new("Replica Hand Light"),
                    ReplicaHandLight,
                    *hand,
                    DynamicLight { levels, on: true },
                    Transform::from_xyz(0.0, height, 0.0),
                    ChildOf(replica),
                ));
            }
            (false, Some(light)) => commands.entity(light).despawn(),
            (false, None) => {}
        }
    }
}

/// A light of `levels` held at eye height: spawn it as a child of a
/// player.
pub fn held_light(levels: Vec3) -> impl Bundle {
    (
        Name::new("Held Light"),
        HeldLight,
        DynamicLight { levels, on: true },
        Transform::from_xyz(0.0, EYE_HEIGHT as f32, 0.0),
    )
}

/// What a light is spread from: while it's the same, so is its reach.
#[derive(Debug, Clone, PartialEq)]
struct Basis {
    /// Where it is, in parts of a block ([`in_parts`]).
    at: I64Vec3,
    /// Its longest visual reach, rounded up.
    levels: u8,
    covered: Covered,
}

/// A light's [`Reach`] as last spread, and what's kept to spread it again.
#[derive(Debug)]
struct Spread {
    /// What it was last spread from, or is being.
    basis: Basis,
    snapshot: Arc<Snapshot>,
    /// The spread from `basis`, until it's in `reach` and `floods`.
    task: Option<Task<(Reach, Vec<Arc<Flood>>)>>,
    reach: Reach,
    /// What `reach` is a blend of.
    floods: Vec<Arc<Flood>>,
    /// Changes each time the reach does, so the buffer is rebuilt only
    /// then.
    generation: u64,
}

/// What's kept between frames: each drawn light's spread, the light rules
/// for the content they were built from, and which spreads the buffer
/// holds, and the lighting the other does.
#[derive(Default)]
struct Kept {
    table: Option<Arc<LightTable>>,
    /// The chunks the lights' boxes cover, as light sees them.
    chunks: HashMap<Entity, Arc<LitChunk>>,
    spreads: HashMap<Entity, Spread>,
    generation: u64,
    in_buffer: Vec<u64>,
    lighting: Option<Lighting>,
}

impl Kept {
    /// Brings the spreads of the `drawn` lights up to date, and forgets the
    /// rest. First those the last frame started are taken; they've had a
    /// frame, so there's seldom any wait. Then each light that's moved,
    /// changed its levels, or whose box covers a chunk that changed, loaded
    /// or went is spread again, for the next frame to take.
    ///
    /// Until then a light is drawn where it is now with the reach of where
    /// it was, which nobody sees after a step. It's waited for where they
    /// would: a light that's new, brighter or [`MOVED`] too far would show
    /// dark edges, one coming out of rock (its player flying through it)
    /// would light nothing, and one beside a block that changed would leave what
    /// that uncovered dark for a frame. All of them are new when the content
    /// (so the light rules) changed.
    fn refresh(
        &mut self,
        drawn: &[(Entity, DynamicLight, Vec3)],
        offset: IVec3,
        content: &Res<Content>,
        map: &ChunkMap,
        chunks: &Query<Ref<Chunk>>,
    ) {
        if content.is_changed() {
            self.table = None;
            self.chunks.clear();
            self.spreads.clear();
        }
        let table = self
            .table
            .get_or_insert_with(|| Arc::new(LightTable::new(content)))
            .clone();
        self.spreads
            .retain(|entity, _| drawn.iter().any(|(e, ..)| e == entity));
        self.take(|_| true);
        let current = |chunk| chunks.get(chunk).is_ok_and(|chunk| !chunk.is_changed());
        self.chunks.retain(|&chunk, _| current(chunk));
        let mut wanted_now = Vec::new();
        for (entity, light, position) in drawn {
            let at = in_parts(*position, offset);
            let voxel = reach::voxel(at);
            let levels = light.levels.max_element().clamp(0.0, 255.0).ceil() as u8;
            let basis = Basis {
                at,
                levels,
                covered: Covered::around(map, voxel, reach::size(levels.into()) as i32),
            };
            let changed = basis
                .covered
                .chunks
                .iter()
                .flatten()
                .any(|&chunk| chunks.get(chunk).is_ok_and(|chunk| chunk.is_changed()));
            let kept = self.spreads.remove(entity);
            let (kept, now) = match kept {
                Some(kept) if kept.basis == basis && !changed => {
                    self.spreads.insert(*entity, kept);
                    continue;
                }
                Some(kept) => {
                    let moved = (at - kept.basis.at).as_vec3().length() / PARTS as f32;
                    let now = changed
                        || kept.basis.levels != levels
                        || moved > MOVED
                        || kept.reach.is_shut_in();
                    (Some(kept), now)
                }
                None => (None, true),
            };
            let snapshot = match &kept {
                Some(kept) if kept.basis.covered == basis.covered && !changed => {
                    kept.snapshot.clone()
                }
                _ => Arc::new(Snapshot::of(
                    &basis.covered,
                    chunks,
                    &table,
                    &mut self.chunks,
                )),
            };
            let (reach, floods, generation) = kept.map_or_else(
                || {
                    (
                        Reach::dark(voxel, reach::size(levels.into())),
                        Vec::new(),
                        0,
                    )
                },
                |kept| {
                    let same = !changed
                        && kept.basis.levels == levels
                        && kept.basis.covered.agrees(&basis.covered);
                    let floods = if same { kept.floods } else { Vec::new() };
                    (kept.reach, floods, kept.generation)
                },
            );
            let spreading = Spreading {
                snapshot: snapshot.clone(),
                levels: f32::from(levels),
                now,
            };
            let task = ComputeTaskPool::get().spawn(spreading.from(at, floods.clone()));
            self.spreads.insert(
                *entity,
                Spread {
                    basis,
                    snapshot,
                    task: Some(task),
                    reach,
                    floods,
                    generation,
                },
            );
            if now {
                wanted_now.push(*entity);
            }
        }
        // One only this map has is one no light covers any more.
        self.chunks.retain(|_, chunk| Arc::strong_count(chunk) > 1);
        self.take(|entity| wanted_now.contains(&entity));
    }

    /// Takes the reaches being spread for the lights that are `wanted`,
    /// helping with the pool's work until they're done.
    fn take(&mut self, wanted: impl Fn(Entity) -> bool) {
        let (spreads, tasks): (Vec<_>, Vec<_>) = self
            .spreads
            .iter_mut()
            .filter(|(entity, _)| wanted(**entity))
            .filter_map(|(_, spread)| spread.task.take().map(|task| (spread, task)))
            .unzip();
        // Helping may pick up something long that has nothing to do with
        // these, so not when they're done.
        let spread_out: Vec<_> = if tasks.iter().all(Task::is_finished) {
            tasks.into_iter().map(block_on).collect()
        } else {
            ComputeTaskPool::get().scope(|scope| {
                for task in tasks {
                    scope.spawn(task);
                }
            })
        };
        for (spread, (reach, floods)) in spreads.into_iter().zip(spread_out) {
            spread.floods = floods;
            // One that came out as it was (something changed out of its
            // reach in a chunk it covers) needn't be uploaded again.
            if spread.generation == 0 || spread.reach != reach {
                self.generation += 1;
                spread.generation = self.generation;
                spread.reach = reach;
            }
        }
    }
}

/// What a light is spread by, on the tasks that do it.
#[derive(Clone)]
struct Spreading {
    snapshot: Arc<Snapshot>,
    /// Its longest visual reach.
    levels: f32,
    /// Whether the frame waits for it.
    now: bool,
}

impl Spreading {
    /// Spreads the light from `at` ([`in_parts`]): a flood from each voxel
    /// around it, but those it has in `floods`, each a task of its own, and
    /// the blend of them. Returned with the floods it's of.
    async fn from(self, at: I64Vec3, floods: Vec<Arc<Flood>>) -> (Reach, Vec<Arc<Flood>>) {
        let starts = starts(at, |pos| self.snapshot.at(pos));
        let flood = |&(from, _): &(IVec3, f32)| {
            if let Some(flood) = floods.iter().find(|flood| flood.from == from) {
                return Ok(flood.clone());
            }
            let this = self.clone();
            Err(ComputeTaskPool::get().spawn(async move {
                let _time = this.time();
                let crossing = |pos| this.snapshot.at(pos);
                Arc::new(Flood::new(from, this.levels, crossing))
            }))
        };
        // All of them started before any is waited for.
        let started: Vec<_> = starts.iter().map(flood).collect();
        let mut floods = Vec::with_capacity(started.len());
        for flood in started {
            floods.push(match flood {
                Ok(flood) => flood,
                Err(task) => task.await,
            });
        }
        let _time = self.time();
        let shares = starts.iter().map(|&(_, share)| share);
        let blended = floods.iter().map(Arc::as_ref).zip(shares);
        (Reach::blend(at, self.levels, blended), floods)
    }

    /// Times a piece of the work until it's dropped.
    fn time(&self) -> impl Sized + use<> {
        let time = if self.now {
            profile::part
        } else {
            profile::task
        };
        time("spreading a moving light", Area::Lighting)
    }
}

/// Puts the sky colour and the dynamic lights nearest the camera into the
/// buffers the chunk materials are lit from, with where each reaches, when
/// they've changed.
fn update_lighting(
    origin: crate::origin::Origin,
    sky: Res<SkyLight>,
    content: Res<Content>,
    lights: Query<(Entity, &DynamicLight, &GlobalTransform)>,
    hands: Query<&HandLight>,
    camera: Query<&GlobalTransform, With<EyeView>>,
    map: Res<ChunkMap>,
    chunks: Query<Ref<Chunk>>,
    block: Res<BlockMaterial>,
    mut kept: Local<Kept>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    settings: Option<Res<StreamingSettings>>,
) {
    let kept = &mut *kept;
    let viewer = camera.iter().next().map_or(Vec3::ZERO, |t| t.translation());
    let drawn = nearest(
        viewer,
        lights.iter().map(|(entity, light, transform)| {
            // Ranking and shadows need only the longest range. Keep
            // the original per-source colors for lighting_of.
            let mut drawn = *light;
            if let Ok(hand) = hands.get(entity) {
                let range = hand
                    .visual_sources()
                    .map(|(rgb, extended)| {
                        crate::lighting::reach(rgb.into_iter().max().unwrap(), extended)
                    })
                    .max()
                    .unwrap_or_default();
                drawn.levels = Vec3::splat(f32::from(range));
            }
            (entity, drawn, transform.translation())
        }),
    );
    kept.refresh(&drawn, origin.offset(), &content, &map, &chunks);
    let spreads: Vec<&Spread> = drawn
        .iter()
        .map(|(entity, ..)| &kept.spreads[entity])
        .collect();
    let mut lighting = lighting_of(
        sky.0,
        drawn
            .iter()
            .zip(&spreads)
            .map(|((entity, light, position), spread)| {
                (
                    *light,
                    *position,
                    spread.reach.origin - origin.offset(),
                    hands.get(*entity).ok(),
                )
            }),
    );
    // Where the loaded land ends: distant land's water turns opaque past
    // it (see `voxel.wesl`).
    lighting.sky.w = settings.map_or(0.0, |settings| {
        (settings.view_radius() * CHUNK_SIZE as i32) as f32
    });
    // Each goes in the buffer's place, only when it's changed. The materials
    // are never touched: changing one has the renderer prepare every mesh
    // drawn with it again, which takes tens of milliseconds with a lot of
    // land in view, and the sky's light changes all through dawn and dusk.
    if kept.lighting.as_ref() != Some(&lighting) {
        put(&mut buffers, &block.lighting, lighting.buffer());
        kept.lighting = Some(lighting);
    }
    // The detours change only with the lights drawn or their reaches:
    // 16 ordinary boxes take half a megabyte, 16 long ones 1.69 MiB.
    let in_buffer: Vec<u64> = spreads.iter().map(|spread| spread.generation).collect();
    if in_buffer != kept.in_buffer {
        let reach = ShaderBuffer::new(reach_bytes(&spreads), RenderAssetUsages::RENDER_WORLD);
        put(&mut buffers, &block.reach, reach);
        kept.in_buffer = in_buffer;
    }
}

/// Puts `buffer` in the place of the one at `handle`.
fn put(buffers: &mut Assets<ShaderBuffer>, handle: &Handle<ShaderBuffer>, buffer: ShaderBuffer) {
    if let Err(error) = buffers.insert(handle, buffer) {
        error!("the chunks' lighting: {error}");
    }
}

/// The lights' detours, one box after another in the order they're drawn,
/// as the shader reads them: a word at least, as a binding can't be empty.
fn reach_bytes(spreads: &[&Spread]) -> Vec<u8> {
    let mut bytes: Vec<u8> = spreads
        .iter()
        .flat_map(|spread| spread.reach.detours.iter().copied())
        .collect();
    if bytes.is_empty() {
        bytes = vec![0; 4];
    }
    bytes
}

/// The chunks a light's box covers, and what it's spread through beside it
/// ([`FLOOD_MARGIN`]).
#[derive(Debug, Clone, PartialEq)]
struct Covered {
    /// The first and last chunks' coordinates.
    low: IVec3,
    high: IVec3,
    /// Their entities, x fastest, then y, then z; `None` for one not loaded.
    chunks: Vec<Option<Entity>>,
}

impl Covered {
    /// The chunks the box of a light in `voxel` covers.
    fn around(map: &ChunkMap, voxel: IVec3, side: i32) -> Self {
        let origin = voxel - (side / 2 + FLOOD_MARGIN);
        let last = origin + (side - 1 + 2 * FLOOD_MARGIN);
        let (low, high) = (ChunkCoord::split(origin).0.0, ChunkCoord::split(last).0.0);
        let mut chunks = Vec::new();
        for z in low.z..=high.z {
            for y in low.y..=high.y {
                for x in low.x..=high.x {
                    chunks.push(map.get(ChunkCoord(IVec3::new(x, y, z))));
                }
            }
        }
        Self { low, high, chunks }
    }

    /// Whether what they both cover is the same chunks, so that a flood
    /// through it is still right.
    fn agrees(&self, other: &Self) -> bool {
        let (low, high) = (self.low.max(other.low), self.high.min(other.high));
        (low.z..=high.z).all(|z| {
            (low.y..=high.y).all(|y| {
                (low.x..=high.x).all(|x| {
                    let coord = IVec3::new(x, y, z);
                    self.chunks[index_in(self.low, self.high, coord)]
                        == other.chunks[index_in(other.low, other.high, coord)]
                })
            })
        })
    }
}

/// The index of the chunk at `coord` among those from `low` to `high`, x
/// fastest, then y, then z.
fn index_in(low: IVec3, high: IVec3, coord: IVec3) -> usize {
    let (at, size) = (coord - low, high - low + 1);
    (at.x + size.x * (at.y + size.y * at.z)) as usize
}

/// A chunk as it was when a light was first spread through it, for tasks to
/// read while the world goes on changing. Cheap to take: most chunks are one
/// block throughout, or few enough kinds to keep in a few bits a voxel (see
/// `ChunkArray`).
#[derive(Debug)]
struct LitChunk {
    chunk: Chunk,
    table: Arc<LightTable>,
    /// What each voxel does to light, by its [`Chunk::index_of`]: worked out
    /// once, by the first task to get to the chunk, for every light.
    crossings: OnceLock<Vec<Crossing>>,
}

impl LitChunk {
    fn at(&self, index: usize) -> Crossing {
        let crossing = |index| self.table.crossing(Lit::at(&self.chunk, index));
        let all = || (0..CHUNK_SIZE.pow(3)).map(crossing).collect();
        self.crossings.get_or_init(all)[index]
    }
}

/// The chunks a light's box covers, as they were when it was taken.
#[derive(Debug)]
struct Snapshot {
    /// The first and last chunks' coordinates.
    low: IVec3,
    high: IVec3,
    /// Each chunk, x fastest, then y, then z; `None` for one not loaded.
    chunks: Vec<Option<Arc<LitChunk>>>,
}

impl Snapshot {
    /// The `covered` chunks, those already `lit` by a light among them.
    fn of(
        covered: &Covered,
        chunks: &Query<Ref<Chunk>>,
        table: &Arc<LightTable>,
        lit: &mut HashMap<Entity, Arc<LitChunk>>,
    ) -> Self {
        let mut chunk = |&entity: &Option<Entity>| {
            let entity = entity?;
            let chunk = chunks.get(entity).ok()?;
            let new = || LitChunk {
                chunk: chunk.for_client(),
                table: table.clone(),
                crossings: OnceLock::new(),
            };
            Some(lit.entry(entity).or_insert_with(|| Arc::new(new())).clone())
        };
        Self {
            low: covered.low,
            high: covered.high,
            chunks: covered.chunks.iter().map(&mut chunk).collect(),
        }
    }

    /// What the voxel `pos` of a covered chunk does to light: `None` if the
    /// chunk isn't loaded.
    fn at(&self, pos: IVec3) -> Option<Crossing> {
        let (coord, local) = ChunkCoord::split(pos);
        let chunk = &self.chunks[index_in(self.low, self.high, coord.0)];
        Some(chunk.as_ref()?.at(Chunk::index_of(local)))
    }
}

/// The lights that are on, nearest `viewer` first (by how close their
/// reach comes), as many as the shader draws.
fn nearest<K>(
    viewer: Vec3,
    lights: impl Iterator<Item = (K, DynamicLight, Vec3)>,
) -> Vec<(K, DynamicLight, Vec3)> {
    let mut lit: Vec<(f32, (K, DynamicLight, Vec3))> = lights
        .filter(|(_, light, _)| light.on && light.levels.max_element() > 0.0)
        .map(|(key, light, position)| {
            let gap = position.distance(viewer) - light.levels.max_element();
            (gap, (key, light, position))
        })
        .collect();
    lit.sort_by(|a, b| a.0.total_cmp(&b.0));
    lit.truncate(MAX_DYNAMIC_LIGHTS);
    lit.into_iter().map(|(_, light)| light).collect()
}

/// The lighting the shader gets: the sky colour, and the lights drawn,
/// each with the corner of its box of detours.
fn lighting_of<'a>(
    sky: Color,
    lights: impl Iterator<Item = (DynamicLight, Vec3, IVec3, Option<&'a HandLight>)>,
) -> Lighting {
    let mut lighting = Lighting {
        sky: Vec4::from_array(sky.to_linear().to_f32_array()).with_w(0.0),
        ..default()
    };
    for (index, (light, position, origin, hand)) in lights.take(MAX_DYNAMIC_LIGHTS).enumerate() {
        let start = lighting.sources.len();
        if let Some(hand) = hand {
            for (rgb, extended) in hand.visual_sources() {
                let mut source = crate::lighting::tint(Vec3::from_array(rgb.map(f32::from)));
                // Negative w selects the extended curve. Magnitude is
                // still the peak, even when sharing a shadow box.
                if extended {
                    source.w = -source.w;
                }
                lighting.sources.push(source);
            }
        } else {
            lighting.sources.push(crate::lighting::tint(light.levels));
        }
        let n = lighting.sources.len() - start;
        lighting.dynamic[index] = GpuDynamicLight {
            position: position.extend(light.levels.max_element()),
            origin: origin.extend(n as i32),
        };
        lighting.dynamic_count += 1;
    }
    lighting
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voxel_material::VoxelMaterial;
    use bevy::render::{render_resource::encase::StorageBuffer, storage::ShaderBufferData};
    use defaria_core::world::{ChunkCoord, ChunkMap};
    use reach::{REACH_BYTES, REACH_CENTRE, UNREACHED};

    fn light(levels: f32) -> DynamicLight {
        DynamicLight {
            levels: Vec3::splat(levels),
            on: true,
        }
    }

    /// A held light sits at the eyes as they're drawn: low while the
    /// player swims flat.
    #[test]
    fn held_lights_follow_the_eyes() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_systems(Update, hold_lights_at_the_eyes);
        let player = app
            .world_mut()
            .spawn(defaria_core::player::Player {
                drawn_eye_height: 0.5,
                ..default()
            })
            .id();
        let light = app
            .world_mut()
            .spawn((held_light(Vec3::splat(15.0)), ChildOf(player)))
            .id();
        app.update();
        let y = app.world().get::<Transform>(light).unwrap().translation.y;
        assert_eq!(y, 0.5);
    }

    #[test]
    fn equipment_has_one_shadow_field_but_separate_ranges() {
        let mut by_reach = [[0; 3]; 15];
        by_reach[7] = [0, 0, 8];
        by_reach[14] = [15, 0, 0];
        let hand = HandLight::ByReach(by_reach);
        let lamp = DynamicLight {
            levels: Vec3::new(15., 0., 8.),
            on: true,
        };
        let lit = lighting_of(
            Color::BLACK,
            [(lamp, Vec3::ZERO, IVec3::ZERO, Some(&hand))].into_iter(),
        );
        assert_eq!(lit.dynamic_count, 1);
        assert_eq!(lit.dynamic[0].origin.w, 2);
        assert_eq!(lit.dynamic[0].position.w, 15.);
        assert_eq!(lit.sources[0], Vec4::new(0., 0., 1., 8.));
        assert_eq!(lit.sources[1], Vec4::new(1., 0., 0., 15.));
    }

    #[test]
    fn the_lighting_holds_the_sky_and_the_lights_that_are_on() {
        let off = DynamicLight {
            on: false,
            ..light(10.0)
        };
        let lights = [
            ((), light(10.0), Vec3::X),
            ((), off, Vec3::Y),
            ((), light(0.0), Vec3::Z),
        ];
        let drawn = nearest(Vec3::ZERO, lights.into_iter());
        let lighting = lighting_of(
            Color::WHITE,
            drawn
                .into_iter()
                .map(|(_, light, at)| (light, at, IVec3::new(-16, -16, -16), None)),
        );
        assert_eq!(lighting.sky, Vec4::new(1.0, 1.0, 1.0, 0.0));
        assert_eq!(lighting.dynamic_count, 1);
        assert_eq!(lighting.dynamic[0].position, Vec4::new(1.0, 0.0, 0.0, 10.0));
        assert_eq!(lighting.sources[0], Vec4::new(1.0, 1.0, 1.0, 10.0));
        assert_eq!(lighting.dynamic[0].origin, IVec4::new(-16, -16, -16, 1));
    }

    /// With more lights than the shader draws, it gets the ones whose reach
    /// comes nearest the camera.
    #[test]
    fn only_the_nearest_lights_are_drawn() {
        let far = (0..MAX_DYNAMIC_LIGHTS).map(|i| ((), light(5.0), Vec3::X * (100.0 + i as f32)));
        // Farther away, but bright enough to reach the camera.
        let bright = ((), light(15.0), Vec3::X * 20.0);
        let near = ((), light(5.0), Vec3::X * 2.0);
        let drawn = nearest(Vec3::ZERO, far.chain([bright, near]));
        let lighting = lighting_of(
            Color::WHITE,
            drawn
                .into_iter()
                .map(|(_, light, at)| (light, at, IVec3::ZERO, None)),
        );
        assert_eq!(lighting.dynamic_count, MAX_DYNAMIC_LIGHTS as u32);
        // The near light's reach covers the camera by 3, the bright one's
        // misses by 5.
        assert_eq!(lighting.dynamic[0].position.x, 2.0);
        assert_eq!(lighting.dynamic[1].position.x, 20.0);
        assert!(lighting.dynamic.iter().all(|l| l.position.x < 100.0 + 14.0));
    }

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            ImagePlugin::default(),
            TransformPlugin,
            DynamicLightPlugin,
        ))
        .init_resource::<SkyLight>()
        .init_resource::<ChunkMap>()
        .insert_resource(defaria_core::content::fixture().clone())
        .init_asset::<VoxelMaterial>()
        .init_asset::<ShaderBuffer>();
        app.init_resource::<BlockMaterial>();
        app
    }

    fn data(app: &App, buffer: impl Fn(&BlockMaterial) -> &Handle<ShaderBuffer>) -> Vec<u8> {
        let buffer = buffer(app.world().resource::<BlockMaterial>());
        let buffers = app.world().resource::<Assets<ShaderBuffer>>();
        let ShaderBufferData::Initialized { data, .. } = &buffers.get(buffer).unwrap().data else {
            panic!("an empty buffer");
        };
        data.to_vec()
    }

    /// The lighting the chunk materials' buffer holds.
    fn lighting(app: &App) -> Lighting {
        let bytes = data(app, |block| &block.lighting);
        StorageBuffer::new(bytes).create().unwrap()
    }

    /// The materials all read the buffers that are kept up to date.
    #[test]
    fn every_material_has_the_same_lighting() {
        let app = app();
        let block = app.world().resource::<BlockMaterial>();
        let materials = app.world().resource::<Assets<VoxelMaterial>>();
        for handle in block.all() {
            let material = materials.get(handle).unwrap();
            assert_eq!(material.lighting, block.lighting);
            assert_eq!(material.reach, block.reach);
        }
    }

    /// Changing the sky's light, or a light that moves, comes, goes or is
    /// spread again, never changes a material: the renderer would prepare
    /// every mesh drawn with it again.
    #[test]
    fn lighting_the_chunks_leaves_the_materials_alone() {
        #[derive(Resource, Default)]
        struct Changes(usize);
        fn count(
            mut events: MessageReader<AssetEvent<VoxelMaterial>>,
            mut changes: ResMut<Changes>,
        ) {
            changes.0 += events.read().count();
        }
        let (mut app, light) = lit_app(&[IVec3::ZERO], 14.0, Vec3::splat(8.5));
        app.init_resource::<Changes>().add_systems(Last, count);
        app.update();
        app.update();
        app.world_mut().resource_mut::<Changes>().0 = 0;
        let mut was = lighting(&app);
        let mut check = |app: &mut App, what: &str| {
            app.update();
            app.update();
            assert_eq!(app.world().resource::<Changes>().0, 0, "{what}");
            let now = lighting(app);
            assert_ne!(now, was, "{what}");
            was = now;
        };
        app.world_mut().resource_mut::<SkyLight>().0 = Color::srgb_u8(200, 150, 120);
        check(&mut app, "the sky's light");
        for x in [8.6, 9.5] {
            app.world_mut()
                .get_mut::<Transform>(light)
                .unwrap()
                .translation
                .x = x;
            check(&mut app, "a light that moves");
        }
        let another = DynamicLight {
            levels: Vec3::splat(9.0),
            on: true,
        };
        let another = (app.world_mut())
            .spawn((another, Transform::from_xyz(3.5, 3.5, 3.5)))
            .id();
        check(&mut app, "a light that comes");
        app.world_mut().despawn(another);
        app.world_mut().despawn(light);
        check(&mut app, "lights that go");
    }

    /// A held light reaches the chunk material where the player is, at
    /// the eyes, and goes when it's taken away.
    #[test]
    fn a_held_light_lights_the_chunks_from_the_eyes() {
        let mut app = app();
        // The player's eyes.
        let at = Vec3::new(3.0, 40.0, -7.0);
        let player = app
            .world_mut()
            .spawn(defaria_core::player::tests::local_player_at(
                Transform::from_translation(at),
            ))
            .id();
        app.update();
        assert_eq!(lighting(&app).dynamic_count, 0, "no light of its own");
        let levels = Vec3::new(15.0, 14.0, 12.0);
        let light = app
            .world_mut()
            .spawn((held_light(levels), ChildOf(player)))
            .id();
        app.update();
        let lit = lighting(&app);
        assert_eq!(lit.dynamic_count, 1);
        let position = lit.dynamic[0].position;
        assert!(position.distance(at.extend(15.0)) < 1e-4, "{position}");
        assert_eq!(lit.sources[0], crate::lighting::tint(levels));
        app.world_mut().despawn(light);
        app.update();
        assert_eq!(lighting(&app).dynamic_count, 0);
    }

    /// The detours the chunk materials have, a box per light drawn, each
    /// with its corner, in the order they're drawn.
    fn reaches(app: &App) -> Vec<Reach> {
        let data = data(app, |block| &block.reach);
        let lighting = lighting(app);
        let lights = &lighting.dynamic[..lighting.dynamic_count as usize];
        let mut bytes = data.as_slice();
        let boxes = lights
            .iter()
            .map(|light| {
                let count = reach::size(light.position.w).pow(3);
                let (detours, rest) = bytes.split_at(count);
                bytes = rest;
                Reach {
                    origin: light.origin.truncate(),
                    detours: detours.to_vec(),
                }
            })
            .collect();
        assert_eq!(bytes.len(), if lights.is_empty() { 4 } else { 0 });
        boxes
    }

    fn first_reach(app: &App) -> Reach {
        reaches(app).remove(0)
    }

    fn air() -> Chunk {
        Chunk::filled(defaria_core::content::BlockState::AIR)
    }

    /// The test app with chunks of air at `coords`, and a light of
    /// `levels` at `at`.
    fn lit_app(coords: &[IVec3], levels: f32, at: Vec3) -> (App, Entity) {
        let mut app = app();
        app.add_plugins(defaria_core::testing::ChunkMapPlugin);
        for &coord in coords {
            defaria_core::testing::insert_chunk(&mut app, coord, air());
        }
        let light = app
            .world_mut()
            .spawn((
                DynamicLight {
                    levels: Vec3::splat(levels),
                    on: true,
                },
                Transform::from_translation(at),
            ))
            .id();
        app.update();
        (app, light)
    }

    /// A light's reach goes to the shader, and is spread again when the
    /// voxels around it change: a wall put up beside it shuts out what's
    /// behind it.
    #[test]
    fn a_wall_put_up_shuts_the_light_out() {
        let (mut app, _) = lit_app(&[IVec3::ZERO], 14.0, Vec3::splat(8.5));
        let reach = first_reach(&app);
        assert_eq!(reach.origin, IVec3::splat(8 - REACH_CENTRE));
        let behind = IVec3::new(12, 8, 8);
        assert_eq!(reach.at(behind), 0);
        // Nothing beyond the chunk is loaded, so a wall across it at x = 10
        // closes the light in.
        let stone = defaria_core::content::block("stone");
        let chunk = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(IVec3::ZERO))
            .unwrap();
        let mut voxels = app.world_mut().get_mut::<Chunk>(chunk).unwrap();
        for y in 0..16 {
            for z in 0..16 {
                voxels.set(10, y, z, stone);
            }
        }
        app.update();
        let reach = first_reach(&app);
        assert_eq!(reach.at(behind), UNREACHED);
        assert_eq!(reach.at(IVec3::new(9, 8, 8)), 0);
    }

    /// A light that jumps is spread again from there at once.
    #[test]
    fn a_light_that_jumps_is_spread_from_where_it_went() {
        let (mut app, light) = lit_app(&[IVec3::ZERO], 6.0, Vec3::splat(2.5));
        let far = IVec3::new(12, 2, 2);
        assert_eq!(first_reach(&app).at(far), UNREACHED, "out of its reach");
        app.world_mut()
            .get_mut::<Transform>(light)
            .unwrap()
            .translation = Vec3::new(10.5, 2.5, 2.5);
        app.update();
        let reach = first_reach(&app);
        assert_eq!(
            reach.origin,
            IVec3::new(10, 2, 2) - IVec3::splat(REACH_CENTRE)
        );
        assert_eq!(reach.at(far), 0);
    }

    /// A light that brightens reaches farther.
    #[test]
    fn a_brighter_light_is_spread_farther() {
        let (mut app, light) = lit_app(&[IVec3::ZERO], 4.0, Vec3::splat(2.5));
        let far = IVec3::new(11, 2, 2);
        assert_eq!(first_reach(&app).at(far), UNREACHED);
        app.world_mut()
            .get_mut::<DynamicLight>(light)
            .unwrap()
            .levels = Vec3::splat(14.0);
        app.update();
        assert_eq!(first_reach(&app).at(far), 0);
    }

    #[test]
    fn mixed_sources_share_only_the_longest_shadow_and_shrink_on_removal() {
        let (mut app, lamp) = lit_app(
            &[IVec3::ZERO, IVec3::X, IVec3::X * 2],
            15.,
            Vec3::new(14.5, 8.5, 8.5),
        );
        let mut rows = [[0; 3]; 30];
        rows[14] = [15, 0, 0];
        rows[15 + 11] = [0, 0, 12];
        app.world_mut()
            .entity_mut(lamp)
            .insert(HandLight::Mixed(rows));
        app.world_mut()
            .spawn((light(2.), Transform::from_xyz(1., 1., 1.)));
        app.update();
        let boxes = reaches(&app);
        let lit = lighting(&app);
        let long = usize::from(lit.dynamic[0].position.w != 19.);
        assert_eq!(lit.dynamic[long].position.w, 19.);
        assert_eq!(lit.sources[long], Vec4::new(1., 0., 0., 15.));
        assert_eq!(lit.sources[long + 1], Vec4::new(0., 0., 1., -12.));
        assert_eq!(boxes[long].detours.len(), 48usize.pow(3));
        assert_eq!(boxes[long].at(IVec3::new(32, 8, 8)), 0);
        assert_eq!(boxes[1 - long].detours.len(), REACH_BYTES);
        assert_eq!(boxes[1 - long].at(IVec3::ONE), 0);
        app.world_mut()
            .entity_mut(lamp)
            .insert(HandLight::Single([15, 0, 0]));
        app.update();
        assert!(reaches(&app).iter().all(|r| r.detours.len() == REACH_BYTES));
    }

    /// A chunk that loads in a light's box is spread into, and one that
    /// goes is dark again.
    #[test]
    fn a_light_is_spread_into_chunks_as_they_load() {
        let (mut app, _) = lit_app(&[IVec3::ZERO], 14.0, Vec3::new(14.5, 8.5, 8.5));
        let across = IVec3::new(18, 8, 8);
        assert_eq!(first_reach(&app).at(across), UNREACHED, "not loaded");
        defaria_core::testing::insert_chunk(&mut app, IVec3::X, air());
        app.update();
        assert_eq!(first_reach(&app).at(across), 0);
        let chunk = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(IVec3::X))
            .unwrap();
        app.world_mut()
            .resource_mut::<ChunkMap>()
            .remove(ChunkCoord(IVec3::X));
        app.world_mut().despawn(chunk);
        app.update();
        // Nothing to see there, so the next frame does.
        app.update();
        assert_eq!(first_reach(&app).at(across), UNREACHED, "gone again");
    }

    /// Moves `light` to `at`.
    fn put(app: &mut App, light: Entity, at: Vec3) {
        app.world_mut()
            .get_mut::<Transform>(light)
            .unwrap()
            .translation = at;
    }

    /// A light that takes a step is drawn where it is at once, and its
    /// reach from there is there the next frame: spread from that very
    /// spot, not the middle of its voxel.
    #[test]
    fn a_steps_reach_is_a_frame_behind_the_light() {
        // Beyond the only chunk loaded nothing's lit, so what's in it, as
        // the light nears a wall's end, says where it was spread from.
        let (mut app, light) = lit_app(&[IVec3::ZERO], 14.0, Vec3::splat(8.5));
        let stone = defaria_core::content::block("stone");
        let chunk = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(IVec3::ZERO))
            .unwrap();
        let mut voxels = app.world_mut().get_mut::<Chunk>(chunk).unwrap();
        for y in 0..16 {
            for z in 0..10 {
                voxels.set(10, y, z, stone);
            }
        }
        app.update();
        let behind = IVec3::new(12, 8, 8);
        // Out to z = 10 and back to 8: four steps the straight way doesn't
        // take.
        assert_eq!(first_reach(&app).at(behind), 4 * PARTS as u8);

        let step = Vec3::new(8.5, 8.5, 8.75);
        put(&mut app, light, step);
        app.update();
        let drawn = lighting(&app).dynamic[0].position;
        assert_eq!(drawn.truncate(), step, "drawn where it is");
        assert_eq!(first_reach(&app).at(behind), 4 * PARTS as u8, "as it was");
        app.update();
        // A quarter nearer the wall's end, and as much farther from what's
        // behind it: the way there is a quarter shorter, and the straight
        // line a quarter longer.
        assert_eq!(first_reach(&app).at(behind), 4 * PARTS as u8 - 8);
    }

    /// A light walked across chunks a step a frame is always spread from
    /// where it was the frame before, with nothing dark on the way.
    #[test]
    fn a_walking_light_is_never_out() {
        let coords: Vec<IVec3> = (-1..=2).map(|x| IVec3::new(x, 0, 0)).collect();
        let (mut app, light) = lit_app(&coords, 14.0, Vec3::new(2.5, 8.5, 8.5));
        let mut x: f32 = 2.5;
        for _ in 1..200 {
            let was = x.floor() as i32;
            x += 0.13;
            put(&mut app, light, Vec3::new(x, 8.5, 8.5));
            app.update();
            let reach = first_reach(&app);
            assert_eq!(reach.origin.x, was - REACH_CENTRE);
            for off in -9..=9 {
                let pos = IVec3::new(x.floor() as i32 + off, 8, 8);
                assert_eq!(reach.at(pos), 0, "at {pos} from {x}");
            }
        }
    }

    /// A light that comes out of rock lights what's there at once.
    #[test]
    fn a_light_coming_out_of_rock_is_lit_at_once() {
        let (mut app, light) = lit_app(&[IVec3::ZERO], 14.0, Vec3::new(4.5, 8.5, 8.5));
        let stone = defaria_core::content::block("stone");
        let chunk = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(IVec3::ZERO))
            .unwrap();
        app.world_mut()
            .get_mut::<Chunk>(chunk)
            .unwrap()
            .set(4, 8, 8, stone);
        app.update();
        let beside = IVec3::new(6, 8, 8);
        assert_eq!(first_reach(&app).at(beside), UNREACHED, "in the rock");
        put(&mut app, light, Vec3::new(5.1, 8.5, 8.5));
        app.update();
        assert_eq!(first_reach(&app).at(beside), 0);
    }

    /// A light that goes from one place to another with nothing loaded
    /// around either (a player sent to another planet) is dark in both.
    #[test]
    fn a_light_can_go_where_nothing_is_loaded() {
        let (mut app, light) = lit_app(&[], 14.0, Vec3::new(5.5, 70.5, 5.5));
        for z in [37.5, -30.5, 500.5] {
            put(&mut app, light, Vec3::new(5.5, 70.5, z));
            app.update();
            let reach = first_reach(&app);
            assert_eq!(reach.origin.z, z.floor() as i32 - REACH_CENTRE);
            assert!(reach.detours.iter().all(|&d| d == UNREACHED));
        }
    }

    /// It's dimmed by the water in the chunks as block light is: a full
    /// voxel of it takes its filter off, and a film hardly any. And it's
    /// spread into the chunks that are loaded, not those that aren't.
    #[test]
    fn water_in_the_chunks_dims_it() {
        use defaria_core::{content::FULL_FLUID, world::VoxelFluid};
        let (mut app, _) = lit_app(&[IVec3::ZERO, IVec3::Y], 14.0, Vec3::splat(8.5));
        let water = defaria_core::content::block("water");
        let filter = defaria_core::content::fixture().state(water).light_filter;
        assert!(filter > 0);
        let (full, film) = (IVec3::new(8, 8, 10), IVec3::new(8, 8, 6));
        let chunk = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(IVec3::ZERO))
            .unwrap();
        let mut voxels = app.world_mut().get_mut::<Chunk>(chunk).unwrap();
        voxels.set_fluid_at(full, VoxelFluid::of(water, FULL_FLUID), FULL_FLUID);
        voxels.set_fluid_at(film, VoxelFluid::of(water, 100), FULL_FLUID);
        app.update();
        let reach = first_reach(&app);
        assert_eq!(reach.at(full), filter * PARTS as u8);
        assert_eq!(reach.at(film), 0);
        assert_eq!(reach.at(IVec3::new(8, 17, 8)), 0, "the chunk above");
        assert_eq!(reach.at(IVec3::new(8, 8, 17)), UNREACHED, "beside it");
    }

    /// Other content, so other light rules, spreads every light again.
    #[test]
    fn new_content_spreads_the_lights_again() {
        let (mut app, _) = lit_app(&[IVec3::ZERO], 14.0, Vec3::splat(8.5));
        let stone = defaria_core::content::block("stone");
        let chunk = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(IVec3::ZERO))
            .unwrap();
        app.world_mut()
            .get_mut::<Chunk>(chunk)
            .unwrap()
            .set(10, 8, 8, stone);
        app.update();
        assert_eq!(first_reach(&app).at(IVec3::new(10, 8, 8)), UNREACHED);
        // Every block see-through: light goes through stone.
        let mut content = defaria_core::content::fixture().clone();
        for state in &mut content.states {
            state.render = defaria_core::content::Render::Cutout;
        }
        app.insert_resource(content);
        app.update();
        assert_eq!(first_reach(&app).at(IVec3::new(10, 8, 8)), 0);
    }

    /// How many times either buffer's been put again.
    #[derive(Resource, Default)]
    struct Uploads(usize);

    fn count_uploads(
        mut events: MessageReader<AssetEvent<ShaderBuffer>>,
        block: Res<BlockMaterial>,
        mut uploads: ResMut<Uploads>,
    ) {
        uploads.0 += (events.read())
            .filter(|event| event.is_modified(&block.reach) || event.is_modified(&block.lighting))
            .count();
    }

    /// The lighting isn't uploaded again while it's the same, and the
    /// detours only when a light's reach changes:
    /// not every frame, nor for a change in a chunk it covers that leaves
    /// its reach as it was.
    #[test]
    fn unchanged_lighting_isnt_uploaded_again() {
        let (mut app, _) = lit_app(&[IVec3::ZERO], 4.0, Vec3::splat(2.5));
        app.init_resource::<Uploads>()
            .add_systems(Last, count_uploads);
        app.update();
        // Twice, as an event may be read on the next frame.
        let uploads = |app: &mut App| {
            app.update();
            app.update();
            app.world().resource::<Uploads>().0
        };
        let uploaded = uploads(&mut app);
        assert_eq!(uploads(&mut app), uploaded, "nothing changed");
        let stone = defaria_core::content::block("stone");
        let chunk = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(IVec3::ZERO))
            .unwrap();
        app.world_mut()
            .get_mut::<Chunk>(chunk)
            .unwrap()
            .set(15, 15, 15, stone);
        assert_eq!(uploads(&mut app), uploaded, "out of its reach");
        app.world_mut()
            .get_mut::<Chunk>(chunk)
            .unwrap()
            .set(3, 2, 2, stone);
        assert_eq!(uploads(&mut app), uploaded + 1, "in its reach");
    }

    /// Several lights' boxes go to the shader in the order the lights are,
    /// each the light's own.
    #[test]
    fn each_light_drawn_has_its_own_box() {
        let (mut app, _) = lit_app(&[IVec3::ZERO], 14.0, Vec3::splat(3.5));
        app.world_mut().spawn((
            DynamicLight {
                levels: Vec3::splat(14.0),
                on: true,
            },
            Transform::from_xyz(12.5, 3.5, 3.5),
        ));
        // A wall between them, so each one's box differs.
        let stone = defaria_core::content::block("stone");
        let chunk = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(IVec3::ZERO))
            .unwrap();
        let mut voxels = app.world_mut().get_mut::<Chunk>(chunk).unwrap();
        for y in 0..16 {
            for z in 0..16 {
                voxels.set(8, y, z, stone);
            }
        }
        app.update();
        let reaches = reaches(&app);
        assert_eq!(reaches.len(), 2);
        for reach in reaches {
            let light = reach.origin + IVec3::splat(REACH_CENTRE);
            assert_eq!(reach.at(light), 0, "lit where it is");
            let other = if light.x < 8 {
                IVec3::new(12, 3, 3)
            } else {
                IVec3::new(3, 3, 3)
            };
            assert_eq!(reach.at(other), UNREACHED, "not past the wall");
        }
    }

    /// Another player's replica lights the world from its eyes with what
    /// its hand gives off, changed in place when that changes (one light,
    /// not another beside it), and put out when it goes dark.
    #[test]
    fn a_replicas_hand_lights_it() {
        let mut app = app();
        let replica = app
            .world_mut()
            .spawn((
                Replica {
                    id: 7,
                    kind: defaria_core::replication::Kind::Player,
                },
                HandLight::Single([15, 14, 12]),
                Transform::default(),
            ))
            .id();
        let lights = |app: &mut App| -> Vec<(Vec3, Entity, f32)> {
            app.world_mut()
                .query_filtered::<(&DynamicLight, &ChildOf, &Transform), With<ReplicaHandLight>>()
                .iter(app.world())
                .map(|(light, parent, at)| (light.levels, parent.parent(), at.translation.y))
                .collect()
        };
        app.update();
        let eyes = (EYE_HEIGHT - SIZE.y / 2.0) as f32;
        assert_eq!(
            lights(&mut app),
            [(Vec3::new(15.0, 14.0, 12.0), replica, eyes)]
        );
        // Replica updates insert the new equipment through Commands.
        app.add_systems(
            Update,
            (move |mut commands: Commands| {
                commands
                    .entity(replica)
                    .insert(HandLight::Single([8, 8, 8]));
            })
            .in_set(crate::replication::TakeEntities)
            .run_if(bevy::ecs::schedule::common_conditions::run_once),
        );
        app.update();
        assert_eq!(lights(&mut app), [(Vec3::splat(8.0), replica, eyes)]);
        *app.world_mut().get_mut::<HandLight>(replica).unwrap() = HandLight::Single([0; 3]);
        app.update();
        assert_eq!(lights(&mut app), []);
    }

    /// The levels of the local player's item light, if it has one.
    fn item_light(app: &mut App) -> Option<Vec3> {
        let mut lights = app
            .world_mut()
            .query_filtered::<&DynamicLight, With<HeldItemLight>>();
        let found: Vec<Vec3> = lights.iter(app.world()).map(|l| l.levels).collect();
        assert!(found.len() <= 1, "{found:?}");
        found.first().copied()
    }

    /// Holding an item whose block gives off light (the test mods'
    /// lamp) lights the hand with its levels, in creative or with one in
    /// the inventory; holding something else, or none of it in survival,
    /// puts it out.
    #[test]
    fn a_held_item_gives_off_its_blocks_light() {
        use defaria_core::{content::fixture, inventory::ItemStack};
        let mut app = app();
        let lamp = fixture().default_item("fixture:lamp").unwrap();
        let stone = fixture().default_item("fixture:stone").unwrap();
        let mut hotbar = Hotbar::default();
        hotbar.0[0] = Some(lamp);
        hotbar.0[1] = Some(stone);
        let player = app
            .world_mut()
            .spawn((
                defaria_core::player::tests::local_player_at(Transform::default()),
                hotbar,
                ActiveSlot(0),
                Inventory::new(),
                GameMode::Creative,
            ))
            .id();
        app.update();
        app.update();
        assert_eq!(item_light(&mut app), Some(Vec3::new(15.0, 14.0, 12.0)));

        app.world_mut().entity_mut(player).insert(ActiveSlot(1));
        app.update();
        app.update();
        assert_eq!(item_light(&mut app), None, "stone gives no light");

        // In survival, only with one to hold.
        app.world_mut()
            .entity_mut(player)
            .insert((ActiveSlot(0), GameMode::Survival));
        app.update();
        app.update();
        assert_eq!(item_light(&mut app), None, "none in the inventory");
        app.world_mut()
            .get_mut::<Inventory>(player)
            .unwrap()
            .add(fixture(), ItemStack::new(lamp, 1));
        app.update();
        app.update();
        assert!(item_light(&mut app).is_some());
    }
}
