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
//! until the nearest one is just outside it, and opens back up as they
//! arrive. Chunks load nearest first, so it opens up steadily. It closes in
//! quickly and opens up slowly ([`CLOSE_SECONDS`], [`OPEN_SECONDS`]).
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

use crate::{far::FarLevels, fly_camera::EyeView, meshing::Meshed};
use defaria_core::{
    content::BlockState,
    fluid::FluidView,
    light::{ChunkLight, SKY},
    streaming::StreamingSettings,
    world::{CHUNK_SIZE, Chunk, ChunkCoord, ChunkMap},
};

/// How far up and down the fog reaches, in blocks, when the land is loaded
/// whatever its height: far enough never to be seen.
pub const OPEN_VERTICALLY: f32 = 65_536.0;

/// The fog starts this far out as a fraction of how far it reaches.
pub const FOG_START: f32 = 0.7;
/// The fog never shrinks below this fraction of its full size, so what's
/// right around the camera stays visible while the world loads.
pub const MIN_SCALE: f32 = 0.15;
/// How quickly the fog closes in on chunks that aren't drawn: the time
/// constant of its approach, in seconds.
pub const CLOSE_SECONDS: f32 = 0.1;
/// How quickly the fog opens up as chunks are drawn, likewise.
pub const OPEN_SECONDS: f32 = 0.6;
/// How quickly the fog closes in and darkens underground, and opens up
/// again out of it: the time constant, in seconds.
pub const UNDER_SECONDS: f32 = 0.4;
/// How far up through a fluid the eyes are in the fog looks for what's
/// over it, in blocks.
const MAX_FLUID_DEPTH: usize = 256;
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
        .add_systems(
            PostUpdate,
            // After transforms propagate, so the fog is measured from
            // where the camera is this frame.
            (follow_the_drawn_world, apply_fog)
                .chain()
                .in_set(FogSystems)
                .after(TransformSystems::Propagate),
        )
        .add_systems(PostUpdate, fog_inside_fluid.after(FogSystems))
        // Each world starts with the fog closed and over ground.
        .add_systems(
            OnEnter(crate::session::GameState::Playing),
            |mut fog: ResMut<ChunkFog>| *fog = default(),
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
            // The box, without the chunk to spare: underground the player
            // moves slowly enough for the chunks to keep up, and the box is
            // small.
            return Self {
                sideways: (settings.radius as f32 - 1.0 - SQRT_2).max(1.0) * size,
                up: (*levels.end() as f32).max(1.0) * size,
                down: (-*levels.start() as f32).max(1.0) * size,
            };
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
    /// How big it is now, as a fraction of [`Self::shape`].
    pub scale: f32,
    /// How big it's heading for: as far as the world is drawn.
    pub target: f32,
    /// How far it's closed in and darkened for being underground: 0 under
    /// the sky, 1 underground.
    pub under: f32,
}

impl Default for ChunkFog {
    /// As close as it gets: nothing's drawn yet.
    fn default() -> Self {
        Self {
            shape: FogShape::new(&StreamingSettings::default()),
            scale: MIN_SCALE,
            target: MIN_SCALE,
            under: 0.0,
        }
    }
}

impl ChunkFog {
    /// Whether the fog has reached the edge of the drawn world.
    pub fn settled(&self) -> bool {
        self.scale == self.target
    }

    /// Moves the fog toward `target` over `seconds`.
    pub fn approach(&mut self, target: f32, seconds: f32) {
        self.target = target;
        let tau = if target < self.scale {
            CLOSE_SECONDS
        } else {
            OPEN_SECONDS
        };
        self.scale += (target - self.scale) * (1.0 - (-seconds / tau).exp());
        if (self.scale - target).abs() < SNAP {
            self.scale = target;
        }
    }
}

