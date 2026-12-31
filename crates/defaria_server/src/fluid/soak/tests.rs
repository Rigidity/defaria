use std::{collections::BTreeMap, time::Duration};

use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};

use super::*;
use crate::{
    fluid::{
        FluidPlugin, FluidSettings, FluidSim, LoadedToWake, SeaBalance,
        evaporation::{Films, evaporate, note_films},
        note_loaded_chunks,
        rain::wake_rained,
        run_flow, wake_around_edits, wake_loaded_chunks,
    },
    simulation::FrozenChunks,
    testing::{move_loader, world_app},
};
use defaria_core::{
    content::{MAX_LIGHT, block, fixture},
    light::Light,
    streaming::StreamingSettings,
    testing::{chunk_app, insert_chunk, unload_chunk},
};

/// The chunks the test's land covers: three by three, one high.
const CHUNKS: std::ops::Range<i32> = 0..3;
/// The height its ground is up to: rain lies at the one above.
const GROUND: i32 = 6;
/// Longer than a pass over the land takes, in seconds.
const A_PASS: f32 = PASS_SECONDS + 2.0;
/// As wet as the test planet gets.
const WET: Soaked = Soaked {
    fallen: 0.0,
    wet: 0.1,
};

/// A chunk of flat stone up to [`GROUND`], but where `put` says what's at a
/// voxel, under a sky that lights each column down to the first thing in
/// it that isn't air.
fn land(chunk: IVec3, put: impl Fn(IVec3) -> Option<BlockState>) -> (Chunk, ChunkLight) {
    let size = CHUNK_SIZE as i32;
    let mut voxels = Chunk::filled(BlockState::AIR);
    let mut light = ChunkLight::default();
    for x in 0..size {
        for z in 0..size {
            let mut lit = true;
            for y in (0..size).rev() {
                let local = IVec3::new(x, y, z);
                let ground = if y <= GROUND {
                    block("stone")
                } else {
                    BlockState::AIR
                };
                let state = put(chunk * size + local).unwrap_or(ground);
                if fixture().state(state).is_fluid() {
                    voxels.fill_fluid_at(local, state);
                } else {
                    voxels.set(x as usize, y as usize, z as usize, state);
                }
                lit &= state == BlockState::AIR;
                if lit {
                    light.set_at(local, Light::new(MAX_LIGHT, [0; 3]));
                }
            }
        }
    }
    (voxels, light)
}

/// Every chunk of the land.
fn chunks() -> impl Iterator<Item = IVec3> {
    CHUNKS.flat_map(|x| CHUNKS.map(move |z| IVec3::new(x, 0, z)))
}

/// The test planet at noon, dry but for what `soaked` says has fallen, with
/// what rain leaves, flow and evaporation, and no land yet.
fn bare_app(soaked: Soaked) -> App {
    let mut app = chunk_app(fixture().clone(), Duration::from_millis(50));
    let noon = fixture().planet().unwrap().sky.start_ticks();
    app.insert_resource(WorldTime { ticks: noon })
        .insert_resource(soaked)
        // Nothing dries until a test says so.
        .insert_resource(EvaporationSpeed(0.0))
        .init_resource::<Weather>()
        .init_resource::<Soaking>()
        .init_resource::<Rainfall>()
        .init_resource::<FluidSettings>()
        .init_resource::<FluidStats>()
        .init_resource::<FluidSim>()
        .init_resource::<SeaBalance>()
        .init_resource::<LoadedToWake>()
        .init_resource::<Films>()
        .add_systems(
            Update,
            (
                wake_around_edits,
                note_loaded_chunks,
                wake_loaded_chunks,
                note_films,
                note_loaded,
            )
                .chain(),
        )
        .add_systems(
            FixedUpdate,
            (soak, go_over_chunks, wake_rained, run_flow, evaporate).chain(),
        );
    app
}

/// [`bare_app`] with [`land`].
fn app(soaked: Soaked, put: impl Fn(IVec3) -> Option<BlockState>) -> App {
    let mut app = bare_app(soaked);
    for chunk in chunks() {
        insert_chunk(&mut app, chunk, land(chunk, &put));
    }
    app
}

