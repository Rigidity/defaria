//! Blocks that give off particles for as long as they're there (a block's
//! `gives_off`, `content::GivesOff`): a chimney's smoke.
//!
//! The server knows nothing of it. Each client looks through the chunks
//! near the local player for them, again when one changes, and has only the
//! nearest [`MAX_EMITTERS`] within [`EMITTER_RANGE`] give any off, picked
//! every [`CHOOSE_SECONDS`]. They leave room for everything else's
//! particles: with [`MAX_PARTICLES`] half used, the furthest wait.

use bevy::{platform::collections::HashMap, prelude::*};

use super::{Burst, Dice, MAX_PARTICLES, Particle, block_effect_burst};
use crate::voxel_material::BlockTiles;
use defaria_core::{
    content::{BlockState, Content},
    player::{Eyes, LocalPlayer},
    world::{CHUNK_SIZE, Chunk, ChunkCoord, ChunkMap},
};

/// The most blocks giving off particles at once: the nearest.
pub const MAX_EMITTERS: usize = 64;
/// How far from the player's eyes, in blocks, a block gives them off.
pub const EMITTER_RANGE: f32 = 32.0;
/// How often the nearest are picked again, in seconds.
const CHOOSE_SECONDS: f32 = 0.25;
/// How many chunks each way from the player's hold blocks within range.
const REACH: i32 = EMITTER_RANGE as i32 / CHUNK_SIZE as i32 + 1;

/// The blocks near the player that give off particles.
#[derive(Resource, Debug, Default)]
pub struct Emitters {
    /// Those in each chunk near enough, if any of the content's blocks do.
    chunks: HashMap<ChunkCoord, Vec<(IVec3, BlockState)>>,
    /// Those giving them off now, nearest first.
    pub nearest: Vec<(IVec3, BlockState)>,
}

/// Leaving the world: there are none.
pub(super) fn forget(mut emitters: ResMut<Emitters>) {
    *emitters = Emitters::default();
}

/// Finds the blocks that give off particles in each chunk near the player,
/// as it comes near or changes.
pub(super) fn find(
    content: Res<Content>,
    map: Res<ChunkMap>,
    players: Query<Eyes, With<LocalPlayer>>,
    chunks: Query<Ref<Chunk>>,
    mut emitters: ResMut<Emitters>,
    mut any: Local<bool>,
) {
    if content.is_changed() {
        *any = content.states.iter().any(|state| state.gives_off.is_some());
        *emitters = Emitters::default();
    }
    if !*any {
        return;
    }
    let Some(eyes) = players.iter().next() else {
        return;
    };
    let (centre, _) = ChunkCoord::split(eyes.transform().translation.floor().as_ivec3());
    let found = &mut emitters.chunks;
    found.retain(|coord, _| {
        (coord.0 - centre.0).abs().max_element() <= REACH && map.get(*coord).is_some()
    });
    let each = -REACH..=REACH;
    for x in each.clone() {
        for y in each.clone() {
            for z in each.clone() {
                let coord = ChunkCoord(centre.0 + IVec3::new(x, y, z));
                let Some(chunk) = map.get(coord).and_then(|chunk| chunks.get(chunk).ok()) else {
                    continue;
                };
                if chunk.is_changed() || !found.contains_key(&coord) {
                    found.insert(coord, in_chunk(&content, coord, &chunk));
                }
            }
        }
    }
}

/// The blocks in the chunk at `coord` that give off particles.
fn in_chunk(content: &Content, coord: ChunkCoord, chunk: &Chunk) -> Vec<(IVec3, BlockState)> {
    let gives_off = |state: BlockState| content.state(state).gives_off.is_some();
    if (chunk.voxels().uniform()).is_some_and(|state| !gives_off(state)) {
        return Vec::new();
    }
    (chunk.voxels().iter().enumerate())
        .filter(|&(_, &state)| gives_off(state))
        .map(|(index, &state)| (coord.origin() + Chunk::position_of(index), state))
        .collect()
}

