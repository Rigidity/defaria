//! Raindrops: thin streaks falling around the camera while it rains,
//! as many as the rain is hard ([`Clouds::rain`]), only where they're
//! under open sky. They're how rain looks, apart from the water it
//! leaves on the land, which the server makes (`fluid::soak` there). Their
//! colour, size, speed and number are the planet's ([`RainLook`]).
//!
//! As many streaks as the heaviest rain has are spawned once it first
//! rains in a world (and again if its look changes), each in a box around
//! the camera; those past how many the rain calls for are hidden. Each
//! falls at the look's speed; one that falls below the box, or into
//! anything that dims the sky's light (the ground, a roof, water), starts
//! again from the top of the box somewhere new, and one the camera leaves
//! behind comes back in from the opposite side ([`around`]). They're shown
//! only while they're under open sky: full sky light, or a chunk that isn't
//! loaded (the empty sky above the land), and no nearby glass roof.
//! Wind leans the streaks, while compact grains face the viewer. While
//! the camera's in the open they're drawn over the water and glass in their
//! chunks, and while it's under a roof (a glass one too) or water, behind them
//! ([`choose_side`]).

use bevy::prelude::*;

use crate::{meshing::draw_order::LandSide, session::GameState, weather::Clouds};
use defaria_core::{
    content::{Content, MAX_LIGHT, RainLook},
    light::{ChunkLight, SKY, SkyLight},
    perlin::splitmix64,
    world::{Chunk, ChunkCoord, ChunkMap, ChunkReader},
};

/// How far from the camera they fall, along each horizontal axis.
pub const AROUND: f32 = 14.0;
/// How far above and below the camera.
pub const ABOVE: f32 = 12.0;
pub const BELOW: f32 = 8.0;
/// How far down from the top of the box streaks start again.
const TOP: f32 = 2.0;
/// How far from the camera across streaks keep, in blocks.
pub const CLEAR: f32 = 2.0;

pub struct RainPlugin;

impl Plugin for RainPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Raindrop>().add_systems(
            Update,
            (spawn_drops, fall, color_drops, choose_side)
                .chain()
                .run_if(in_state(GameState::Playing)),
        );
    }
}

/// One streak, the `index`th: shown while the rain calls for more than
/// `index` of them.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
#[require(Transform, Visibility)]
pub struct Raindrop {
    pub index: usize,
    /// Whether it's under open sky where it is now, down to its end.
    pub open: bool,
}

/// The look the streaks were spawned with, and their shared material, if
/// anything's drawn.
#[derive(Resource)]
struct DropLook {
    look: RainLook,
    material: Option<Handle<StandardMaterial>>,
}

/// How rain looks on the world's planet, if it rains there.
fn rain_look(content: &Content, kind: Option<&str>) -> Option<RainLook> {
    let climate = content.planet()?.weather.as_ref()?;
    Some(climate.variant(kind).map_or(climate.look, |v| v.look))
}

/// Spawns the streaks, the first time it rains in a world, spread
/// through the box around the camera. Should the rain's look change (other
/// content, another planet), those of the old one go and new ones come.
fn spawn_drops(
    origin: crate::origin::Origin,
    mut commands: Commands,
    clouds: Res<Clouds>,
    content: Res<Content>,
    old: Option<Res<DropLook>>,
    drops: Query<Entity, With<Raindrop>>,
    cameras: Query<&GlobalTransform, With<Camera3d>>,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut dice: Local<Dice>,
) {
    let Some(look) = rain_look(&content, clouds.shown.as_deref()).filter(|_| clouds.rain > 0.0)
    else {
        return;
    };
    let there = !drops.is_empty() || look.count == 0;
    if there && old.is_some_and(|old| old.look == look) {
        return;
    }
    for drop in &drops {
        commands.entity(drop).despawn();
    }
    let Some(camera) = cameras
        .iter()
        .next()
        .map(|camera| origin.local(origin.previous(camera)))
    else {
        return;
    };
    let looks = meshes.zip(materials).map(|(mut meshes, mut materials)| {
        let material = materials.add(StandardMaterial {
            base_color: look.color,
            unlit: true,
            fog_enabled: false,
            double_sided: true,
            cull_mode: None,
            alpha_mode: AlphaMode::Blend,
            ..default()
        });
        (meshes.add(Rectangle::from_size(look.size)), material)
    });
    commands.insert_resource(DropLook {
        look,
        material: looks.as_ref().map(|(_, material)| material.clone()),
    });
    for index in 0..look.count {
        let at = camera + dice.in_box(-BELOW, ABOVE);
        let mut drop = commands.spawn((
            Name::new("Raindrop"),
            Raindrop { index, open: false },
            LandSide::InFront,
            Transform::from_translation(at),
            Visibility::Hidden,
            DespawnOnExit(GameState::Playing),
        ));
        if let Some((mesh, material)) = &looks {
            drop.insert((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone())));
        }
    }
}