fn run(app: &mut App, seconds: f32) {
    for _ in 0..(seconds / 0.05) as usize {
        app.update();
    }
}

/// The water in every chunk loaded, by where.
fn water(app: &mut App) -> BTreeMap<[i32; 3], u16> {
    let mut chunks = app.world_mut().query::<(&ChunkCoord, &Chunk)>();
    (chunks.iter(app.world()))
        .flat_map(|(coord, chunk)| {
            chunk.fluids().map(|(index, fluid)| {
                let pos = coord.origin() + Chunk::position_of(index);
                assert_eq!(fluid.kind, block("water"), "{pos}");
                (pos.to_array(), fluid.amount)
            })
        })
        .collect()
}

/// How deep the test's water has to be to spread.
fn film() -> u16 {
    fixture().state(block("water")).fluid.as_ref().unwrap().film
}

fn total(water: &BTreeMap<[i32; 3], u16>) -> u64 {
    water.values().map(|&amount| u64::from(amount)).sum()
}

fn stats(app: &App) -> &FluidStats {
    app.world().resource::<FluidStats>()
}

/// The land gets as wet as `soaked` says, all at once, and a pass goes by.
fn soak_to(app: &mut App, soaked: Soaked) {
    app.insert_resource(soaked);
    run(app, A_PASS);
}

/// Where a square hole, `across` and a block deep, is dug in the middle.
fn hole(across: i32) -> impl Fn(IVec3) -> Option<BlockState> {
    move |pos| {
        let from = pos - IVec3::new(20, GROUND, 20);
        let within = (0..across).contains(&from.x) && (0..across).contains(&from.z);
        (within && from.y == 0).then_some(BlockState::AIR)
    }
}

#[test]
fn puddles_cover_their_share_of_level_ground_and_lie_still() {
    let mut app = app(WET, |_| None);
    run(&mut app, 1.0);
    let puddles = water(&mut app);
    assert!(puddles.values().all(|&amount| amount == film() - 1));
    assert!(puddles.keys().all(|pos| pos[1] == GROUND + 1));
    // (Two blocks at the edge of what's loaded hold none.)
    let share = puddles.len() as f32 / (44.0 * 44.0);
    assert!((0.15..0.35).contains(&share), "{share} of it");
    assert_eq!(stats(&app).rained, total(&puddles));
    assert_eq!(stats(&app).stepped, 0, "flow has nothing to do");

    // Nor does it when it looks at them.
    app.world_mut()
        .run_system_once(|mut sim: ResMut<FluidSim>, cells: WorldCells| {
            for x in 0..48 {
                for z in 0..48 {
                    let pos = IVec3::new(x, GROUND + 1, z);
                    sim.sim.wake_around(&cells, pos);
                }
            }
        })
        .unwrap();
    run(&mut app, 2.0);
    assert_eq!(stats(&app).active, 0);
    assert_eq!(water(&mut app), puddles);
}

#[test]
fn puddles_spread_as_it_rains_and_shrink_as_they_dry() {
    let mut app = app(Soaked::default(), |_| None);
    run(&mut app, 1.0);
    assert!(water(&mut app).is_empty());

    let mut last = BTreeMap::new();
    for wet in [0.03, 0.06, 0.1] {
        soak_to(&mut app, Soaked { fallen: 0.0, wet });
        let now = water(&mut app);
        assert!(now.len() > last.len());
        assert!(last.keys().all(|pos| now.contains_key(pos)), "none moved");
        last = now;
    }
    let rained = stats(&app).rained;
    assert_eq!(rained, total(&last));
    for wet in [0.06, 0.03] {
        soak_to(&mut app, Soaked { fallen: 0.0, wet });
        let now = water(&mut app);
        assert!(now.len() < last.len());
        assert!(now.iter().all(|(pos, amount)| last[pos] == *amount));
        last = now;
    }
    soak_to(&mut app, Soaked::default());
    assert!(water(&mut app).is_empty());
    assert_eq!(stats(&app).rained, rained);
    assert_eq!(stats(&app).evaporated, rained, "all of it counted");
}

