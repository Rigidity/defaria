//! What's in the sky: the planet's star and moons, plain discs going
//! round it by the time of day, and stars that turn with it and show
//! as it darkens (`star`, `moons` and `stars` in a planet's `sky`; see
//! "Days and the sky" in `docs/modding.md`).
//!
//! They hang far out around the local player, on a [`SkyDome`] that
//! follows it, much further than any terrain is drawn, so the land is
//! always in front of them; they're unlit and unfogged, and never
//! culled, as nothing of them is near the camera's far plane. Each
//! moon is a little nearer than the star and the one before it, so a
//! moon passes in front of the star, and the stars are furthest of all.
//! The time is the client's [`SkyClock`], as for the sky's colours.
//!
//! They're built from the content as it is: a world on another planet,
//! or other mods, builds them again.

use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::NoFrustumCulling,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};

use crate::sky::SkyClock;
use defaria_core::{
    content::{Content, Sky, SkyBodies, Stars},
    player::LocalPlayer,
};

/// How far out the star is, in blocks.
pub const STAR_DISTANCE: f32 = 9_000.0;
/// How much nearer each moon is than the star or the moon before it.
pub const MOON_STEP: f32 = 100.0;
/// How far out the stars are.
pub const STARS_DISTANCE: f32 = 10_000.0;
/// How many sides a disc has.
const DISC_SIDES: u32 = 48;

pub struct SkyBodiesPlugin;

impl Plugin for SkyBodiesPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<SkyDome>()
            .register_type::<SkyBody>()
            .init_resource::<DrawnSky>()
            .add_systems(Update, build_the_sky.run_if(resource_changed::<Content>))
            .add_systems(
                PostUpdate,
                (follow_the_player, turn_the_sky, shine_the_stars)
                    .before(TransformSystems::Propagate),
            );
    }
}

/// What the sky's bodies hang on: follows the local player, unturned.
#[derive(Component, Reflect, Debug, Default)]
#[reflect(Component)]
#[require(Transform, Visibility)]
pub struct SkyDome;

/// One of the things in the sky.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
#[require(Transform, Visibility, NoFrustumCulling)]
pub enum SkyBody {
    /// The planet's star.
    Star,
    /// The planet's moon of this index in its `moons`.
    Moon(usize),
    /// All the stars, in one mesh.
    Stars,
}

/// The sky's bodies the dome was built from, so it's built again only
/// when they change.
#[derive(Resource, Debug, Default)]
struct DrawnSky(Option<SkyBodies>);

/// Builds the dome and what hangs on it from the planet's sky, again
/// whenever that changes, and takes it down with no planet. Without
/// render assets (in tests) the bodies have no meshes, but are placed
/// all the same.
fn build_the_sky(
    mut commands: Commands,
    content: Res<Content>,
    mut drawn: ResMut<DrawnSky>,
    domes: Query<Entity, With<SkyDome>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let bodies = content.planet().map(|planet| planet.sky.bodies.clone());
    if drawn.0 == bodies {
        return;
    }
    for dome in &domes {
        commands.entity(dome).despawn();
    }
    drawn.0 = bodies.clone();
    let Some(bodies) = bodies else {
        return;
    };
    let dome = commands.spawn((Name::new("Sky Dome"), SkyDome)).id();
    let mut hang = |kind: SkyBody, mesh: Option<Mesh>, material: Option<StandardMaterial>| {
        let mut body = commands.spawn((Name::new("Sky Body"), kind, ChildOf(dome)));
        if let (Some(meshes), Some(materials), Some(mesh), Some(material)) = (
            meshes.as_deref_mut(),
            materials.as_deref_mut(),
            mesh,
            material,
        ) {
            body.insert((
                Mesh3d(meshes.add(mesh)),
                MeshMaterial3d(materials.add(material)),
            ));
        }
    };
    let disc = || Some(Circle::new(1.0).mesh().resolution(DISC_SIDES).build());
    if let Some(star) = bodies.star {
        hang(
            SkyBody::Star,
            disc(),
            Some(unlit(star.color, AlphaMode::Opaque)),
        );
    }
    for (i, moon) in bodies.moons.iter().enumerate() {
        hang(
            SkyBody::Moon(i),
            disc(),
            Some(unlit(moon.body.color, AlphaMode::Opaque)),
        );
    }
    if let Some(stars) = bodies.stars {
        hang(
            SkyBody::Stars,
            Some(star_mesh(&stars)),
            // Added to the sky's colour; how brightly is set as it darkens.
            Some(unlit(Color::BLACK, AlphaMode::Add)),
        );
    }
}