/// Whether rain can fall in the `voxel`: it has the sky's full light, or
/// its chunk isn't loaded (the empty sky above the land).
fn under_open_sky(map: &ChunkMap, lights: &Query<&ChunkLight>, voxel: IVec3) -> bool {
    let (coord, local) = ChunkCoord::split(voxel);
    map.get(coord)
        .and_then(|chunk| lights.get(chunk).ok())
        .is_none_or(|light| light.at(local).get(SKY) == MAX_LIGHT)
}

/// Moves the streaks down, starts again those that have landed or fallen
/// out of the box, keeps the rest around the camera as it moves, and shows
/// as many as the rain calls for of those under open sky.
fn fall(
    origin: crate::origin::Origin,
    time: Res<Time>,
    clouds: Res<Clouds>,
    content: Res<Content>,
    look: Option<Res<DropLook>>,
    cameras: Query<&GlobalTransform, With<Camera3d>>,
    map: Res<ChunkMap>,
    lights: Query<&ChunkLight>,
    chunks: Query<&'static Chunk>,
    mut drops: Query<(&mut Raindrop, &mut Transform, &mut Visibility)>,
    mut dice: Local<Dice>,
) {
    let (Some(camera), Some(look)) = (
        cameras
            .iter()
            .next()
            .map(|camera| origin.local(origin.previous(camera))),
        look.map(|spawned| spawned.look),
    ) else {
        return;
    };
    let variant = content
        .planet()
        .and_then(|p| p.weather.as_ref())
        .and_then(|weather| weather.variant(clouds.shown.as_deref()));
    let seconds = time.elapsed_secs();
    let gust = 1.0 + 0.22 * (seconds * 1.7).sin() + 0.12 * (seconds * 0.73).sin();
    let wind = variant.map_or(Vec2::ZERO, |v| v.wind * gust);
    let shown = (clouds.rain * look.count as f32).round() as usize;
    let blocks = ChunkReader::new(&map, &chunks);
    let open_sky = |at: Vec3| {
        let pos = origin.voxel(at);
        under_open_sky(&map, &lights, pos)
            && !defaria_core::weather::under_roof(&content, pos - IVec3::Y, |p| blocks.get(p))
    };
    // Where a long streak has landed: its lower end, but for the half block
    // that even a slab's roof hides.
    let end = Vec3::Y * (look.size.y / 2.0 - 0.5).max(0.0);
    let fell = look.speed * time.delta_secs();
    for (mut drop, mut transform, mut visibility) in &mut drops {
        if drop.index >= shown {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        }
        let phase = drop.index as f32 * 2.4;
        let mut velocity = Vec3::new(wind.x, -look.speed, wind.y);
        if let Some(v) = variant
            && v.drift > 0.0
        {
            let (dx, dz) = (seconds * (1.4 + (drop.index % 7) as f32 * 0.12) + phase).sin_cos();
            velocity += Vec3::new(dx, 0.0, dz) * v.drift;
        }
        let mut at = transform.translation + velocity * time.delta_secs();
        let open = open_sky(at - end);
        let landed = drop.open && !open;
        // Past the bottom of the box, but not so far that the camera must
        // have jumped up.
        let under = -BELOW - (at.y - camera.y);
        let fallen_out = under > 0.0 && under <= TOP + fell;
        let relative = at - camera;
        let wrapped = around(relative);
        if landed || fallen_out {
            at = camera + dice.in_box(ABOVE - TOP, ABOVE);
            drop.open = open_sky(at - end);
        } else if relative != wrapped {
            at = camera + wrapped;
            drop.open = open_sky(at - end);
        } else {
            drop.open = open;
        }
        let facing = camera - at;
        transform.translation = at;
        let yaw = Quat::from_rotation_y(facing.x.atan2(facing.z));
        transform.rotation = if variant.is_none() {
            yaw
        } else if look.size.y > look.size.x * 2.0 {
            // Lean streaks along their projected velocity.
            yaw * Quat::from_rotation_z(velocity.dot(yaw * Vec3::X).atan2(look.speed))
        } else {
            // Compact grains face the camera even when looking straight up.
            Transform::IDENTITY
                .looking_to(-facing.normalize_or(Vec3::Z), Vec3::Y)
                .rotation
                * Quat::from_rotation_z(phase + seconds * variant.map_or(0.0, |v| v.drift))
        };
        visibility.set_if_neq(
            if drop.open && (variant.is_none() || facing.length_squared() >= CLEAR * CLEAR) {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            },
        );
    }
}

