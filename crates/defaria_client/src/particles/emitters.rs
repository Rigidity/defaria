//! Blocks that give off particles for as long as they're there (a block's
//! `gives_off`, `content::GivesOff`): a chimney's smoke.
//!
//! The server knows nothing of it. Each client looks through the chunks
//! near the local player for them, again when one changes, and has only the
//! nearest [`MAX_EMITTERS`] within [`EMITTER_RANGE`] give any off, picked
//! every [`CHOOSE_SECONDS`]: those not covered ([`covered`]), and as many
//! as keep to half of [`MAX_PARTICLES`] between them, which leaves room for
//! everything else's.

use bevy::{platform::collections::HashMap, prelude::*};

use super::{Burst, Dice, LONGEST_LIFE, MAX_PARTICLES, Particle, block_effect_burst};
use crate::voxel_material::BlockTiles;
use defaria_core::{
    content::{BlockState, Content, Direction, GivesOff, ParticleEffect},
    player::{Eyes, LocalPlayer},
    world::{CHUNK_SIZE, Chunk, ChunkCoord, ChunkMap, ChunkReader},
};

/// The most blocks giving off particles at once: the nearest.
pub const MAX_EMITTERS: usize = 64;
/// How far from the player's eyes, in blocks, a block gives them off.
pub const EMITTER_RANGE: f32 = 32.0;
/// How often the nearest are picked again, in seconds.
const CHOOSE_SECONDS: f32 = 0.25;
/// How many chunks each way from the player's hold blocks within range.
const REACH: i32 = (EMITTER_RANGE as usize).div_ceil(CHUNK_SIZE) as i32;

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
    for coord in centre.around(REACH) {
        let Some(chunk) = map.get(coord).and_then(|chunk| chunks.get(chunk).ok()) else {
            continue;
        };
        if chunk.is_changed() || !found.contains_key(&coord) {
            found.insert(coord, in_chunk(&content, coord, &chunk));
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
        .filter_map(|(index, &state)| {
            let source = content.state(state).gives_off?;
            let local = Chunk::position_of(index);
            // Cull the interior of a canopy once per chunk change.
            // Leave cross-chunk neighbours to the live check below.
            if source.air_only {
                let start = local + source.at.floor().as_ivec3();
                if start.min_element() >= 0
                    && start.max_element() < CHUNK_SIZE as i32
                    && !chunk.at(start).is_air()
                {
                    return None;
                }
            }
            Some((coord.origin() + local, state))
        })
        .collect()
}

/// Whether what the block at `pos` gives off can't be seen, as it starts
/// inside an opaque block and has no way out: another block, or its own with
/// one on every side.
fn covered(pos: IVec3, at: Vec3, opaque: impl Fn(IVec3) -> bool) -> bool {
    let from = pos + at.floor().as_ivec3();
    let sides = || Direction::ALL.map(|side| pos + side.normal());
    opaque(from) && (from != pos || sides().into_iter().all(opaque))
}

/// Checked both when choosing sources and when a burst is due: the
/// source or the space in front of it can change between selections.
fn exposed(content: &Content, reader: &ChunkReader, pos: IVec3, source: GivesOff) -> bool {
    if source.air_only {
        return matches!(
            reader.get_with_fluid(pos + source.at.floor().as_ivec3()),
            Some((BlockState::AIR, None))
        );
    }
    !covered(pos, source.at, |at| {
        reader
            .get(at)
            .is_some_and(|state| content.state(state).is_opaque())
    })
}

/// The most particles a block giving off `effect` once `every` so many
/// seconds has alive at once.
fn most_alive(effect: &ParticleEffect, every: f32) -> usize {
    effect.count * ((effect.life * LONGEST_LIFE / every) as usize + 1)
}

/// Picks the nearest blocks to give particles off, every
/// [`CHOOSE_SECONDS`].
pub(super) fn choose(
    time: Res<Time>,
    content: Res<Content>,
    map: Res<ChunkMap>,
    chunks: Query<&'static Chunk>,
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
            let middle = pos.as_dvec3() + 0.5;
            (middle.distance_squared(eyes) as f32, (pos, state))
        })
        .filter(|&(distance, _)| distance <= EMITTER_RANGE * EMITTER_RANGE)
        .collect();
    let reader = ChunkReader::new(&map, &chunks);
    near.retain(|&(_, (pos, state))| {
        content
            .state(state)
            .gives_off
            .is_some_and(|source| exposed(&content, &reader, pos, source))
    });
    // Break ties by position and only sort the few we can use.
    let order = |(a, (at, _)): &(f32, (IVec3, BlockState)),
                 (b, (other, _)): &(f32, (IVec3, BlockState))| {
        a.total_cmp(b)
            .then_with(|| at.to_array().cmp(&other.to_array()))
    };
    if near.len() > MAX_EMITTERS {
        near.select_nth_unstable_by(MAX_EMITTERS, order);
        near.truncate(MAX_EMITTERS);
    }
    near.sort_unstable_by(order);
    let mut alive = 0;
    emitters.nearest = (near.into_iter().map(|(_, emitter)| emitter))
        // Those that fit, but for the first, however many it gives off.
        .take_while(|&(_, state)| {
            let first = alive == 0;
            if let Some((effect, gives_off)) = given_off(&content, state) {
                alive += most_alive(effect, gives_off.puffs.every);
            }
            first || alive <= MAX_PARTICLES / 2
        })
        .collect();
}

