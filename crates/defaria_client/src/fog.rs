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
//! Under the sky, the fog waits only for the land: the box of chunks
//! around the player reaches under it, and moves with the player, so each
//! chunk crossed into loads a slice of rock under the land a few chunks
//! off sideways (and a layer under the player going down), which can't
//! be seen from above it, but which the fog, open up and down, would
//! close in to till it's drawn. The server says which chunks those are
//! ([`UnderTheLand`]) and how far out it has the land without them
//! ([`LoadedAround::land`]), as it loads only the land beyond the box.
//! With the eyes in such a chunk (a little way into a cave, lit faintly
//! from its mouth), the fog waits for the whole box, as underground.
//!
//! Underground, where no sky light reaches the eyes, only the box of
//! chunks around the player is loaded below the land (see `streaming`), so
//! the fog closes in to that box, and darkens, rather than leave the edge
//! of a cave that runs past it open to the sky ([`ChunkFog::under`]). It
//! eases in and out over [`UNDER_SECONDS`].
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
    meshing::Meshed,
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
/// How quickly the fog closes in and darkens underground, and opens up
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
            falloff: falloff(&ChunkFog::default()),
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
        Self::of(settings, false)
    }

    /// [`Self::new`], or underground, where only the box around the player
    /// is loaded below the land, the box's.
    pub fn of(settings: &StreamingSettings, underground: bool) -> Self {
        let size = CHUNK_SIZE as f32;
        let levels = settings.drawn_levels();
        if underground && settings.surface > 0 {
            return Self::underground(settings, settings.radius as f32);
        }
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

    /// Underground, where only the box around the player is loaded below
    /// the land: the box, `radius` chunks wide (wider underground, and
    /// part way while it widens), without the chunk to spare, as the
    /// player moves slowly enough there for the chunks to keep up.
    pub fn underground(settings: &StreamingSettings, radius: f32) -> Self {
        let size = CHUNK_SIZE as f32;
        let levels = settings.drawn_levels();
        Self {
            sideways: (radius - 1.0 - SQRT_2).max(1.0) * size,
            up: (*levels.end() as f32).max(1.0) * size,
            down: (-*levels.start() as f32).max(1.0) * size,
        }
    }

    /// Part way from `open` to `closed`, by `t` (0 to 1): sideways
    /// straight, up and down by the inverse, so a fog open as far as
    /// [`OPEN_VERTICALLY`] closes in smoothly.
    pub fn between(open: Self, closed: Self, t: f32) -> Self {
        let inverse = |a: f32, b: f32| 1.0 / (1.0 / a).lerp(1.0 / b, t);
        Self {
            sideways: open.sideways.lerp(closed.sideways, t),
            up: inverse(open.up, closed.up),
            down: inverse(open.down, closed.down),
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
    /// The full size it's easing to, going underground or out again and
    /// as the box there widens: [`Self::shape`], once it's there.
    pub shape_target: FogShape,
    /// How big it is now, as a fraction of [`Self::shape`].
    pub scale: f32,
    /// How big it's heading for: as far as the world is drawn.
    pub target: f32,
    /// How far it's closed in and darkened for being underground: 0 under
    /// the sky, 1 underground.
    pub under: f32,
    /// Whether it reaches out to the distant land ([`LoadedLand::far`]),
    /// or only to the chunks.
    pub far: bool,
    /// How wide a box (in chunks sideways) it closes in to underground:
    /// the widest the server has said is all there
    /// ([`LoadedLand::box_loaded`]), in at once and out smoothly as the
    /// box widens and its ring comes.
    pub boxed: f32,
}

impl Default for ChunkFog {
    /// As close as it gets: nothing's drawn yet.
    fn default() -> Self {
        let shape = FogShape::new(&StreamingSettings::default());
        Self {
            shape,
            shape_target: shape,
            scale: MIN_SCALE,
            target: MIN_SCALE,
            under: 0.0,
            far: false,
            boxed: StreamingSettings::default().radius as f32,
        }
    }
}

impl ChunkFog {
    /// Whether the fog has reached the edge of the drawn world, its shape
    /// done easing too, and that edge isn't right at the camera (nothing
    /// drawn, or not known yet).
    pub fn settled(&self) -> bool {
        self.scale == self.target && self.shape == self.shape_target && self.target > MIN_SCALE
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
}

/// Every chunk column nearer than `radius` chunks to chunk `around`'s has
/// all its chunks, and nearer than `land` all its land: all but the box
/// around the player under the land, which can't be seen from above it.
/// `box_radius` is how wide that box is: wider underground.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct LoadedAround {
    pub around: IVec3,
    pub radius: f32,
    pub land: f32,
    pub box_radius: i32,
}

/// What a word on what's loaded vouches for ([`LoadedAround::reach`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extent {
    /// The land, at any height: what's seen from above it.
    Land,
    /// Everything: the land, and the box around the player.
    All,
    /// The box around the player, no further out than it reaches: what's
    /// seen underground.
    Box,
}

impl LoadedAround {
    /// How far sideways from `camera` `extent` is all drawn, in blocks
    /// (negative when the camera's past it). A column is drawn once its
    /// neighbours have all their chunks too, so within `radius - √2`
    /// chunks of `around`'s column; a point `d` blocks from the middle of
    /// that is in a column at most `d + 8√2` blocks (half a chunk's
    /// diagonal) from it.
    ///
    /// The box is around the player's level, so a word on it holds only
    /// with the camera within a level of `around` (after a jump up or
    /// down, nothing's known yet); the land is loaded whatever its height.
    /// The box reaches `box_radius` columns out, so a word on it vouches
    /// no further, however far the land's all there: a narrower box's
    /// word still holds inside a wider one.
    pub fn reach(&self, camera: impl Into<bevy::math::DVec3>, extent: Extent) -> f32 {
        let camera = camera.into();
        let level = ChunkCoord::split(camera.floor().as_ivec3()).0.0.y;
        if extent != Extent::Land && (level - self.around.y).abs() > 1 {
            return f32::NEG_INFINITY;
        }
        let radius = match extent {
            Extent::Land => self.land,
            Extent::All => self.radius,
            // A column `box_radius` out is in the box: as if every column
            // nearer than one more had all its chunks.
            Extent::Box => self.radius.min(self.box_radius as f32 + 1.0),
        };
        let size = CHUNK_SIZE as f32;
        let middle = (self.around.xz().as_dvec2() + 0.5) * f64::from(size);
        (radius - 1.5 * SQRT_2) * size - camera.xz().distance(middle) as f32
    }
}

impl LoadedLand {
    /// Trusts what's been heard no further out than the land's now loaded,
    /// `surface` chunks: what was beyond may go, though the player stays
    /// where it is, and a wider range's distant land is still to come.
    pub fn limit(&mut self, surface: i32) {
        for word in [&mut self.now, &mut self.before].into_iter().flatten() {
            let most = most_loaded(surface, word.box_radius);
            word.radius = word.radius.min(most);
            word.land = word.land.min(most);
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
    pub fn hear(&mut self, around: IVec3, radius: f32, land: f32, box_radius: i32, far: bool) {
        let mut heard = LoadedAround {
            around,
            radius,
            land,
            box_radius,
        };
        match self.now {
            Some(now) if (now.around - around).abs().max_element() > 1 => {
                // A jump: what was loaded around the old place is going,
                // and the distant land is the new place's to send.
                self.before = None;
                self.far = false;
            }
            // The box widened (going underground): the words on the narrow
            // one still hold inside it, till the wide one's has caught up.
            // The better of the two stays as the one before (the last may
            // be from a level just crossed, still loading).
            Some(now) if now.box_radius < box_radius => {
                let better = |a: LoadedAround, b: LoadedAround| match a.radius >= b.radius {
                    true => a,
                    false => b,
                };
                self.before = Some(self.before.map_or(now, |before| better(now, before)));
            }
            // It narrowed: what the wide one had beyond the narrow one goes.
            // The land's word still holds.
            Some(now) if now.box_radius > box_radius => {
                self.before = None;
                if now.around == around {
                    heard.land = land.max(now.land);
                }
            }
            // While the player stays in its chunk, nothing it had goes:
            // a column whose land grew into a new chunk still has what it
            // had, drawn.
            Some(now) if now.around == around => {
                heard.radius = radius.max(now.radius);
                heard.land = land.max(now.land);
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

    /// How wide a box around the player (in chunks sideways) the server
    /// has said is all there, around `camera`'s level: the box it was
    /// loading, or less while that's still coming. `None` with no word
    /// around there.
    pub fn box_loaded(&self, camera: impl Into<bevy::math::DVec3>) -> Option<f32> {
        let camera = camera.into();
        let level = ChunkCoord::split(camera.floor().as_ivec3()).0.0.y;
        [self.now, self.before]
            .into_iter()
            .flatten()
            .filter(|loaded| (level - loaded.around.y).abs() <= 1)
            .map(|loaded| (loaded.box_radius as f32).min(loaded.radius - 1.0).max(0.0))
            .reduce(f32::max)
    }

    /// How far sideways from `camera` `extent` is all drawn, in blocks, by
    /// the better of the last word and the one before (see
    /// [`LoadedAround::reach`]).
    pub fn reach(&self, camera: impl Into<bevy::math::DVec3>, extent: Extent) -> f32 {
        let camera = camera.into();
        [self.now, self.before]
            .into_iter()
            .flatten()
            .map(|loaded| loaded.reach(camera, extent))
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

/// The most the server says of what's loaded with the land out to `surface`
/// chunks and a box of `box_radius`: every column nearer than one more.
fn most_loaded(surface: i32, box_radius: i32) -> f32 {
    surface.max(box_radius) as f32 + 1.0
}

/// The player had the land loaded further out or less far while playing
/// ([`LoadedLand::limit`]). With nothing heard yet, there's nothing to
/// forget: a world just joined, whose server may have a distance of its own.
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
            land,
            box_radius,
            surface,
            far,
        } = *message
        {
            let most = settings.as_ref().map_or(f32::INFINITY, |settings| {
                most_loaded(settings.surface, box_radius)
            });
            let far = loaded.trusts_far(surface) && far;
            loaded.hear(around, radius.min(most), land.min(most), box_radius, far);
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
    under_the_land: Query<(), With<UnderTheLand>>,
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
    // then stays out while new ones mesh at its edge. (Going underground, it eases in
    // from the distant land, as from the chunks.)
    let far = !visit.changing()
        && loaded.far_around(camera)
        && settings.far > 0
        && settings.surface > 0
        && (fog.far || far_unmeshed.is_empty());
    // Closing from distant land, the last fraction of the horizon
    // can still be more than a chunk. Keep the snap as small in blocks
    // as it is without distant land. Opening ends out at the horizon.
    let snap = if far && under == 1.0 {
        SNAP * settings.surface as f32 / settings.far_radius() as f32
    } else {
        SNAP
    };
    fog.under += (under - fog.under) * (1.0 - (-time.delta_secs() / UNDER_SECONDS).exp());
    if (fog.under - under).abs() < snap {
        fog.under = under;
    }
    let open = match far {
        true => FogShape::new(settings),
        false => FogShape::new(&StreamingSettings {
            far: 0,
            ..settings.clone()
        }),
    };
    // Underground, the box the server says is all there: wider there (see
    // `StreamingSettings::underground`) once it's widened and loaded,
    // opening out to it smoothly.
    let boxed = loaded.box_loaded(camera).unwrap_or(settings.radius as f32);
    if boxed < fog.boxed {
        fog.boxed = boxed;
    } else {
        fog.boxed += (boxed - fog.boxed) * (1.0 - (-time.delta_secs() / OPEN_SECONDS).exp());
        if boxed - fog.boxed < 0.01 {
            fog.boxed = boxed;
        }
    }
    let closed = |boxed: f32| match settings.surface {
        // No land: the box is all there is, open or not.
        0 => FogShape::new(settings),
        _ => FogShape::underground(settings, boxed),
    };
    let shape = FogShape::between(open, closed(fog.boxed), fog.under);
    if fog.far != far {
        // Where it ends stays put as the shape switches.
        fog.scale = (fog.scale * fog.shape.sideways / shape.sideways).min(1.0);
        fog.far = far;
    }
    fog.shape = shape;
    fog.shape_target = FogShape::between(open, closed(boxed), under);
    let eyes = ChunkCoord::split(camera.floor().as_ivec3()).0;
    let reach = if far {
        1.0
    } else {
        // Under the sky, the box of chunks around the player under the
        // land can't be seen: its rock is hidden by the land over it. Not
        // with the eyes in it, though, a way into a cave whose mouth
        // lets in a little of the sky: what's around them is in view.
        let eyes_under_the_land = map
            .get(eyes)
            .is_some_and(|entity| under_the_land.contains(entity));
        let land_only = fog.under == 0.0 && !eyes_under_the_land;
        // Nor while the eyes are only going under: the fog is still open
        // up and down, so the rock under the land (sent as the box widens
        // underground) would snap it in; it counts once the fog has closed
        // in to the box, and with it its depth.
        let rock_hidden = fog.under < 1.0 && !eyes_under_the_land;
        // Loaded and all air counts as drawn: there's nothing in it to
        // hide (flying, the sky around the player loads ahead of its
        // meshes).
        let undrawn = undrawn
            .iter()
            .filter(|(_, chunk, under_the_land)| {
                !(rock_hidden && *under_the_land)
                    && !(chunk.voxels().uniform() == Some(BlockState::AIR)
                        && (chunk.fluid_layer().uniform()).is_some_and(|(kind, _)| kind.is_air()))
            })
            .map(|(coord, ..)| coord.0);
        // How far the server says it's all there: under the sky the land
        // (or all of it, going under or with the eyes in the land),
        // underground the box, and between the two as the shape is.
        let above = match land_only {
            true => Extent::Land,
            false => Extent::All,
        };
        let above = loaded.reach(camera, above).max(0.0);
        let below = loaded.reach(camera, Extent::Box).max(0.0);
        let sent = (above.lerp(below, fog.under) / fog.shape.sideways).min(1.0);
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
pub fn falloff(fog: &ChunkFog) -> FogFalloff {
    let FogShape { sideways, up, down } = fog.shape;
    cylinder_falloff(Vec3::new(sideways, up, down) * fog.scale, FOG_START)
}

/// The [`DistanceFog`] falloff for fog that's clear up to `start` blocks
/// from the camera and thick from `end`, in every direction.
pub fn falloff_between(start: f32, end: f32) -> FogFalloff {
    cylinder_falloff(Vec3::splat(end), start / end)
}

/// The falloff for fog ending at a cylinder `end` blocks out sideways, up
/// and down, and starting `start` of the way there. Bevy passes the
/// atmospheric falloff's two vectors to the shader unchanged, where they're
/// read as `be` and `bi` (see `assets/shaders/voxel.wesl`): this is that
/// encoding, not Bevy's atmospheric fog.
fn cylinder_falloff(end: Vec3, start: f32) -> FogFalloff {
    FogFalloff::Atmospheric {
        extinction: end,
        inscattering: Vec3::new(start, 0.0, 0.0),
    }
}

/// Puts [`ChunkFog`] on the cameras, in the sky's colour.
fn apply_fog(
    fog: Res<ChunkFog>,
    sky: Res<ClearColor>,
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
        view.falloff = falloff(&fog);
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
        loaded.hear(IVec3::ZERO, radius, radius, 6, true);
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
                assert!(
                    loaded.reach(camera, Extent::All) >= shape.sideways,
                    "{camera}"
                );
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
            land: 6.0,
            box_radius: 6,
        };
        let size = CHUNK_SIZE as f32;
        for camera in [Vec3::new(56.0, 0.0, -24.0), Vec3::new(50.0, 3.0, -30.0)] {
            let reach = loaded.reach(camera, Extent::All);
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
        assert!(loaded.reach(Vec3::new(56.0 + 6.0 * size, 0.0, -24.0), Extent::All) < 0.0);
        // The box's word reaches no further than the box: 6 columns.
        let wide = LoadedAround {
            radius: 25.0,
            ..loaded
        };
        let camera = Vec3::new(56.0, 0.0, -24.0);
        assert_eq!(
            wide.reach(camera, Extent::Box),
            loaded.reach(camera, Extent::All) + 16.0
        );
        assert!(wide.reach(camera, Extent::All) > wide.reach(camera, Extent::Box));
        // Up or down more than a level, the box's word doesn't hold; the
        // land's does.
        let below = Vec3::new(56.0, -2.0 * size, -24.0);
        assert_eq!(loaded.reach(below, Extent::All), f32::NEG_INFINITY);
        assert!(loaded.reach(below, Extent::Land) > 0.0);
        assert!(loaded.reach(Vec3::new(56.0, -size, -24.0), Extent::All) > 0.0);
    }

    /// Crossing into the next chunk keeps the word on the last one until
    /// the next comes; a jump drops it, and the distant land with it.
    #[test]
    fn the_word_before_holds_only_next_door() {
        let mut loaded = LoadedLand::default();
        assert_eq!(loaded.reach(Vec3::ZERO, Extent::All), f32::NEG_INFINITY);
        loaded.hear(IVec3::ZERO, 10.0, 10.0, 6, true);
        loaded.hear(IVec3::X, 3.0, 3.0, 6, false);
        let camera = Vec3::new(17.0, 8.0, 8.0);
        assert_eq!(loaded.before.unwrap().radius, 10.0);
        assert!(loaded.far, "the distant land isn't gone for a step");
        assert_eq!(
            loaded.reach(camera, Extent::All),
            loaded.before.unwrap().reach(camera, Extent::All),
            "the better of the two"
        );
        assert!(loaded.far_around(camera));
        assert!(!loaded.far_around(camera + Vec3::X * 2000.0), "jumped");
        // In the same chunk, the radius never shrinks: what was there stays.
        loaded.hear(IVec3::X, 2.0, 2.0, 6, false);
        assert_eq!(loaded.now.unwrap().radius, 3.0);
        // The land's likewise, and apart from the box.
        loaded.hear(IVec3::X, 2.0, 9.0, 6, false);
        loaded.hear(IVec3::X, 1.0, 4.0, 6, false);
        assert_eq!(
            (loaded.now.unwrap().radius, loaded.now.unwrap().land),
            (3.0, 9.0)
        );
        let now = loaded.now.unwrap();
        assert!(now.reach(camera, Extent::Land) > now.reach(camera, Extent::All));
        // The box widened in place (underground): the word on the wide one
        // isn't the narrow one's, which still holds inside it as the one
        // before, or the one before that if it said more (the last may be
        // from a level just crossed, still loading); narrowed again, the
        // wide one's goes.
        let (narrow, before) = (loaded.now.unwrap(), loaded.before.unwrap());
        assert!(before.radius > narrow.radius);
        loaded.hear(IVec3::X, 1.0, 9.0, 8, false);
        let now = loaded.now.unwrap();
        assert_eq!((now.radius, now.land, now.box_radius), (1.0, 9.0, 8));
        assert_eq!(loaded.before, Some(before));
        assert!(loaded.far, "the distant land isn't gone with it");
        let camera = Vec3::new(24.0, 8.0, 8.0);
        assert_eq!(
            loaded.reach(camera, Extent::Box),
            before.reach(camera, Extent::Box)
        );
        let mut fresh = LoadedLand::default();
        fresh.hear(IVec3::X, 3.0, 9.0, 6, false);
        fresh.hear(IVec3::X, 1.0, 9.0, 8, false);
        assert_eq!(
            fresh.before,
            Some(narrow),
            "with none before, the narrow one"
        );
        loaded.hear(IVec3::X, 10.0, 10.0, 6, false);
        assert_eq!(loaded.before, None);
        loaded.hear(IVec3::new(5, 0, 0), 10.0, 10.0, 8, false);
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

    /// Under the sky, a chunk not drawn yet under the land (rock the box
    /// around the player takes in as it crosses into another chunk)
    /// doesn't close the fog, nor do chunks of the box under the land the
    /// server hasn't sent: the land over them hides them. Any other chunk
    /// not drawn does; and underground, those under the land do too.
    #[test]
    fn under_the_sky_the_rock_under_the_land_doesnt_close_the_fog() {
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
        assert!(opens(true, all, 15));
        assert!(!opens(false, all, 15));
        assert!(!opens(true, all, 0), "underground");
        // The box isn't all there, but the land is.
        let mut land_only = LoadedLand::default();
        let radius = settings.view_radius() as f32 + 1.0;
        land_only.hear(IVec3::ZERO, 1.0, radius, 6, true);
        assert!(opens(true, land_only, 15));
        assert!(!opens(true, land_only, 0), "underground");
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
        // Nor the land.
        let mut neither = LoadedLand::default();
        neither.hear(IVec3::ZERO, 1.0, 1.0, 6, true);
        assert!(!opens(true, neither, 15));
    }

    /// Where no sky light reaches the eyes, the fog eases in to the box
    /// around the player and darkens, and back out under the sky.
    #[test]
    fn underground_the_fog_closes_in_to_the_box_and_darkens() {
        // No distant land: the client hasn't been sent any.
        let settings = StreamingSettings {
            surface: 10,
            far: 0,
            ..settings()
        };
        let (open, closed) = (FogShape::new(&settings), FogShape::of(&settings, true));
        assert!(closed.sideways < open.sideways && closed.up < open.up);
        let size = CHUNK_SIZE as f32;
        assert_eq!(closed.sideways, (6.0 - 1.0 - SQRT_2) * size);
        assert_eq!((closed.up, closed.down), (3.0 * size, 4.0 * size));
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
        assert_eq!(fog.shape, closed);
        let (color, ..) = view_fog(&app, view);
        assert_eq!(color.to_linear().red, 0.0);
        // The box widens: the fog, already open to all of it, opens out to
        // the wider one smoothly, and only then has it settled.
        assert!(fog.settled());
        let narrow = *app.world().resource::<LoadedLand>();
        let mut wide = narrow;
        wide.hear(IVec3::ZERO, 11.0, 11.0, 8, true);
        app.insert_resource(wide);
        app.update();
        let fog = *app.world().resource::<ChunkFog>();
        assert_eq!((fog.scale, fog.target), (1.0, 1.0));
        assert!(fog.shape.sideways > closed.sideways && !fog.settled());
        for _ in 0..300 {
            app.update();
        }
        let fog = *app.world().resource::<ChunkFog>();
        assert_eq!(fog.shape, FogShape::underground(&settings, 8.0));
        assert!(fog.settled());
        app.insert_resource(narrow);
        app.update();
        // Halfway out, between the two; then open.
        light(15, &mut app);
        app.update();
        let fog = *app.world().resource::<ChunkFog>();
        assert!(fog.under > 0.0 && fog.under < 1.0, "{}", fog.under);
        assert!(fog.shape.sideways > closed.sideways && fog.shape.sideways < open.sideways);
        assert!(!fog.settled());
        for _ in 0..300 {
            app.update();
        }
        let fog = *app.world().resource::<ChunkFog>();
        assert_eq!((fog.under, fog.shape), (0.0, open));
        assert_eq!(view_fog(&app, view).0, Color::srgb(0.1, 0.2, 0.3));
    }

    /// The tail of the dive through a mountain in noclip-flight.txt.
    /// At level five the final 0.2% used to hide more than a chunk
    /// in one frame, while the preceding steps were about one block.
    #[test]
    fn closing_from_distant_land_doesnt_snap_a_chunk_out_of_view() {
        let settings = StreamingSettings {
            far: defaria_core::far::MAX_LEVELS,
            ..default()
        };
        let (mut app, _) = fog_app(settings.clone());
        app.insert_resource(FarLevels(settings.far));
        let mut loaded = LoadedLand::default();
        loaded.hear(IVec3::ZERO, 25.0, 25.0, settings.underground, true);
        app.insert_resource(loaded);
        let dark = ChunkLight::uniform(Light::DARK);
        insert_chunk(&mut app, IVec3::ZERO, (Meshed, dark));
        app.update();
        let boxed = settings.underground as f32;
        let closed = FogShape::underground(&settings, boxed);
        let mut fog = app.world_mut().resource_mut::<ChunkFog>();
        fog.boxed = boxed;
        fog.far = true;
        fog.scale = 1.0;
        fog.under = 1.0 - 1.1 * SNAP;
        let mut previous = FogShape::between(FogShape::new(&settings), closed, fog.under).sideways;
        for _ in 0..150 {
            app.update();
            let fog = app.world().resource::<ChunkFog>();
            let radius = fog.shape.sideways * fog.scale;
            assert!(
                (0.0..2.0).contains(&(previous - radius)),
                "{previous} to {radius}"
            );
            previous = radius;
        }
        let fog = app.world().resource::<ChunkFog>();
        assert_eq!((fog.under, fog.shape), (1.0, closed));
        assert!(fog.settled());
    }

    /// Deep in the sea, which dims the sky light, the eyes are still under
    /// the sky: the fog stays open, a block floating over the water above
    /// them too. In a flooded cave, with no sky over the water, it closes
    /// in.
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
            shape_target: shape,
            scale,
            target: scale,
            under: 0.0,
            far: false,
            boxed: 6.0,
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
            land: radius,
            box_radius: 6,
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
        loaded.hear(IVec3::ZERO, 3.0, 3.0, 6, false);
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
                    land,
                    box_radius: 4,
                    surface,
                    far: true,
                }));
            app.update();
        };
        let land = |app: &App| {
            let loaded = app.world().resource::<LoadedLand>();
            (loaded.now.unwrap().land, loaded.far)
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