/// Where a streak `away` from the camera goes: where it is, or, once the
/// camera's moved so that it's out of the box to a side or above, or
/// jumped far above it, back in from the opposite side. Starting those again from the top would leave
/// none around a player outrunning slow rain.
fn around(away: Vec3) -> Vec3 {
    let within = |at: f32, low: f32, high: f32| {
        if (low..=high).contains(&at) {
            at
        } else {
            low + (at - low).rem_euclid(high - low)
        }
    };
    Vec3::new(
        within(away.x, -AROUND, AROUND),
        within(away.y, -BELOW, ABOVE),
        within(away.z, -AROUND, AROUND),
    )
}

/// Lights the streaks as the sky's light does the world.
fn color_drops(
    content: Res<Content>,
    clock: Option<Res<crate::sky::SkyClock>>,
    clouds: Res<Clouds>,
    sky: Option<Res<SkyLight>>,
    look: Option<Res<DropLook>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let (Some(look), Some(materials)) = (look, materials.as_deref_mut()) else {
        return;
    };
    let Some(material) = &look.material else {
        return;
    };
    // Light scattered by flakes and ice comes from above the overcast.
    // Keep their own colours readable against grey sky even in a storm,
    // while still following the day and night.
    let light = if clouds.shown.is_some()
        && let (Some(planet), Some(clock)) = (content.planet(), clock)
    {
        planet
            .sky
            .at(clock.time_of_day(&planet.sky))
            .light
            .to_linear()
    } else {
        sky.map_or(LinearRgba::WHITE, |sky| sky.0.to_linear())
    };
    let base = look.look.color.to_linear();
    let color = Color::from(LinearRgba::new(
        base.red * light.red,
        base.green * light.green,
        base.blue * light.blue,
        base.alpha,
    ));
    if materials
        .get(material)
        .is_some_and(|material| material.base_color != color)
        && let Some(mut material) = materials.get_mut(material)
    {
        material.base_color = color;
    }
}

/// Has the streaks drawn over the see-through faces in their chunks (a pond
/// they fall in front of), or behind them while the camera's under a roof or
/// water, and looks out at it through a window or the water's surface.
fn choose_side(
    origin: crate::origin::Origin,
    content: Res<Content>,
    chunks: Query<&'static Chunk>,
    cameras: Query<&GlobalTransform, With<Camera3d>>,
    map: Res<ChunkMap>,
    lights: Query<&ChunkLight>,
    mut drops: Query<&mut LandSide, With<Raindrop>>,
) {
    let Some(camera) = cameras.iter().next() else {
        return;
    };
    let eyes = origin.previous(camera).floor().as_ivec3();
    let blocks = ChunkReader::new(&map, &chunks);
    let side = if under_open_sky(&map, &lights, eyes)
        && !defaria_core::weather::under_roof(&content, eyes, |at| blocks.get(at))
    {
        LandSide::InFront
    } else {
        LandSide::Behind
    };
    for mut drop in &mut drops {
        drop.set_if_neq(side);
    }
}

