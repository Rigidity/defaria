//! Looped sounds: what's found flowing and working in a chunk, which
//! loops are chosen, and how they fade. There's no audio in tests, so
//! they read [`Loops`] and the [`SoundLog`].

use std::time::Duration;

use bevy::state::app::StatesPlugin;

use super::*;
use crate::{fly_camera::FlyCamera, settings::SettingsPlugin, sky::SkyClock, sound::SoundPlugin};
use defaria_core::{
    content::{block, fixture},
    light::{ChunkLight, Light, SKY},
    player::LocalPlayer,
    testing::{chunk_app, insert_chunk},
};

fn water(amount: u16) -> VoxelFluid {
    VoxelFluid {
        kind: block("water"),
        amount,
    }
}

/// Reads a voxel of `chunk` (the chunk at the origin) by world position;
/// outside it, nothing's loaded.
fn reader(chunk: &Chunk) -> impl Fn(IVec3) -> Option<(BlockState, Option<VoxelFluid>)> + '_ {
    |pos: IVec3| {
        let inside = pos.cmpge(IVec3::ZERO).all() && pos.cmplt(IVec3::splat(16)).all();
        inside.then(|| (chunk.at(pos), chunk.fluid_at(pos)))
    }
}

/// A chunk of air with `fluids` in it, standing on stone at y 0.
fn pool(fluids: &[(IVec3, u16)]) -> Chunk {
    let mut chunk = Chunk::default();
    for x in 0..16 {
        for z in 0..16 {
            chunk.set_at(IVec3::new(x, 0, z), block("stone"));
        }
    }
    for &(pos, amount) in fluids {
        chunk.set_fluid_at(pos, Some(water(amount)), FULL_FLUID);
    }
    chunk
}

/// Fluid falls while there's room under it, and runs across toward dry
/// ground or lower fluid; level fluid, a full pool or a film too thin to
/// spread is still, and so is fluid by voxels that aren't loaded.
#[test]
fn fluid_flows_where_it_falls_or_runs_downhill() {
    let content = fixture();
    let full = FULL_FLUID;
    let flows = |chunk: &Chunk, pos: IVec3| {
        flowing(content, pos, chunk.fluid_at(pos).unwrap(), reader(chunk))
    };
    // Over air: falling.
    let chunk = pool(&[(IVec3::new(5, 4, 5), full)]);
    assert!(flows(&chunk, IVec3::new(5, 4, 5)));
    // On stone, alone: runs off across the dry ground.
    let chunk = pool(&[(IVec3::new(5, 1, 5), full)]);
    assert!(flows(&chunk, IVec3::new(5, 1, 5)));
    // A film too thin to spread, on stone: still.
    let chunk = pool(&[(IVec3::new(5, 1, 5), 1)]);
    assert!(!flows(&chunk, IVec3::new(5, 1, 5)));
    // Walled in level fluid: still; beside lower fluid: running to it.
    let mut level = Vec::new();
    for x in 4..=6 {
        for z in 4..=6 {
            level.push((IVec3::new(x, 1, z), full / 2));
        }
    }
    let mut chunk = pool(&level);
    for x in 3..=7 {
        for z in 3..=7 {
            if !(4..=6).contains(&x) || !(4..=6).contains(&z) {
                chunk.set_at(IVec3::new(x, 1, z), block("stone"));
            }
        }
    }
    assert!(!flows(&chunk, IVec3::new(5, 1, 5)));
    chunk.set_fluid_at(IVec3::new(6, 1, 5), Some(water(full / 4)), FULL_FLUID);
    assert!(flows(&chunk, IVec3::new(5, 1, 5)));
    // On full water, with full water around: still.
    let mut deep = Vec::new();
    for y in 1..=3 {
        for x in 0..16 {
            for z in 0..16 {
                deep.push((IVec3::new(x, y, z), full));
            }
        }
    }
    let chunk = pool(&deep);
    assert!(!flows(&chunk, IVec3::new(5, 2, 5)));
    // At the edge of what's loaded, the full voxels there are still too.
    assert!(!flows(&chunk, IVec3::new(0, 2, 0)));
}

