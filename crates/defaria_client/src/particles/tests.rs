//! Particles: what bursts spawn, how they move and go, and the bits a
//! block effect throws.

use std::time::Duration;

use bevy::{state::app::StatesPlugin, time::TimeUpdateStrategy};

use super::*;
use defaria_core::{
    content::{block, block_with, fixture},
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
        kept_in: false,
        at,
        spread: Vec3::ZERO,
        ring: 0.0,
        count,
        colors: vec![],
        unlit: false,
        flutter: None,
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

/// One that starts inside a block flies out of it through whatever's
/// beside it (a reaction's steam out of deep stone), but one kept in goes
/// only out into the open, along the block if something's in its way.
#[test]
fn particles_inside_a_block_come_out_of_it() {
    let fly = |at: Vec3, kept_in: bool| {
        let mut app = app();
        // Upward and never along, through the stone below y 16.
        app.world_mut().write_message(Burst {
            kept_in,
            lift: 4.0,
            gravity: 0.0,
            life: 2.0,
            ..burst(at, 5)
        });
        for _ in 0..20 {
            app.update();
        }
        let ys = particles(&mut app)
            .into_iter()
            .map(|(_, at)| at.translation.y);
        ys.collect::<Vec<f32>>()
    };
    let deep = Vec3::new(4.5, 13.5, 4.5);
    assert!(fly(deep, false).iter().all(|&y| y > 16.0));
    let kept = fly(deep, true);
    assert!(
        kept.len() == 5 && kept.iter().all(|&y| y < 14.0),
        "{kept:?}"
    );
    let top = Vec3::new(4.5, 15.5, 4.5);
    assert!(fly(top, true).iter().all(|&y| y > 16.0), "open above");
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
    let light_at = |voxel: IVec3| -> Option<(Sample, bool)> {
        let (level, opaque) = match voxel - stone {
            IVec3::ZERO => (Light::DARK, true),
            IVec3::Y => (Light::new(15, [0; 3]), false),
            IVec3::X => (Light::new(3, [9, 0, 0]), false),
            IVec3::NEG_X => (Light::new(15, [0; 3]), true),
            _ => (Light::new(1, [0; 3]), false),
        };
        Some((level.into(), opaque))
    };
    assert_eq!(
        light_near(stone, light_at),
        Light::new(15, [9, 0, 0]).into()
    );
    assert_eq!(
        light_near(stone + IVec3::X, light_at),
        Light::new(3, [9, 0, 0]).into()
    );
    assert_eq!(
        light_near(stone, |_| None),
        Light::new(15, [0; 3]).into(),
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
            at: at.as_dvec3(),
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
            at: at.as_dvec3(),
            effect: 9999,
        })));
    let before = particles(&mut app).len();
    app.update();
    assert!(particles(&mut app).len() <= before, "nothing new");
}

/// A block with `particles` breaks into its own effect rather than bits,
/// in the block's colours where the effect has none, and one hit throws
/// it off the face toward the player.
#[test]
fn blocks_break_into_the_effects_they_name() {
    let content = fixture();
    let shards = content
        .particle_effect("fixture:shards")
        .map(|effect| &content.particles[effect as usize])
        .unwrap();
    let glass = block_with("stained_glass", &[("color", "fixture:white_glass")]);
    // Every tile of one colour.
    let tiles = vec![[10, 20, 30, 255].repeat(16 * 16); content.textures.len()];
    let pos = IVec3::new(4, 16, 4);
    let middle = Vec3::new(4.5, 16.5, 4.5);
    let mut dice = Dice::default();
    let mut burst = |state, kind| {
        let effect = BlockEffect { pos, state, kind };
        block_burst(
            content,
            &tiles,
            &effect,
            middle + Vec3::X * 3.0,
            IVec3::ZERO,
            &mut dice,
        )
    };
    let broken = burst(glass, BlockEffectKind::Broken).unwrap();
    assert_eq!((broken.count, broken.speed), (shards.count, shards.speed));
    assert_eq!(
        (broken.at, broken.spread),
        (middle, Vec3::splat(shards.spread))
    );
    assert_eq!(broken.colors, vec![Color::srgb_u8(10, 20, 30); 8]);
    let hit = burst(glass, BlockEffectKind::Hit).unwrap();
    assert_eq!(hit.count, shards.count);
    assert_eq!(hit.at, middle + Vec3::X * 0.56);
    assert_eq!(hit.spread, Vec3::new(0.0, shards.spread, shards.spread));
    // Placing it still puffs, and a hit that does nothing shows nothing.
    assert!(burst(glass, BlockEffectKind::Placed).unwrap().ring > 0.0);
    assert_eq!(burst(glass, BlockEffectKind::Blocked), None);
    // Of an item put down there's nothing of the block's to fly off.
    let laid = block("laid_item");
    for kind in [BlockEffectKind::Placed, BlockEffectKind::Broken] {
        assert_eq!(burst(laid, kind), None);
    }
    // A mushroom's own colours, and bits of it when it's hit.
    let mushroom = block("mushroom");
    let spores = burst(mushroom, BlockEffectKind::Broken).unwrap();
    assert_ne!(spores.colors, vec![Color::srgb_u8(10, 20, 30); 8]);
    assert_eq!(burst(mushroom, BlockEffectKind::Hit).unwrap().count, 6);
}

