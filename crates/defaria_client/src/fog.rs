//! Distance fog that hides the edge of the drawn world.
//!
//! The fog is a cylinder around the camera, like the loaded world (see
//! `streaming`): it thickens toward the cylinder's side, top and bottom,
//! and hides everything beyond them. Its full size, [`FogShape`], follows
//! the camera smoothly and always fits inside what's drawn once the world
//! around the camera has loaded, with a chunk to spare. So moving into
//! another chunk, sideways or up and down, doesn't bring chunks that
//! haven't loaded yet inside it: the chunks that start loading then are
//! already in the fog.
//!
//! When chunks inside the cylinder aren't drawn (after a jump, at the start,
//! or moving faster than the world loads), the fog shrinks the cylinder
//! until they're just outside it, and opens back up as they arrive. What
//! the client can't know for itself, which chunks the land around it has
//! and whether they've all come, the server says ([`LoadedLand`]: every
//! column out to a radius has all its chunks); then the fog waits for the
//! chunks it has to be drawn. Chunks load nearest first, so it opens up
//! steadily. It closes in at once and opens up smoothly
//! ([`OPEN_SECONDS`]). With distant land, once it has all come the fog
//! opens out to its furthest level, and the chunks still loading are
//! under the distant land rather than in the fog.
//!
//! The player's cylinder and the surface keep the same horizontal
//! reach everywhere. Skylight only changes the colour. The outside
//! layers moving above and below the player mustn't pull in the entire
//! horizon while their meshes catch up.
//!
//! The fog is Bevy's [`DistanceFog`] on the camera, so it reaches the chunk
//! shader in the view's bindings rather than in the material, which would
//! make every chunk be prepared again each frame it changes. Bevy's falloffs
//! don't have a cylinder, so the shape travels in the
//! [`FogFalloff::Atmospheric`] fields, which are passed to the shader as
//! they are (see [`apply_fog`] and `assets/shaders/voxel.wesl`). The colour
//! is the sky's ([`ClearColor`]), so the world fades into it.

use std::f32::consts::SQRT_2;

use bevy::{pbr::FogFalloff, prelude::*};

use crate::{
    far::{FarLevels, FarPieces, FarTile},
    fly_camera::EyeView,
    meshing::{ChunkParts, Meshed},
    net::{FromServer, PlanetVisit, UnderTheLand},
};
use defaria_core::{
    content::BlockState,
    fluid::FluidView,
    light::Underground,
    net::ServerMessage,
    streaming::StreamingSettings,
    world::{AwaitingNeighbours, CHUNK_SIZE, Chunk, ChunkCoord, ChunkMap},
};

/// How far up and down the fog reaches, in blocks, when the land is loaded
/// whatever its height: far enough never to be seen.
pub const OPEN_VERTICALLY: f32 = 65_536.0;

/// The fog starts this far out as a fraction of how far it reaches.
pub const FOG_START: f32 = 0.7;
/// The fog never shrinks below this fraction of its full size, so what's
/// right around the camera stays visible while the world loads.
pub const MIN_SCALE: f32 = 0.15;
/// How quickly the fog opens up as chunks are drawn, likewise.
pub const OPEN_SECONDS: f32 = 0.6;
/// How quickly the fog darkens underground and brightens
/// again out of it: the time constant, in seconds.
pub const UNDER_SECONDS: f32 = 0.4;
/// The fog counts as having reached its size within this fraction of it,
/// and snaps there.
const SNAP: f32 = 0.002;

pub struct FogPlugin;

impl Plugin for FogPlugin {
    fn build(&self, app: &mut App) {
        // On the camera from the start, so its first frame is fogged and its
        // pipelines are only built with fog.
        app.register_required_components_with::<EyeView, DistanceFog>(|| DistanceFog {
            falloff: falloff(&ChunkFog::default(), &StreamingSettings::default(), None),
            ..default()
        })
        .init_resource::<ChunkFog>()
        .init_resource::<LoadedLand>()
        .init_resource::<PlanetVisit>()
        .add_message::<FromServer>()
        .register_type::<LoadedLand>()
        .add_systems(
            PreUpdate,
            hear_what_is_loaded.after(crate::net::ReceiveSystems),
        )
        .add_systems(
            PostUpdate,
            // After transforms propagate, so the fog is measured from
            // where the camera is this frame.
            // The view distance changes in `Update`: what may go is
            // forgotten before the fog's next worked out.
            (
                forget_what_may_go.run_if(resource_exists_and_changed::<StreamingSettings>),
                follow_the_drawn_world,
                apply_fog,
            )
                .chain()
                .in_set(FogSystems)
                .after(TransformSystems::Propagate),
        )
        .add_systems(PostUpdate, tag_cave_meshes)
        .add_systems(PostUpdate, fog_inside_fluid.after(FogSystems))
        // Each world starts with the fog closed and over ground.
        .add_systems(
            OnEnter(crate::session::GameState::Playing),
            |mut fog: ResMut<ChunkFog>, mut loaded: ResMut<LoadedLand>| {
                *fog = default();
                *loaded = default();
            },
        );
    }
}

/// Mesh tag bit above the nine used for distant land transitions.
/// Only terrain below the surface needs the cylinder's finite edges.
/// The sky, mountains and distant tiles keep the full surface horizon.
pub(crate) const CAVE: u32 = 1 << 9;

/// The server can identify rock after the mesh arrives, or before.
fn tag_cave_meshes(
    mut commands: Commands,
    chunks: Query<
        (Entity, Option<&ChunkParts>),
        (
            With<UnderTheLand>,
            With<Meshed>,
            Or<(Added<UnderTheLand>, Added<Meshed>, Added<ChunkParts>)>,
        ),
    >,
    mut removed: RemovedComponents<UnderTheLand>,
    exposed: Query<Option<&ChunkParts>, Without<UnderTheLand>>,
    tags: Query<&bevy::mesh::MeshTag>,
) {
    let buried = chunks.iter().map(|(entity, parts)| (entity, parts, true));
    let opened = removed
        .read()
        .filter_map(|entity| Some((entity, exposed.get(entity).ok()?, false)));
    for (entity, parts, under) in buried.chain(opened) {
        let parts = parts.into_iter().flat_map(|p| [p.cutout, p.translucent]);
        for mesh in std::iter::once(entity).chain(parts) {
            let fade = tags.get(mesh).map_or(0, |tag| tag.value & !CAVE);
            if !under && fade == 0 {
                commands.entity(mesh).remove::<bevy::mesh::MeshTag>();
            } else {
                commands
                    .entity(mesh)
                    .insert(bevy::mesh::MeshTag::new(if under {
                        fade | CAVE
                    } else {
                        fade
                    }));
            }
        }
    }
}

/// Where the fog is put on the cameras, in [`PostUpdate`]. Anything that
/// changes it, such as the view from inside water, runs after.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct FogSystems;

/// How far the fog reaches from the camera at its full size, in blocks: the
/// cylinder that ends it.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct FogShape {
    /// Sideways: the cylinder's radius.
    pub sideways: f32,
    /// Up to its top.
    pub up: f32,
    /// Down to its bottom.
    pub down: f32,
}