/// A material showing `color` as it is, unfogged, from both sides.
fn unlit(color: Color, alpha_mode: AlphaMode) -> StandardMaterial {
    StandardMaterial {
        base_color: color,
        unlit: true,
        fog_enabled: false,
        double_sided: true,
        cull_mode: None,
        alpha_mode,
        ..default()
    }
}

/// Every star as a small square facing the middle, [`STARS_DISTANCE`]
/// out, scattered over the whole sphere the same way every time, each
/// its own size (from half `size` to `size`) and brightness (in its
/// vertex colours, which the material's colour multiplies).
fn star_mesh(stars: &Stars) -> Mesh {
    let mut dice = Dice(0x5eed_57a2);
    let count = stars.count as usize;
    let mut positions = Vec::with_capacity(count * 4);
    let mut normals = Vec::with_capacity(count * 4);
    let mut colors = Vec::with_capacity(count * 4);
    let mut indices = Vec::with_capacity(count * 6);
    let color = stars.color.to_linear();
    for _ in 0..count {
        // Uniform over the sphere.
        let z = dice.next() * 2.0 - 1.0;
        let angle = dice.next() * std::f32::consts::TAU;
        let ring = (1.0 - z * z).max(0.0).sqrt();
        let direction = Vec3::new(ring * angle.cos(), ring * angle.sin(), z);
        let size = stars.size * (0.5 + 0.5 * dice.next());
        let half = STARS_DISTANCE * (size / 2.0).tan();
        let brightness = 0.35 + 0.65 * dice.next();
        let (across, up) = direction.any_orthonormal_pair();
        let middle = direction * STARS_DISTANCE;
        let first = positions.len() as u32;
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            positions.push((middle + (across * a + up * b) * half).to_array());
            normals.push((-direction).to_array());
            colors.push((color * brightness).with_alpha(1.0).to_f32_array());
        }
        indices.extend([first, first + 1, first + 2, first, first + 2, first + 3]);
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    .with_inserted_indices(Indices::U32(indices))
}

/// Quick randomness for scattering the stars, the same every time.
struct Dice(u64);