/// Rain and sun, as the weather and the daylight have them.
#[test]
fn the_land_gets_wet_in_the_rain_and_dries_after() {
    let mut app = app(Soaked::default(), |_| None);
    app.insert_resource(EvaporationSpeed(1.0))
        .insert_resource(Weather {
            kind: None,
            rain: 1.0,
            until: None,
        });
    // At 0.005 blocks a second, as wet as it gets in 20.
    run(&mut app, 40.0);
    let soaked = *app.world().resource::<Soaked>();
    assert!((soaked.fallen - 0.2).abs() < 0.001, "{soaked:?}");
    assert_eq!(soaked.wet, 0.1, "and no wetter");
    let wet = water(&mut app);
    assert!(!wet.is_empty());

    app.insert_resource(Weather::default())
        .insert_resource(EvaporationSpeed(20.0));
    run(&mut app, 10.0);
    let halfway = *app.world().resource::<Soaked>();
    assert_eq!(halfway.fallen, soaked.fallen);
    assert!((0.04..0.06).contains(&halfway.wet), "{halfway:?}");
    // Those left are as deep as ever: they don't thin a film at a time.
    app.insert_resource(EvaporationSpeed(0.0));
    run(&mut app, A_PASS);
    let left = water(&mut app);
    assert!(!left.is_empty() && left.len() < wet.len());
    assert!(left.iter().all(|(pos, amount)| wet[pos] == *amount));

    app.insert_resource(EvaporationSpeed(20.0));
    run(&mut app, 20.0 + A_PASS);
    assert!(water(&mut app).is_empty());
    assert_eq!(stats(&app).evaporated, stats(&app).rained);
}

/// The same land, whether it was simulated, frozen, or not even loaded as
/// it rained.
#[test]
fn the_land_is_as_wet_wherever_anyone_was() {
    let dug = hole(4);
    let wet = Soaked {
        fallen: 0.3,
        wet: 0.1,
    };
    let mut near = app(Soaked::default(), &dug);
    run(&mut near, 1.0);
    for step in 1..=3 {
        let share = f64::from(step) / 3.0;
        soak_to(
            &mut near,
            Soaked {
                fallen: wet.fallen * share,
                wet: wet.wet * share,
            },
        );
    }
    let expected = water(&mut near);
    assert!(expected.values().any(|&amount| amount > 200), "the hole");
    assert!(expected.len() > 100, "puddles");

    let mut frozen = app(Soaked::default(), &dug);
    frozen.insert_resource(FrozenChunks::of(chunks().filter(|chunk| chunk.x > 0)));
    run(&mut frozen, 1.0);
    soak_to(&mut frozen, wet);
    assert_eq!(water(&mut frozen), expected);

    let mut after = app(wet, &dug);
    run(&mut after, 1.0);
    assert_eq!(water(&mut after), expected);
}

/// A chunk that was away has dried when it loads, if the land has, and is
/// left as it was if the land's as wet as when it went.
#[test]
fn a_chunk_away_catches_up_when_it_loads() {
    let mut app = app(WET, |_| None);
    run(&mut app, 1.0);
    let wet = water(&mut app);
    let rained = stats(&app).rained;
    let away = IVec3::new(1, 0, 1);
    let light = land(away, |_| None).1;
    let saved = unload_chunk(&mut app, away);
    insert_chunk(&mut app, away, (saved, light.clone()));
    run(&mut app, 1.0);
    assert_eq!(water(&mut app), wet);
    assert_eq!(stats(&app).rained, rained);

    let saved = unload_chunk(&mut app, away);
    soak_to(&mut app, Soaked::default());
    assert!(water(&mut app).is_empty());
    insert_chunk(&mut app, away, (saved, light));
    run(&mut app, 1.0);
    assert!(water(&mut app).is_empty());
    assert_eq!(stats(&app).evaporated, rained);
}

