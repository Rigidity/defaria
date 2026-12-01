//! Particles: what bursts spawn, how they move and go, and the bits a
//! block effect throws.

use std::time::Duration;

use bevy::{state::app::StatesPlugin, time::TimeUpdateStrategy};

use super::*;
use defaria_core::{
    content::{block, fixture},
    testing::{chunk_app, insert_chunk},
};

/// Particles over a chunk of stone at the origin (y 0 to 15) with air
/// above, frames of 50 ms.
fn app() -> App {
    let mut app = chunk_app(fixture().clone(), Duration::from_millis(50));
    app.add_plugins(StatesPlugin)
        .init_state::<GameState>()
        .add_message::<FromServer>()
        .init_resource::<BlockTiles>()
        .add_plugins(ParticlePlugin);
    insert_chunk(&mut app, IVec3::ZERO, Chunk::filled(block("stone")));
    insert_chunk(&mut app, IVec3::Y, Chunk::default());
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        50,
    )));
    app.update();
    app
}

fn burst(at: Vec3, count: usize) -> Burst {
    Burst {
        at,
        spread: Vec3::ZERO,
        ring: 0.0,
        count,
        colors: vec![],
        speed: 0.0,
        lift: 0.0,
        gravity: 10.0,
        life: 1.0,
        size: 0.1,
    }
}

fn particles(app: &mut App) -> Vec<(Particle, Transform)> {
    let world = app.world_mut();
    world
        .query::<(&Particle, &Transform)>()
        .iter(world)
        .map(|(p, t)| (p.clone(), *t))
        .collect()
}

/// A burst spawns its count; they fall onto the stone and rest on it,
/// shrink at the end of their life, and go.
#[test]
fn particles_fall_rest_and_go() {
    let mut app = app();
    app.world_mut()
        .write_message(burst(Vec3::new(4.5, 17.0, 4.5), 5));
    app.update();
    assert_eq!(particles(&mut app).len(), 5);
    for _ in 0..12 {
        app.update();
    }
    for (_, transform) in particles(&mut app) {
        let y = transform.translation.y;
        assert!((16.0..16.6).contains(&y), "resting on the stone: {y}");
    }
    // Their life is 1 to 1.5 seconds: shrinking by the end, then gone.
    for _ in 0..12 {
        app.update();
    }
    let left = particles(&mut app);
    assert!(left.iter().all(|(p, t)| t.scale.x <= p.size + 1e-6));
    for _ in 0..20 {
        app.update();
    }
    assert!(particles(&mut app).is_empty());
}

/// Never more than [`MAX_PARTICLES`]: the oldest go first.
#[test]
fn the_oldest_go_past_the_most() {
    let mut app = app();
    app.world_mut()
        .write_message(burst(Vec3::new(4.5, 20.0, 4.5), MAX_PARTICLES - 10));
    app.update();
    app.world_mut()
        .write_message(burst(Vec3::new(4.5, 30.0, 4.5), 20));
    app.update();
    let all = particles(&mut app);
    assert_eq!(all.len(), MAX_PARTICLES);
    // All 20 new ones are there.
    let high = all.iter().filter(|(_, t)| t.translation.y > 25.0).count();
    assert_eq!(high, 20);
}

/// The colours of a block's bits come from its texture's opaque texels;
/// with no texture loaded there are none.
#[test]
fn bits_are_coloured_by_the_texture() {
    let content = fixture();
    let stone = block("stone");
    let mut dice = Dice::default();
    assert!(block_colors(content, &[], stone, 4, &mut dice).is_empty());
    let layers = content
        .state(stone)
        .faces
        .iter()
        .map(|f| f.layer)
        .max()
        .unwrap();
    // Every tile one opaque colour and one transparent texel.
    let mut tile = vec![0u8; 16 * 16 * 4];
    for texel in tile.as_chunks_mut::<4>().0 {
        texel.copy_from_slice(&[10, 20, 30, 255]);
    }
    tile[..4].copy_from_slice(&[200, 0, 0, 0]);
    let tiles = vec![tile; layers as usize + 1];
    let colors = block_colors(content, &tiles, stone, 6, &mut dice);
    assert_eq!(colors, vec![Color::srgb_u8(10, 20, 30); 6]);
}

/// A block broken throws more bits, faster and further, than one placed
/// puffs.
#[test]
fn breaking_and_placing_show_bursts() {
    let mut app = app();
    let effect = |kind| {
        FromServer(ServerMessage::BlockEffect(BlockEffect {
            pos: IVec3::new(4, 16, 4),
            state: block("stone"),
            kind,
        }))
    };
    app.world_mut()
        .write_message(effect(BlockEffectKind::Broken));
    app.update();
    let broken = particles(&mut app).len();
    for _ in 0..60 {
        app.update();
    }
    assert!(particles(&mut app).is_empty());
    app.world_mut()
        .write_message(effect(BlockEffectKind::Placed));
    app.update();
    let placed = particles(&mut app).len();
    assert!(broken > placed && placed > 0, "{broken} {placed}");
}

/// A particle starting in an opaque block (the block just placed) is lit
/// by the brightest of the voxels beside it, channel by channel, not by
/// the block's own darkness; in air, by its own voxel's light.
#[test]
fn particles_in_a_block_are_lit_from_beside_it() {
    let stone = IVec3::new(4, 4, 4);
    let light_at = |voxel: IVec3| -> Option<(Light, bool)> {
        Some(match voxel - stone {
            IVec3::ZERO => (Light::DARK, true),
            IVec3::Y => (Light::new(15, [0; 3]), false),
            IVec3::X => (Light::new(3, [9, 0, 0]), false),
            IVec3::NEG_X => (Light::new(15, [0; 3]), true),
            _ => (Light::new(1, [0; 3]), false),
        })
    };
    assert_eq!(light_near(stone, light_at), Light::new(15, [9, 0, 0]));
    assert_eq!(
        light_near(stone + IVec3::X, light_at),
        Light::new(3, [9, 0, 0])
    );
    assert_eq!(
        light_near(stone, |_| None),
        Light::new(15, [0; 3]),
        "unloaded"
    );
}

/// A mod's particle effect from the server bursts as its file says: the
/// fixture's steam, rising.
#[test]
fn a_mods_effect_shows_as_its_file_says() {
    use defaria_core::effect::ParticlesAt;

    let mut app = app();
    let (index, steam) = fixture()
        .particles
        .iter()
        .enumerate()
        .find(|(_, effect)| effect.id == "fixture:steam")
        .unwrap();
    let at = Vec3::new(4.5, 20.5, 4.5);
    app.world_mut()
        .write_message(FromServer(ServerMessage::Particles(ParticlesAt {
            at,
            effect: index as u32,
        })));
    app.update();
    let spawned = particles(&mut app);
    assert_eq!(spawned.len(), steam.count);
    assert!(
        spawned
            .iter()
            .all(|(p, _)| p.gravity == steam.gravity && p.size == steam.size)
    );
    for _ in 0..5 {
        app.update();
    }
    assert!(
        particles(&mut app)
            .iter()
            .all(|(_, t)| t.translation.y > at.y),
        "steam rises"
    );
    // One no mod has: nothing.
    app.world_mut()
        .write_message(FromServer(ServerMessage::Particles(ParticlesAt {
            at,
            effect: 9999,
        })));
    let before = particles(&mut app).len();
    app.update();
    assert!(particles(&mut app).len() <= before, "nothing new");
}