/// A chunk's sounds: each machine working (not idle), and each fluid
/// sound flowing, with how much flows and where its middle is.
#[test]
fn a_chunk_finds_its_machines_working_and_its_fluid_flowing() {
    let content = fixture();
    let idle = block("combustion_generator");
    let working = content.machine(idle).unwrap().active;
    assert_ne!(idle, working);
    let hum = content.sound("fixture:hum").unwrap();
    let flow = content.sound("fixture:flow").unwrap();
    assert_eq!(content.running_sound(working), Some(hum));
    assert_eq!(content.running_sound(idle), None);
    // A machine without a `sound` hums nothing, working or not.
    let lamp = block("powered_lamp");
    assert_eq!(
        content.running_sound(content.machine(lamp).unwrap().active),
        None
    );

    let mut chunk = pool(&[
        (IVec3::new(2, 6, 2), FULL_FLUID),
        (IVec3::new(2, 4, 2), FULL_FLUID),
    ]);
    chunk.set_at(IVec3::new(9, 1, 9), working);
    chunk.set_at(IVec3::new(9, 1, 10), idle);
    let coord = ChunkCoord(IVec3::new(0, 0, 0));
    let sounds = chunk_sounds(content, coord, &chunk, reader(&chunk));
    assert_eq!(sounds.machines, [(IVec3::new(9, 1, 9), hum)]);
    assert_eq!(
        sounds.flowing,
        [(flow, 2, bevy::math::DVec3::new(2.5, 5.5, 2.5))]
    );
    // Elsewhere, at its own place in the world.
    let far = ChunkCoord(IVec3::new(1, 0, 0));
    let read = |pos: IVec3| reader(&chunk)(pos - IVec3::new(16, 0, 0));
    let sounds = chunk_sounds(content, far, &chunk, read);
    assert_eq!(sounds.machines, [(IVec3::new(25, 1, 9), hum)]);
    // Stone and air: nothing.
    let quiet = chunk_sounds(content, coord, &pool(&[]), reader(&pool(&[])));
    assert_eq!(quiet, ChunkSounds::default());
}

/// Only those within range play, the nearest first, at most
/// [`MAX_LOOPS`]; a little fluid flowing plays quieter than a lot.
#[test]
fn the_nearest_loops_in_range_play() {
    let sounds = ChunkSounds {
        machines: (0..12).map(|i| (IVec3::new(i * 2, 0, 0), 7)).collect(),
        flowing: vec![
            (3, 3, bevy::math::DVec3::new(-0.5, 0.5, 0.5)),
            (3, 40, bevy::math::DVec3::new(0.5, 30.5, 0.5)),
        ],
    };
    let wanted = nearest(
        bevy::math::DVec3::splat(0.5),
        [(IVec3::ZERO, &sounds)].into_iter(),
    );
    assert_eq!(wanted.len(), MAX_LOOPS);
    assert_eq!(wanted[0].key, LoopKey::Machine(IVec3::ZERO));
    assert_eq!(
        wanted[1].key,
        LoopKey::Flow {
            chunk: IVec3::ZERO,
            sound: 3
        }
    );
    assert_eq!(wanted[1].volume, 3.0 / FULL_FLOW);
    assert_eq!(wanted[7].key, LoopKey::Machine(IVec3::new(12, 0, 0)));
    // The lot of fluid flowing far overhead is out of range.
    assert!(wanted.iter().all(|wanted| wanted.at.unwrap().y < 1.0));
}

/// Rain is heard in full in the open, less under cover, at least
/// [`SHELTERED`] under a roof with sky above, and not at all deep under
/// cover.
#[test]
fn rain_is_quieter_under_cover() {
    assert_eq!(shelter(15, true), 1.0);
    assert_eq!(shelter(12, true), 0.8);
    assert_eq!(shelter(0, true), SHELTERED);
    assert_eq!(shelter(0, false), 0.0);
    assert_eq!(shelter(3, false), 0.2);
}