/// Picks the nearest blocks to give particles off, every
/// [`CHOOSE_SECONDS`].
pub(super) fn choose(
    time: Res<Time>,
    players: Query<Eyes, With<LocalPlayer>>,
    mut emitters: ResMut<Emitters>,
    mut since: Local<f32>,
) {
    *since += time.delta_secs();
    if *since < CHOOSE_SECONDS {
        return;
    }
    *since = 0.0;
    let Some(eyes) = players.iter().next() else {
        return;
    };
    let eyes = eyes.transform().translation;
    let mut near: Vec<(f32, (IVec3, BlockState))> = (emitters.chunks.values().flatten())
        .map(|&(pos, state)| {
            let middle = pos.as_vec3() + Vec3::splat(0.5);
            (middle.distance_squared(eyes), (pos, state))
        })
        .filter(|&(distance, _)| distance <= EMITTER_RANGE * EMITTER_RANGE)
        .collect();
    // By where they are too, so those as near as each other don't take
    // turns.
    near.sort_by(|(a, (at, _)), (b, (other, _))| {
        (a.total_cmp(b)).then_with(|| at.to_array().cmp(&other.to_array()))
    });
    near.truncate(MAX_EMITTERS);
    emitters.nearest = near.into_iter().map(|(_, emitter)| emitter).collect();
}

/// Each of the nearest gives off a burst every so often, not all at once.
pub(super) fn give_off(
    time: Res<Time>,
    content: Res<Content>,
    tiles: Res<BlockTiles>,
    emitters: Res<Emitters>,
    particles: Query<(), With<Particle>>,
    mut bursts: MessageWriter<Burst>,
    mut rng: Local<Dice>,
) {
    if emitters.nearest.is_empty() {
        return;
    }
    let (now, last) = (time.elapsed_secs_f64(), time.delta_secs_f64());
    let mut room = (MAX_PARTICLES / 2).saturating_sub(particles.iter().count());
    for &(pos, state) in &emitters.nearest {
        let Some(gives_off) = content.state(state).gives_off else {
            continue;
        };
        if !due(pos, gives_off.puffs.every, now - last, now) {
            continue;
        }
        let Some(effect) = content.particles.get(gives_off.puffs.effect as usize) else {
            continue;
        };
        let Some(left) = room.checked_sub(effect.count) else {
            return;
        };
        room = left;
        let at = pos.as_vec3() + gives_off.at;
        bursts.write(block_effect_burst(
            &content, &tiles.0, effect, state, at, &mut rng,
        ));
    }
}