/// What a block in `state` gives off, and its effect.
fn given_off(content: &Content, state: BlockState) -> Option<(&ParticleEffect, GivesOff)> {
    let gives_off = content.state(state).gives_off?;
    let effect = content.particles.get(gives_off.puffs.effect as usize)?;
    Some((effect, gives_off))
}

/// Each of the nearest gives off a burst every so often, not all at once.
/// With other particles about, some may have to miss one.
pub(super) fn give_off(
    origin: crate::origin::Origin,
    time: Res<Time>,
    content: Res<Content>,
    tiles: Res<BlockTiles>,
    materials: Option<Res<Assets<StandardMaterial>>>,
    emitters: Res<Emitters>,
    map: Res<ChunkMap>,
    chunks: Query<&'static Chunk>,
    players: Query<Eyes, With<LocalPlayer>>,
    particles: Query<(), With<Particle>>,
    mut bursts: MessageWriter<Burst>,
    mut rng: Local<Dice>,
) {
    if emitters.nearest.is_empty() {
        return;
    }
    let Some(eyes) = players.iter().next() else {
        return;
    };
    let eyes = eyes.transform().translation;
    let reader = ChunkReader::new(&map, &chunks);
    let (now, last) = (time.elapsed_secs_f64(), time.delta_secs_f64());
    let mut room = (MAX_PARTICLES / 2).saturating_sub(particles.iter().count());
    for &(pos, state) in &emitters.nearest {
        let Some((effect, gives_off)) = given_off(&content, state) else {
            continue;
        };
        if !due(pos, gives_off.puffs.every, now - last, now) {
            continue;
        }
        if (pos.as_dvec3() + 0.5).distance_squared(eyes) > f64::from(EMITTER_RANGE * EMITTER_RANGE)
            || reader.get(pos) != Some(state)
            || !exposed(&content, &reader, pos, gives_off)
        {
            continue;
        }
        let Some(left) = room.checked_sub(effect.count) else {
            continue;
        };
        let at = (pos - origin.offset()).as_vec3() + gives_off.at;
        let burst = block_effect_burst(&content, &tiles.0, effect, state, at, &mut rng);
        // A rendered client waiting for tiles would otherwise keep white
        // flecks for their full lifetime. Headless logic tests have no tiles.
        if materials.is_some() && tiles.0.is_empty() && burst.colors.is_empty() {
            continue;
        }
        room = left;
        bursts.write(Burst {
            kept_in: true,
            ..burst
        });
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
        testing::{chunk_app, insert_chunk, unload_chunk},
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
            assert!(burst.kept_in, "it stays out of the blocks beside it");
        }
        set(&mut app, pos, BlockState::AIR);
        bursts(&mut app, 6);
        assert!(bursts(&mut app, 40).is_empty(), "gone");
    }

    /// Only the nearest give any off, within range, in chunks loaded.
    #[test]
    fn only_the_nearest_give_any_off() {
        let mut content = fixture().clone();
        // So few that there's room for the most blocks' at once.
        smoke(&mut content).count = 1;
        let mut app = app(content);
        let far = IVec3::new(3, 0, 0);
        insert_chunk(&mut app, far, Chunk::filled(lit()));
        bursts(&mut app, 8);
        assert!(app.world().resource::<Emitters>().nearest.is_empty());
        // Two floors of them, open above.
        let mut floors = Chunk::default();
        for i in 0..CHUNK_SIZE * CHUNK_SIZE {
            for y in [0, 8] {
                floors.set(i % CHUNK_SIZE, y, i / CHUNK_SIZE, lit());
            }
        }
        insert_chunk(&mut app, IVec3::Y, floors);
        bursts(&mut app, 8);
        let nearest = app.world().resource::<Emitters>().nearest.clone();
        assert_eq!(nearest.len(), MAX_EMITTERS);
        // Over the player's head, not off in a corner.
        assert!(nearest.iter().all(|(pos, _)| pos.y < 20), "{nearest:?}");
        let first = nearest[0].0.as_vec3() + Vec3::splat(0.5);
        assert!((first - Vec3::new(8.0, 16.5, 8.0)).length() < 1.0);
    }

    /// The effect the generators give off, to change.
    fn smoke(content: &mut Content) -> &mut ParticleEffect {
        let smoke = content.particle_effect("fixture:smoke").unwrap() as usize;
        &mut content.particles[smoke]
    }

    /// With more than there's room for, the nearest give off all of theirs
    /// and the furthest none, rather than each now and then.
    #[test]
    fn the_nearest_come_first_when_there_are_too_many() {
        let mut content = fixture().clone();
        let effect = smoke(&mut content);
        // At one every 0.3 seconds, 440 of each at most.
        (effect.count, effect.life) = (40, 2.0);
        let mut app = app(content);
        for x in 0..8 {
            set(&mut app, IVec3::new(x, 8, 8), lit());
        }
        bursts(&mut app, 8);
        let nearest = app.world().resource::<Emitters>().nearest.clone();
        let at = |x| (IVec3::new(x, 8, 8), lit());
        assert_eq!(nearest, [at(7), at(6)]);
        // 6 seconds.
        let seen = bursts(&mut app, 120);
        for x in [7, 6] {
            let theirs = seen.iter().filter(|burst| burst.at.x == x as f32 + 0.5);
            assert!((19..=21).contains(&theirs.count()), "{x}");
        }
    }

    /// One whose particles would start inside another block gives none off,
    /// nor one in its own opaque block with one on every side, and neither
    /// takes another's place.
    #[test]
    fn covered_blocks_give_none_off() {
        let mut app = app(fixture().clone());
        // A floor of more than the most there can be, under stone, near the
        // player, and one in the open further off.
        let floor: Vec<IVec3> = (0..9 * 9)
            .map(|i| IVec3::new(4 + i % 9, 6, 4 + i / 9))
            .collect();
        assert!(floor.len() > MAX_EMITTERS);
        for &pos in &floor {
            set(&mut app, pos, lit());
            set(&mut app, pos + IVec3::Y, block("stone"));
        }
        let open = IVec3::new(0, 1, 0);
        set(&mut app, open, lit());
        bursts(&mut app, 8);
        let nearest = app.world().resource::<Emitters>().nearest.clone();
        assert_eq!(nearest, [(open, lit())]);
        set(&mut app, open, BlockState::AIR);
        let pos = floor[0];
        bursts(&mut app, 8);
        assert!(bursts(&mut app, 40).is_empty(), "under stone");
        set(&mut app, pos + IVec3::Y, block("glass"));
        bursts(&mut app, 8);
        assert!(!bursts(&mut app, 40).is_empty(), "under glass");

        let inside = Vec3::splat(0.5);
        let stone_but = |gap: IVec3| move |at: IVec3| at != gap;
        assert!(covered(pos, inside, |_| true));
        assert!(!covered(pos, inside, stone_but(pos + IVec3::X)));
        assert!(!covered(pos, inside, stone_but(pos)), "see through");
        assert!(covered(pos, Vec3::new(0.5, 1.05, 0.5), stone_but(pos)));
    }

    /// They're forgotten as their chunk unloads, the content changes and the
    /// world is left.
    #[test]
    fn blocks_that_are_gone_give_none_off() {
        let near = |app: &App| {
            let emitters = app.world().resource::<Emitters>();
            (
                emitters.chunks.values().flatten().count(),
                emitters.nearest.len(),
            )
        };
        let start = || {
            let mut app = app(fixture().clone());
            set(&mut app, IVec3::new(3, 4, 5), lit());
            bursts(&mut app, 8);
            assert_eq!(near(&app), (1, 1));
            app
        };
        let mut unloaded = start();
        let chunk = (unloaded.world_mut().resource_mut::<ChunkMap>())
            .remove(ChunkCoord(IVec3::ZERO))
            .unwrap();
        unloaded.world_mut().despawn(chunk);
        bursts(&mut unloaded, 8);
        assert_eq!(near(&unloaded), (0, 0));

        let mut changed = start();
        let mut content = fixture().clone();
        for state in &mut content.states {
            state.gives_off = None;
        }
        changed.insert_resource(content);
        changed.update();
        assert_eq!(near(&changed), (0, 0));

        let mut left = start();
        (left.world_mut().resource_mut::<NextState<GameState>>()).set(GameState::Menu);
        left.update();
        assert_eq!(near(&left), (0, 0));
    }

    /// They leave room for other particles, however many there are.
    #[test]
    fn they_use_half_the_particles_at_most() {
        let mut content = fixture().clone();
        let effect = smoke(&mut content);
        (effect.count, effect.life) = (60, 10.0);
        let mut app = app(content);
        // One alone gives off more than that.
        set(&mut app, IVec3::new(3, 4, 5), lit());
        bursts(&mut app, 140);
        let world = app.world_mut();
        let alive = world.query::<&Particle>().iter(world).count();
        assert!((900..=MAX_PARTICLES / 2).contains(&alive), "{alive}");
    }

    #[test]
    fn air_only_checks_across_chunks_and_rechecks_before_emitting() {
        let mut content = fixture().clone();
        let leaf = block("leaves");
        let source = content.states[leaf.0 as usize].gives_off.as_mut().unwrap();
        source.puffs.every = 0.05;
        let mut app = app(content);
        let pos = IVec3::new(8, 16, 8);
        insert_chunk(&mut app, IVec3::Y, Chunk::default());
        set(&mut app, pos, leaf);
        set(&mut app, pos - IVec3::Y, block("glass"));
        assert!(bursts(&mut app, 10).is_empty());
        set(&mut app, pos - IVec3::Y, BlockState::AIR);
        let seen = bursts(&mut app, 8);
        assert!(!seen.is_empty());
        assert!(
            seen.iter()
                .all(|b| b.flutter == Some(1.65) && b.at.y < 16.0)
        );
        set(&mut app, pos - IVec3::Y, block("glass"));
        assert!(bursts(&mut app, 1).is_empty(), "covered before reselection");
        set(&mut app, pos - IVec3::Y, BlockState::AIR);
        bursts(&mut app, 3);
        set(&mut app, pos, BlockState::AIR);
        assert!(bursts(&mut app, 1).is_empty(), "removed before reselection");
        assert_eq!(app.world().resource::<Emitters>().nearest, [(pos, leaf)]);

        set(&mut app, pos, leaf);
        let mut below = unload_chunk(&mut app, IVec3::ZERO);
        assert!(bursts(&mut app, 6).is_empty(), "unloaded");
        below.fill_fluid_at(pos - IVec3::Y, block("water"));
        insert_chunk(&mut app, IVec3::ZERO, below);
        assert!(bursts(&mut app, 6).is_empty(), "water");
        unload_chunk(&mut app, IVec3::ZERO);
        insert_chunk(&mut app, IVec3::ZERO, Chunk::default());
        assert!(!bursts(&mut app, 8).is_empty(), "open again");
    }

    #[test]
    fn distance_and_placement_are_checked_before_the_next_selection() {
        use defaria_core::player::tests::{local, put_eyes};
        use defaria_core::use_action::UseStep;
        let mut content = fixture().clone();
        let leaf = block("leaves");
        content.states[leaf.0 as usize]
            .gives_off
            .as_mut()
            .unwrap()
            .puffs
            .every = 0.05;
        let mut app = app(content);
        let pos = IVec3::splat(8);
        set(&mut app, pos, leaf);
        assert!(!bursts(&mut app, 6).is_empty());
        let player = local(&mut app);
        put_eyes(app.world_mut(), player, Transform::from_xyz(41.0, 8.0, 8.0));
        assert!(bursts(&mut app, 1).is_empty(), "outside the range");
        put_eyes(app.world_mut(), player, Transform::from_xyz(8.0, 8.0, 8.0));
        assert_eq!(bursts(&mut app, 1).len(), 1);
        app.add_systems(
            Update,
            (move |mut voxels: Voxels| {
                voxels.set(pos - IVec3::Y, block("glass"));
            })
            .in_set(UseStep::Place),
        );
        assert!(bursts(&mut app, 1).is_empty(), "covered this frame");
        assert_eq!(app.world().resource::<Emitters>().nearest, [(pos, leaf)]);
    }

    #[test]
    fn rendered_texture_particles_wait_for_their_colours() {
        let mut content = fixture().clone();
        let leaf = block("leaves");
        let state = &mut content.states[leaf.0 as usize];
        state.gives_off.as_mut().unwrap().puffs.every = 0.05;
        let layer = state.faces[0].layer as usize;
        let mut app = app(content);
        app.init_resource::<Assets<StandardMaterial>>();
        set(&mut app, IVec3::splat(8), leaf);
        assert!(bursts(&mut app, 8).is_empty());
        let mut tiles = vec![vec![]; layer + 1];
        tiles[layer] = vec![34, 112, 43, 255];
        app.insert_resource(BlockTiles(tiles));
        let seen = bursts(&mut app, 4);
        assert!(!seen.is_empty());
        assert_eq!(seen[0].colors[0], Color::srgb_u8(34, 112, 43));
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