impl FogShape {
    /// The biggest cylinder that stays inside what `settings` draw wherever
    /// the camera is in its chunk, with a chunk to spare all round. It's
    /// never less than a chunk each way, so with tiny settings (a radius of
    /// 4 or less, or 2 or fewer levels up or down) it doesn't quite fit.
    ///
    /// Drawn chunks are those within `radius - 1` chunks of the camera's
    /// chunk sideways (see [`StreamingSettings::drawn`]). A point within
    /// `d` blocks of the camera is in a chunk less than `d / 16 + 1` chunks
    /// away on each axis, so up to `d / 16 + √2` chunks away diagonally:
    /// `d` up to `radius - 1 - √2` chunks fits. The spare chunk keeps the
    /// chunks that start loading when the camera moves into the next chunk
    /// outside: they're at least a chunk nearer the edge than those were.
    ///
    /// With the land loaded around the player at any height
    /// ([`StreamingSettings::surface`]), it doesn't close in up or down
    /// ([`OPEN_VERTICALLY`]): the land below and above is there however
    /// far it is, so from a summit the valleys show, and from high in the
    /// air the ground.
    pub fn new(settings: &StreamingSettings) -> Self {
        let size = CHUNK_SIZE as f32;
        let levels = settings.drawn_levels();
        let sideways = (settings.far_radius() as f32 - 2.0 - SQRT_2).max(1.0) * size;
        if settings.surface > 0 {
            return Self {
                sideways,
                up: OPEN_VERTICALLY,
                down: OPEN_VERTICALLY,
            };
        }
        Self {
            sideways,
            // The camera's chunk is drawn up to its top, `above - 1` chunks
            // up, so `above - 1` chunks above the camera are always drawn,
            // less one to spare; likewise below.
            up: (*levels.end() as f32 - 1.0).max(1.0) * size,
            down: (-*levels.start() as f32 - 1.0).max(1.0) * size,
        }
    }

    /// How far `offset` from the camera is through the cylinder: 1 on its
    /// surface, more outside.
    pub fn depth(&self, offset: Vec3) -> f32 {
        (offset.xz().length() / self.sideways)
            .max(offset.y / self.up)
            .max(-offset.y / self.down)
    }
}

/// The fog's size and shape.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Resource)]
pub struct ChunkFog {
    /// Its full size.
    pub shape: FogShape,
    /// How big it is now, as a fraction of [`Self::shape`].
    pub scale: f32,
    /// How big it's heading for: as far as the world is drawn.
    pub target: f32,
    /// How far it's darkened for being underground: 0 under
    /// the sky, 1 underground.
    pub under: f32,
    /// Whether it reaches out to the distant land ([`LoadedLand::far`]),
    /// or only to the chunks.
    pub far: bool,
}

impl Default for ChunkFog {
    /// As close as it gets: nothing's drawn yet.
    fn default() -> Self {
        let shape = FogShape::new(&StreamingSettings::default());
        Self {
            shape,
            scale: MIN_SCALE,
            target: MIN_SCALE,
            under: 0.0,
            far: false,
        }
    }
}

impl ChunkFog {
    /// Whether the fog has reached the edge of the drawn world, its colour
    /// done easing too, and that edge isn't right at the camera (nothing
    /// drawn, or not known yet).
    pub fn settled(&self) -> bool {
        self.scale == self.target && matches!(self.under, 0.0 | 1.0) && self.target > MIN_SCALE
    }

    /// Moves the fog toward `target` over `seconds`: in at once, so what
    /// isn't drawn is never seen, and out smoothly.
    pub fn approach(&mut self, target: f32, seconds: f32) {
        self.target = target;
        if target < self.scale {
            self.scale = target;
            return;
        }
        self.scale += (target - self.scale) * (1.0 - (-seconds / OPEN_SECONDS).exp());
        if (self.scale - target).abs() < SNAP {
            self.scale = target;
        }
    }
}

/// How far around the player the server last said the client has every
/// chunk in its range ([`ServerMessage::Loaded`]), and before that from
/// the chunk next to it, which still holds while the player crosses into
/// the next chunk: what was loaded around the chunk it left only unloads
/// past the margin.
#[derive(Resource, Reflect, Debug, Clone, Copy, Default, PartialEq)]
#[reflect(Resource)]
pub struct LoadedLand {
    /// The last word.
    pub now: Option<LoadedAround>,
    /// The one before, if it was around a chunk next to `now`'s.
    pub before: Option<LoadedAround>,
    /// Whether the distant land has all come since the player last
    /// jumped (moved further than the next chunk): once it has, the fog
    /// opens out to it, and new tiles at its far edge come inside the fog.
    pub far: bool,
    /// The view distance the player's just changed to, until the server
    /// says something of it: what it says of another till then was said
    /// before it heard, and its distant land may be going.
    awaited: Option<i32>,
    /// A dedicated server can have a shorter full-resolution range.
    server_surface: Option<i32>,
}

/// The server has sent the surface and cylinder interior in every
/// column nearer than `radius` chunks to `around`.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct LoadedAround {
    pub around: IVec3,
    pub radius: f32,
}

impl LoadedAround {
    /// How far sideways from `camera` the world is drawn, in blocks
    /// (negative when the camera's past it). A column is drawn once its
    /// neighbours have all their chunks too, so within `radius - √2`
    /// chunks of `around`'s column; a point `d` blocks from the middle of
    /// that is in a column at most `d + 8√2` blocks (half a chunk's
    /// diagonal) from it.
    ///
    /// The box is around the player's level, so a word on it holds only
    /// with the camera within a level of `around` (after a jump up or
    /// down, nothing's known yet); the land is loaded whatever its height.
    pub fn reach(&self, camera: impl Into<bevy::math::DVec3>) -> f32 {
        let camera = camera.into();
        let level = ChunkCoord::split(camera.floor().as_ivec3()).0.0.y;
        if (level - self.around.y).abs() > 1 {
            return f32::NEG_INFINITY;
        }
        let size = CHUNK_SIZE as f32;
        let middle = (self.around.xz().as_dvec2() + 0.5) * f64::from(size);
        (self.radius - 1.5 * SQRT_2) * size - camera.xz().distance(middle) as f32
    }
}

impl LoadedLand {
    /// Trusts what's been heard no further out than the land's now loaded,
    /// `surface` chunks: what was beyond may go, though the player stays
    /// where it is, and a wider range's distant land is still to come.
    pub fn limit(&mut self, surface: i32) {
        for word in [&mut self.now, &mut self.before].into_iter().flatten() {
            let most = surface as f32 + 1.0;
            word.radius = word.radius.min(most);
        }
        self.far = false;
        self.awaited = Some(surface);
    }

    /// Whether a word said with the land loaded out to `surface` chunks
    /// may be taken for the distant land: not one from before the server
    /// heard of the view distance the player's changed to.
    fn trusts_far(&mut self, surface: i32) -> bool {
        self.awaited.take_if(|awaited| *awaited == surface);
        self.awaited.is_none()
    }

    /// Takes in the server's word.
    pub fn hear(&mut self, around: IVec3, radius: f32, far: bool) {
        let mut heard = LoadedAround { around, radius };
        match self.now {
            Some(now) if (now.around - around).abs().max_element() > 1 => {
                // A jump: what was loaded around the old place is going,
                // and the distant land is the new place's to send.
                self.before = None;
                self.far = false;
            }
            // While the player stays in its chunk, nothing it had goes:
            // a column whose land grew into a new chunk still has what it
            // had, drawn.
            Some(now) if now.around == around => {
                heard.radius = radius.max(now.radius);
            }
            Some(now) => self.before = Some(now),
            None => {}
        }
        self.now = Some(heard);
        self.far |= far;
    }

    /// Whether the distant land has all come around `camera`: the last
    /// word was from its chunk or one next to it (until the server hears
    /// of a jump, the word is the old place's).
    pub fn far_around(&self, camera: impl Into<bevy::math::DVec3>) -> bool {
        let camera = camera.into();
        let chunk = ChunkCoord::split(camera.floor().as_ivec3()).0.0;
        self.far
            && self
                .now
                .is_some_and(|now| (now.around - chunk).xz().abs().max_element() <= 1)
    }

