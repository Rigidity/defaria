//! Particles: small squares that fly, fall and fade, for effects that
//! change nothing but how the world looks.
//!
//! Anything spawns them by writing a [`Burst`]: how many, where, in what
//! colours, how fast and for how long. They face the camera, fall by
//! their own gravity, stop on solid blocks, shrink away at the end of
//! their life and are lit, as blocks are, by the light where they start.
//! There are never more than [`MAX_PARTICLES`]; past that, the oldest go.
//!
//! This module also turns what the server shows (`defaria_core::effect`)
//! into bursts: a mod's particle effect (`particles/`, such as a
//! reaction's steam) as its file says, and of blocks: bits of the block, coloured by its
//! texture ([`block_colors`]), or the effect its `particles` name, fly off
//! when one is hit or broken, and a puff of bits when one is placed.
//! [`emitters`] has blocks that give off particles all the time do so.

pub mod emitters;

use std::collections::VecDeque;

use bevy::{platform::collections::HashMap, prelude::*};

use crate::{
    lighting::{
        placed::{Sample, Tints},
        sampled_color,
    },
    net::FromServer,
    session::GameState,
    voxel_material::BlockTiles,
};
use emitters::Emitters;

use defaria_core::{
    content::{BlockState, Content, ParticleEffect},
    effect::{BlockEffect, BlockEffectKind},
    light::{ChunkLight, Light, SkyLight},
    net::ServerMessage,
    player::{Eyes, LocalPlayer},
    world::{Chunk, ChunkCoord, ChunkMap},
};

/// The most particles alive at once.
pub const MAX_PARTICLES: usize = 2000;
/// How much longer than its burst's `life` a particle lives, at most.
const LONGEST_LIFE: f32 = 1.5;
/// How many particle materials are kept for reuse before they're
/// forgotten (each colour in each light is one).
const MAX_MATERIALS: usize = 512;

/// All render-space bursts must be consumed before the next origin shift.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SpawnBursts;

pub struct ParticlePlugin;

impl Plugin for ParticlePlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Particle>()
            .add_message::<Burst>()
            .init_resource::<ParticleLooks>()
            .init_resource::<Alive>()
            .init_resource::<Emitters>()
            .add_systems(OnExit(GameState::Playing), (forget, emitters::forget))
            .add_systems(
                Update,
                (
                    show_block_effects,
                    (emitters::find, emitters::choose, emitters::give_off)
                        .chain()
                        // Check the outlet after a predicted placement can cover it.
                        .after(defaria_core::use_action::UseStep::Place)
                        .run_if(in_state(GameState::Playing)),
                    spawn_bursts
                        .in_set(SpawnBursts)
                        .after(crate::meshing::RemeshChunks),
                    (move_particles, face_the_camera).chain(),
                )
                    .chain(),
            );
    }
}

/// A burst of particles to spawn this frame.
#[derive(Message, Debug, Clone, PartialEq)]
pub struct Burst {
    /// Whether those that start inside an opaque block only come out of it
    /// into the open, rather than on through the blocks beside it: for what
    /// blocks give off, which would rise through floors.
    pub kept_in: bool,
    /// The middle of the box they start in, in this frame’s render space.
    pub at: Vec3,
    /// Half the size of that box, each way.
    pub spread: Vec3,
    /// If more than 0, they start on the edge of a square this far each
    /// way from the middle, around it (a puff around a block's foot),
    /// rather than anywhere in the box, and fly outward from it.
    pub ring: f32,
    pub count: usize,
    /// Each particle takes one of these at random (sRGB). None: white.
    pub colors: Vec<Color>,
    /// Ignore ambient lighting.
    pub unlit: bool,
    /// Seconds for a full sideways swing, if any.
    pub flutter: Option<f32>,
    /// How fast they fly out from the middle, at most, in blocks a second.
    pub speed: f32,
    /// How fast they rise to start with, on top of that.
    pub lift: f32,
    /// How fast they fall faster, in blocks a second each second.
    pub gravity: f32,
    /// How long they last, in seconds: each between this and half again.
    pub life: f32,
    /// How wide they are, in blocks.
    pub size: f32,
}