#[test]
fn a_hollow_rises_with_the_rain_up_to_its_depth() {
    let mut app = app(Soaked::default(), hole(4));
    run(&mut app, 1.0);
    let hollow = |app: &mut App| -> Vec<u16> {
        let water = water(app);
        (0..16)
            .map(|i| {
                let pos = [20 + i % 4, GROUND, 20 + i / 4];
                water.get(&pos).copied().unwrap_or(0)
            })
            .collect()
    };
    let fallen = |fallen| Soaked { fallen, wet: 0.0 };
    // It rises a film's depth at a time.
    let film = film();
    soak_to(&mut app, fallen(0.13));
    assert_eq!(hollow(&mut app), [2 * film; 16]);
    soak_to(&mut app, fallen(0.4));
    assert_eq!(hollow(&mut app), [6 * film; 16]);
    soak_to(&mut app, fallen(5.0));
    assert_eq!(hollow(&mut app), [500; 16], "half a block, as it says");
    soak_to(&mut app, fallen(10.0));
    assert_eq!(hollow(&mut app), [500; 16]);
    assert_eq!(stats(&app).rained, 500 * 16);
    assert_eq!(stats(&app).evaporated, 0);

    // What's bailed out isn't put back, but by rain that falls after.
    app.world_mut()
        .run_system_once(|mut voxels: Voxels| {
            for i in 0..16 {
                let pos = IVec3::new(20 + i % 4, GROUND, 20 + i / 4);
                voxels.set_fluid(pos, None);
            }
        })
        .unwrap();
    run(&mut app, A_PASS);
    assert_eq!(hollow(&mut app), [0; 16]);
    soak_to(&mut app, fallen(10.13));
    let risen = hollow(&mut app);
    assert!(
        risen
            .iter()
            .all(|&amount| (film..=3 * film).contains(&amount))
    );
}

/// A hollow over a border fills as deep, whichever side of it is gone over
/// first and flows into the other.
#[test]
fn a_hollow_over_a_border_fills_as_deep() {
    let mut app = bare_app(Soaked {
        fallen: 5.0,
        wet: 0.0,
    });
    // Four across, half on each side.
    let hollow = |pos: IVec3| {
        let dug = (14..18).contains(&pos.x) && (20..24).contains(&pos.z);
        (dug && pos.y == GROUND).then_some(BlockState::AIR)
    };
    let late = IVec3::new(1, 0, 1);
    for chunk in chunks() {
        insert_chunk(&mut app, chunk, land(chunk, hollow));
    }
    let map = app.world().resource::<ChunkMap>();
    let late = map.get(ChunkCoord(late)).unwrap();
    app.world_mut().entity_mut(late).insert(AwaitingNeighbours);
    run(&mut app, 3.0);
    let first = water(&mut app);
    assert_eq!(total(&first), 500 * 8, "its half, in all of it");
    assert_eq!(first.len(), 16);
    // More rain tops its half up, and flows into the other too.
    soak_to(
        &mut app,
        Soaked {
            fallen: 10.0,
            wet: 0.0,
        },
    );
    let mut entity = app.world_mut().entity_mut(late);
    entity.remove::<AwaitingNeighbours>();
    run(&mut app, 3.0);
    let both = water(&mut app);
    // (A share is rounded down.)
    assert!((500 * 16 - 16..=500 * 16).contains(&total(&both)));
    assert!(both.values().all(|amount| amount.abs_diff(500) <= 5));
}

/// Water that isn't rain's counts towards its depth too.
#[test]
fn a_hollow_with_water_in_it_fills_no_deeper() {
    for (poured, after) in [(400, 500), (900, 900)] {
        let mut app = app(Soaked::default(), hole(4));
        run(&mut app, 1.0);
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                for i in 0..16 {
                    let pos = IVec3::new(20 + i % 4, GROUND, 20 + i / 4);
                    voxels.set_fluid(pos, VoxelFluid::of(block("water"), poured));
                }
            })
            .unwrap();
        let fallen = Soaked {
            fallen: 5.0,
            wet: 0.0,
        };
        soak_to(&mut app, fallen);
        let filled = water(&mut app);
        assert_eq!(filled.len(), 16);
        assert!(filled.values().all(|&amount| amount == after), "{filled:?}");
    }
}