impl Dice {
    /// 0 to 1.
    fn next(&mut self) -> f32 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        (z >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Keeps the dome on the local player, so what's on it stays as far
/// away wherever the player goes.
fn follow_the_player(
    players: Query<&Transform, (With<LocalPlayer>, Without<SkyDome>)>,
    mut domes: Query<&mut Transform, With<SkyDome>>,
) {
    let Some(player) = players.iter().next() else {
        return;
    };
    for mut dome in &mut domes {
        dome.translation = player.translation;
    }
}

/// The world's time the client counts, or before the server has said,
/// the planet's start.
fn ticks(clock: &SkyClock, sky: &Sky) -> f64 {
    match clock.heard {
        Some(_) => clock.ticks,
        None => sky.start_ticks() as f64,
    }
}

/// Puts the star and moons where they are at the time, facing the
/// middle, hidden once they've gone wholly below the horizon (the land
/// beyond the fog isn't drawn to hide them), and turns the stars with
/// the sky.
fn turn_the_sky(
    content: Res<Content>,
    clock: Res<SkyClock>,
    mut bodies: Query<(&SkyBody, &mut Transform, &mut Visibility)>,
) {
    let Some(planet) = content.planet() else {
        return;
    };
    let sky = &planet.sky;
    let ticks = ticks(&clock, sky);
    for (body, mut transform, mut visibility) in &mut bodies {
        let (direction, distance, size) = match *body {
            SkyBody::Star => {
                let Some(star) = sky.bodies.star else {
                    continue;
                };
                (sky.star_direction(ticks), STAR_DISTANCE, star.size)
            }
            SkyBody::Moon(i) => {
                let Some(moon) = sky.bodies.moons.get(i) else {
                    continue;
                };
                let distance = STAR_DISTANCE - MOON_STEP * (i + 1) as f32;
                (sky.moon_direction(moon, ticks), distance, moon.body.size)
            }
            SkyBody::Stars => {
                transform.set_if_neq(Transform::from_rotation(
                    sky.turning(clock.time_of_day(sky)),
                ));
                continue;
            }
        };
        transform.set_if_neq(disc_at(direction, distance, size));
        visibility.set_if_neq(if above_the_horizon(direction, size) {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

/// Whether any of a disc `size` radians across, `direction` from the
/// middle, is above the horizon.
fn above_the_horizon(direction: Vec3, size: f32) -> bool {
    direction.y.asin() > -size / 2.0
}

/// A unit disc (facing +Z) moved `distance` out along `direction`,
/// facing back along it, and as wide as `size` radians across looks.
fn disc_at(direction: Vec3, distance: f32, size: f32) -> Transform {
    Transform {
        translation: direction * distance,
        rotation: Quat::from_rotation_arc(Vec3::Z, -direction),
        scale: Vec3::splat(distance * (size / 2.0).tan()),
    }
}

/// Brightens the stars as the sky darkens, and hides them by day. The
/// material changes only when their brightness does, by a step of 8-bit
/// colour, since changing it prepares it again.
fn shine_the_stars(
    content: Res<Content>,
    clock: Res<SkyClock>,
    mut stars: Query<(
        &SkyBody,
        &mut Visibility,
        Option<&MeshMaterial3d<StandardMaterial>>,
    )>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let Some(planet) = content.planet() else {
        return;
    };
    let sky = &planet.sky;
    let shine = (sky.starlight(clock.time_of_day(sky)) * 255.0).round() / 255.0;
    for (body, mut visibility, material) in &mut stars {
        if *body != SkyBody::Stars {
            continue;
        }
        visibility.set_if_neq(if shine > 0.0 {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        let (Some(material), Some(materials)) = (material, materials.as_deref_mut()) else {
            continue;
        };
        let color = Color::linear_rgb(shine, shine, shine);
        if materials
            .get(&material.0)
            .is_some_and(|material| material.base_color != color)
            && let Some(mut material) = materials.get_mut(&material.0)
        {
            material.base_color = color;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::state::app::StatesPlugin;
    use defaria_core::{
        content::{Moon, SkyBody as Body, fixture},
        net::ServerMessage,
        network::TICKS_PER_SECOND,
    };

    use crate::{net::FromServer, session::GameState, sky::SkyPlugin};

    /// The fixture's planet, with a day of 100 seconds, a star, two moons
    /// and stars, and no tilt.
    fn content() -> Content {
        let mut content = fixture().clone();
        let sky = &mut content.planets.last_mut().unwrap().sky;
        sky.day = Some(100 * u64::from(TICKS_PER_SECOND));
        let disc = |size: f32| Body {
            color: Color::WHITE,
            size: size.to_radians(),
        };
        sky.bodies = SkyBodies {
            star: Some(disc(8.0)),
            moons: vec![
                Moon {
                    body: disc(4.0),
                    period: 1.0,
                    phase: 0.0,
                },
                Moon {
                    body: disc(2.0),
                    period: 2.0,
                    phase: 0.5,
                },
            ],
            stars: Some(Stars {
                count: 10,
                color: Color::WHITE,
                size: 0.5_f32.to_radians(),
            }),
            tilt: 0.0,
        };
        content
    }

    fn app(content: Content) -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin, TransformPlugin))
            .init_state::<GameState>()
            .insert_resource(content)
            .add_message::<FromServer>()
            .add_plugins((SkyPlugin, SkyBodiesPlugin));
        app
    }

    fn tell_the_time(app: &mut App, ticks: u64) {
        app.world_mut()
            .write_message(FromServer(ServerMessage::Time(ticks)));
        app.update();
    }

    /// Where `body` is from the dome, and whether it's shown.
    fn body(app: &mut App, body: SkyBody) -> (Transform, Visibility) {
        let mut query = app
            .world_mut()
            .query::<(&SkyBody, &Transform, &Visibility)>();
        query
            .iter(app.world())
            .find(|(kind, ..)| **kind == body)
            .map(|(_, transform, visibility)| (*transform, *visibility))
            .unwrap_or_else(|| panic!("no {body:?}"))
    }

    fn direction(transform: &Transform) -> Vec3 {
        transform.translation.normalize()
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < 1e-3
    }

    /// The star, the moons and the stars are built from the planet's sky,
    /// one each, on one dome.
    #[test]
    fn the_sky_is_built_from_the_planet() {
        let mut app = app(content());
        app.update();
        let mut kinds: Vec<SkyBody> = app
            .world_mut()
            .query::<&SkyBody>()
            .iter(app.world())
            .copied()
            .collect();
        kinds.sort_by_key(|kind| format!("{kind:?}"));
        assert_eq!(
            kinds,
            [
                SkyBody::Moon(0),
                SkyBody::Moon(1),
                SkyBody::Star,
                SkyBody::Stars
            ]
        );
        let domes = app
            .world_mut()
            .query::<&SkyDome>()
            .iter(app.world())
            .count();
        assert_eq!(domes, 1);

        // A sky without them takes them down.
        let mut bare = content();
        bare.planets.last_mut().unwrap().sky.bodies = SkyBodies::default();
        app.insert_resource(bare);
        app.update();
        app.update();
        let left = app
            .world_mut()
            .query::<&SkyBody>()
            .iter(app.world())
            .count();
        assert_eq!(left, 0);
    }

    /// The star goes round with the time of day the server says: up in
    /// the east at sunrise, overhead at noon, in the west at sunset, as
    /// wide as its size; the moons at their own pace.
    #[test]
    fn the_star_and_moons_follow_the_time() {
        let mut app = app(content());
        app.update();
        // Day 3's sunrise, noon and sunset: 2000 ticks a day.
        tell_the_time(&mut app, 2 * 2000 + 500);
        let (star, _) = body(&mut app, SkyBody::Star);
        assert!(close(direction(&star), Vec3::X), "{star:?}");
        tell_the_time(&mut app, 2 * 2000 + 1000);
        let (star, _) = body(&mut app, SkyBody::Star);
        assert!(close(direction(&star), Vec3::Y), "{star:?}");
        assert!((star.translation.length() - STAR_DISTANCE).abs() < 0.5);
        // 8 degrees across, seen from the middle.
        let across = 2.0 * (star.scale.x / STAR_DISTANCE).atan();
        assert!((across.to_degrees() - 8.0).abs() < 1e-3, "{across}");
        // Facing the middle: the disc's face points back down at it.
        assert!(close(star.rotation * Vec3::Z, -Vec3::Y));
        tell_the_time(&mut app, 2 * 2000 + 1500);
        let (star, visibility) = body(&mut app, SkyBody::Star);
        assert!(close(direction(&star), -Vec3::X), "{star:?}");
        assert_eq!(visibility, Visibility::Inherited, "half set");

        // The first moon goes round once a day from midnight's place,
        // so it's where the star is at the same time: setting. The
        // second, a little nearer, goes at its own pace.
        let (moon, _) = body(&mut app, SkyBody::Moon(0));
        assert!(close(direction(&moon), -Vec3::X), "{moon:?}");
        assert!(moon.translation.length() < STAR_DISTANCE);
        let (far_moon, _) = body(&mut app, SkyBody::Moon(1));
        assert!(far_moon.translation.length() < moon.translation.length());
        let sky = &app.world().resource::<Content>().planet().unwrap().sky;
        let expected = sky.moon_direction(&sky.bodies.moons[1], 5500.0);
        assert!(close(direction(&far_moon), expected), "{far_moon:?}");
    }

    /// The stars turn with the sky, show at night and hide by day.
    #[test]
    fn the_stars_come_out_at_night() {
        let mut app = app(content());
        app.update();
        // The fixture's noon.
        tell_the_time(&mut app, 1000);
        let (_, visibility) = body(&mut app, SkyBody::Stars);
        assert_eq!(visibility, Visibility::Hidden);
        tell_the_time(&mut app, 2000);
        let (stars, visibility) = body(&mut app, SkyBody::Stars);
        assert_eq!(visibility, Visibility::Inherited);
        // The star's under the ground, out of sight.
        assert_eq!(body(&mut app, SkyBody::Star).1, Visibility::Hidden);
        // At midnight the sky has turned three quarters round from
        // sunrise: what rose in the east is underfoot.
        assert!(close(stars.rotation * Vec3::X, -Vec3::Y), "{stars:?}");
    }

    /// The dome stays on the local player.
    #[test]
    fn the_dome_follows_the_player() {
        let mut app = app(content());
        app.update();
        app.world_mut()
            .spawn((LocalPlayer, Transform::from_xyz(100.0, 50.0, -30.0)));
        app.update();
        let mut domes = app
            .world_mut()
            .query_filtered::<&Transform, With<SkyDome>>();
        let dome = domes.single(app.world()).unwrap();
        assert_eq!(dome.translation, Vec3::new(100.0, 50.0, -30.0));
    }
}
