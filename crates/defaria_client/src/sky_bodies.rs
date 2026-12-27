//! What's in the sky: the planet's star and moons, plain discs going
//! round it by the time of day, the world's other planets, going round
//! as moons do and lit by the star from where it is, and stars that
//! turn with it and show as it darkens (`star`, `moons`, `planets` and
//! `stars` in a planet's `sky`; see "Days and the sky" in
//! `docs/modding.md`).
//!
//! They hang far out around the local player, on a [`SkyDome`] that
//! follows it, much further than any terrain is drawn, so the land is
//! always in front of them; they're unlit and unfogged, and never
//! culled, as nothing of them is near the camera's far plane. From the
//! nearest: the [`InTheSky::Horizon`], an opaque skirt in the sky's
//! colour below eye level that the rest set behind, since the land
//! beyond the fog isn't drawn to hide them; the moons, each nearer than
//! the one after it, so it passes in front; the star; the other planets,
//! whose dark side is clear (blended by how lit each point is, so it
//! shows the sky and stars behind, as a crescent moon does), the first
//! nearest; and the stars, furthest of all.
//!
//! The stars are added to the colour behind them. They're cut into
//! patches by direction, each sorted by its own middle, far out, so
//! glass and water nearer the camera are drawn over them rather than
//! under. The time is the client's [`SkyClock`], as for the sky's
//! colours.
//!
//! They're built from the content as it is: a world on another planet,
//! or other mods, builds them again.

use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::NoFrustumCulling,
    mesh::{Indices, PrimitiveTopology},
    platform::collections::HashMap,
    prelude::*,
};

use crate::{sky::SkyClock, weather::Clouds};
use defaria_core::{
    content::{Content, MAX_MOONS, MAX_SKY_PLANETS, Sky, SkyBodies, Stars},
    player::LocalPlayer,
};

/// How far out the stars are, in blocks.
pub const STARS_DISTANCE: f32 = 10_000.0;
/// How far out the star is.
pub const STAR_DISTANCE: f32 = 9_000.0;
/// How much nearer each moon is than the star or the moon after it.
pub const MOON_STEP: f32 = 100.0;
/// How far out the horizon's skirt is: nearer than the nearest moon.
pub const HORIZON_DISTANCE: f32 = STAR_DISTANCE - MOON_STEP * (MAX_MOONS + 2) as f32;
/// How far out the first of the other planets is, and how much further
/// each after it: between the star and the stars.
pub const PLANET_DISTANCE: f32 = STAR_DISTANCE + PLANET_STEP;
/// How much further each of the other planets is than the one before.
pub const PLANET_STEP: f32 = 50.0;
const _: () = assert!(
    PLANET_DISTANCE + PLANET_STEP * (MAX_SKY_PLANETS as f32) < STARS_DISTANCE,
    "the planets are in front of the stars"
);
/// How many sides a disc, and the horizon, has round.
const SIDES: u32 = 48;
/// How many rings a disc, and the horizon, has from its middle out, so
/// its faces keep close to the sphere it's on.
const RINGS: u32 = 12;
/// The stars are cut into patches by which way they are: each face of
/// a cube around the middle in this many by this many.
const PATCHES_ACROSS: usize = 3;

pub struct SkyBodiesPlugin;

impl Plugin for SkyBodiesPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<SkyDome>()
            .register_type::<LitFrom>()
            .register_type::<InTheSky>()
            .init_resource::<DrawnSky>()
            .add_systems(Update, build_the_sky.run_if(resource_changed::<Content>))
            .add_systems(
                PostUpdate,
                (
                    follow_the_player,
                    turn_the_sky,
                    shine_the_stars,
                    color_the_horizon,
                    hide_underground,
                    cloud_the_discs,
                    light_the_planets.after(turn_the_sky),
                )
                    .before(TransformSystems::Propagate),
            );
    }
}

