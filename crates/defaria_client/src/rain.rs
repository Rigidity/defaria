//! Raindrops: thin streaks falling around the camera while it rains,
//! as many as the rain is hard ([`Clouds::rain`]), only where they're
//! under open sky. They're how rain looks, apart from the water it adds
//! to the world, which the server makes (`fluid::rain` there).
//!
//! A fixed set of [`MAX_DROPS`] streaks is spawned once it first rains
//! in a world, each in a box around the camera; those past how many the
//! rain calls for are hidden. Each falls at [`FALL_SPEED`]; one that
//! falls below the box, into anything that dims the sky's light (the
//! ground, a roof, water) or out of it sideways as the camera moves,
//! starts again from the top of the box somewhere new, and is shown only
//! while it's under open sky: full sky light, or a chunk that isn't
//! loaded (the empty sky above the land). They face the camera, turning
//! only about the vertical, and take the sky light's colour.

use bevy::prelude::*;

use crate::{session::GameState, weather::Clouds};
use defaria_core::{
    content::MAX_LIGHT,
    light::{ChunkLight, SKY, SkyLight},
    perlin::splitmix64,
    world::{ChunkCoord, ChunkMap},
};

/// The most streaks drawn, in the heaviest rain.
pub const MAX_DROPS: usize = 700;
/// How fast they fall, in blocks a second.
pub const FALL_SPEED: f32 = 22.0;
/// How far from the camera they fall, along each horizontal axis.
pub const AROUND: f32 = 14.0;
/// How far above and below the camera.
pub const ABOVE: f32 = 12.0;
pub const BELOW: f32 = 8.0;
/// How far from the camera across streaks keep, in blocks.
pub const CLEAR: f32 = 2.0;
/// A streak's width and length.
const SIZE: Vec2 = Vec2::new(0.03, 0.7);
/// A streak's colour in full white sky light.
const COLOR: Color = Color::srgba(0.72, 0.78, 0.9, 0.55);

pub struct RainPlugin;

impl Plugin for RainPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Raindrop>().add_systems(
            Update,
            (spawn_drops, fall, color_drops)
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
    /// Whether it's under open sky where it is now.
    pub open: bool,
}

/// The streaks' shared material, once they're spawned.
#[derive(Resource)]
struct DropLook(Handle<StandardMaterial>);

/// Spawns the streaks, the first time it rains in a world, spread
/// through the box around the camera.
fn spawn_drops(
    mut commands: Commands,
    clouds: Res<Clouds>,
    drops: Query<(), With<Raindrop>>,
    cameras: Query<&GlobalTransform, With<Camera3d>>,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut dice: Local<Dice>,
) {
    if clouds.rain <= 0.0 || !drops.is_empty() {
        return;
    }
    let Some(camera) = cameras.iter().next().map(GlobalTransform::translation) else {
        return;
    };
    let looks = meshes.zip(materials).map(|(mut meshes, mut materials)| {
        let material = materials.add(StandardMaterial {
            base_color: COLOR,
            unlit: true,
            fog_enabled: false,
            double_sided: true,
            cull_mode: None,
            alpha_mode: AlphaMode::Blend,
            ..default()
        });
        commands.insert_resource(DropLook(material.clone()));
        (meshes.add(Rectangle::from_size(SIZE)), material)
    });
    for index in 0..MAX_DROPS {
        let at = camera + dice.in_box(-BELOW, ABOVE);
        let mut drop = commands.spawn((
            Name::new("Raindrop"),
            Raindrop { index, open: false },
            Transform::from_translation(at),
            Visibility::Hidden,
            DespawnOnExit(GameState::Playing),
        ));
        if let Some((mesh, material)) = &looks {
            drop.insert((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone())));
        }
    }
}

/// Moves the streaks down, starts again those that have landed or left
/// the box, and shows as many as the rain calls for of those under open
/// sky.
fn fall(
    time: Res<Time>,
    clouds: Res<Clouds>,
    cameras: Query<&GlobalTransform, With<Camera3d>>,
    map: Res<ChunkMap>,
    lights: Query<&ChunkLight>,
    mut drops: Query<(&mut Raindrop, &mut Transform, &mut Visibility)>,
    mut dice: Local<Dice>,
) {
    let Some(camera) = cameras.iter().next().map(GlobalTransform::translation) else {
        return;
    };
    let shown = (clouds.rain * MAX_DROPS as f32).round() as usize;
    let open_sky = |at: Vec3| {
        let (coord, local) = ChunkCoord::split(at.floor().as_ivec3());
        map.get(coord)
            .and_then(|chunk| lights.get(chunk).ok())
            .is_none_or(|light| light.at(local).get(SKY) == MAX_LIGHT)
    };
    let fell = FALL_SPEED * time.delta_secs();
    for (mut drop, mut transform, mut visibility) in &mut drops {
        if drop.index >= shown {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        }
        let mut at = transform.translation - Vec3::Y * fell;
        let away = at - camera;
        let landed = drop.open && !open_sky(at);
        if landed || away.y < -BELOW || away.x.abs() > AROUND || away.z.abs() > AROUND {
            // Again from the top, somewhere new.
            at = camera + dice.in_box(ABOVE - 2.0, ABOVE);
        }
        drop.open = open_sky(at);
        let facing = camera - at;
        transform.translation = at;
        transform.rotation = Quat::from_rotation_y(facing.x.atan2(facing.z));
        visibility.set_if_neq(if drop.open {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

/// Lights the streaks as the sky's light does the world.
fn color_drops(
    sky: Option<Res<SkyLight>>,
    look: Option<Res<DropLook>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let (Some(look), Some(materials)) = (look, materials.as_deref_mut()) else {
        return;
    };
    let light = sky.map_or(LinearRgba::WHITE, |sky| sky.0.to_linear());
    let base = COLOR.to_linear();
    let color = Color::from(LinearRgba::new(
        base.red * light.red,
        base.green * light.green,
        base.blue * light.blue,
        base.alpha,
    ));
    if materials
        .get(&look.0)
        .is_some_and(|material| material.base_color != color)
        && let Some(mut material) = materials.get_mut(&look.0)
    {
        material.base_color = color;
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
        content::fixture,
        light::Light,
        testing::{chunk_app, insert_chunk},
        world::Chunk,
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
            })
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

    /// As many streaks fall as the rain is hard, around the camera, and
    /// they keep falling there.
    #[test]
    fn rain_falls_around_the_camera() {
        let mut app = app(0.5, sky_lit());
        app.update();
        let first = shown(&mut app);
        assert_eq!(first.len(), MAX_DROPS / 2);
        for _ in 0..40 {
            app.update();
        }
        let later = shown(&mut app);
        assert_eq!(later.len(), MAX_DROPS / 2);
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
}