/// Nor over a border in frozen land, where it can't level.
#[test]
fn a_frozen_hollow_with_water_in_it_fills_level() {
    let mut app = bare_app(Soaked {
        fallen: 5.0,
        wet: 0.0,
    });
    app.insert_resource(FrozenChunks::of(chunks()));
    let dug = |pos: IVec3| (14..18).contains(&pos.x) && (20..24).contains(&pos.z);
    for coord in chunks() {
        let hollow = |pos: IVec3| (dug(pos) && pos.y == GROUND).then_some(BlockState::AIR);
        let (mut chunk, light) = land(coord, hollow);
        for x in 0..16 {
            for z in 0..16 {
                let local = IVec3::new(x, GROUND, z);
                if dug(coord * CHUNK_SIZE as i32 + local) {
                    let poured = VoxelFluid::of(block("water"), 400);
                    chunk.start_fluid_at(local, poured, FULL_FLUID);
                }
            }
        }
        insert_chunk(&mut app, coord, (chunk, light));
    }
    run(&mut app, 2.0);
    let filled = water(&mut app);
    assert_eq!(filled.len(), 16);
    assert!(filled.values().all(|&amount| amount == 500), "{filled:?}");
}

/// A chunk with a hollow that reaches into land not loaded yet waits for
/// it, rather than going without.
#[test]
fn a_hollow_reaching_past_whats_loaded_waits() {
    let mut app = bare_app(Soaked {
        fallen: 5.0,
        wet: 0.0,
    });
    // A trench over all three chunks.
    let trench = |pos: IVec3| {
        let dug = (4..44).contains(&pos.x) && pos.z == 20;
        (dug && pos.y == GROUND).then_some(BlockState::AIR)
    };
    for chunk in chunks().filter(|chunk| chunk.x < 2) {
        let entity = insert_chunk(&mut app, chunk, land(chunk, trench));
        if chunk.x == 1 {
            app.world_mut()
                .entity_mut(entity)
                .insert(AwaitingNeighbours);
        }
    }
    run(&mut app, 2.0);
    assert!(water(&mut app).is_empty());
    for chunk in chunks().filter(|chunk| chunk.x == 2) {
        insert_chunk(&mut app, chunk, land(chunk, trench));
    }
    let mut waiting = app
        .world_mut()
        .query_filtered::<Entity, With<AwaitingNeighbours>>();
    let waiting: Vec<Entity> = waiting.iter(app.world()).collect();
    for entity in waiting {
        let mut entity = app.world_mut().entity_mut(entity);
        entity.remove::<AwaitingNeighbours>();
    }
    run(&mut app, 5.0);
    let filled = water(&mut app);
    assert_eq!(filled.len(), 40);
    assert_eq!(total(&filled), 500 * 40);
}

/// Nothing piles up on a planet it never rains on.
#[test]
fn a_dry_planet_notes_no_chunks() {
    let mut app = bare_app(WET);
    let mut content = app.world().resource::<Content>().clone();
    content.planets[0].weather = None;
    app.insert_resource(content);
    for chunk in chunks() {
        insert_chunk(&mut app, chunk, land(chunk, |_| None));
    }
    run(&mut app, 1.0);
    assert!(water(&mut app).is_empty());
    assert!(app.world().resource::<Soaking>().loaded.is_empty());
}

#[test]
fn rain_leaves_nothing_on_slopes_or_beside_water_or_under_a_roof() {
    // Steps two blocks wide, down to the east, over the west; a pond in
    // the middle; and a roof over the east.
    let mut app = app(
        Soaked {
            fallen: 1.0,
            wet: 0.1,
        },
        |pos| match pos.x {
            0..12 if pos.y > GROUND - pos.x / 2 => Some(BlockState::AIR),
            // Bigger than a hollow.
            16..32 if pos.y == GROUND => Some(block("water")),
            32.. if pos.y == GROUND + 4 => Some(block("stone")),
            _ => None,
        },
    );
    run(&mut app, 2.0);
    let water = water(&mut app);
    let on = |from: i32, to: i32| {
        water
            .iter()
            .filter(move |(p, _)| (from..to).contains(&p[0]))
    };
    assert_eq!(on(0, 10).count(), 0, "on the steps");
    assert!(on(10, 12).count() > 0, "at the foot of them");
    assert_eq!(on(12, 14).count(), 0, "at an edge");
    assert_eq!(on(16, 32).count(), 16 * 48, "on the pond");
    assert!(on(16, 32).all(|(pos, &amount)| pos[1] == GROUND && amount == FULL_FLUID));
    assert!(on(32, 48).count() > 0, "on the roof");
    assert!(on(32, 48).all(|(pos, _)| pos[1] == GROUND + 5));
}