/// A loop fades in over [`FADE_SECONDS`], counted as it starts, and once;
/// no longer wanted, it fades out over as long, and is gone.
#[test]
fn loops_start_once_and_fade_in_and_out() {
    let content = fixture();
    let hum = content.sound("fixture:hum").unwrap();
    let mut loops = Loops::default();
    let mut log = SoundLog::default();
    let key = LoopKey::Machine(IVec3::ONE);
    let wanted = [Wanted {
        key,
        sound: hum,
        at: Some(bevy::math::DVec3::ONE),
        volume: 1.0,
    }];
    want(&mut loops, &wanted, content, &mut log);
    want(&mut loops, &wanted, content, &mut log);
    assert_eq!(log.count("fixture:hum"), 1);
    assert_eq!(loops.0[&key].level, 0.0);
    assert_eq!(fade(0.0, 1.0, FADE_SECONDS / 4.0), 0.25);
    assert_eq!(fade(0.9, 1.0, FADE_SECONDS / 4.0), 1.0);
    assert_eq!(fade(1.0, 0.0, FADE_SECONDS / 2.0), 0.5);
    assert_eq!(fade(0.1, 0.0, FADE_SECONDS / 2.0), 0.0);
    want(&mut loops, &[], content, &mut log);
    assert_eq!(loops.0[&key].target, 0.0);
    assert_eq!(loops.sounding().count(), 0);
}

/// A world of stone at noon, the player standing in the chunk at the
/// origin (lit by `sky` sky light) at `feet`, with the chunks' sounds and
/// loops running a tenth of a second a frame.
fn app(sky: u8, feet: Vec3) -> App {
    let mut app = chunk_app(fixture().clone(), Duration::from_millis(100));
    app.add_plugins(StatesPlugin)
        .insert_state(GameState::Playing)
        .add_message::<crate::net::FromServer>()
        .init_resource::<Clouds>()
        .add_plugins((SettingsPlugin, SoundPlugin, AmbiencePlugin));
    let planet = fixture().planet().unwrap();
    let noon = planet.sky.next(0, 0.5);
    app.insert_resource(SkyClock {
        ticks: noon as f64,
        heard: Some(noon),
    });
    let mut light = Light::default();
    light.set(SKY, sky);
    let coord = ChunkCoord::split(feet.floor().as_ivec3()).0;
    for y in -1..=2 {
        insert_chunk(
            &mut app,
            coord.0 + IVec3::Y * y,
            (
                if y == 0 { pool(&[]) } else { Chunk::default() },
                ChunkLight::uniform(light),
            ),
        );
    }
    app.world_mut()
        .spawn((LocalPlayer, Transform::from_translation(feet)));
    app.world_mut().spawn((
        FlyCamera::default(),
        GlobalTransform::from_translation(feet + Vec3::Y * 1.6),
    ));
    app.update();
    app
}

fn run(app: &mut App, seconds: f32) {
    for _ in 0..(seconds * 10.0).round() as usize {
        app.update();
    }
}

fn played(app: &App, id: &str) -> usize {
    app.world().resource::<SoundLog>().count(id)
}

fn level(app: &App, key: LoopKey) -> Option<f32> {
    app.world().resource::<Loops>().0.get(&key).map(|l| l.level)
}

/// A machine that starts working near the player hums, fading in, until
/// it stops, when it fades out and is gone; one out of range never plays.
#[test]
fn a_machine_hums_while_it_works() {
    let mut app = app(0, Vec3::new(4.0, 1.0, 4.0));
    let idle = block("combustion_generator");
    let working = fixture().machine(idle).unwrap().active;
    let set = |app: &mut App, pos: IVec3, state: BlockState| {
        let (coord, local) = ChunkCoord::split(pos);
        let chunk = app.world().resource::<ChunkMap>().get(coord).unwrap();
        app.world_mut()
            .get_mut::<Chunk>(chunk)
            .unwrap()
            .set_at(local, state);
    };
    let here = IVec3::new(8, 1, 8);
    set(&mut app, here, working);
    run(&mut app, 0.5);
    assert_eq!(played(&app, "fixture:hum"), 1);
    let fading_in = level(&app, LoopKey::Machine(here)).unwrap();
    assert!(fading_in > 0.0 && fading_in < 1.0, "{fading_in}");
    run(&mut app, 1.0);
    assert_eq!(level(&app, LoopKey::Machine(here)), Some(1.0));
    set(&mut app, here, idle);
    run(&mut app, 0.5);
    assert!(level(&app, LoopKey::Machine(here)).is_some_and(|l| l < 1.0));
    run(&mut app, 1.0);
    assert_eq!(level(&app, LoopKey::Machine(here)), None);
    assert_eq!(played(&app, "fixture:hum"), 1);
    // A chunk away and more: out of range.
    let away = IVec3::new(8, 1 + 2 * 16, 8);
    set(&mut app, away, working);
    run(&mut app, 1.0);
    assert_eq!(played(&app, "fixture:hum"), 1);
}