/// One particle.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(Component)]
pub struct Particle {
    pub velocity: Vec3,
    /// Seconds per swing. Horizontal velocity is its peak speed.
    pub flutter: Option<f32>,
    pub gravity: f32,
    /// Seconds it's lasted, and will.
    pub age: f32,
    pub life: f32,
    pub size: f32,
    /// See [`Burst::kept_in`].
    pub kept_in: bool,
}

/// The square every particle is drawn on, and a material per colour
/// (rounded, so they're shared), made when first needed and forgotten
/// with the world.
#[derive(Resource, Debug, Default)]
struct ParticleLooks {
    mesh: Option<Handle<Mesh>>,
    materials: HashMap<[u8; 3], Handle<StandardMaterial>>,
}

/// The particles alive, oldest first, so the oldest go past the most.
#[derive(Resource, Debug, Default)]
struct Alive(VecDeque<Entity>);

fn forget(mut looks: ResMut<ParticleLooks>, mut alive: ResMut<Alive>) {
    *looks = ParticleLooks::default();
    alive.0.clear();
}

/// The randomness particles are scattered by: quick, and the same every
/// run.
#[derive(Debug, Clone)]
pub struct Dice(u64);

impl Default for Dice {
    fn default() -> Self {
        Self(0x005e_ed0f_9a27)
    }
}

impl Dice {
    /// A number from 0 to 1.
    fn unit(&mut self) -> f32 {
        (defaria_core::perlin::splitmix64(&mut self.0) >> 40) as f32 / (1u64 << 24) as f32
    }

    /// A number between `low` and `high`.
    pub fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.unit()
    }

    /// An index below `len` (more than 0).
    pub fn index(&mut self, len: usize) -> usize {
        (defaria_core::perlin::splitmix64(&mut self.0) % len as u64) as usize
    }
}

/// `count` colours picked at random from the opaque texels of `state`'s
/// faces' textures: what bits of the block look like. Empty before the
/// textures have loaded, or for a block with no faces.
pub fn block_colors(
    content: &Content,
    tiles: &[Vec<u8>],
    state: BlockState,
    count: usize,
    rng: &mut Dice,
) -> Vec<Color> {
    let texels: Vec<[u8; 3]> = content
        .state(state)
        .faces
        .iter()
        .filter_map(|face| tiles.get(face.layer as usize))
        .flat_map(|tile| tile.as_chunks::<4>().0)
        .filter(|texel| texel[3] > 127)
        .map(|texel| [texel[0], texel[1], texel[2]])
        .collect();
    if texels.is_empty() {
        return Vec::new();
    }
    (0..count)
        .map(|_| {
            let [r, g, b] = texels[rng.index(texels.len())];
            Color::srgb_u8(r, g, b)
        })
        .collect()
}

/// Chips fly off a block hit and bits off one broken, a block placed
/// puffs, and a mod's particle effect shows as it says.
fn show_block_effects(
    origin: crate::origin::Origin,
    mut messages: MessageReader<FromServer>,
    content: Res<Content>,
    tiles: Res<BlockTiles>,
    players: Query<Eyes, With<LocalPlayer>>,
    mut bursts: MessageWriter<Burst>,
    mut rng: Local<Dice>,
) {
    let rng = &mut *rng;
    let eye = (players.iter().next()).map_or(Vec3::ZERO, |eyes| {
        origin.local(eyes.transform().translation)
    });
    for FromServer(message) in messages.read() {
        match message {
            ServerMessage::BlockEffect(effect) => {
                if let Some(burst) =
                    block_burst(&content, &tiles.0, effect, eye, origin.offset(), rng)
                {
                    bursts.write(burst);
                }
            }
            ServerMessage::Particles(shown) => {
                if let Some(effect) = content.particles.get(shown.effect as usize) {
                    bursts.write(effect_burst(effect, origin.local(shown.at)));
                }
            }
            _ => {}
        }
    }
}

/// The burst a mod's particle effect makes at `at`.
pub fn effect_burst(effect: &ParticleEffect, at: Vec3) -> Burst {
    Burst {
        kept_in: false,
        at,
        spread: Vec3::splat(effect.spread),
        ring: 0.0,
        count: effect.count,
        colors: effect.colors.clone(),
        unlit: effect.unlit,
        flutter: effect.flutter,
        speed: effect.speed,
        lift: effect.lift,
        gravity: effect.gravity,
        life: effect.life,
        size: effect.size,
    }
}