/// Underground, where the fog closes in and darkens (`fog`), the sky's
/// bodies don't show through a cave running past what's loaded.
fn hide_underground(
    fog: Option<Res<crate::fog::ChunkFog>>,
    mut domes: Query<&mut Visibility, With<SkyDome>>,
) {
    let under = fog.is_some_and(|fog| fog.under > 0.5);
    let wanted = if under {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    for mut visibility in &mut domes {
        visibility.set_if_neq(wanted);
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
#[require(Transform, Visibility, NoFrustumCulling, LitFrom)]
pub enum InTheSky {
    /// The planet's star.
    Star,
    /// The planet's moon of this index in its `moons`.
    Moon(usize),
    /// The other planet of this index in its sky's `planets`.
    Planet(usize),
    /// All the stars: their patches are its children.
    Stars,
    /// What hides everything else below eye level.
    Horizon,
}

/// Which way the star lit a lit planet in the sky from when its colours
/// were last worked out, in the disc's own frame (its middle +Z): it's
/// coloured again only when that's moved.
#[derive(Component, Reflect, Debug, Default, Clone, Copy)]
#[reflect(Component)]
pub struct LitFrom(pub Option<Vec3>);

/// A patch of the stars.
#[derive(Component, Reflect, Debug, Default)]
#[reflect(Component)]
#[require(Transform, Visibility, NoFrustumCulling)]
pub struct StarPatch;

/// The sky's bodies the dome was built from, so it's built again only
/// when they change.
#[derive(Resource, Debug, Default)]
struct DrawnSky(Option<SkyBodies>);

/// Builds the dome and what hangs on it from the planet's sky, again
/// whenever that changes, and takes it down with no planet. Without
/// render assets the bodies have no meshes, but are placed all the
/// same.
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
    let mut looks = |mesh: Mesh, material: StandardMaterial| match (
        meshes.as_deref_mut(),
        materials.as_deref_mut(),
    ) {
        (Some(meshes), Some(materials)) => Some((
            Mesh3d(meshes.add(mesh)),
            MeshMaterial3d(materials.add(material)),
        )),
        _ => None,
    };
    let mut hang = |kind: InTheSky, looks: Option<(Mesh3d, MeshMaterial3d<StandardMaterial>)>| {
        let mut entity = commands.spawn((Name::new("In The Sky"), kind, ChildOf(dome)));
        if let Some(looks) = looks {
            entity.insert(looks);
        }
        entity.id()
    };
    // Every way below eye level; its colour is the sky's, set as that
    // changes.
    hang(
        InTheSky::Horizon,
        looks(
            sphere_cap(HORIZON_DISTANCE, std::f32::consts::FRAC_PI_2),
            unlit(Color::BLACK, AlphaMode::Opaque),
        ),
    );
    if let Some(star) = bodies.star {
        hang(
            InTheSky::Star,
            looks(
                sphere_cap(STAR_DISTANCE, star.size / 2.0),
                unlit(star.color, AlphaMode::Opaque),
            ),
        );
    }
    for (i, moon) in bodies.moons.iter().enumerate() {
        hang(
            InTheSky::Moon(i),
            looks(
                sphere_cap(moon_distance(i), moon.body.size / 2.0),
                unlit(moon.body.color, AlphaMode::Opaque),
            ),
        );
    }
    for (i, planet) in bodies.planets.iter().enumerate() {
        let (mesh, material) = match planet.lit {
            // Coloured by how lit each point is (`light_the_planets`).
            true => (
                planet_disc(planet_distance(i), planet.orbit.body.size / 2.0),
                unlit(planet.orbit.body.color, AlphaMode::Blend),
            ),
            false => (
                sphere_cap(planet_distance(i), planet.orbit.body.size / 2.0),
                unlit(planet.orbit.body.color, AlphaMode::Opaque),
            ),
        };
        hang(InTheSky::Planet(i), looks(mesh, material));
    }
    let Some(stars) = bodies.stars else {
        return;
    };
    let all = hang(InTheSky::Stars, None);
    // One material for every patch: added to the sky's colour, how
    // brightly set as it darkens.
    let material = materials
        .as_deref_mut()
        .map(|materials| materials.add(unlit(Color::BLACK, AlphaMode::Add)));
    for patch in star_patches(&stars) {
        let mut entity = commands.spawn((Name::new("Star Patch"), StarPatch, ChildOf(all)));
        if let (Some(meshes), Some(material)) = (meshes.as_deref_mut(), &material) {
            entity.insert((Mesh3d(meshes.add(patch)), MeshMaterial3d(material.clone())));
        }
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

/// The part of a sphere `radius` round the middle within `angle`
/// (radians) of +Z: a disc in the sky that far out and `2 * angle`
/// across, every point of it as far out, so what's nearer or further
/// is in front or behind all over, however big it is. Its faces face
/// the middle.
fn sphere_cap(radius: f32, angle: f32) -> Mesh {
    let mut positions = vec![[0.0, 0.0, radius]];
    let mut indices = Vec::new();
    for ring in 1..=RINGS {
        let from_middle = angle * ring as f32 / RINGS as f32;
        for side in 0..SIDES {
            let around = side as f32 / SIDES as f32 * std::f32::consts::TAU;
            let point = Vec3::new(
                from_middle.sin() * around.cos(),
                from_middle.sin() * around.sin(),
                from_middle.cos(),
            ) * radius;
            positions.push(point.to_array());
        }
        // This ring's first vertex, the one before's (or the middle).
        let this = 1 + (ring - 1) * SIDES;
        for side in 0..SIDES {
            let next = (side + 1) % SIDES;
            if ring == 1 {
                indices.extend([0, this + next, this + side]);
            } else {
                let before = this - SIDES;
                indices.extend([before + side, this + next, this + side]);
                indices.extend([before + side, before + next, this + next]);
            }
        }
    }
    let normals: Vec<[f32; 3]> = positions
        .iter()
        .map(|p| (-Vec3::from(*p).normalize()).to_array())
        .collect();
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_indices(Indices::U32(indices))
}

/// A [`sphere_cap`] with a colour at each vertex, all white: what
/// [`light_the_planets`] makes as lit as the star leaves it.
fn planet_disc(radius: f32, angle: f32) -> Mesh {
    let mesh = sphere_cap(radius, angle);
    let count = mesh.count_vertices();
    mesh.with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0f32; 4]; count])
}

/// How far across a lit planet's disc its rim is taken to be, for its
/// light (see [`planet_light`]).
const RIM: f32 = 0.97;

/// How lit each vertex of a lit planet's disc ([`planet_disc`], `angle`
/// its half width) is, as vertex colours (white, its alpha the light),
/// with the star at `star` in the disc's own frame (its middle +Z, the
/// viewer at the origin). Each point of the disc is the point of a ball
/// that faces the viewer there, so the light falls on it as on a moon.
fn planet_light(positions: &[[f32; 3]], angle: f32, star: Vec3) -> Vec<[f32; 4]> {
    positions
        .iter()
        .map(|position| {
            let point = Vec3::from(*position).normalize();
            // How far across the disc, 0 in the middle to its edge, taken
            // a little inside it: the rim's own normal is edge on, neither
            // towards the star nor away, and would dim a full disc's rim
            // and ring a new one's.
            let across = (point.truncate().length() / angle.sin()).min(RIM);
            let sideways = point.truncate().normalize_or_zero() * across;
            let normal = Vec3::new(
                sideways.x,
                sideways.y,
                -(1.0 - across * across).max(0.0).sqrt(),
            );
            [1.0, 1.0, 1.0, Sky::lit(star, normal)]
        })
        .collect()
}

/// Colours each lit planet's disc by how the star lights it from where
/// it is, when that's moved by more than a little.
fn light_the_planets(
    content: Res<Content>,
    clock: Res<SkyClock>,
    mut planets: Query<(&InTheSky, &Transform, &Mesh3d, &mut LitFrom)>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
) {
    let Some(planet) = content.planet() else {
        return;
    };
    let sky = &planet.sky;
    let star = sky.star_direction(clock.ticks_on(sky));
    let Some(meshes) = meshes.as_deref_mut() else {
        return;
    };
    for (body, transform, mesh, mut lit) in &mut planets {
        let InTheSky::Planet(i) = *body else {
            continue;
        };
        let Some(other) = sky.bodies.planets.get(i).filter(|other| other.lit) else {
            continue;
        };
        let from = transform.rotation.inverse() * star;
        if lit
            .0
            .is_some_and(|before| before.angle_between(from) < 0.002)
        {
            continue;
        }
        lit.0 = Some(from);
        let Some(mut mesh) = meshes.get_mut(&mesh.0) else {
            continue;
        };
        let Some(positions) = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(|positions| positions.as_float3())
            .map(<[_]>::to_vec)
        else {
            continue;
        };
        let colors = planet_light(&positions, other.orbit.body.size / 2.0, from);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    }
}

/// Every star as a small square facing the middle, [`STARS_DISTANCE`]
/// out, scattered over the whole sphere the same way every time, each
/// its own size (from half `size` to `size`) and brightness (in its
/// vertex colours, which the material's colour multiplies), cut into
/// patches by direction ([`PATCHES_ACROSS`]); none empty.
fn star_patches(stars: &Stars) -> Vec<Mesh> {
    #[derive(Default)]
    struct Patch {
        positions: Vec<[f32; 3]>,
        normals: Vec<[f32; 3]>,
        colors: Vec<[f32; 4]>,
        indices: Vec<u32>,
    }
    let mut patches: HashMap<usize, Patch> = HashMap::default();
    let mut dice = Dice(0x5eed_57a2);
    let color = stars.color.to_linear();
    for _ in 0..stars.count {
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
        let patch = patches.entry(patch_of(direction)).or_default();
        let first = patch.positions.len() as u32;
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            patch
                .positions
                .push((middle + (across * a + up * b) * half).to_array());
            patch.normals.push((-direction).to_array());
            patch
                .colors
                .push((color * brightness).with_alpha(1.0).to_f32_array());
        }
        patch
            .indices
            .extend([first, first + 1, first + 2, first, first + 2, first + 3]);
    }
    let mut patches: Vec<_> = patches.into_iter().collect();
    patches.sort_by_key(|(key, _)| *key);
    patches
        .into_iter()
        .map(|(_, patch)| {
            Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::default(),
            )
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, patch.positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, patch.normals)
            .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, patch.colors)
            .with_inserted_indices(Indices::U32(patch.indices))
        })
        .collect()
}