/// Whether the block at `pos` gives off a burst after `from` and by `to`,
/// in seconds, with one `every` so many: at times of its own, by where it
/// is, so a row of them don't all go at once.
fn due(pos: IVec3, every: f32, from: f64, to: f64) -> bool {
    let mut seed = (pos.x as u32 as u64)
        ^ ((pos.y as u32 as u64) << 24).rotate_left(8)
        ^ ((pos.z as u32 as u64) << 16).rotate_left(32);
    let offset = (defaria_core::perlin::splitmix64(&mut seed) >> 40) as f64 / (1u64 << 24) as f64;
    let bursts = |at: f64| (at / f64::from(every) + offset).floor();
    bursts(to) > bursts(from)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::{state::app::StatesPlugin, time::TimeUpdateStrategy};

    use super::{super::ParticlePlugin, *};
    use crate::{net::FromServer, session::GameState};
    use defaria_core::{
        content::{block, block_with, fixture},
        player::tests::local_player_at,
        testing::{chunk_app, insert_chunk},
        world::Voxels,
    };

    /// A player at the middle of a chunk of air, frames of 50 ms.
    fn app(content: Content) -> App {
        let mut app = chunk_app(content, Duration::from_millis(50));
        app.add_plugins(StatesPlugin)
            .insert_state(GameState::Playing)
            .add_message::<FromServer>()
            .init_resource::<BlockTiles>()
            .add_plugins(ParticlePlugin)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                50,
            )));
        app.world_mut()
            .spawn(local_player_at(Transform::from_xyz(8.0, 8.0, 8.0)));
        insert_chunk(&mut app, IVec3::ZERO, Chunk::default());
        app
    }

    fn lit() -> BlockState {
        block_with("combustion_generator", &[("lit", "true")])
    }

    fn set(app: &mut App, pos: IVec3, state: BlockState) {
        app.world_mut()
            .run_system_cached_with(
                |In((pos, state)): In<(IVec3, BlockState)>, mut voxels: Voxels| {
                    voxels.set(pos, state);
                },
                (pos, state),
            )
            .unwrap();
    }

    /// The bursts in the next `frames`.
    fn bursts(app: &mut App, frames: usize) -> Vec<Burst> {
        let mut seen = Vec::new();
        let mut reader = app
            .world()
            .resource::<Messages<Burst>>()
            .get_cursor_current();
        for _ in 0..frames {
            app.update();
            seen.extend(
                reader
                    .read(app.world().resource::<Messages<Burst>>())
                    .cloned(),
            );
        }
        seen
    }

    /// A generator smokes from its top while it's lit, as often as its
    /// block says, and stops when it goes out.
    #[test]
    fn a_block_gives_off_particles_while_its_state_does() {
        let mut app = app(fixture().clone());
        let pos = IVec3::new(3, 4, 5);
        set(&mut app, pos, block("combustion_generator"));
        assert!(bursts(&mut app, 40).is_empty(), "unlit");
        set(&mut app, pos, lit());
        bursts(&mut app, 6);
        // 3 seconds, one every 0.3.
        let smoke = bursts(&mut app, 60);
        assert!((9..=11).contains(&smoke.len()), "{}", smoke.len());
        let effect =
            &fixture().particles[fixture().particle_effect("fixture:smoke").unwrap() as usize];
        for burst in &smoke {
            assert_eq!(burst.at, Vec3::new(3.5, 5.05, 5.5));
            assert_eq!((burst.count, &burst.colors), (effect.count, &effect.colors));
        }
        set(&mut app, pos, BlockState::AIR);
        bursts(&mut app, 6);
        assert!(bursts(&mut app, 40).is_empty(), "gone");
    }

    /// Only the nearest give any off, within range, in chunks loaded.
    #[test]
    fn only_the_nearest_give_any_off() {
        let mut app = app(fixture().clone());
        let far = IVec3::new(3, 0, 0);
        insert_chunk(&mut app, far, Chunk::filled(lit()));
        bursts(&mut app, 8);
        assert!(app.world().resource::<Emitters>().nearest.is_empty());
        insert_chunk(&mut app, IVec3::Y, Chunk::filled(lit()));
        bursts(&mut app, 8);
        let nearest = app.world().resource::<Emitters>().nearest.clone();
        assert_eq!(nearest.len(), MAX_EMITTERS);
        // Over the player's head, not off in a corner.
        assert!(nearest.iter().all(|(pos, _)| pos.y < 20), "{nearest:?}");
        let first = nearest[0].0.as_vec3() + Vec3::splat(0.5);
        assert!((first - Vec3::new(8.0, 16.5, 8.0)).length() < 1.0);
    }

    /// They leave room for other particles, however many there are.
    #[test]
    fn they_use_half_the_particles_at_most() {
        let mut content = fixture().clone();
        let smoke = content.particle_effect("fixture:smoke").unwrap() as usize;
        content.particles[smoke].count = 60;
        content.particles[smoke].life = 10.0;
        let mut app = app(content);
        insert_chunk(&mut app, IVec3::Y, Chunk::filled(lit()));
        bursts(&mut app, 60);
        let world = app.world_mut();
        let alive = world.query::<&Particle>().iter(world).count();
        assert!((900..=MAX_PARTICLES / 2).contains(&alive), "{alive}");
    }

    /// Blocks in a row take turns, each as often as it should.
    #[test]
    fn a_row_of_them_take_turns() {
        let at = |x, frame: u32| {
            let from = f64::from(frame) * 0.05;
            due(IVec3::new(x, 0, 0), 1.0, from, from + 0.05)
        };
        for x in 0..20 {
            assert_eq!((0..200).filter(|&frame| at(x, frame)).count(), 10, "{x}");
        }
        let most = (0..20)
            .map(|frame| (0..20).filter(|&x| at(x, frame)).count())
            .max();
        assert!(most < Some(6), "{most:?}");
    }
}