/// How far the drawn world reaches from `camera`, as a fraction of `shape`
/// (at most 1): how far through it the nearest chunk that the settings draw
/// but isn't drawn yet is (by its nearest point).
pub fn drawn_reach(
    camera: Vec3,
    shape: &FogShape,
    settings: &StreamingSettings,
    drawn: impl Fn(IVec3) -> bool,
) -> f32 {
    let size = CHUNK_SIZE as f32;
    // How far `at` is from chunk `low`'s span along one axis: negative
    // below it, positive above, zero inside.
    let gap = |low: i32, at: f32| {
        let (low, high) = (low as f32 * size, (low + 1) as f32 * size);
        if at < low {
            low - at
        } else if at > high {
            high - at
        } else {
            0.0
        }
    };
    let (center, _) = ChunkCoord::split(camera.floor().as_ivec3());
    let mut reach = 1.0f32;
    let radius = settings.radius;
    // With the land loaded beyond the box around the camera, the fog
    // reaches past the box, so only the box's chunks with every chunk
    // around them in it count: those on its edge, or a chunk in from it
    // on the diagonals, may have neighbours that are never loaded.
    let inset = if settings.surface > 0 { 2 } else { 1 };
    let counts = |offset: IVec3| settings.reaches(offset, -inset);
    for x in -radius..=radius {
        for z in -radius..=radius {
            if !counts(IVec3::new(x, 0, z)) {
                continue;
            }
            let column = center.0 + IVec3::new(x, 0, z);
            let sideways = Vec2::new(gap(column.x, camera.x), gap(column.z, camera.z));
            if shape.depth(sideways.extend(0.0).xzy()) >= reach {
                continue;
            }
            for y in settings.drawn_levels() {
                if !counts(IVec3::new(x, y, z)) {
                    continue;
                }
                let chunk = column + IVec3::new(0, y, 0);
                let offset = Vec3::new(sideways.x, gap(chunk.y, camera.y), sideways.y);
                let depth = shape.depth(offset);
                if depth < reach && !drawn(chunk) {
                    reach = depth;
                }
            }
        }
    }
    reach
}