/// As [`effect_burst`], of an effect that comes off a block of `state`: in
/// its texture's colours, if the effect has none of its own.
fn block_effect_burst(
    content: &Content,
    tiles: &[Vec<u8>],
    effect: &ParticleEffect,
    state: BlockState,
    at: Vec3,
    rng: &mut Dice,
) -> Burst {
    let mut burst = effect_burst(effect, at);
    if burst.colors.is_empty() {
        let levels = content.state(state).light;
        if effect.unlit && levels != [0; 3] {
            let tint = crate::lighting::tint(Vec3::from_array(levels.map(f32::from)));
            burst.colors.push(Color::linear_rgb(tint.x, tint.y, tint.z));
        } else {
            burst.colors = block_colors(content, tiles, state, 8, rng);
        }
    }
    burst
}

/// The burst a block effect makes, if it makes one, seen from `eye`: a hit
/// that does nothing makes none, nor does a block with nothing to see. One broken, or hit, is as the block's
/// `particles` say, or bits of it.
fn block_burst(
    content: &Content,
    tiles: &[Vec<u8>],
    effect: &BlockEffect,
    eye: Vec3,
    offset: IVec3,
    rng: &mut Dice,
) -> Option<Burst> {
    let middle = (effect.pos - offset).as_vec3() + Vec3::splat(0.5);
    let own = content.state(effect.state).particles;
    let own = match effect.kind {
        BlockEffectKind::Hit => own.hit,
        BlockEffectKind::Broken => own.broken,
        _ => None,
    };
    let own = own.and_then(|own| content.particles.get(own as usize));
    // The face of the block toward the eye, and across it.
    let toward = eye - middle;
    let axis = toward.abs().max_position();
    let mut face = Vec3::ZERO;
    face[axis] = toward[axis].signum();
    if let Some(own) = own {
        let mut burst = block_effect_burst(content, tiles, own, effect.state, middle, rng);
        if effect.kind == BlockEffectKind::Hit {
            burst.at += face * 0.56;
            burst.spread[axis] = 0.0;
        }
        return Some(burst);
    }
    // Nothing of it to fly off: an item put down, which isn't its block's.
    if content.state(effect.state).faces.is_empty() {
        return None;
    }
    let mut colors = || block_colors(content, tiles, effect.state, 8, rng);
    Some(match effect.kind {
        BlockEffectKind::Blocked => return None,
        BlockEffectKind::Hit => {
            // Chips, just off the face of the block toward the eye, across
            // it.
            let mut spread = Vec3::splat(0.4);
            spread[axis] = 0.0;
            Burst {
                kept_in: false,
                at: middle + face * 0.56,
                spread,
                ring: 0.0,
                count: 6,
                colors: colors(),
                unlit: false,
                flutter: None,
                speed: 1.8,
                lift: 1.2,
                gravity: 18.0,
                life: 0.4,
                size: 0.1,
            }
        }
        BlockEffectKind::Broken => Burst {
            kept_in: false,
            at: middle,
            spread: Vec3::splat(0.35),
            ring: 0.0,
            count: 24,
            colors: colors(),
            unlit: false,
            flutter: None,
            speed: 2.5,
            lift: 2.0,
            gravity: 18.0,
            life: 0.6,
            size: 0.14,
        },
        BlockEffectKind::Placed => Burst {
            kept_in: false,
            // Around its foot, outward.
            at: middle - Vec3::Y * 0.4,
            spread: Vec3::Y * 0.08,
            ring: 0.6,
            count: 16,
            colors: colors(),
            unlit: false,
            flutter: None,
            speed: 1.2,
            lift: 0.3,
            gravity: 0.5,
            life: 0.35,
            size: 0.1,
        },
    })
}