/// Which patch of stars `direction` (a unit vector) is in: the face of
/// a cube it points through, and the cell of that face.
fn patch_of(direction: Vec3) -> usize {
    let axis = direction.abs().max_position();
    let face = axis * 2 + usize::from(direction[axis] < 0.0);
    let cell = |along: f32| {
        let at = (along / direction[axis].abs() + 1.0) / 2.0;
        ((at * PATCHES_ACROSS as f32) as usize).min(PATCHES_ACROSS - 1)
    };
    let (u, v) = (direction[(axis + 1) % 3], direction[(axis + 2) % 3]);
    (face * PATCHES_ACROSS + cell(u)) * PATCHES_ACROSS + cell(v)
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

/// Turns the star and moons to where they are at the time, the stars
/// with the sky, and the horizon down.
fn turn_the_sky(
    content: Res<Content>,
    clock: Res<SkyClock>,
    mut bodies: Query<(&InTheSky, &mut Transform)>,
) {
    let Some(planet) = content.planet() else {
        return;
    };
    let sky = &planet.sky;
    let ticks = clock.ticks_on(sky);
    for (body, mut transform) in &mut bodies {
        let placed = match *body {
            InTheSky::Star => sky.bodies.star.map(|_| towards(sky.star_direction(ticks))),
            InTheSky::Moon(i) => sky
                .bodies
                .moons
                .get(i)
                .map(|moon| towards(sky.moon_direction(moon, ticks))),
            InTheSky::Planet(i) => sky
                .bodies
                .planets
                .get(i)
                .map(|planet| towards(sky.moon_direction(&planet.orbit, ticks))),
            InTheSky::Stars => Some(Transform::from_rotation(
                sky.turning(clock.time_of_day(sky)),
            )),
            InTheSky::Horizon => Some(towards(Vec3::NEG_Y)),
        };
        if let Some(placed) = placed {
            transform.set_if_neq(placed);
        }
    }
}

/// How far out moon `i` is: the first nearest, so the later ones, more
/// often the smaller and further, pass behind it.
fn moon_distance(i: usize) -> f32 {
    STAR_DISTANCE - MOON_STEP * (MAX_MOONS - i) as f32
}

/// How far out the other planet `i` in the sky is: the first nearest.
fn planet_distance(i: usize) -> f32 {
    PLANET_DISTANCE + PLANET_STEP * i as f32
}

/// Turns a disc around +Z ([`sphere_cap`]) to `direction`.
fn towards(direction: Vec3) -> Transform {
    Transform::from_rotation(Quat::from_rotation_arc(Vec3::Z, direction))
}

/// Changes `handle`'s colour to `color` if it isn't already: changing a
/// material prepares it again, so it isn't done every frame.
fn recolor(
    materials: &mut Assets<StandardMaterial>,
    handle: &Handle<StandardMaterial>,
    color: Color,
) {
    if materials
        .get(handle)
        .is_some_and(|material| material.base_color != color)
        && let Some(mut material) = materials.get_mut(handle)
    {
        material.base_color = color;
    }
}

/// Brightens the stars as the sky darkens, by steps of 8-bit colour,
/// and hides them by day and behind the rain's clouds.
fn shine_the_stars(
    content: Res<Content>,
    clock: Res<SkyClock>,
    clouds: Option<Res<Clouds>>,
    mut stars: Query<(&InTheSky, &mut Visibility, &Children)>,
    patches: Query<&MeshMaterial3d<StandardMaterial>, With<StarPatch>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let Some(planet) = content.planet() else {
        return;
    };
    let sky = &planet.sky;
    let clear = 1.0 - clouds.map_or(0.0, |clouds| clouds.rain);
    let shine = (sky.starlight(clock.time_of_day(sky)) * clear * 255.0).round() / 255.0;
    for (body, mut visibility, children) in &mut stars {
        if *body != InTheSky::Stars {
            continue;
        }
        visibility.set_if_neq(if shine > 0.0 {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        // The patches share one material.
        let Some(material) = children.iter().find_map(|child| patches.get(child).ok()) else {
            continue;
        };
        if let Some(materials) = materials.as_deref_mut() {
            recolor(
                materials,
                &material.0,
                Color::linear_rgb(shine, shine, shine),
            );
        }
    }
}

/// Fades the star and moons behind the rain's clouds, by steps of 8-bit
/// alpha: blended while they're fading, opaque again once it's clear.
fn cloud_the_discs(
    content: Res<Content>,
    clouds: Option<Res<Clouds>>,
    discs: Query<(&InTheSky, &MeshMaterial3d<StandardMaterial>)>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let (Some(planet), Some(materials)) = (content.planet(), materials.as_deref_mut()) else {
        return;
    };
    let rain = clouds.map_or(0.0, |clouds| clouds.rain);
    let alpha = ((1.0 - rain) * 255.0).round() / 255.0;
    for (body, material) in &discs {
        let bodies = &planet.sky.bodies;
        let (color, lit) = match *body {
            InTheSky::Star => (bodies.star.map(|star| star.color), false),
            InTheSky::Moon(i) => (bodies.moons.get(i).map(|moon| moon.body.color), false),
            InTheSky::Planet(i) => match bodies.planets.get(i) {
                Some(other) => (Some(other.orbit.body.color), other.lit),
                None => (None, false),
            },
            InTheSky::Stars | InTheSky::Horizon => (None, false),
        };
        let Some(color) = color else {
            continue;
        };
        // Opaque in a clear sky, so it hides the stars behind it; blended
        // only while it's fading. A lit planet is always blended, by how
        // lit each point is.
        let alpha_mode = if alpha < 1.0 || lit {
            AlphaMode::Blend
        } else {
            AlphaMode::Opaque
        };
        let color = color.with_alpha(alpha);
        if materials
            .get(&material.0)
            .is_some_and(|m| m.base_color != color || m.alpha_mode != alpha_mode)
            && let Some(mut material) = materials.get_mut(&material.0)
        {
            material.base_color = color;
            material.alpha_mode = alpha_mode;
        }
    }
}

/// Keeps the horizon the sky's colour, so it can't be told from it.
fn color_the_horizon(
    clear: Res<ClearColor>,
    horizons: Query<(&InTheSky, &MeshMaterial3d<StandardMaterial>)>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let Some(materials) = materials.as_deref_mut() else {
        return;
    };
    for (body, material) in &horizons {
        if *body == InTheSky::Horizon {
            recolor(materials, &material.0, clear.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Underground, where the fog darkens, the sky's bodies are hidden,
    /// and shown again out of it.
    #[test]
    fn the_sky_hides_underground() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_systems(Update, hide_underground);
        let dome = app.world_mut().spawn(SkyDome).id();
        let visibility = |app: &App| *app.world().get::<Visibility>(dome).unwrap();
        app.update();
        assert_eq!(visibility(&app), Visibility::Inherited);
        app.insert_resource(crate::fog::ChunkFog {
            under: 1.0,
            ..default()
        });
        app.update();
        assert_eq!(visibility(&app), Visibility::Hidden);
        app.world_mut().resource_mut::<crate::fog::ChunkFog>().under = 0.0;
        app.update();
        assert_eq!(visibility(&app), Visibility::Inherited);
    }
    use std::time::Duration;

    use bevy::{mesh::VertexAttributeValues, state::app::StatesPlugin, time::TimeUpdateStrategy};
    use defaria_core::{
        content::{Moon, SkyBody, SkyPlanet, fixture},
        net::ServerMessage,
        network::TICKS_PER_SECOND,
    };

    use crate::{net::FromServer, session::GameState, sky::SkyPlugin};

    /// The fixture's planet, with a day of 100 seconds, a star, two moons
    /// and stars, and no tilt.
    fn content() -> Content {
        let mut content = fixture().clone();
        let sky = &mut content.planets.first_mut().unwrap().sky;
        sky.day = Some(100 * u64::from(TICKS_PER_SECOND));
        let disc = |size: f32| SkyBody {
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
            stars: Some(stars(10)),
            tilt: 0.0,
            planets: vec![SkyPlanet {
                planet: "fixture:masses".into(),
                orbit: Moon {
                    body: disc(6.0),
                    period: 1.0,
                    phase: 0.5,
                },
                lit: true,
            }],
        };
        content
    }

    fn stars(count: u32) -> Stars {
        Stars {
            count,
            color: Color::WHITE,
            size: 0.5_f32.to_radians(),
        }
    }

    /// The sky's plugins, with meshes and materials as assets. No time
    /// passes on its own: the sky moves only as [`tell_the_time`] says, not
    /// by how long the frames between take on a busy machine.
    fn app(content: Content) -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            StatesPlugin,
            TransformPlugin,
            AssetPlugin::default(),
        ))
        .init_asset::<Mesh>()
        .init_asset::<StandardMaterial>()
        .init_resource::<ClearColor>()
        .init_state::<GameState>()
        .insert_resource(content)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO))
        .add_message::<FromServer>()
        .add_plugins((SkyPlugin, SkyBodiesPlugin));
        app
    }

    fn tell_the_time(app: &mut App, ticks: u64) {
        app.world_mut()
            .write_message(FromServer(ServerMessage::Time(ticks)));
        app.update();
    }

    /// Where `body` is from the dome, whether it's shown, and its
    /// material's colour, if it has one.
    fn body(app: &mut App, body: InTheSky) -> (Transform, Visibility, Option<Color>) {
        let mut query = app.world_mut().query::<(
            &InTheSky,
            &Transform,
            &Visibility,
            Option<&MeshMaterial3d<StandardMaterial>>,
        )>();
        let (transform, visibility, material) = query
            .iter(app.world())
            .find(|(kind, ..)| **kind == body)
            .map(|(_, transform, visibility, material)| {
                (*transform, *visibility, material.map(|m| m.0.clone()))
            })
            .unwrap_or_else(|| panic!("no {body:?}"));
        let materials = app.world().resource::<Assets<StandardMaterial>>();
        let color = material.map(|handle| materials.get(&handle).unwrap().base_color);
        (transform, visibility, color)
    }

    /// The stars' shared material's colour.
    fn starlight(app: &mut App) -> Color {
        let mut patches = app
            .world_mut()
            .query_filtered::<&MeshMaterial3d<StandardMaterial>, With<StarPatch>>();
        let handle = patches.iter(app.world()).next().unwrap().0.clone();
        app.world()
            .resource::<Assets<StandardMaterial>>()
            .get(&handle)
            .unwrap()
            .base_color
    }

    fn direction(transform: &Transform) -> Vec3 {
        transform.rotation * Vec3::Z
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < 1e-3
    }

    /// The horizon, the star, the moons and the stars are built from the
    /// planet's sky, one each, on one dome.
    #[test]
    fn the_sky_is_built_from_the_planet() {
        let mut app = app(content());
        app.update();
        let mut kinds: Vec<InTheSky> = app
            .world_mut()
            .query::<&InTheSky>()
            .iter(app.world())
            .copied()
            .collect();
        kinds.sort_by_key(|kind| format!("{kind:?}"));
        assert_eq!(
            kinds,
            [
                InTheSky::Horizon,
                InTheSky::Moon(0),
                InTheSky::Moon(1),
                InTheSky::Planet(0),
                InTheSky::Star,
                InTheSky::Stars
            ]
        );
        let domes = app
            .world_mut()
            .query::<&SkyDome>()
            .iter(app.world())
            .count();
        assert_eq!(domes, 1);

        // A sky without them takes them down, but for the horizon.
        let mut bare = content();
        bare.planets.first_mut().unwrap().sky.bodies = SkyBodies::default();
        app.insert_resource(bare);
        app.update();
        app.update();
        let left: Vec<InTheSky> = app
            .world_mut()
            .query::<&InTheSky>()
            .iter(app.world())
            .copied()
            .collect();
        assert_eq!(left, [InTheSky::Horizon]);
        let patches = app
            .world_mut()
            .query::<&StarPatch>()
            .iter(app.world())
            .count();
        assert_eq!(patches, 0);
    }

    /// The star goes round with the time of day the server says: up in
    /// the east at sunrise, overhead at noon, in the west at sunset, as
    /// wide as its size; the moons at their own pace, nearer.
    #[test]
    fn the_star_and_moons_follow_the_time() {
        let mut app = app(content());
        app.update();
        // Day 3's sunrise, noon and sunset: 2000 ticks a day.
        tell_the_time(&mut app, 2 * 2000 + 500);
        let (star, ..) = body(&mut app, InTheSky::Star);
        assert!(close(direction(&star), Vec3::X), "{star:?}");
        tell_the_time(&mut app, 2 * 2000 + 1000);
        let (star, ..) = body(&mut app, InTheSky::Star);
        assert!(close(direction(&star), Vec3::Y), "{star:?}");
        tell_the_time(&mut app, 2 * 2000 + 1500);
        let (star, ..) = body(&mut app, InTheSky::Star);
        assert!(close(direction(&star), -Vec3::X), "{star:?}");

        // The first moon goes round once a day from midnight's place,
        // so it's where the star is at the same time: setting. The
        // second goes at its own pace.
        let (moon, ..) = body(&mut app, InTheSky::Moon(0));
        assert!(close(direction(&moon), -Vec3::X), "{moon:?}");
        let (second, ..) = body(&mut app, InTheSky::Moon(1));
        let sky = &app.world().resource::<Content>().planet().unwrap().sky;
        let expected = sky.moon_direction(&sky.bodies.moons[1], 5500.0);
        assert!(close(direction(&second), expected), "{second:?}");
        // The other planet goes round opposite the star: rising in the
        // east as it sets, and full, lit all over from behind the viewer.
        let (planet, ..) = body(&mut app, InTheSky::Planet(0));
        assert!(close(direction(&planet), Vec3::X), "{planet:?}");
        app.update();
        let lit = lit_share(&mut app);
        assert!(lit > 0.99, "full: {lit}");
        // One that keeps its own pace, half a day a trip: lit otherwise a
        // quarter of a day on, and coloured only when it's moved.
        let mut paced = content();
        let planets = &mut paced.planets.first_mut().unwrap().sky.bodies.planets;
        planets[0].orbit.period = 0.5;
        app.insert_resource(paced);
        app.update();
        tell_the_time(&mut app, 4 * 2000);
        app.update();
        let before = lit_share(&mut app);
        tell_the_time(&mut app, 4 * 2000 + 500);
        app.update();
        let after = lit_share(&mut app);
        assert!((before - after).abs() > 0.3, "{before} then {after}");
        set_lit_share(&mut app, 0.5);
        app.update();
        assert_eq!(lit_share(&mut app), 0.5, "not coloured again unmoved");
        // A planet beside the star is new: dark all over.
        let mut new = content();
        let planets = &mut new.planets.first_mut().unwrap().sky.bodies.planets;
        planets[0].orbit.phase = 0.0;
        app.insert_resource(new);
        app.update();
        tell_the_time(&mut app, 3 * 2000 + 1000);
        app.update();
        let lit = lit_share(&mut app);
        assert!(lit < 0.01, "new: {lit}");
    }

    /// How much of the other planet's disc is lit: its vertices' mean
    /// alpha.
    fn lit_share(app: &mut App) -> f32 {
        let mut planets = app.world_mut().query::<(&InTheSky, &Mesh3d)>();
        let handle = planets
            .iter(app.world())
            .find(|(kind, _)| **kind == InTheSky::Planet(0))
            .map(|(_, mesh)| mesh.0.clone())
            .unwrap();
        let mesh = app.world().resource::<Assets<Mesh>>().get(&handle).unwrap();
        let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
        else {
            panic!("no colours");
        };
        colors.iter().map(|color| color[3]).sum::<f32>() / colors.len() as f32
    }

    /// Sets every vertex of the other planet's disc to alpha `alpha`.
    fn set_lit_share(app: &mut App, alpha: f32) {
        let mut planets = app.world_mut().query::<(&InTheSky, &Mesh3d)>();
        let handle = planets
            .iter(app.world())
            .find(|(kind, _)| **kind == InTheSky::Planet(0))
            .map(|(_, mesh)| mesh.0.clone())
            .unwrap();
        let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
        let mut mesh = meshes.get_mut(&handle).unwrap();
        let count = mesh.count_vertices();
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0, 1.0, 1.0, alpha]; count]);
    }

    /// A planet's disc is lit as a ball facing the viewer would be: all
    /// of it with the star behind the viewer, none with the star behind
    /// it, and the half towards the star with the star to one side.
    #[test]
    fn a_planet_is_lit_from_the_star() {
        let angle = 5_f32.to_radians();
        let disc = planet_disc(PLANET_DISTANCE, angle);
        let Some(VertexAttributeValues::Float32x3(positions)) =
            disc.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("no positions");
        };
        let share = |star: Vec3| {
            let colors = planet_light(positions, angle, star);
            colors.iter().map(|color| color[3]).sum::<f32>() / colors.len() as f32
        };
        assert!(share(-Vec3::Z) > 0.99, "full");
        assert!(share(Vec3::Z) < 0.01, "new");
        let colors = planet_light(positions, angle, Vec3::X);
        for (position, color) in positions.iter().zip(&colors) {
            let x = position[0] / (PLANET_DISTANCE * angle.sin());
            if x > 0.3 {
                assert!(color[3] > 0.9, "{position:?} lit");
            } else if x < -0.3 {
                assert_eq!(color[3], 0.0, "{position:?} dark");
            }
        }
    }

    /// The stars turn with the sky, shine at night and hide by day.
    #[test]
    fn the_stars_come_out_at_night() {
        let mut app = app(content());
        app.update();
        // The fixture's noon.
        tell_the_time(&mut app, 1000);
        let (_, visibility, _) = body(&mut app, InTheSky::Stars);
        assert_eq!(visibility, Visibility::Hidden);
        assert_eq!(starlight(&mut app), Color::linear_rgb(0.0, 0.0, 0.0));
        tell_the_time(&mut app, 2000);
        let (stars, visibility, _) = body(&mut app, InTheSky::Stars);
        assert_eq!(visibility, Visibility::Inherited);
        assert_eq!(starlight(&mut app), Color::linear_rgb(1.0, 1.0, 1.0));
        // At midnight the sky has turned three quarters round from
        // sunrise: what rose in the east is underfoot.
        assert!(close(stars.rotation * Vec3::X, -Vec3::Y), "{stars:?}");
    }

    /// The horizon is the sky's colour as it changes.
    #[test]
    fn the_horizon_is_the_skys_colour() {
        let mut app = app(content());
        app.update();
        tell_the_time(&mut app, 1000);
        let clear = app.world().resource::<ClearColor>().0;
        assert_eq!(body(&mut app, InTheSky::Horizon).2, Some(clear));
        tell_the_time(&mut app, 2000);
        let night = app.world().resource::<ClearColor>().0;
        assert_ne!(night, clear);
        assert_eq!(body(&mut app, InTheSky::Horizon).2, Some(night));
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

    /// Every star is a square, four corners and two triangles, the same
    /// way every time; the patches hold them all, each its own part of
    /// the sky, with its middle far out that way.
    #[test]
    fn the_stars_are_squares_in_patches() {
        let patches = star_patches(&stars(1000));
        assert!(patches.len() > 6, "{}", patches.len());
        let mut corners = 0;
        for patch in &patches {
            let Some(VertexAttributeValues::Float32x3(positions)) =
                patch.attribute(Mesh::ATTRIBUTE_POSITION)
            else {
                panic!("no positions");
            };
            assert_eq!(
                patch.attribute(Mesh::ATTRIBUTE_NORMAL).unwrap().len(),
                positions.len()
            );
            assert_eq!(
                patch.attribute(Mesh::ATTRIBUTE_COLOR).unwrap().len(),
                positions.len()
            );
            assert_eq!(patch.indices().unwrap().len() * 4, positions.len() * 6);
            corners += positions.len();
            let middle = positions
                .iter()
                .fold(Vec3::ZERO, |sum, p| sum + Vec3::from(*p))
                / positions.len() as f32;
            assert!(middle.length() > STARS_DISTANCE * 0.5, "{middle}");
            // The stars of a patch all lie within its part of the sky.
            for corner in positions {
                let angle = Vec3::from(*corner).angle_between(middle).to_degrees();
                assert!(angle < 50.0, "{angle}");
            }
        }
        assert_eq!(corners, 4000);
        let again = star_patches(&stars(1000));
        assert_eq!(
            patches[0]
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
                .as_float3(),
            again[0]
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
                .as_float3()
        );
    }

    #[test]
    fn patches_split_the_sky_by_cube_face_and_cell() {
        assert_ne!(patch_of(Vec3::X), patch_of(-Vec3::X));
        assert_ne!(patch_of(Vec3::Y), patch_of(Vec3::Z));
        let tilted = Vec3::new(1.0, 0.9, 0.0).normalize();
        assert_ne!(patch_of(Vec3::X), patch_of(tilted));
        assert!(patch_of(-Vec3::ONE.normalize()) < 6 * PATCHES_ACROSS * PATCHES_ACROSS);
    }

    /// From the nearest: the horizon, the moons in order, the star, the
    /// other planets in order and the stars.
    #[test]
    fn the_sky_is_layered() {
        let mut out = vec![HORIZON_DISTANCE];
        out.extend((0..MAX_MOONS).map(moon_distance));
        out.push(STAR_DISTANCE);
        out.extend((0..MAX_SKY_PLANETS).map(planet_distance));
        out.push(STARS_DISTANCE);
        assert!(out.windows(2).all(|pair| pair[0] < pair[1]), "{out:?}");
    }

    /// A disc is a cap of a sphere: every corner as far out, its rim
    /// `angle` from its middle, and its faces close to the sphere
    /// (nearer by much less than a moon is from the next), facing in.
    #[test]
    fn discs_are_caps_of_a_sphere() {
        let angle = 30_f32.to_radians();
        let cap = sphere_cap(STAR_DISTANCE, angle);
        let Some(VertexAttributeValues::Float32x3(positions)) =
            cap.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("no positions");
        };
        let corners: Vec<Vec3> = positions.iter().map(|p| Vec3::from(*p)).collect();
        for corner in &corners {
            assert!((corner.length() - STAR_DISTANCE).abs() < 0.5);
            assert!(corner.angle_between(Vec3::Z) <= angle + 1e-4);
        }
        let rim = corners.last().unwrap().angle_between(Vec3::Z);
        assert!((rim - angle).abs() < 1e-4, "{rim}");
        let Some(Indices::U32(indices)) = cap.indices() else {
            panic!("no indices");
        };
        for triangle in indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| corners[triangle[i] as usize]);
            let middle = (a + b + c) / 3.0;
            assert!(STAR_DISTANCE - middle.length() < MOON_STEP / 4.0);
            // Wound to face the middle of the sphere.
            assert!((b - a).cross(c - a).dot(-middle) > 0.0);
        }
    }
}