/// Particles that have gone don't count toward the most, so those that
/// last aren't pushed out by many that came and went.
#[test]
fn ones_that_have_gone_leave_room() {
    let mut app = app();
    let at = Vec3::new(4.5, 24.5, 4.5);
    let lasting = Burst {
        life: 10.0,
        gravity: 0.0,
        ..burst(at, 10)
    };
    app.world_mut().write_message(lasting);
    app.update();
    for _ in 0..4 {
        app.world_mut().write_message(burst(at, MAX_PARTICLES / 2));
        for _ in 0..40 {
            app.update();
        }
    }
    assert_eq!(particles(&mut app).len(), 10);
}

#[test]
fn a_particle_keeps_falling_on_its_block_through_a_shift() {
    use defaria_core::player::{DrawnFeet, LocalPlayer};
    let mut app = app();
    app.add_plugins(crate::origin::OriginPlugin);
    let start = bevy::math::DVec3::X * -1_000_000.0;
    let player = app
        .world_mut()
        .spawn((LocalPlayer, DrawnFeet(start), Transform::default()))
        .id();
    insert_chunk(&mut app, IVec3::X * -62500, Chunk::filled(block("stone")));
    app.update();
    app.world_mut()
        .write_message(burst(Vec3::new(4.5, 17.0, 4.5), 1));
    app.update();
    app.world_mut().get_mut::<DrawnFeet>(player).unwrap().0.x -= 128.0;
    for _ in 0..12 {
        app.update();
    }
    let at = particles(&mut app)[0].1.translation;
    assert_eq!(at.x, 132.5);
    assert!((16.0..16.6).contains(&at.y), "{at}");
}

#[test]
fn unlit_chips_use_the_source_light_unless_they_have_a_palette() {
    let content = fixture();
    let state = block_with("combustion_generator", &[("lit", "true")]);
    let mut effect =
        content.particles[content.particle_effect("fixture:spores").unwrap() as usize].clone();
    let burst = |effect: &ParticleEffect| {
        block_effect_burst(
            content,
            &[],
            effect,
            state,
            Vec3::ZERO,
            &mut Dice::default(),
        )
    };
    assert!(burst(&effect).unlit);
    assert_eq!(burst(&effect).colors, effect.colors);
    effect.colors.clear();
    let tint = burst(&effect).colors[0].to_linear();
    assert_eq!(tint.red, 1.0);
    assert!(tint.red > tint.green && tint.green > tint.blue);
}

#[test]
fn flutter_reverses_and_returns_to_the_start_in_one_period() {
    let mut app = app();
    app.world_mut().spawn(Camera3d::default());
    let start = Vec3::new(8.0, 24.0, 8.0);
    app.world_mut().write_message(Burst {
        flutter: Some(1.0),
        speed: 1.0,
        lift: -1.0,
        gravity: 0.0,
        life: 2.0,
        ..burst(start, 1)
    });
    let mut after = |frames| {
        for _ in 0..frames {
            app.update();
        }
        particles(&mut app)[0].1
    };
    let right = after(5);
    assert!(right.scale.y < 1e-5);
    assert!((right.rotation * Vec3::X).distance(Vec3::Y) < 1e-5);
    let half = after(5);
    assert!((half.scale.y - half.scale.x).abs() < 1e-5);
    let left = after(5);
    let first = (right.translation - start).xz();
    assert!(first.length() > 0.04);
    assert!(((left.translation - start).xz() + first).length() < 1e-5);
    assert!(after(5).translation.distance(start - Vec3::Y) < 2e-5);
}