/// Spawns this frame's bursts, each particle lit by the light where it
/// starts, and
/// lets the oldest particles go past [`MAX_PARTICLES`].
fn spawn_bursts(
    origin: crate::origin::Origin,
    mut commands: Commands,
    mut bursts: MessageReader<Burst>,
    mut looks: ResMut<ParticleLooks>,
    mut alive: ResMut<Alive>,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
    sky: Option<Res<SkyLight>>,
    content: Res<Content>,
    map: Res<ChunkMap>,
    lights: Query<&ChunkLight>,
    tints: Option<Res<Tints>>,
    blocks: Query<&Chunk>,
    particles: Query<(), With<Particle>>,
    mut rng: Local<Dice>,
) {
    // Those that have gone don't count toward the most.
    if !bursts.is_empty() {
        alive.0.retain(|&particle| particles.contains(particle));
    }
    let rng = &mut *rng;
    let (mut meshes, mut materials) = (meshes, materials);
    let sky = sky.map_or(Color::WHITE, |sky| sky.0).to_linear();
    if looks.materials.len() > MAX_MATERIALS {
        // Those still in use keep their own handles.
        looks.materials.clear();
    }
    let light_at = |voxel: IVec3| {
        let (coord, local) = ChunkCoord::split(voxel);
        let chunk = map.get(coord)?;
        let light = lights.get(chunk).ok()?.at(local);
        let opaque = blocks
            .get(chunk)
            .is_ok_and(|blocks| content.state(blocks.at(local)).is_opaque());
        Some((
            Sample::at(light, tints.as_ref().and_then(|t| t.get(coord)), local),
            opaque,
        ))
    };
    for burst in bursts.read() {
        for _ in 0..burst.count {
            let mut offset = Vec3::new(
                rng.between(-1.0, 1.0),
                rng.between(-1.0, 1.0),
                rng.between(-1.0, 1.0),
            ) * burst.spread;
            let mut out = Vec3::new(
                rng.between(-1.0, 1.0),
                rng.between(-0.5, 1.0),
                rng.between(-1.0, 1.0),
            )
            .normalize_or_zero();
            if burst.ring > 0.0 {
                // A side, and a place along it.
                let along = rng.between(-burst.ring, burst.ring);
                let side = [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z][rng.index(4)];
                let across = Vec3::new(side.z, 0.0, side.x);
                offset = side * burst.ring + across * along + Vec3::Y * offset.y;
                out = (side + Vec3::Y * 0.3).normalize();
            }
            if burst.flutter.is_some() {
                out.y = 0.0;
                out = out.normalize_or_zero();
            }
            let velocity = out * burst.speed * rng.between(0.3, 1.0) + Vec3::Y * burst.lift;
            let color = if burst.colors.is_empty() {
                Color::WHITE
            } else {
                burst.colors[rng.index(burst.colors.len())]
            };
            let particle = Particle {
                velocity,
                flutter: burst.flutter,
                gravity: burst.gravity,
                age: 0.0,
                life: burst.life * rng.between(1.0, LONGEST_LIFE),
                size: burst.size,
                kept_in: burst.kept_in,
            };
            let start = burst.at + offset;
            let lit = if burst.unlit {
                LinearRgba::WHITE
            } else {
                sampled_color(sky, light_near(origin.voxel(start), light_at)).to_linear()
            };
            let mut entity = commands.spawn((
                Name::new("Particle"),
                particle,
                Transform::from_translation(start).with_scale(Vec3::splat(burst.size)),
                Visibility::default(),
                DespawnOnExit(GameState::Playing),
            ));
            if let (Some(meshes), Some(materials)) = (&mut meshes, &mut materials) {
                let (mesh, material) = looks.of(color, lit, meshes, materials);
                entity.insert((Mesh3d(mesh), MeshMaterial3d(material)));
            }
            alive.0.push_back(entity.id());
        }
    }
    while alive.0.len() > MAX_PARTICLES {
        if let Some(oldest) = alive.0.pop_front() {
            commands.entity(oldest).try_despawn();
        }
    }
}

/// The light a particle starting in `voxel` is lit by: the voxel's, or
/// in an opaque block (which holds none: the block just placed, a face
/// it's on) the brightest of the voxels beside it, channel by channel.
/// Full sky light where nothing's loaded.
fn light_near(voxel: IVec3, light_at: impl Fn(IVec3) -> Option<(Sample, bool)>) -> Sample {
    let Some((light, opaque)) = light_at(voxel) else {
        return Light::new(15, [0; 3]).into();
    };
    if !opaque {
        return light;
    }
    let mut brightest = Sample::from(Light::DARK);
    for side in [
        IVec3::X,
        IVec3::NEG_X,
        IVec3::Y,
        IVec3::NEG_Y,
        IVec3::Z,
        IVec3::NEG_Z,
    ] {
        if let Some((near, false)) = light_at(voxel + side) {
            brightest = brightest.max(near);
        }
    }
    brightest
}