    /// How far sideways from `camera` the world is drawn, in blocks, by
    /// the better of the last word and the one before (see
    /// [`LoadedAround::reach`]).
    pub fn reach(&self, camera: impl Into<bevy::math::DVec3>) -> f32 {
        let camera = camera.into();
        [self.now, self.before]
            .into_iter()
            .flatten()
            .map(|loaded| loaded.reach(camera))
            .fold(f32::NEG_INFINITY, f32::max)
    }
}

/// How far through `shape` from `camera` the nearest of the `undrawn`
/// chunks is, by its nearest point: at most 1.
pub fn undrawn_reach(
    camera: impl Into<bevy::math::DVec3>,
    shape: &FogShape,
    undrawn: impl IntoIterator<Item = IVec3>,
) -> f32 {
    let camera = camera.into();
    let size = CHUNK_SIZE as f64;
    // How far `at` is from chunk `low`'s span along one axis: negative
    // below it, positive above, zero inside.
    let gap = |low: i32, at: f64| {
        let (low, high) = (low as f64 * size, (low + 1) as f64 * size);
        if at < low {
            low - at
        } else if at > high {
            high - at
        } else {
            0.0
        }
    };
    undrawn
        .into_iter()
        .map(|chunk| {
            let offset = bevy::math::DVec3::new(
                gap(chunk.x, camera.x),
                gap(chunk.y, camera.y),
                gap(chunk.z, camera.z),
            );
            shape.depth(offset.as_vec3())
        })
        .fold(1.0, f32::min)
}

fn forget_what_may_go(
    settings: Res<StreamingSettings>,
    mut last: Local<Option<i32>>,
    mut loaded: ResMut<LoadedLand>,
) {
    let was = last.replace(settings.surface);
    if was.is_some_and(|was| was != settings.surface) && loaded.now.is_some() {
        loaded.limit(settings.surface);
    }
}

/// Takes in what the server says is loaded around the player. What it said
/// of a wider range than the player's just chosen, on its way since, goes
/// for no more than the new one's.
fn hear_what_is_loaded(
    mut messages: MessageReader<FromServer>,
    settings: Option<Res<StreamingSettings>>,
    mut loaded: ResMut<LoadedLand>,
    mut fog: ResMut<ChunkFog>,
) {
    for FromServer(message) in messages.read() {
        // The same coordinates on another planet say nothing about
        // what's drawn here. Keep reports after the marker in this batch.
        if matches!(message, ServerMessage::ChunksOf { .. }) {
            *loaded = default();
            *fog = default();
        } else if let ServerMessage::Loaded {
            around,
            radius,
            surface,
            far,
        } = *message
        {
            let most = settings.as_ref().map_or(f32::INFINITY, |settings| {
                settings.view_radius() as f32 + 1.0
            });
            loaded.server_surface = (surface > 0).then_some(surface);
            let far = loaded.trusts_far(surface) && far;
            loaded.hear(around, radius.min(most), far);
        }
    }
}

/// Moves [`ChunkFog`] toward the edge of the drawn world: no further out
/// than the server has sent everything ([`LoadedLand`]), nor than the
/// nearest chunk the client has that could be drawn but isn't yet
/// (waiting for its mesh). With the distant land all come, out to it,
/// whatever the chunks: what isn't drawn yet is under the distant land.
fn follow_the_drawn_world(
    origin: crate::origin::Origin,
    camera: Query<&GlobalTransform, With<EyeView>>,
    settings: Res<StreamingSettings>,
    far: Option<Res<FarLevels>>,
    map: Res<ChunkMap>,
    undrawn: Query<
        (&ChunkCoord, &Chunk, Has<UnderTheLand>),
        (Without<Meshed>, Without<AwaitingNeighbours>),
    >,
    loaded: Res<LoadedLand>,
    visit: Res<PlanetVisit>,
    // Distant land not drawn yet: tiles never meshed.
    far_unmeshed: Query<(), (With<FarTile>, Without<FarPieces>)>,
    time: Res<Time>,
    underground: Underground,
    mut fog: ResMut<ChunkFog>,
) {
    let Some(camera) = camera.iter().next() else {
        return;
    };
    // Underground: no sky light where the eyes are (see
    // `light::underground`).
    let under = match underground.at(origin.voxel(camera.translation())) {
        true => 1.0,
        false => 0.0,
    };
    let camera = origin.world(camera.translation());
    // As far as the distant land the server sends, if any.
    let settings = &StreamingSettings {
        far: far.map_or(0, |far| far.0),
        ..settings.clone()
    };
    // Out to the distant land once it has all come, and to the chunks
    // till then: the fog's least is a share of the chunks' reach, so it
    // closes in on the camera while the chunks load.
    // It opens out once the distant land's tiles have all been drawn too,
    // then stays out while new ones mesh at its edge.
    let far = !visit.changing()
        && loaded.far_around(camera)
        && settings.far > 0
        && settings.surface > 0
        && (fog.far || far_unmeshed.is_empty());
    fog.under += (under - fog.under) * (1.0 - (-time.delta_secs() / UNDER_SECONDS).exp());
    if (fog.under - under).abs() < SNAP {
        fog.under = under;
    }
    let shape = match far {
        true => FogShape::new(settings),
        false => FogShape::new(&StreamingSettings {
            far: 0,
            ..settings.clone()
        }),
    };
    if fog.far != far {
        // Where it ends stays put as the shape switches.
        fog.scale = (fog.scale * fog.shape.sideways / shape.sideways).min(1.0);
        fog.far = far;
    }
    fog.shape = shape;
    let eyes = ChunkCoord::split(camera.floor().as_ivec3()).0;
    let reach = if far {
        1.0
    } else {
        // A vertical step exposes a new outer layer. Its inner neighbour
        // can now mesh, but waiting on it would collapse the horizontal
        // view even when that layer is directly below the player.
        let levels = settings.drawn_levels();
        // Loaded and all air counts as drawn: there's nothing in it to
        // hide (flying, the sky around the player loads ahead of its
        // meshes).
        let undrawn = undrawn
            .iter()
            .filter(|(coord, chunk, under_the_land)| {
                let dy = coord.0.y - eyes.0.y;
                !(*under_the_land && (dy <= *levels.start() || dy >= *levels.end()))
                    && !(chunk.voxels().uniform() == Some(BlockState::AIR)
                        && (chunk.fluid_layer().uniform()).is_some_and(|(kind, _)| kind.is_air()))
            })
            .map(|(coord, ..)| coord.0);
        let sent = (loaded.reach(camera) / fog.shape.sideways).clamp(0.0, 1.0);
        undrawn_reach(camera, &fog.shape, undrawn).min(sent)
    };
    // The eyes' own chunk not here (a jump, as it loads): nothing around
    // is known.
    let reach = if !visit.changing() && map.get(eyes).is_some() {
        reach
    } else {
        0.0
    };
    fog.approach(reach.max(MIN_SCALE), time.delta_secs());
}

/// The [`DistanceFog`] falloff that carries `fog` to the shader.
pub fn falloff(
    fog: &ChunkFog,
    settings: &StreamingSettings,
    server_surface: Option<i32>,
) -> FogFalloff {
    let FogShape { sideways, up, down } = fog.shape;
    // Below the surface, the outermost fully surrounded chunks fade
    // at the cylinder edge. This is independent of the camera's light.
    let size = CHUNK_SIZE as f32;
    let full = settings.view_radius();
    let radius = (server_surface.unwrap_or(full).min(full) as f32 - 1.0 - SQRT_2).max(1.0) * size;
    let height = (settings.above.min(settings.below) - 1).max(1) as f32 * size;
    FogFalloff::Atmospheric {
        extinction: Vec3::new(sideways, up, down) * fog.scale,
        inscattering: Vec3::new(FOG_START, radius, height),
    }
}