/// While it rains, in the open, the rain's sound plays as loud as it
/// rains; deep under cover it doesn't.
#[test]
fn rain_plays_while_it_rains() {
    let mut open = app(15, Vec3::new(4.0, 1.0, 4.0));
    run(&mut open, 1.0);
    assert_eq!(played(&open, "fixture:rain"), 0);
    open.world_mut().resource_mut::<Clouds>().rain = 0.5;
    run(&mut open, 2.0);
    assert_eq!(played(&open, "fixture:rain"), 1);
    assert_eq!(
        level(
            &open,
            LoopKey::Ambience(fixture().sound("fixture:rain").unwrap())
        ),
        Some(0.5)
    );

    open.world_mut().resource_mut::<Clouds>().shown = Some("snow".into());
    run(&mut open, 2.0);
    assert_eq!(played(&open, "fixture:wind"), 1);
    assert_eq!(
        level(
            &open,
            LoopKey::Ambience(fixture().sound("fixture:rain").unwrap())
        )
        .unwrap_or_default(),
        0.0
    );
    open.world_mut().resource_mut::<Clouds>().shown = Some("storm".into());
    run(&mut open, 2.0);
    assert_eq!(
        level(
            &open,
            LoopKey::Ambience(fixture().sound("fixture:rain").unwrap())
        ),
        Some(0.5)
    );

    let mut deep = app(0, Vec3::new(4.0, 1.0, 4.0));
    deep.world_mut().resource_mut::<Clouds>().shown = Some("storm".into());
    deep.world_mut().resource_mut::<Clouds>().rain = 1.0;
    run(&mut deep, 2.0);
    assert_eq!(played(&deep, "fixture:rain"), 0);
    assert_eq!(played(&deep, "fixture:wind"), 0);
}

/// The fixture planet's wind plays well above the sea in the open, and
/// not down by it.
#[test]
fn ambience_plays_where_its_when_holds() {
    let mut high = app(15, Vec3::new(4.0, 50.0, 4.0));
    run(&mut high, 2.0);
    assert_eq!(played(&high, "fixture:wind"), 1);
    high.world_mut().resource_mut::<Clouds>().shown = Some("storm".into());
    high.world_mut().resource_mut::<Clouds>().rain = 0.5;
    run(&mut high, 2.0);
    assert_eq!(played(&high, "fixture:wind"), 1, "still a single wind loop");
    assert_eq!(
        level(
            &high,
            LoopKey::Ambience(fixture().sound("fixture:wind").unwrap())
        ),
        Some(1.0)
    );
    let mut low = app(15, Vec3::new(4.0, 1.0, 4.0));
    run(&mut low, 2.0);
    assert_eq!(played(&low, "fixture:wind"), 0);
}

/// A chunk's sounds are found while it's within hearing; when the
/// listener goes far off they're forgotten, and found again on its
/// return.
#[test]
fn chunks_out_of_hearing_forget_their_sounds() {
    let mut app = app(0, Vec3::new(4.0, 1.0, 4.0));
    let chunk = app
        .world()
        .resource::<ChunkMap>()
        .get(ChunkCoord(IVec3::ZERO))
        .unwrap();
    let working = fixture()
        .machine(block("combustion_generator"))
        .unwrap()
        .active;
    app.world_mut()
        .get_mut::<Chunk>(chunk)
        .unwrap()
        .set_at(IVec3::new(8, 1, 8), working);
    run(&mut app, 0.2);
    let machines =
        |app: &App| (app.world().get::<ChunkSounds>(chunk)).map(|sounds| sounds.machines.len());
    assert_eq!(machines(&app), Some(1));
    let mut ear = app
        .world_mut()
        .query_filtered::<&mut GlobalTransform, With<FlyCamera>>();
    *ear.single_mut(app.world_mut()).unwrap() = GlobalTransform::from_xyz(400.0, 2.6, 4.0);
    run(&mut app, 0.2);
    assert_eq!(machines(&app), None);
    *ear.single_mut(app.world_mut()).unwrap() = GlobalTransform::from_xyz(4.0, 2.6, 4.0);
    run(&mut app, 0.2);
    assert_eq!(machines(&app), Some(1));
}