#[test]
fn puddles_lie_under_leaves_and_grass_but_not_on_leaves() {
    let bare = {
        let mut app = app(WET, |_| None);
        run(&mut app, 1.0);
        water(&mut app)
    };
    let mut app = app(WET, |pos| match pos.x {
        ..24 if pos.y == GROUND + 4 => Some(block("leaves")),
        _ => None,
    });
    run(&mut app, 1.0);
    assert_eq!(water(&mut app), bare);
}

/// Drops land there instead (`rain`), and react.
#[test]
fn no_rain_is_left_against_lava() {
    // In a corner of a hollow, on its floor; frozen, so it doesn't flow.
    let lava = IVec3::new(20, GROUND, 20);
    let dug = hole(4);
    let wet = Soaked {
        fallen: 5.0,
        wet: 0.0,
    };
    let mut app = app(wet, |pos| {
        let dug = dug(pos);
        if pos == lava {
            Some(block("lava"))
        } else {
            dug
        }
    });
    app.insert_resource(FrozenChunks::of(chunks()));
    run(&mut app, 2.0);
    let held = app
        .world_mut()
        .run_system_once(|voxels: Voxels| -> Vec<(IVec3, VoxelFluid)> {
            (0..16)
                .map(|i| IVec3::new(20 + i % 4, GROUND, 20 + i / 4))
                .filter_map(|pos| Some((pos, voxels.get_with_fluid(pos)?.1?)))
                .collect()
        })
        .unwrap();
    for (pos, fluid) in &held {
        if *pos == lava {
            assert_eq!(*fluid, VoxelFluid::of(block("lava"), FULL_FLUID).unwrap());
        } else {
            assert_eq!(*fluid, VoxelFluid::of(block("water"), 500).unwrap());
            assert!((*pos - lava).abs().element_sum() > 1, "{pos} is beside it");
        }
    }
    assert_eq!(held.len(), 14, "all but the two beside it");
}

/// Going over the land costs a share of it a tick, none of it at once.
#[test]
fn the_land_is_gone_over_a_little_at_a_time() {
    let mut app = app(Soaked::default(), |_| None);
    run(&mut app, 1.0);
    app.insert_resource(WET);
    let wet_chunks = |app: &mut App| {
        let mut chunks = app.world_mut().query::<&Chunk>();
        (chunks.iter(app.world()))
            .filter(|chunk| chunk.rain != RainHad::default())
            .count()
    };
    run(&mut app, PASS_SECONDS / 2.0);
    assert!((3..=6).contains(&wet_chunks(&mut app)));
    run(&mut app, PASS_SECONDS / 2.0 + 1.0);
    assert_eq!(wet_chunks(&mut app), 9);
}

/// Puddles are where the planet's seed puts them, the share it says.
#[test]
fn puddles_are_as_common_as_they_say() {
    let puddles = Puddles {
        cover: 0.12,
        after: 0.15,
        spacing: 7.0,
    };
    let (one, other) = (Patches::new(1, puddles), Patches::new(2, puddles));
    let columns = || (0..200).flat_map(|x| (0..200).map(move |z| IVec2::new(x - 100, z - 100)));
    let share = |patches: &Patches, steps: u8| {
        let under = columns().filter(|&column| patches.from(column) <= steps);
        under.count() as f32 / 40_000.0
    };
    for patches in [&one, &other] {
        let most = share(patches, SPREADS);
        assert!((0.09..0.15).contains(&most), "{most}");
        let half = share(patches, SPREADS / 2);
        assert!((0.04..0.08).contains(&half), "{half}");
        assert_eq!(share(patches, 0), 0.0);
    }
    assert!(columns().any(|column| one.from(column) != other.from(column)));
}