/// The [`DistanceFog`] falloff for fog that's clear up to `start` blocks
/// from the camera and thick from `end`, in every direction.
pub fn falloff_between(start: f32, end: f32) -> FogFalloff {
    FogFalloff::Atmospheric {
        extinction: Vec3::splat(end),
        inscattering: Vec3::new(start / end, 0.0, 0.0),
    }
}

/// Puts [`ChunkFog`] on the cameras, in the sky's colour.
fn apply_fog(
    fog: Res<ChunkFog>,
    sky: Res<ClearColor>,
    settings: Res<StreamingSettings>,
    loaded: Res<LoadedLand>,
    mut views: Query<(&mut DistanceFog, Option<&mut Camera>), With<EyeView>>,
) {
    // Darkened underground.
    let color = match fog.under {
        0.0 => sky.0,
        under => (sky.0.to_linear() * (1.0 - under))
            .with_alpha(sky.0.alpha())
            .into(),
    };
    for (mut view, camera) in &mut views {
        view.color = color;
        // What's behind the land darkens with it.
        if let Some(mut camera) = camera {
            let same = match (&camera.clear_color, fog.under) {
                (ClearColorConfig::Default, 0.0) => true,
                (ClearColorConfig::Custom(now), under) => under != 0.0 && *now == color,
                _ => false,
            };
            if !same {
                camera.clear_color = match fog.under {
                    0.0 => ClearColorConfig::Default,
                    _ => ClearColorConfig::Custom(color),
                };
            }
        }
        view.falloff = falloff(&fog, &settings, loaded.server_surface);
    }
}