/// Moves [`ChunkFog`] toward the edge of the drawn world.
///
/// Once the fog is fully open it stays open until the camera moves into
/// another chunk, a chunk goes or the streaming settings change (chunks
/// are only ever drawn more, never less, while they're loaded), so the scan
/// is skipped until then.
fn follow_the_drawn_world(
    camera: Query<&GlobalTransform, With<EyeView>>,
    settings: Res<StreamingSettings>,
    far: Option<Res<FarLevels>>,
    map: Res<ChunkMap>,
    meshed: Query<(), With<Meshed>>,
    chunks: Query<&Chunk>,
    mut unmeshed: RemovedComponents<Meshed>,
    time: Res<Time>,
    lights: Query<&ChunkLight>,
    fluids: FluidView,
    mut fog: ResMut<ChunkFog>,
    mut last_chunk: Local<Option<IVec3>>,
) {
    let Some(camera) = camera.iter().next() else {
        return;
    };
    let chunk = ChunkCoord::split(camera.translation().floor().as_ivec3())
        .0
        .0;
    let removed = unmeshed.read().count() > 0;
    let moved = last_chunk.replace(chunk) != Some(chunk);
    // Underground: no sky light where the eyes are (once it's lit), nor,
    // in a fluid, anywhere up through it or just over it. The sea dims the
    // sky light it's under, but it's still under the sky (and a block
    // floating over it is lit around), where a flooded cave isn't.
    let sky_at = |pos: IVec3| {
        let (coord, local) = ChunkCoord::split(pos);
        let light = map.get(coord).and_then(|entity| lights.get(entity).ok())?;
        Some(light.at(local).get(SKY))
    };
    let mut eyes = camera.translation().floor().as_ivec3();
    let mut underground = sky_at(eyes) == Some(0);
    for _ in 0..MAX_FLUID_DEPTH {
        if !underground || fluids.voxel(eyes).is_none() {
            break;
        }
        eyes.y += 1;
        underground = sky_at(eyes) == Some(0);
    }
    let under = if underground { 1.0 } else { 0.0 };
    let easing = fog.under != under;
    fog.under += (under - fog.under) * (1.0 - (-time.delta_secs() / UNDER_SECONDS).exp());
    if (fog.under - under).abs() < SNAP {
        fog.under = under;
    }
    let far_changed = far.as_ref().is_some_and(|far| far.is_changed());
    if fog.scale == 1.0
        && fog.settled()
        && !moved
        && !removed
        && !easing
        && !settings.is_changed()
        && !far_changed
    {
        return;
    }
    // As far as the distant land the server sends, if any.
    let settings = &StreamingSettings {
        far: far.map_or(0, |far| far.0),
        ..settings.clone()
    };
    fog.shape = FogShape::between(
        FogShape::new(settings),
        FogShape::of(settings, true),
        fog.under,
    );
    // Drawn, or loaded and all air (nothing to draw, so nothing to hide:
    // flying, the sky around the player loads ahead of its meshes).
    let reach = drawn_reach(camera.translation(), &fog.shape, settings, |chunk| {
        map.get(ChunkCoord(chunk)).is_some_and(|entity| {
            meshed.contains(entity)
                || chunks.get(entity).is_ok_and(|chunk| {
                    chunk.voxels().uniform() == Some(BlockState::AIR)
                        && chunk
                            .fluid_layer()
                            .uniform()
                            .is_some_and(|(kind, _)| kind.is_air())
                })
        })
    });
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
    fluids: FluidView,
    mut views: Query<(&GlobalTransform, &mut DistanceFog), With<EyeView>>,
) {
    for (transform, mut fog) in &mut views {
        let inside = fluids.fluid_at(transform.translation());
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
        light::Light,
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

    #[test]
    fn with_everything_drawn_the_fog_is_full_size() {
        let settings = settings();
        let shape = FogShape::new(&settings);
        let drawn = everything(&settings, IVec3::ZERO);
        let reach = drawn_reach(Vec3::splat(8.0), &shape, &settings, |c| drawn.contains(&c));
        assert_eq!(reach, 1.0);
    }

    #[test]
    fn moving_into_the_next_chunk_doesnt_bring_the_fog_in() {
        let settings = settings();
        let shape = FogShape::new(&settings);
        let size = CHUNK_SIZE as f32;
        // Drawn around chunk (0, 0, 0), but the camera has just moved into
        // the next chunk up, east, or down, where more is wanted.
        let drawn = everything(&settings, IVec3::ZERO);
        for camera in [
            Vec3::new(8.0, size + 0.01, 8.0),
            Vec3::new(size + 0.01, 8.0, 8.0),
            Vec3::new(8.0, -0.01, 8.0),
        ] {
            let reach = drawn_reach(camera, &shape, &settings, |c| drawn.contains(&c));
            assert_eq!(reach, 1.0, "at {camera}");
        }
    }

    #[test]
    fn the_fog_stops_at_the_nearest_chunk_not_drawn() {
        let settings = settings();
        let shape = FogShape::new(&settings);
        let mut drawn = everything(&settings, IVec3::ZERO);
        // A chunk two columns east, at the camera's level, isn't drawn yet:
        // 24 blocks away sideways.
        drawn.remove(&IVec3::new(2, 0, 0));
        let camera = Vec3::splat(8.0);
        let reach = drawn_reach(camera, &shape, &settings, |c| drawn.contains(&c));
        assert_eq!(reach, 24.0 / shape.sideways);

        // One straight above, a level up, is 8 blocks up.
        drawn.insert(IVec3::new(2, 0, 0));
        drawn.remove(&IVec3::new(0, 1, 0));
        let reach = drawn_reach(camera, &shape, &settings, |c| drawn.contains(&c));
        assert_eq!(reach, 8.0 / shape.up);
    }

    #[test]
    fn with_nothing_drawn_the_fog_is_at_the_camera() {
        let settings = settings();
        let shape = FogShape::new(&settings);
        let reach = drawn_reach(Vec3::splat(8.0), &shape, &settings, |_| false);
        assert_eq!(reach, 0.0);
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
        // Halfway out, between the two; then open.
        light(15, &mut app);
        app.update();
        let fog = *app.world().resource::<ChunkFog>();
        assert!(fog.under > 0.0 && fog.under < 1.0, "{}", fog.under);
        assert!(fog.shape.sideways > closed.sideways && fog.shape.sideways < open.sideways);
        for _ in 0..300 {
            app.update();
        }
        let fog = *app.world().resource::<ChunkFog>();
        assert_eq!((fog.under, fog.shape), (0.0, open));
        assert_eq!(view_fog(&app, view).0, Color::srgb(0.1, 0.2, 0.3));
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
    fn the_fog_closes_quickly_and_opens_slowly() {
        let shape = FogShape::new(&settings());
        let at = |scale: f32| ChunkFog {
            shape,
            scale,
            target: scale,
            under: 0.0,
        };

        // One step, against the exponential approach it should follow.
        let mut fog = at(1.0);
        fog.approach(0.5, 0.1);
        let closed = 1.0 - 0.5 * (1.0 - (-0.1 / CLOSE_SECONDS).exp());
        assert!((fog.scale - closed).abs() < 1e-5, "{}", fog.scale);
        assert!(!fog.settled());
        let mut fog = at(0.5);
        fog.approach(1.0, 0.1);
        let opened = 0.5 + 0.5 * (1.0 - (-0.1 / OPEN_SECONDS).exp());
        assert!((fog.scale - opened).abs() < 1e-5, "{}", fog.scale);

        // The same however the time is split into frames.
        for target in [0.5, 1.0] {
            let (mut once, mut twice) = (at(0.75), at(0.75));
            once.approach(target, 0.1);
            twice.approach(target, 0.05);
            twice.approach(target, 0.05);
            assert!((once.scale - twice.scale).abs() < 1e-6);
        }

        // It gets there in the end, exactly.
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

        // Everything's drawn: it opens all the way, a little each frame,
        // and the camera's fog follows.
        draw(&mut app, everything(&settings, IVec3::ZERO));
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
        app.world_mut().entity_mut(entity).remove::<Meshed>();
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
        draw(&mut app, everything(settings, IVec3::ZERO));
        for _ in 0..600 {
            app.update();
        }
        assert_eq!(app.world().resource::<ChunkFog>().scale, 1.0);
        (app, view)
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
        let camera = Vec3::splat(8.0);
        let reach =
            |undrawn: IVec3| drawn_reach(camera, &shape, &settings, |chunk| chunk != undrawn);
        // On the box's edge, a chunk in on its diagonal, and over it.
        for undrawn in [
            IVec3::new(4, 0, 0),
            IVec3::new(3, 0, 1),
            IVec3::new(0, 3, 0),
        ] {
            assert_eq!(reach(undrawn), 1.0, "{undrawn}");
        }
        assert!(reach(IVec3::new(2, 0, 0)) < 1.0);
        assert!(reach(IVec3::new(0, 2, 0)) < 1.0);
    }

    /// Loading further sends the fog further, once that's drawn.
    #[test]
    fn the_fog_follows_the_settings() {
        let settings = settings();
        let (mut app, _) = opened(&settings);
        let further = StreamingSettings {
            radius: settings.radius + 2,
            ..settings
        };
        app.insert_resource(further.clone());
        app.update();
        let fog = *app.world().resource::<ChunkFog>();
        assert_eq!(fog.shape, FogShape::new(&further));
        assert!(fog.target < 1.0, "the new ring isn't drawn yet: {fog:?}");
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