impl ParticleLooks {
    /// The square, and a material of `color` lit by `light`.
    fn of(
        &mut self,
        color: Color,
        light: LinearRgba,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
    ) -> (Handle<Mesh>, Handle<StandardMaterial>) {
        let mesh = self
            .mesh
            .get_or_insert_with(|| meshes.add(Rectangle::new(1.0, 1.0)))
            .clone();
        let color = color.to_linear();
        let lit = LinearRgba::rgb(
            color.red * light.red,
            color.green * light.green,
            color.blue * light.blue,
        );
        let key = Color::from(lit).to_srgba().to_u8_array_no_alpha();
        let material = self
            .materials
            .entry(key)
            .or_insert_with(|| {
                materials.add(StandardMaterial {
                    base_color: Color::srgb_u8(key[0], key[1], key[2]),
                    unlit: true,
                    fog_enabled: false,
                    double_sided: true,
                    cull_mode: None,
                    ..default()
                })
            })
            .clone();
        (mesh, material)
    }
}

/// Particles fly and fall, stop against solid blocks they meet, shrink
/// away at the end and go.
fn move_particles(
    origin: crate::origin::Origin,
    time: Res<Time>,
    mut commands: Commands,
    content: Res<Content>,
    map: Res<ChunkMap>,
    chunks: Query<&Chunk>,
    mut particles: Query<(Entity, &mut Particle, &mut Transform)>,
) {
    let dt = time.delta_secs();
    let solid = |at: Vec3| {
        let (coord, local) = ChunkCoord::split(origin.voxel(at));
        map.get(coord)
            .and_then(|chunk| chunks.get(chunk).ok())
            .is_some_and(|chunk| content.state(chunk.at(local)).is_opaque())
    };
    for (entity, mut particle, mut transform) in &mut particles {
        particle.age += dt;
        if particle.age >= particle.life {
            commands.entity(entity).despawn();
            continue;
        }
        particle.velocity.y -= particle.gravity * dt;
        let at = transform.translation;
        let inside = solid(at);
        let mut travel = particle.velocity * dt;
        if let Some(period) = particle.flutter {
            // Integrate the horizontal cosine over this step, so the
            // swing covers the same distance at every frame rate.
            let rate = std::f32::consts::TAU / period;
            let swing = ((particle.age * rate).sin() - ((particle.age - dt) * rate).sin()) / rate;
            travel.x = particle.velocity.x * swing;
            travel.z = particle.velocity.z * swing;
        }
        if inside && particle.kept_in {
            // Not on into the next block: along it instead, to an open side.
            for axis in 0..3 {
                let mut next = at;
                next[axis] += travel[axis];
                if next.floor() != at.floor() && solid(next) {
                    particle.velocity[axis] = 0.0;
                    travel[axis] = 0.0;
                }
            }
        }
        let next = at + travel;
        // Comes to rest against a block it meets, but one that starts in
        // a block (the block just placed) flies out of it.
        if solid(next) && !inside {
            particle.velocity = Vec3::ZERO;
            particle.flutter = None;
        } else {
            transform.translation = next;
        }
        // The last quarter of its life, it shrinks away.
        let left = ((particle.life - particle.age) / (particle.life * 0.25)).min(1.0);
        transform.scale = Vec3::splat(particle.size * left);
    }
}

/// Every particle faces the camera.
fn face_the_camera(
    cameras: Query<&GlobalTransform, With<Camera3d>>,
    mut particles: Query<(&mut Transform, &Particle)>,
) {
    let Some(camera) = cameras.iter().next() else {
        return;
    };
    let rotation = camera.rotation();
    for (mut transform, particle) in &mut particles {
        transform.rotation = rotation;
        if let Some(period) = particle.flutter {
            let phase = std::f32::consts::TAU * particle.age / period;
            transform.rotate_local_z(phase);
            transform.scale.y *= phase.cos().abs();
        }
    }
}

#[cfg(test)]
mod tests;