/// In a generated world: the land a player walks to is as wet as if they'd
/// been there all along.
#[test]
fn a_world_is_as_wet_where_nobody_was() {
    let here = Vec3::new(8.0, 40.0, 8.0);
    let there = here + Vec3::X * 160.0;
    // On most of the level ground: there's little of it in the hills.
    let mut content = fixture().clone();
    let climate = content.planets[0].weather.as_mut().unwrap();
    climate.puddles.as_mut().unwrap().cover = 0.9;
    let world = |home| {
        world_app(content.clone())
            .plugins(FluidPlugin)
            .resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                50,
            )))
            .resource(WorldTime {
                ticks: fixture().planet().unwrap().sky.start_ticks(),
            })
            // Room for hills over and under it.
            .resource(StreamingSettings {
                radius: 2,
                above: 3,
                below: 3,
                surface: 0,
                ..default()
            })
            .home(home)
            .build()
    };
    let wet = Soaked {
        fallen: 0.4,
        wet: 0.1,
    };
    // By no more than evaporation dries in a test.
    let soaked = |app: &mut App| {
        app.insert_resource(EvaporationSpeed(0.0));
        soak_to(app, wet);
    };
    let mut stayed = world(there);
    soaked(&mut stayed);
    let mut came = world(here);
    soaked(&mut came);
    move_loader(&mut came, there);
    run(&mut came, 3.0);

    // What rain left, round the middle of what's loaded.
    let middle = ChunkCoord::split(there.as_ivec3()).0.0;
    let rain = |app: &mut App| -> BTreeMap<[i32; 3], u16> {
        let mut chunks = app.world_mut().query::<(&ChunkCoord, &Chunk)>();
        (chunks.iter(app.world()))
            .filter(|(coord, _)| (coord.0 - middle).xz().abs().max_element() <= 1)
            .flat_map(|(coord, chunk)| {
                chunk.fluids().map(|(index, fluid)| {
                    let pos = coord.origin() + Chunk::position_of(index);
                    (pos.to_array(), fluid.amount)
                })
            })
            .collect()
    };
    let (stayed_wet, came_wet) = (rain(&mut stayed), rain(&mut came));
    let puddles = stayed_wet
        .values()
        .filter(|&&amount| amount == film() - 1)
        .count();
    assert!(puddles > 20, "{puddles} puddles of {}", stayed_wet.len());
    assert_eq!(came_wet, stayed_wet);
}

#[test]
fn a_plot_intercepts_the_fallen_water_once_only_while_exposed() {
    use crate::block_entity::BlockEntity;
    use defaria_core::{block_entity::BlockEntityPart, machine::Tanks};
    let plot = block("test_plot");
    let low = IVec3::new(20, GROUND, 20);
    let high = low + IVec3::Y * 3;
    let mut app = app(Soaked::default(), |pos| {
        [low, high].contains(&pos).then_some(plot)
    });
    app.add_systems(FixedUpdate, collect.after(soak));
    app.world_mut().resource_mut::<Weather>().rain = 1.0;
    let [below, above] = [low, high].map(|pos| {
        app.world_mut()
            .spawn((BlockEntity { pos }, Tanks::new(plot, fixture()).unwrap()))
            .id()
    });
    run(&mut app, A_PASS);
    let held = |app: &App, id| app.world().get::<Tanks>(id).unwrap().total("fixture:water");
    assert_eq!(held(&app, below), 0);
    let fallen = app.world().resource::<Soaked>().fallen;
    let amount = (fallen * f64::from(FULL_FLUID)) as u64;
    assert!(amount > 0);
    assert_eq!(held(&app, above), amount.min(100));
    let wet = water(&mut app);
    assert!(!wet.contains_key(&(high + IVec3::Y).to_array()));
    assert_eq!(stats(&app).rained, total(&wet) + held(&app, above));
    app.world_mut().insert_resource(Weather::default());
    run(&mut app, 1.0);
    assert_eq!(held(&app, above), amount.min(100));
}