/// Quick randomness for where streaks start.
#[derive(Debug)]
struct Dice(u64);

impl Default for Dice {
    fn default() -> Self {
        Self(0x7a1d_5eed)
    }
}

impl Dice {
    /// 0 to 1.
    fn next(&mut self) -> f32 {
        (splitmix64(&mut self.0) >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Somewhere in the box around the camera, from `low` to `high` above
    /// it, but never within [`CLEAR`] of it across: a streak that close
    /// would fill the view.
    fn in_box(&mut self, low: f32, high: f32) -> Vec3 {
        loop {
            let (x, z) = (
                (self.next() * 2.0 - 1.0) * AROUND,
                (self.next() * 2.0 - 1.0) * AROUND,
            );
            if x.abs().max(z.abs()) >= CLEAR {
                return Vec3::new(x, low + (high - low) * self.next(), z);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use bevy::{state::app::StatesPlugin, time::TimeUpdateStrategy};
    use defaria_core::{
        content::{block, fixture},
        light::Light,
        testing::{chunk_app, insert_chunk},
    };

    /// Rain falling `rain` hard on a camera at the origin, over the
    /// `chunk` and `light` below it (chunk y -1).
    fn app(rain: f32, light: ChunkLight) -> App {
        let mut app = chunk_app(fixture().clone(), Duration::from_millis(50));
        app.add_plugins(StatesPlugin)
            .init_state::<GameState>()
            .insert_resource(Clouds {
                heard: rain,
                rain,
                told: true,
                ..default()
            })
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_plugins(RainPlugin);
        app.world_mut().spawn((
            Camera3d::default(),
            GlobalTransform::from_translation(Vec3::new(8.0, 4.0, 8.0)),
        ));
        insert_chunk(&mut app, IVec3::ZERO, (Chunk::default(), light));
        app.update();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            50,
        )));
        app
    }

    fn sky_lit() -> ChunkLight {
        let mut light = ChunkLight::default();
        for x in 0..16 {
            for y in 0..16 {
                for z in 0..16 {
                    light.set_at(IVec3::new(x, y, z), Light::new(MAX_LIGHT, [0; 3]));
                }
            }
        }
        light
    }

    fn shown(app: &mut App) -> Vec<Vec3> {
        let world = app.world_mut();
        world
            .query::<(&Raindrop, &Transform, &Visibility)>()
            .iter(world)
            .filter(|(_, _, visibility)| **visibility != Visibility::Hidden)
            .map(|(_, transform, _)| transform.translation)
            .collect()
    }

    /// Streaks are drawn after the water and glass around them, and before
    /// them for a camera out of the rain, under a roof or water, or a roof
    /// of glass, which lets the sky's light through.
    #[test]
    fn rain_is_drawn_beyond_the_window_its_seen_through() {
        let mut app = app(1.0, sky_lit());
        let side = |app: &mut App, eyes: Vec3| {
            let mut cameras =
                (app.world_mut()).query_filtered::<&mut GlobalTransform, With<Camera3d>>();
            *cameras.single_mut(app.world_mut()).unwrap() = GlobalTransform::from_translation(eyes);
            app.update();
            let mut drops = app
                .world_mut()
                .query_filtered::<&LandSide, With<Raindrop>>();
            let sides: Vec<LandSide> = drops.iter(app.world()).copied().collect();
            assert!(!sides.is_empty());
            assert!(sides.iter().all(|side| *side == sides[0]), "{sides:?}");
            sides[0]
        };
        insert_chunk(
            &mut app,
            IVec3::X,
            (Chunk::default(), ChunkLight::default()),
        );
        let (outside, inside) = (Vec3::new(8.5, 6.0, 8.5), Vec3::new(24.5, 6.0, 8.5));
        assert_eq!(side(&mut app, outside), LandSide::InFront);
        assert_eq!(side(&mut app, inside), LandSide::Behind);
        assert_eq!(side(&mut app, outside), LandSide::InFront);

        // One pane, in the chunk above.
        let mut pane = Chunk::default();
        pane.put(IVec3::new(8, 3, 8), block("glass"));
        insert_chunk(&mut app, IVec3::NEG_X, (Chunk::default(), sky_lit()));
        insert_chunk(&mut app, IVec3::new(-1, 1, 0), (pane, sky_lit()));
        let (under, beside) = (Vec3::new(-7.5, 6.0, 8.5), Vec3::new(-6.5, 6.0, 8.5));
        assert_eq!(side(&mut app, under), LandSide::Behind);
        assert_eq!(side(&mut app, beside), LandSide::InFront);

        // The same places, as the origin shifts: the camera's still where
        // it was drawn last frame, around the one before.
        let (now, previous) = (IVec3::new(96, 0, -64), IVec3::new(-32, 64, 0));
        crate::origin::draw_around(app.world_mut(), now, previous);
        let drawn = |eyes: Vec3| eyes - previous.as_vec3();
        assert_eq!(side(&mut app, drawn(under)), LandSide::Behind);
        assert_eq!(side(&mut app, drawn(beside)), LandSide::InFront);
        assert_eq!(side(&mut app, drawn(inside)), LandSide::Behind);
    }

    /// As many streaks fall as the rain is hard, around the camera, and
    /// they keep falling there.
    #[test]
    fn rain_falls_around_the_camera() {
        let mut app = app(0.5, sky_lit());
        app.update();
        let first = shown(&mut app);
        let count = rain_look(fixture(), None).unwrap().count;
        assert_eq!(first.len(), count / 2);
        for _ in 0..40 {
            app.update();
        }
        let later = shown(&mut app);
        assert_eq!(later.len(), count / 2);
        for at in &later {
            let away = *at - Vec3::new(8.0, 4.0, 8.0);
            assert!(away.x.abs() <= AROUND && away.z.abs() <= AROUND, "{at}");
            assert!((-BELOW..=ABOVE).contains(&away.y), "{at}");
        }
        assert_ne!(first, later, "they fall");
    }

    /// None show where the sky's light doesn't reach, as under a roof,
    /// and none when it isn't raining.
    #[test]
    fn no_rain_under_a_roof_or_a_clear_sky() {
        let mut app = app(1.0, ChunkLight::default());
        app.update();
        // Only those outside the dark chunk, where nothing's loaded,
        // show.
        let outside = shown(&mut app);
        assert!(!outside.is_empty());
        let inside = |at: &&Vec3| at.cmpge(Vec3::ZERO).all() && at.cmplt(Vec3::splat(16.0)).all();
        assert_eq!(outside.iter().filter(inside).count(), 0);

        let mut dry = app_dry();
        dry.update();
        assert!(shown(&mut dry).is_empty());
    }

    fn app_dry() -> App {
        app(0.0, sky_lit())
    }

    /// The streaks are as many, as fast and as big as the planet's `look`
    /// says, and are made again for another planet's.
    #[test]
    fn rain_looks_as_its_planet_says() {
        let mut app = app(1.0, sky_lit());
        app.update();
        let fell = |app: &mut App| {
            let drops = |app: &mut App| {
                let mut drops = app.world_mut().query::<(Entity, &Transform)>();
                drops
                    .iter(app.world())
                    .filter(|(drop, _)| app.world().get::<Raindrop>(*drop).is_some())
                    .map(|(drop, at)| (drop, at.translation.y))
                    .collect::<Vec<_>>()
            };
            let before = drops(app);
            app.update();
            let after = drops(app);
            // Most only fell; a few started again.
            let mut falls: Vec<f32> = (before.iter().zip(&after))
                .map(|((a, from), (b, to))| {
                    assert_eq!(a, b, "the same streaks");
                    from - to
                })
                .collect();
            falls.sort_by(f32::total_cmp);
            (falls.len(), falls[falls.len() / 2])
        };
        // How big the streaks are drawn, and in what colour.
        let drawn = |app: &mut App| {
            let mut drops =
                (app.world_mut()).query::<(&Mesh3d, &MeshMaterial3d<StandardMaterial>)>();
            let (mesh, material) = drops.iter(app.world()).next().unwrap();
            let meshes = app.world().resource::<Assets<Mesh>>();
            let materials = app.world().resource::<Assets<StandardMaterial>>();
            let positions = (meshes.get(mesh).unwrap())
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .and_then(|positions| positions.as_float3())
                .unwrap();
            let corner = (positions.iter()).map(|&at| Vec3::from(at).truncate());
            let corner = corner.reduce(Vec2::max).unwrap();
            let color = materials.get(material).unwrap().base_color;
            (corner * 2.0, color.to_srgba())
        };
        let looks = |app: &mut App, look: RainLook| {
            let (size, color) = drawn(app);
            assert!((size - look.size).length() < 1e-5, "{size}");
            let off =
                Vec4::from(color.to_f32_array()) - Vec4::from(look.color.to_srgba().to_f32_array());
            assert!(off.length() < 1e-4, "{color:?}");
        };
        let home = rain_look(fixture(), None).unwrap();
        looks(&mut app, home);
        let (count, fall) = fell(&mut app);
        assert_eq!(count, home.count);
        assert!((fall - home.speed * 0.05).abs() < 1e-3, "{fall}");

        let mut content = fixture().clone();
        content.set_planet("fixture:pools").unwrap();
        let pools = rain_look(&content, None).unwrap();
        assert_ne!(pools, home);
        app.insert_resource(content);
        app.update();
        looks(&mut app, pools);
        let (count, fall) = fell(&mut app);
        assert_eq!(count, pools.count);
        assert!((fall - pools.speed * 0.05).abs() < 1e-3, "{fall}");
        assert_eq!(app.world().resource::<DropLook>().look, pools);
    }

    /// Rain that falls slowly stays around a camera that outruns it, to the
    /// side or down.
    #[test]
    fn slow_rain_keeps_up_with_the_camera() {
        for step in [Vec3::X, Vec3::NEG_Z, Vec3::NEG_Y] {
            // Loaded chunks are left behind, so there's open sky all around.
            let mut app = app(1.0, sky_lit());
            set_look(&mut app, |look| look.speed = 1.0);
            let world = app.world_mut();
            let camera = (world.query_filtered::<Entity, With<Camera3d>>())
                .single(world)
                .unwrap();
            let mut at = Vec3::new(8.0, 4.0, 8.0);
            for _ in 0..100 {
                at += step * 0.5;
                (app.world_mut().entity_mut(camera)).insert(GlobalTransform::from_translation(at));
                app.update();
            }
            let drops = shown(&mut app);
            for drop in &drops {
                let away = *drop - at;
                assert!(away.x.abs() <= AROUND && away.z.abs() <= AROUND, "{away}");
                assert!((-BELOW..=ABOVE).contains(&away.y), "{away}");
            }
            // Spread as they started: about a quarter in each quarter of
            // the box's height, and half to each side.
            let share = |of: &dyn Fn(Vec3) -> bool| {
                drops.iter().filter(|&&drop| of(drop - at)).count() as f32 / drops.len() as f32
            };
            let level = share(&|away| away.y.abs() < 2.5);
            assert!((0.15..0.35).contains(&level), "{step}: {level}");
            let ahead = share(&|away| away.dot(step) > if step.y == 0.0 { 0.0 } else { -2.0 });
            assert!((0.4..0.6).contains(&ahead), "{step}: {ahead}");
        }
    }

    /// Slow rain is all around a player who's just been sent far up, not
    /// only overhead.
    #[test]
    fn slow_rain_follows_a_jump_up() {
        let mut app = app(1.0, sky_lit());
        set_look(&mut app, |look| look.speed = 1.0);
        let world = app.world_mut();
        let camera = (world.query_filtered::<Entity, With<Camera3d>>())
            .single(world)
            .unwrap();
        // Above the chunk loaded, so in open sky before and after.
        for y in [100.0, 150.0] {
            let at = Vec3::new(8.0, y, 8.0);
            (app.world_mut().entity_mut(camera)).insert(GlobalTransform::from_translation(at));
            app.update();
            app.update();
            let drops = shown(&mut app);
            let level = drops.iter().filter(|drop| (drop.y - y).abs() < 2.5).count();
            let share = level as f32 / drops.len() as f32;
            assert!((0.15..0.35).contains(&share), "{y}: {share}");
        }
    }

    /// Changes how the rain of the planet being played looks.
    fn set_look(app: &mut App, change: impl Fn(&mut RainLook)) {
        let mut content = fixture().clone();
        let id = content.planet().unwrap().id.clone();
        let planet = content.planets.iter_mut().find(|planet| planet.id == id);
        change(&mut planet.unwrap().weather.as_mut().unwrap().look);
        app.insert_resource(content);
    }

    /// However long they are, no streak hangs through a roof.
    #[test]
    fn long_streaks_stop_at_a_roof() {
        // Open sky above y 8 alone: a roof a block thick under it.
        let mut light = ChunkLight::default();
        for (x, y, z) in (0..16 * 8 * 16).map(|i| (i % 16, 8 + i / 16 % 8, i / 128)) {
            light.set_at(IVec3::new(x, y, z), Light::new(MAX_LIGHT, [0; 3]));
        }
        let mut app = app(1.0, light);
        set_look(&mut app, |look| {
            (look.size, look.speed) = (Vec2::new(0.1, 4.0), 5.0);
        });
        // Those whose ends are in the chunk: what's under it isn't loaded.
        let mut seen = 0;
        for _ in 0..60 {
            app.update();
            for at in shown(&mut app) {
                if (0.0..16.0).contains(&at.x)
                    && (0.0..16.0).contains(&at.z)
                    && (2.0..16.0).contains(&at.y)
                {
                    seen += 1;
                    assert!(at.y - 2.0 >= 7.0, "{at} reaches under the roof");
                }
            }
        }
        assert!(seen > 0);
    }

    #[test]
    fn a_glass_roof_keeps_out_every_kind() {
        let mut app = app(1.0, sky_lit());
        let mut roof = Chunk::default();
        for x in 0..16 {
            for z in 0..16 {
                roof.put(IVec3::new(x, 8, z), block("glass"));
            }
        }
        insert_chunk(&mut app, IVec3::ZERO, (roof, sky_lit()));
        for name in ["snow", "hail", "storm"] {
            app.world_mut().resource_mut::<Clouds>().shown = Some(name.into());
            app.update();
            let after = shown(&mut app);
            assert!(!after.is_empty());
            assert!(
                after.iter().all(|p| p.y >= 9.0
                    || !(0.0..16.0).contains(&p.x)
                    || !(0.0..16.0).contains(&p.z)),
                "{name}"
            );
        }
    }

    #[test]
    fn particle_motion_follows_wind_drift_and_speed() {
        for (name, expected_speed) in [("snow", 1.5), ("hail", 31.0), ("storm", 23.0)] {
            let mut app = app(1.0, sky_lit());
            app.world_mut().resource_mut::<Clouds>().shown = Some(name.into());
            app.update();
            // Start two known grains above the camera in unobstructed air.
            let start = Vec3::new(12., 12., 8.);
            let mut drops = app.world_mut().query::<(&Raindrop, &mut Transform)>();
            for (_, mut transform) in drops.iter_mut(app.world_mut()) {
                transform.translation = start;
            }
            app.update();
            let mut velocity = |index| {
                let (_, at) = drops
                    .iter(app.world())
                    .find(|(d, _)| d.index == index)
                    .unwrap();
                assert_eq!(at.scale, Vec3::ONE);
                (at.translation - start) / 0.05
            };
            let v = velocity(0);
            assert!((v.y + expected_speed).abs() < 0.001, "{name}: {v}");
            match name {
                "snow" => assert!((v - velocity(1)).length() > 1.0, "independent flutter"),
                "hail" => assert!(v.x < -3.0 && v.z > 1.0),
                _ => assert!(v.x > 10.0 && v.z < -3.0),
            }
        }
    }
}