/// With the eyes inside a fluid, the fog is the fluid's: its color, from
/// right at the eyes out to its `view.distance`, in place of the fog at the
/// edge of the world.
fn fog_inside_fluid(
    origin: crate::origin::Origin,
    fluids: FluidView,
    mut views: Query<(&GlobalTransform, &mut DistanceFog), With<EyeView>>,
) {
    for (transform, mut fog) in &mut views {
        let inside = fluids.fluid_at(origin.world(transform.translation()));
        let Some(fluid) = inside.and_then(|kind| fluids.fluid(kind)) else {
            continue;
        };
        fog.color = fluid.view_color;
        fog.falloff = falloff_between(0.0, fluid.view_distance);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::{platform::collections::HashSet, time::TimeUpdateStrategy};

    use super::*;
    use defaria_core::{
        content::{FULL_FLUID, block, fixture},
        light::{ChunkLight, Light},
        testing::insert_chunk,
        world::{CHUNK_VOLUME, Chunk, VoxelFluid},
    };

    fn settings() -> StreamingSettings {
        StreamingSettings {
            radius: 6,
            above: 4,
            below: 5,
            surface: 0,
            ..default()
        }
    }

    /// Every chunk the settings draw around chunk `center`.
    fn everything(settings: &StreamingSettings, center: IVec3) -> HashSet<IVec3> {
        let r = settings.radius;
        let mut chunks = HashSet::new();
        for x in -r..=r {
            for z in -r..=r {
                for y in settings.drawn_levels() {
                    let offset = IVec3::new(x, y, z);
                    if settings.drawn(offset) {
                        chunks.insert(center + offset);
                    }
                }
            }
        }
        chunks
    }

    #[test]
    fn the_shape_fits_inside_the_drawn_world() {
        let settings = settings();
        let shape = FogShape::new(&settings);
        let size = CHUNK_SIZE as f32;
        assert_eq!(shape.up, 2.0 * size);
        assert_eq!(shape.down, 3.0 * size);
        assert_eq!(shape.sideways, (4.0 - SQRT_2) * size);

        // Every point inside it is in a drawn chunk, wherever the camera
        // is in its chunk.
        let drawn = everything(&settings, IVec3::ZERO);
        for camera in [Vec3::ZERO, Vec3::splat(8.0), Vec3::splat(15.99)] {
            for step in 0..64 {
                let angle = step as f32 / 64.0 * std::f32::consts::TAU;
                for offset in [
                    Vec3::new(angle.cos(), 0.0, angle.sin()) * shape.sideways,
                    Vec3::new(angle.cos() * shape.sideways, shape.up, 0.0),
                    Vec3::new(0.0, -shape.down, angle.sin() * shape.sideways),
                ] {
                    let point = (camera + offset * 0.999).floor().as_ivec3();
                    let (chunk, _) = ChunkCoord::split(point);
                    assert!(drawn.contains(&chunk.0), "{camera} + {offset}");
                }
            }
        }
    }

    /// Everything loaded around chunk (0, 0, 0), as the server would say
    /// with `settings`.
    fn all_loaded(settings: &StreamingSettings) -> LoadedLand {
        let mut loaded = LoadedLand::default();
        let radius = settings.view_radius() as f32 + 1.0;
        loaded.hear(IVec3::ZERO, radius, true);
        loaded
    }

    /// With everything loaded, the fog fits wherever the camera is in its
    /// chunk, and in the chunk next to it before the server's word on the
    /// new chunk has come.
    #[test]
    fn with_everything_loaded_the_fog_is_full_size() {
        for settings in [
            settings(),
            StreamingSettings {
                surface: 16,
                far: 0,
                ..settings()
            },
        ] {
            let shape = FogShape::new(&settings);
            let loaded = all_loaded(&settings);
            let size = CHUNK_SIZE as f32;
            for camera in [
                Vec3::ZERO,
                Vec3::splat(8.0),
                Vec3::splat(15.99),
                Vec3::new(size + 15.99, 8.0, -15.99),
                Vec3::new(8.0, 8.0, size + 15.99),
            ] {
                assert!(loaded.reach(camera) >= shape.sideways, "{camera}");
            }
        }
    }

    /// The server's word on what's loaded holds out to the columns whose
    /// neighbours have everything: a point closer than the reach is in a
    /// column within `radius - √2` chunks.
    #[test]
    fn the_reach_stays_inside_the_drawn_columns() {
        let loaded = LoadedAround {
            around: IVec3::new(3, 0, -2),
            radius: 6.0,
        };
        let size = CHUNK_SIZE as f32;
        for camera in [Vec3::new(56.0, 0.0, -24.0), Vec3::new(50.0, 3.0, -30.0)] {
            let reach = loaded.reach(camera);
            assert!(reach > 0.0);
            for step in 0..256 {
                let angle = step as f32 / 256.0 * std::f32::consts::TAU;
                let point = camera + Vec3::new(angle.cos(), 0.0, angle.sin()) * reach * 0.999;
                let column = (point.xz() / size).floor().as_ivec2();
                let offset = (column - loaded.around.xz()).as_vec2().length();
                assert!(offset + SQRT_2 < loaded.radius, "{camera} {point}");
            }
        }
        // Past it, nothing.
        assert!(loaded.reach(Vec3::new(56.0 + 6.0 * size, 0.0, -24.0)) < 0.0);
        // A vertical jump leaves the loaded cylinder.
        let below = Vec3::new(56.0, -2.0 * size, -24.0);
        assert_eq!(loaded.reach(below), f32::NEG_INFINITY);
        assert!(loaded.reach(Vec3::new(56.0, -size, -24.0)) > 0.0);
    }

    /// Crossing into the next chunk keeps the word on the last one until
    /// the next comes; a jump drops it, and the distant land with it.
    #[test]
    fn the_word_before_holds_only_next_door() {
        let mut loaded = LoadedLand::default();
        assert_eq!(loaded.reach(Vec3::ZERO), f32::NEG_INFINITY);
        loaded.hear(IVec3::ZERO, 10.0, true);
        loaded.hear(IVec3::X, 3.0, false);
        let camera = Vec3::new(17.0, 8.0, 8.0);
        assert_eq!(loaded.before.unwrap().radius, 10.0);
        assert!(loaded.far, "the distant land isn't gone for a step");
        assert_eq!(
            loaded.reach(camera),
            loaded.before.unwrap().reach(camera),
            "the better of the two"
        );
        assert!(loaded.far_around(camera));
        assert!(!loaded.far_around(camera + Vec3::X * 2000.0), "jumped");
        // In the same chunk, the radius never shrinks: what was there stays.
        loaded.hear(IVec3::X, 2.0, false);
        assert_eq!(loaded.now.unwrap().radius, 3.0);
        loaded.hear(IVec3::new(5, 0, 0), 10.0, false);
        assert_eq!(loaded.before, None);
        assert!(!loaded.far);
    }

    #[test]
    fn the_fog_stops_at_the_nearest_chunk_not_drawn() {
        let settings = settings();
        let shape = FogShape::new(&settings);
        let camera = Vec3::splat(8.0);
        assert_eq!(undrawn_reach(camera, &shape, []), 1.0);
        // A chunk two columns east, at the camera's level: 24 blocks away
        // sideways.
        let reach = undrawn_reach(camera, &shape, [IVec3::new(2, 0, 0)]);
        assert_eq!(reach, 24.0 / shape.sideways);
        // One straight above, a level up, is 8 blocks up; the nearer wins.
        let reach = undrawn_reach(camera, &shape, [IVec3::new(2, 0, 0), IVec3::new(0, 1, 0)]);
        assert_eq!(reach, 8.0 / shape.up);
        // The camera's own: right here.
        assert_eq!(undrawn_reach(camera, &shape, [IVec3::ZERO]), 0.0);
    }

    /// A loaded chunk that's all air counts as drawn though it isn't
    /// meshed yet: there's nothing in it to hide. One with something in it
    /// doesn't.
    #[test]
    fn all_air_chunks_count_as_drawn() {
        let settings = settings();
        let gap = IVec3::new(1, 0, 0);
        let opens = |chunk: Chunk| {
            let (mut app, _) = fog_app(settings.clone());
            app.insert_resource(all_loaded(&settings));
            draw(
                &mut app,
                everything(&settings, IVec3::ZERO)
                    .into_iter()
                    .filter(|&c| c != gap),
            );
            insert_chunk(&mut app, gap, chunk);
            for _ in 0..600 {
                app.update();
            }
            app.world().resource::<ChunkFog>().scale == 1.0
        };
        assert!(opens(Chunk::default()));
        assert!(!opens(Chunk::filled(block("stone"))));
    }

    /// A mesh gap near the eyes counts even if marked under the land.
    #[test]
    fn mesh_gaps_count_in_any_light() {
        let settings = StreamingSettings {
            surface: 10,
            ..settings()
        };
        let gap = IVec3::new(2, -1, 0);
        // Whether the fog opens all the way with `gap` not drawn (marked
        // under the land or not), the server's word `loaded`, and the
        // camera's chunk lit by the sky or not.
        let opens = |under_the_land: bool, loaded: LoadedLand, sky: u8| {
            let (mut app, _) = fog_app(settings.clone());
            app.insert_resource(loaded);
            draw(
                &mut app,
                everything(&settings, IVec3::ZERO)
                    .into_iter()
                    .filter(|c| *c != gap && *c != IVec3::ZERO),
            );
            let light = ChunkLight::uniform(Light::new(sky, [0; 3]));
            insert_chunk(&mut app, IVec3::ZERO, (light, Meshed));
            let entity = insert_chunk(&mut app, gap, Chunk::filled(block("stone")));
            if under_the_land {
                app.world_mut().entity_mut(entity).insert(UnderTheLand);
            }
            for _ in 0..600 {
                app.update();
            }
            app.world().resource::<ChunkFog>().scale == 1.0
        };
        let all = all_loaded(&settings);
        assert!(!opens(true, all, 15));
        assert!(!opens(false, all, 15));
        assert!(!opens(true, all, 0), "underground");
        // The eyes in a chunk under the land, lit a little from a cave's
        // mouth: as underground.
        {
            let (mut app, _) = fog_app(settings.clone());
            app.insert_resource(all_loaded(&settings));
            draw(
                &mut app,
                everything(&settings, IVec3::ZERO)
                    .into_iter()
                    .filter(|c| *c != gap && *c != IVec3::ZERO),
            );
            let light = ChunkLight::uniform(Light::new(2, [0; 3]));
            insert_chunk(&mut app, IVec3::ZERO, (light, Meshed, UnderTheLand));
            let entity = insert_chunk(&mut app, gap, Chunk::filled(block("stone")));
            app.world_mut().entity_mut(entity).insert(UnderTheLand);
            for _ in 0..600 {
                app.update();
            }
            let fog = *app.world().resource::<ChunkFog>();
            assert_eq!(fog.under, 0.0, "the eyes see a little of the sky");
            assert!(fog.scale < 1.0, "{fog:?}");
        }
        // A server-side gap also limits the view.
        let mut neither = LoadedLand::default();
        neither.hear(IVec3::ZERO, 1.0, true);
        assert!(!opens(true, neither, 15));
    }

    #[test]
    fn underground_only_the_fog_colour_changes() {
        let settings = StreamingSettings {
            surface: 10,
            far: 0,
            ..settings()
        };
        let open = FogShape::new(&settings);
        let (mut app, view) = fog_app(settings.clone());
        app.insert_resource(all_loaded(&settings));
        draw(&mut app, everything(&settings, IVec3::ZERO));
        let camera = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(IVec3::ZERO))
            .unwrap();
        let light = |sky: u8, app: &mut App| {
            let light = ChunkLight::uniform(Light::new(sky, [0; 3]));
            app.world_mut().entity_mut(camera).insert(light);
        };
        light(0, &mut app);
        for _ in 0..300 {
            app.update();
        }
        let fog = *app.world().resource::<ChunkFog>();
        assert_eq!(fog.under, 1.0);
        assert_eq!(fog.shape, open);
        let (color, ..) = view_fog(&app, view);
        assert_eq!(color.to_linear().red, 0.0);
        assert!(fog.settled());
        light(15, &mut app);
        app.update();
        let fog = *app.world().resource::<ChunkFog>();
        assert!(fog.under > 0.0 && fog.under < 1.0, "{}", fog.under);
        assert_eq!(fog.shape, open);
        assert!(!fog.settled());
        for _ in 0..300 {
            app.update();
        }
        let fog = *app.world().resource::<ChunkFog>();
        assert_eq!((fog.under, fog.shape), (0.0, open));
        assert_eq!(view_fog(&app, view).0, Color::srgb(0.1, 0.2, 0.3));
    }

    #[test]
    fn only_cave_meshes_get_the_finite_edges_even_when_identified_late() {
        use bevy::mesh::MeshTag;
        let mut app = App::new();
        app.add_systems(PostUpdate, tag_cave_meshes);
        let root = app.world_mut().spawn((Meshed, MeshTag::new(13))).id();
        app.update();
        let tag = |app: &App, entity| app.world().get::<MeshTag>(entity).unwrap().value;
        assert_eq!(tag(&app, root), 13);
        app.world_mut().entity_mut(root).insert(UnderTheLand);
        app.update();
        assert_eq!(tag(&app, root), CAVE | 13);
        let cutout = app.world_mut().spawn_empty().id();
        let translucent = app.world_mut().spawn_empty().id();
        app.world_mut().entity_mut(root).insert(ChunkParts {
            cutout,
            translucent,
        });
        app.update();
        for part in [cutout, translucent] {
            assert_eq!(tag(&app, part), CAVE);
        }
        app.world_mut().entity_mut(root).remove::<UnderTheLand>();
        app.update();
        assert_eq!(tag(&app, root), 13);
        for part in [cutout, translucent] {
            assert!(app.world().get::<MeshTag>(part).is_none());
        }
    }

    #[test]
    fn distant_land_stays_in_view_in_the_dark() {
        let settings = StreamingSettings {
            far: defaria_core::far::MAX_LEVELS,
            ..default()
        };
        let (mut app, _) = fog_app(settings.clone());
        app.insert_resource(FarLevels(settings.far));
        app.insert_resource(all_loaded(&settings));
        insert_chunk(
            &mut app,
            IVec3::ZERO,
            (Meshed, ChunkLight::uniform(Light::DARK)),
        );
        for _ in 0..400 {
            app.update();
        }
        let fog = app.world().resource::<ChunkFog>();
        assert_eq!(fog.under, 1.0);
        assert_eq!(fog.scale, 1.0);
        assert_eq!(fog.shape, FogShape::new(&settings));
        let FogFalloff::Atmospheric {
            extinction,
            inscattering,
        } = falloff(fog, &settings, None)
        else {
            unreachable!()
        };
        assert_eq!(extinction.x, fog.shape.sideways);
        assert_eq!(inscattering.y, (24.0 - 1.0 - SQRT_2) * 16.0);
        assert_eq!(inscattering.z, 48.0);
        let FogFalloff::Atmospheric { inscattering, .. } = falloff(fog, &settings, Some(8)) else {
            unreachable!()
        };
        assert_eq!(inscattering.y, (8.0 - 1.0 - SQRT_2) * 16.0);
    }

    /// Deep in the sea, which dims the sky light, the eyes are still under
    /// the sky: the fog stays open, a block floating over the water above
    /// them too. In a flooded cave, with no sky over the water, it darkens.
    #[test]
    fn under_the_sea_isnt_underground() {
        let settings = StreamingSettings {
            surface: 10,
            ..settings()
        };
        let (mut app, _) = fog_app(settings.clone());
        let mut water = Chunk::default();
        for i in 0..CHUNK_VOLUME {
            water.fill_fluid_at(Chunk::position_of(i), block("water"));
        }
        let dark = ChunkLight::uniform(Light::new(0, [0; 3]));
        insert_chunk(&mut app, IVec3::ZERO, (water, dark.clone(), Meshed));
        let above = insert_chunk(
            &mut app,
            IVec3::Y,
            (
                Chunk::default(),
                ChunkLight::uniform(Light::new(15, [0; 3])),
                Meshed,
            ),
        );
        for _ in 0..300 {
            app.update();
        }
        assert_eq!(app.world().resource::<ChunkFog>().under, 0.0);
        // A block over the column, lit around: the water's top still has
        // sky light from the side.
        let mut covered = ChunkLight::uniform(Light::new(0, [0; 3]));
        for i in 0..CHUNK_VOLUME {
            let pos = Chunk::position_of(i);
            // The water's top layer, under the block too, lit from the
            // side.
            if pos.y == 15 {
                covered.set_at(pos, Light::new(12, [0; 3]));
            }
        }
        let mut block_over = Chunk::default();
        block_over.set_at(IVec3::new(8, 0, 8), block("stone"));
        let mut stone_light = ChunkLight::uniform(Light::new(15, [0; 3]));
        stone_light.set_at(IVec3::new(8, 0, 8), Light::new(0, [0; 3]));
        app.world_mut()
            .entity_mut(above)
            .insert((block_over, stone_light));
        let water = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(IVec3::ZERO))
            .unwrap();
        app.world_mut().entity_mut(water).insert(covered);
        for _ in 0..300 {
            app.update();
        }
        assert_eq!(app.world().resource::<ChunkFog>().under, 0.0);
        app.world_mut().entity_mut(water).insert(dark.clone());
        app.world_mut().entity_mut(above).insert(dark);
        for _ in 0..300 {
            app.update();
        }
        assert_eq!(app.world().resource::<ChunkFog>().under, 1.0);
    }

    #[test]
    fn the_fog_closes_at_once_and_opens_slowly() {
        let shape = FogShape::new(&settings());
        let at = |scale: f32| ChunkFog {
            shape,
            scale,
            target: scale,
            under: 0.0,
            far: false,
        };

        // In, at once: what's beyond it isn't drawn.
        let mut fog = at(1.0);
        fog.approach(0.5, 0.01);
        assert_eq!(fog.scale, 0.5);
        // Out, one step, against the exponential approach it should
        // follow.
        let mut fog = at(0.5);
        fog.approach(1.0, 0.1);
        let opened = 0.5 + 0.5 * (1.0 - (-0.1 / OPEN_SECONDS).exp());
        assert!((fog.scale - opened).abs() < 1e-5, "{}", fog.scale);

        // The same however the time is split into frames.
        {
            let target = 1.0;
            let (mut once, mut twice) = (at(0.75), at(0.75));
            once.approach(target, 0.1);
            twice.approach(target, 0.05);
            twice.approach(target, 0.05);
            assert!((once.scale - twice.scale).abs() < 1e-6);
        }

        // It gets there in the end, exactly.
        assert!(!fog.settled());
        for _ in 0..600 {
            fog.approach(1.0, 1.0 / 60.0);
        }
        assert!(fog.settled());
        assert_eq!(fog.scale, 1.0);

        // Where it already is, nothing happens.
        let mut fog = at(0.4);
        fog.approach(0.4, 0.1);
        assert_eq!(fog, at(0.4));
    }

    /// The fog plugin around a camera in chunk (0, 0, 0), with `settings`,
    /// stepping 16 ms a frame; and its eye view.
    fn fog_app(settings: StreamingSettings) -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin))
            .insert_resource(settings)
            .insert_resource(fixture().clone())
            .init_resource::<ChunkMap>()
            .insert_resource(ClearColor(Color::srgb(0.1, 0.2, 0.3)))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                16,
            )))
            .add_plugins(FogPlugin);
        // The eyes the view is a child of.
        let eyes = app
            .world_mut()
            .spawn(Transform::from_xyz(8.0, 8.0, 8.0))
            .id();
        let view = app.world_mut().spawn((EyeView, ChildOf(eyes))).id();
        (app, view)
    }

    /// Spawns a drawn chunk entity at each of `chunks`, in the chunk map.
    fn draw(app: &mut App, chunks: impl IntoIterator<Item = IVec3>) {
        for chunk in chunks {
            insert_chunk(app, chunk, Meshed);
        }
    }

    fn view_fog(app: &App, view: Entity) -> (Color, Vec3, f32) {
        let fog = app.world().get::<DistanceFog>(view).unwrap();
        let FogFalloff::Atmospheric {
            extinction,
            inscattering,
        } = fog.falloff
        else {
            panic!("the shape travels in the atmospheric falloff");
        };
        (fog.color, extinction, inscattering.x)
    }

    #[test]
    fn the_camera_has_fog_from_the_start() {
        let (app, view) = fog_app(settings());
        // Before any update: a required component, closed in.
        let shape = FogShape::new(&StreamingSettings::default());
        let (_, extinction, start) = view_fog(&app, view);
        assert_eq!(
            extinction,
            Vec3::new(shape.sideways, shape.up, shape.down) * MIN_SCALE
        );
        assert_eq!(start, FOG_START);
    }

    #[test]
    fn fog_waits_for_the_new_planets_land() {
        use crate::net::{ClientNetPlugin, ServerConnection};
        let (mut app, _) = fog_app(settings());
        let (client, mut server) = defaria_core::net::link();
        app.add_plugins(ClientNetPlugin)
            .insert_resource(ServerConnection(client));
        draw(&mut app, [IVec3::ZERO]);
        let loaded = |radius, far| ServerMessage::Loaded {
            around: IVec3::ZERO,
            radius,
            surface: 0,
            far,
        };
        let planet = |visit| ServerMessage::Planet {
            id: format!("test:planet_{visit}"),
            visit,
        };
        server.send(planet(0));
        server.send(ServerMessage::ChunksOf { visit: 0 });
        server.send(loaded(7.0, true));
        app.update();
        assert_eq!(app.world().resource::<ChunkFog>().target, 1.0);

        // The sky changed, but the old terrain is still going away.
        server.send(planet(1));
        app.update();
        assert_eq!(app.world().resource::<ChunkFog>().target, MIN_SCALE);

        // Same coordinates, only the camera's chunk here. The last report
        // from home and the first from here arrive in the same frame.
        server.send(loaded(7.0, true));
        server.send(ServerMessage::ChunksOf { visit: 1 });
        server.send(loaded(1.0, false));
        app.update();
        assert_eq!(app.world().resource::<ChunkFog>().target, MIN_SCALE);
        let land = app.world().resource::<LoadedLand>();
        assert_eq!(land.now.unwrap().radius, 1.0);
        assert!(!land.far);
        server.send(loaded(7.0, true));
        app.update();
        assert_eq!(app.world().resource::<ChunkFog>().target, 1.0);
        // Chunks first: keep the report, but wait for the sky.
        server.send(ServerMessage::ChunksOf { visit: 2 });
        server.send(loaded(7.0, true));
        app.update();
        assert_eq!(app.world().resource::<ChunkFog>().target, MIN_SCALE);
        server.send(planet(2));
        app.update();
        let fog = app.world().resource::<ChunkFog>();
        assert_eq!(fog.target, 1.0);
        assert!((MIN_SCALE..1.0).contains(&fog.scale));

        // Both streams together: no intervening frame to close the fog.
        app.world_mut().resource_mut::<ChunkFog>().scale = 1.0;
        server.send(planet(3));
        server.send(ServerMessage::ChunksOf { visit: 3 });
        server.send(loaded(7.0, true));
        app.update();
        let fog = app.world().resource::<ChunkFog>();
        assert_eq!(fog.target, 1.0);
        assert!((MIN_SCALE..1.0).contains(&fog.scale));
    }

    #[test]
    fn the_fog_opens_as_chunks_are_drawn_and_closes_on_a_gap() {
        let settings = settings();
        let shape = FogShape::new(&settings);
        let (mut app, view) = fog_app(settings.clone());
        app.update();
        app.update();
        // Nothing's drawn: as close as it gets, in the sky's colour.
        let fog = *app.world().resource::<ChunkFog>();
        assert_eq!((fog.scale, fog.target), (MIN_SCALE, MIN_SCALE));
        let (color, extinction, _) = view_fog(&app, view);
        assert_eq!(color, Color::srgb(0.1, 0.2, 0.3));
        let full = Vec3::new(shape.sideways, shape.up, shape.down);
        assert_eq!(extinction, full * MIN_SCALE);

        // Drawn, but the server hasn't said it's all there: still closed.
        draw(&mut app, everything(&settings, IVec3::ZERO));
        app.update();
        assert_eq!(app.world().resource::<ChunkFog>().scale, MIN_SCALE);

        // Everything's loaded and drawn: it opens all the way, a little
        // each frame, and the camera's fog follows.
        app.insert_resource(all_loaded(&settings));
        app.update();
        let first = app.world().resource::<ChunkFog>().scale;
        assert!(first > MIN_SCALE && first < 1.0, "{first}");
        assert_eq!(view_fog(&app, view).1, full * first);
        for _ in 0..600 {
            app.update();
        }
        let fog = *app.world().resource::<ChunkFog>();
        assert_eq!(fog.scale, 1.0);
        assert!(fog.settled());
        assert_eq!(view_fog(&app, view).1, full);

        // A chunk a level up isn't drawn any more (loaded, but not meshed):
        // the fog closes in to it, 8 blocks up.
        let gap = IVec3::new(0, 1, 0);
        let entity = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(gap))
            .unwrap();
        app.world_mut()
            .entity_mut(entity)
            .remove::<Meshed>()
            .insert(Chunk::filled(block("stone")));
        app.update();
        let fog = *app.world().resource::<ChunkFog>();
        assert_eq!(fog.target, 8.0 / shape.up);
        assert!(fog.scale < 1.0);

        // And the sky's colour is followed.
        app.insert_resource(ClearColor(Color::srgb(0.5, 0.5, 0.5)));
        app.update();
        assert_eq!(view_fog(&app, view).0, Color::srgb(0.5, 0.5, 0.5));
    }

    /// Opens the fog all the way around a camera in chunk (0, 0, 0).
    fn opened(settings: &StreamingSettings) -> (App, Entity) {
        let (mut app, view) = fog_app(settings.clone());
        app.insert_resource(all_loaded(settings));
        draw(&mut app, everything(settings, IVec3::ZERO));
        for _ in 0..600 {
            app.update();
        }
        assert_eq!(app.world().resource::<ChunkFog>().scale, 1.0);
        (app, view)
    }

    /// With the camera's own chunk not loaded (just after a jump), the fog
    /// closes in, whatever the server last said.
    #[test]
    fn without_the_cameras_chunk_the_fog_closes_in() {
        let (mut app, view) = opened(&settings());
        let eyes = app.world().get::<ChildOf>(view).unwrap().parent();
        app.world_mut()
            .get_mut::<Transform>(eyes)
            .unwrap()
            .translation
            .y += 300.0;
        app.update();
        assert_eq!(app.world().resource::<ChunkFog>().scale, MIN_SCALE);
    }

    /// Moving on faster than the world loads: three chunks east, nothing
    /// there is drawn, and the fog closes in.
    #[test]
    fn the_fog_looks_again_when_the_camera_changes_chunk() {
        let (mut app, view) = opened(&settings());
        let eyes = app.world().get::<ChildOf>(view).unwrap().parent();
        app.world_mut()
            .get_mut::<Transform>(eyes)
            .unwrap()
            .translation
            .x += 48.0;
        app.update();
        let fog = *app.world().resource::<ChunkFog>();
        assert!(fog.target < 1.0, "{fog:?}");
    }

    /// With the land loaded wherever it is, the fog reaches out to the
    /// land's radius sideways and doesn't close in up or down; and it
    /// waits only for the chunks of the box around the camera with all
    /// their neighbours in it, not those on its edge or above or below it,
    /// which may never be drawn.
    #[test]
    fn with_the_land_the_fog_opens_up_and_down() {
        let settings = StreamingSettings {
            radius: 4,
            above: 4,
            below: 4,
            surface: 16,
            far: 0,
            ..default()
        };
        let shape = FogShape::new(&settings);
        assert_eq!(shape.up, OPEN_VERTICALLY);
        assert_eq!(shape.down, OPEN_VERTICALLY);
        assert_eq!(shape.sideways, (16.0 - 2.0 - SQRT_2) * CHUNK_SIZE as f32);
        // With distant land, out to its furthest level: 16, 32, 64.
        let far = FogShape::new(&StreamingSettings {
            far: 2,
            ..settings.clone()
        });
        assert_eq!(far.sideways, (64.0 - 2.0 - SQRT_2) * CHUNK_SIZE as f32);
        // Chunks waiting for neighbours that may never come (on the box's
        // edge, over the land) aren't waited for.
        let (mut app, _) = fog_app(settings.clone());
        app.insert_resource(all_loaded(&settings));
        draw(&mut app, everything(&settings, IVec3::ZERO));
        insert_chunk(
            &mut app,
            IVec3::new(5, 0, 0),
            (Chunk::filled(block("stone")), AwaitingNeighbours),
        );
        for _ in 0..600 {
            app.update();
        }
        assert_eq!(app.world().resource::<ChunkFog>().scale, 1.0);
    }

    /// Loading further sends the fog further, once the server says it's
    /// loaded.
    #[test]
    fn the_fog_follows_the_settings() {
        let settings = settings();
        let (mut app, _) = opened(&settings);
        let further = StreamingSettings {
            radius: settings.radius + 4,
            ..settings
        };
        app.insert_resource(further.clone());
        app.update();
        let fog = *app.world().resource::<ChunkFog>();
        assert_eq!(fog.shape, FogShape::new(&further));
        assert!(fog.target < 1.0, "the new ring isn't loaded yet: {fog:?}");
        app.insert_resource(all_loaded(&further));
        draw(&mut app, everything(&further, IVec3::ZERO));
        for _ in 0..600 {
            app.update();
        }
        assert_eq!(app.world().resource::<ChunkFog>().scale, 1.0);
    }

    /// Till the distant land has come, the fog is the chunks' size, so its
    /// closest is close; once it has, the fog opens out to it, whatever
    /// chunks are still on their way, without jumping.
    #[test]
    fn with_the_distant_land_come_the_fog_opens_out_to_it() {
        let settings = StreamingSettings {
            surface: 8,
            far: 2,
            ..settings()
        };
        let (mut app, _) = fog_app(settings.clone());
        app.insert_resource(crate::far::FarLevels(settings.far));
        let mut loaded = LoadedLand::default();
        loaded.hear(IVec3::ZERO, 3.0, false);
        app.insert_resource(loaded);
        // The camera's own chunk, drawn; one beside it not.
        draw(&mut app, [IVec3::ZERO]);
        insert_chunk(&mut app, IVec3::new(1, 0, 0), Chunk::filled(block("stone")));
        for _ in 0..600 {
            app.update();
        }
        let near = FogShape::new(&StreamingSettings {
            far: 0,
            ..settings.clone()
        });
        let fog = *app.world().resource::<ChunkFog>();
        assert_eq!((fog.shape, fog.far, fog.scale), (near, false, MIN_SCALE));
        app.world_mut().resource_mut::<LoadedLand>().far = true;
        app.update();
        let fog = *app.world().resource::<ChunkFog>();
        assert!(fog.far);
        // From where it was, one frame's opening on.
        let end = fog.scale * fog.shape.sideways;
        let step = fog.shape.sideways * (1.0 - (-0.016f32 / OPEN_SECONDS).exp());
        assert!(
            end < MIN_SCALE * near.sideways + step * 1.01,
            "it jumped out to {end}"
        );
        for _ in 0..600 {
            app.update();
        }
        let fog = *app.world().resource::<ChunkFog>();
        assert_eq!(fog.scale, 1.0);
        assert_eq!(fog.shape, FogShape::new(&settings));
    }

    /// Having less land loaded while standing still, what's beyond isn't
    /// trusted to be there when there's to be more again, till the server
    /// says it's come back; nor is the distant land.
    #[test]
    fn another_view_distance_trusts_only_what_stays() {
        let mut app = App::new();
        app.add_message::<FromServer>()
            .init_resource::<LoadedLand>()
            .init_resource::<ChunkFog>()
            .insert_resource(StreamingSettings {
                surface: 24,
                ..settings()
            })
            .add_systems(
                Update,
                (
                    forget_what_may_go.run_if(resource_exists_and_changed::<StreamingSettings>),
                    hear_what_is_loaded,
                )
                    .chain(),
            );
        // With the land loaded out to `surface`, all of it there.
        let say = |app: &mut App, surface: i32| {
            let land = surface as f32 + 1.0;
            app.world_mut()
                .write_message(FromServer(ServerMessage::Loaded {
                    around: IVec3::ZERO,
                    radius: land,
                    surface,
                    far: true,
                }));
            app.update();
        };
        let land = |app: &App| {
            let loaded = app.world().resource::<LoadedLand>();
            (loaded.now.unwrap().radius, loaded.far)
        };
        let show = |app: &mut App, surface: i32| {
            app.world_mut().resource_mut::<StreamingSettings>().surface = surface;
            app.update();
        };
        say(&mut app, 24);
        assert_eq!(land(&app), (25.0, true));
        show(&mut app, 6);
        assert_eq!(land(&app), (7.0, false));
        // Said before the server heard.
        say(&mut app, 24);
        assert_eq!(land(&app), (7.0, false));
        say(&mut app, 6);
        assert_eq!(land(&app), (7.0, true));
        show(&mut app, 24);
        assert_eq!(land(&app), (7.0, false), "it's still to load again");
        say(&mut app, 6);
        assert_eq!(land(&app), (7.0, false), "nor has the distant land come");
        say(&mut app, 24);
        assert_eq!(land(&app), (25.0, true));
        // In a new world, nothing's been said yet, so the first word goes,
        // though its server loads less.
        *app.world_mut().resource_mut::<LoadedLand>() = default();
        show(&mut app, 32);
        say(&mut app, 24);
        assert_eq!(land(&app), (25.0, true));
        assert_eq!(
            app.world().resource::<LoadedLand>().server_surface,
            Some(24)
        );
        // Another setting changes nothing.
        app.world_mut()
            .resource_mut::<StreamingSettings>()
            .simulation = 3;
        app.update();
        assert_eq!(land(&app), (25.0, true));
    }

    /// The fog reaches as far as the distant land the server sends, and
    /// without any, only as far as the chunks.
    #[test]
    fn the_fog_reaches_the_distant_land_sent() {
        let settings = StreamingSettings {
            surface: 6,
            far: 3,
            ..settings()
        };
        let (mut app, _) = opened(&settings);
        let none = StreamingSettings {
            far: 0,
            ..settings.clone()
        };
        assert_eq!(
            app.world().resource::<ChunkFog>().shape,
            FogShape::new(&none)
        );
        app.insert_resource(FarLevels(2));
        app.update();
        let two = StreamingSettings { far: 2, ..settings };
        let shape = app.world().resource::<ChunkFog>().shape;
        assert_eq!(shape, FogShape::new(&two));
        assert!(shape.sideways > FogShape::new(&none).sideways);
    }

    /// Fog between two distances ends at the far one in every direction,
    /// and starts the near one's share of the way there.
    #[test]
    fn fog_between_two_distances() {
        let FogFalloff::Atmospheric {
            extinction,
            inscattering,
        } = falloff_between(2.0, 8.0)
        else {
            panic!("not the cylinder encoding");
        };
        assert_eq!(extinction, Vec3::splat(8.0));
        assert_eq!(inscattering.x, 0.25);
    }

    /// With the eyes under a fluid's surface, the fog is the fluid's; above
    /// it, or in a voxel's empty top, it's left alone.
    #[test]
    fn the_fog_inside_fluid_is_the_fluids() {
        let mut app =
            defaria_core::testing::chunk_app(fixture().clone(), Duration::from_millis(50));
        app.add_systems(Update, fog_inside_fluid);
        let mut chunk = Chunk::default();
        let half = VoxelFluid::of(block("water"), FULL_FLUID / 2);
        chunk.set_fluid_at(IVec3::splat(4), half, FULL_FLUID);
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        let fog_at = |app: &mut App, y: f32| {
            let eye = app
                .world_mut()
                .spawn((
                    EyeView,
                    GlobalTransform::from_translation(Vec3::new(4.5, y, 4.5)),
                    DistanceFog::default(),
                ))
                .id();
            app.update();
            let fog = app.world().get::<DistanceFog>(eye).unwrap().clone();
            app.world_mut().despawn(eye);
            (fog.color, fog.falloff)
        };
        let water = fixture().state(block("water")).fluid.clone().unwrap();
        assert_eq!(fog_at(&mut app, 4.25).0, water.view_color);
        assert_eq!(
            format!("{:?}", fog_at(&mut app, 4.25).1),
            format!("{:?}", falloff_between(0.0, water.view_distance))
        );
        assert_eq!(fog_at(&mut app, 4.75).0, DistanceFog::default().color);
        assert_eq!(fog_at(&mut app, 3.5).0, DistanceFog::default().color);
    }
}
