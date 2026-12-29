//! The fog through the whole game: whatever's inside it is drawn, every
//! frame, while the world loads after a jump and while the player flies
//! on, so nothing pops in where it can be seen; and once the world has
//! loaded, the fog stays open.

use bevy::{ecs::system::RunSystemOnce, prelude::*};
use defaria_client::{
    fly_camera::EyeView,
    fog::{ChunkFog, FogShape, LoadedLand},
    meshing::{Meshed, testing::finish_mesh_tasks},
    net::UnderTheLand,
};
use defaria_core::{
    content::BlockState,
    streaming::{Reach, StreamingSettings},
    world::{AwaitingNeighbours, CHUNK_SIZE, Chunk, ChunkCoord, ChunkMap},
};
use defaria_server::streaming::{
    ChunkLoader, Chunks, finish_loads,
    underground::{LINGER_SECONDS, UnderTheSky},
};

use crate::headless::{Script, run_more, runner::ScriptRunner, server, test_game};

/// What the player's loader reaches on the server: wider underground.
fn players_reach(app: &mut App) -> Reach {
    let settings = app.world().resource::<StreamingSettings>().clone();
    let server = server(app);
    let mut loaders = server.query::<&ChunkLoader>();
    let loader = loaders
        .iter(server)
        .find(|loader| loader.reach.is_none())
        .expect("the player's loader");
    loader.reach_with(&settings)
}

/// Chunks the server loads around the camera (its land, and the box but
/// for its edge), in columns inside the fog,
/// that the client hasn't drawn: missing, or loaded and not meshed (but
/// for all air, and those waiting on a neighbour the server never loads).
/// Under the sky, with the eyes out of the land, but for chunks under the
/// land too, which can't be seen from there.
fn undrawn_in_fog(app: &mut App) -> Vec<IVec3> {
    let settings = app.world().resource::<StreamingSettings>().clone();
    let local = app
        .world_mut()
        .query_filtered::<&GlobalTransform, With<EyeView>>()
        .single(app.world())
        .unwrap()
        .translation();
    let camera = app
        .world_mut()
        .run_system_once(move |origin: defaria_client::origin::Origin| origin.world(local))
        .unwrap();

    let fog = *app.world().resource::<ChunkFog>();
    let end = fog.scale * fog.shape.sideways;
    let center = ChunkCoord::split(camera.floor().as_ivec3()).0.0;
    // The box the fog goes by: under the sky the one the client was last
    // told of, underground the one it closes in to (what the server has
    // said is all there).
    let told = app.world().resource::<LoadedLand>().now;
    let radius = match fog.under {
        0.0 => told.map_or(settings.radius, |now| now.box_radius),
        _ => fog.boxed.floor() as i32,
    };
    let reach = Reach {
        radius,
        ..settings.reach()
    };
    let window = server(app)
        .resource::<Chunks>()
        .player_window(reach, center);
    let wanted: bevy::platform::collections::HashSet<IVec3> = window.iter().copied().collect();
    let size = CHUNK_SIZE as f64;
    let world = app.world();
    let map = world.resource::<ChunkMap>();
    let under_the_land = |chunk: IVec3| {
        map.get(ChunkCoord(chunk))
            .is_some_and(|entity| world.entity(entity).contains::<UnderTheLand>())
    };
    // As the fog goes by: until the eyes are all the way underground.
    let above_the_land = fog.under < 1.0 && !under_the_land(center);
    wanted
        .iter()
        .copied()
        // The box around the player moves with it, under the land too:
        // the chunks its edge takes in are out of sight, in the rock, or
        // in the land's bands.
        .filter(|&chunk| {
            let offset = chunk - center;
            !reach.reaches(offset, 0) || reach.reaches(offset, -2)
        })
        .filter(|&chunk| !(above_the_land && under_the_land(chunk)))
        .filter(|chunk| {
            let low = chunk.xz().as_dvec2() * size;
            let nearest = camera.xz().clamp(low, low + size);
            nearest.distance(camera.xz()) < f64::from(end)
        })
        .filter(|&chunk| {
            let Some(entity) = map.get(ChunkCoord(chunk)) else {
                return true;
            };
            let entity = world.entity(entity);
            if entity.contains::<Meshed>() {
                return false;
            }
            let air = entity
                .get::<Chunk>()
                .is_some_and(|c| c.voxels().uniform() == Some(BlockState::AIR));
            let never = entity.contains::<AwaitingNeighbours>()
                && ChunkCoord(chunk)
                    .neighbours()
                    .any(|n| !wanted.contains(&n.0));
            !(air || never)
        })
        .collect()
}

/// How long the player's eyes have been under the sky, in seconds, as the
/// server counts it to narrow the box again.
fn under_the_sky(app: &mut App) -> f32 {
    let server = server(app);
    let mut loaders = server.query::<&UnderTheSky>();
    loaders.single(server).unwrap().0
}

/// Asserts the fog stayed open, but for a sliver: crossing into a chunk,
/// the land at its edge comes a few frames later. For [`run_keeping_up`],
/// where it never comes later than that because the machine is busy.
fn assert_stays_open(scales: &[f32]) {
    let least = scales.iter().copied().fold(1.0, f32::min);
    assert!(least > 0.99, "it closed in to {least}: {scales:?}");
}

/// Runs `script` a frame at a time, checking that nothing inside the fog
/// is missing each frame; returns the fog's scale each frame. The world
/// loads as fast as the machine does it, however many frames that takes.
fn run_checking(app: &mut App, script: &str) -> Vec<f32> {
    run_with(app, script, false)
}

/// [`run_checking`], with the world keeping up with the frames: chunks
/// load and mesh on other threads, and each frame waits for those under
/// way. Frames here take as long as they take, not a 60th of a second, so
/// on a busy machine a script would otherwise fly much faster than any
/// player past land still loading, which the fog rightly closes in to.
fn run_keeping_up(app: &mut App, script: &str) -> Vec<f32> {
    run_with(app, script, true)
}

fn run_with(app: &mut App, script: &str, keep_up: bool) -> Vec<f32> {
    let script = Script::parse(script).unwrap();
    app.world_mut()
        .resource_mut::<ScriptRunner>()
        .commands
        .extend(script.commands);
    let mut scales = Vec::new();
    while !app.world().resource::<ScriptRunner>().finished() {
        app.update();
        if keep_up {
            finish_loads(server(app));
            finish_mesh_tasks(app.world_mut());
        }
        let undrawn = undrawn_in_fog(app);
        let fog = *app.world().resource::<ChunkFog>();
        let settings = app.world().resource::<StreamingSettings>().clone();
        let near = FogShape::new(&StreamingSettings { far: 0, ..settings });
        if fog.far {
            // Out to the distant land only once it has all come.
            let mut far_lands = server(app).query::<&defaria_server::far::FarLand>();
            let server = server(app);
            assert!(
                far_lands.iter(server).all(|far| far.done()),
                "frame {}: open to distant land still coming",
                scales.len()
            );
        } else {
            assert!(
                fog.scale * fog.shape.sideways <= near.sideways * 1.001,
                "frame {}: past the chunks before the distant land came ({fog:?})",
                scales.len()
            );
        }
        // The fog's at its least: there's nothing nearer to show. Out
        // to the distant land, it's under that.
        if fog.scale > defaria_client::fog::MIN_SCALE && !fog.far {
            assert!(
                undrawn.is_empty(),
                "frame {}: {undrawn:?} inside the fog ({fog:?})",
                scales.len()
            );
        }
        scales.push(fog.scale);
        assert!(scales.len() < 20_000, "the script never finished");
    }
    scales
}

#[test]
fn nothing_pops_in_inside_the_fog() {
    let mut app = test_game(Script::parse("wait 1\n").unwrap());
    let settings = StreamingSettings {
        far: 0,
        ..StreamingSettings::out_to(6)
    };
    app.insert_resource(settings.clone());
    run_more(&mut app, "camera 8.5 60 8.5 0 0\nsettle\n");
    // A jump: it closes in, then opens as the land comes, never past it.
    let scales = run_checking(&mut app, "camera 3000.5 60 -2000.5 0 0\nsettle\n");
    assert_eq!(*scales.last().unwrap(), 1.0, "it opened all the way");
    assert_eq!(
        app.world().resource::<ChunkFog>().shape,
        FogShape::new(&settings)
    );
    // Opening, it doesn't close again (more than a meshing hiccup): the
    // land loads nearest first.
    let least = (0..scales.len())
        .min_by(|&a, &b| scales[a].total_cmp(&scales[b]))
        .unwrap();
    for pair in scales[least..].windows(2) {
        assert!(pair[1] > pair[0] - 0.05, "{pair:?}");
    }
    // Flying on over loaded land and beyond, nothing pops in either.
    run_checking(&mut app, "hold MouseLeft 1\nhold KeyW 240\n");
}

/// Crossing chunks back and forth in a loaded world, the fog doesn't
/// move at all.
#[test]
fn the_fog_holds_still_crossing_chunks() {
    let mut app = test_game(Script::parse("wait 1\n").unwrap());
    app.insert_resource(StreamingSettings {
        far: 0,
        ..StreamingSettings::out_to(6)
    });
    run_more(&mut app, "camera 15.5 60 15.5 0 0\nsettle\n");
    for _ in 0..3 {
        for script in ["camera 16.5 60 16.5 0 0\n", "camera 15.5 60 15.5 0 0\n"] {
            let scales = run_checking(&mut app, &format!("{script}wait 20\n"));
            assert!(scales.iter().all(|&s| s == 1.0), "{scales:?}");
        }
    }
}

/// Moving on over the land into chunks not visited yet, sideways and up
/// and down, the fog stays open: the box of chunks around the player
/// moves with it, and the rock it takes in, buried under the land, is out
/// of sight however near it is sideways.
#[test]
fn the_fog_stays_open_moving_on_over_the_land() {
    let mut app = test_game(Script::parse("wait 1\n").unwrap());
    app.insert_resource(StreamingSettings {
        far: 0,
        ..StreamingSettings::out_to(6)
    });
    run_more(&mut app, "camera 8.5 40 8.5 0 0\nsettle\n");
    let mut script = String::new();
    for step in 1..=6 {
        let x = 8.5 + 16.0 * step as f32;
        // Up a level and back down, then on east.
        let y = if step % 2 == 0 { 40.0 } else { 56.0 };
        script.push_str(&format!("camera {x} {y} 8.5 0 0\nwait 30\n"));
    }
    let scales = run_keeping_up(&mut app, &script);
    assert_stays_open(&scales);
}

/// Jumping over bumps while walking on, the eyes cross a chunk's top and
/// back every few frames while the box around the player is still
/// loading under the land: the server's word on what's loaded counts only
/// the land, so the fog stays open.
#[test]
fn the_fog_stays_open_bobbing_across_a_chunk_top() {
    let mut app = test_game(Script::parse("wait 1\n").unwrap());
    app.insert_resource(StreamingSettings {
        far: 0,
        // Few enough that the box is still loading when the eyes cross
        // back, on any machine, while the land keeps up.
        spawns_per_frame: 6,
        ..StreamingSettings::out_to(6)
    });
    run_more(&mut app, "camera 8.5 47 8.5 0 0\nsettle\n");
    let mut script = String::new();
    // At about a flying player's speed.
    for step in 0..64 {
        let x = 8.5 + 1.0 * step as f32;
        // Either side of the top of chunk level 2, at y 48.
        let y = if step % 2 == 0 { 49.0 } else { 47.0 };
        script.push_str(&format!("camera {x} {y} 8.5 0 0\nwait 4\n"));
    }
    let scales = run_keeping_up(&mut app, &script);
    assert_stays_open(&scales);
}

/// Underground, the server widens the box around the player, and the
/// fog opens out to it once it has loaded, with nothing missing inside;
/// back under the sky, the box narrows again after a while.
#[test]
fn underground_the_box_widens_and_the_fog_with_it() {
    let mut app = test_game(Script::parse("wait 1\n").unwrap());
    let settings = StreamingSettings {
        far: 0,
        underground: 7,
        ..StreamingSettings::out_to(8)
    };
    assert!(settings.radius < settings.underground);
    app.insert_resource(settings.clone());
    run_more(&mut app, "camera 8.5 90 8.5 0 0\nsettle\n");
    assert_eq!(players_reach(&mut app), settings.reach());
    // Deep in the rock: it closes in to the wider box, then opens as it
    // comes, never over a gap.
    let scales = run_checking(&mut app, "camera 8.5 -60 8.5 0 0\nsettle\n");
    assert_eq!(players_reach(&mut app), settings.reach_underground());
    let fog = *app.world().resource::<ChunkFog>();
    assert_eq!(fog.under, 1.0);
    // The box the server says it loads, wider than the settings' radius.
    let boxed = StreamingSettings {
        radius: settings.reach_underground().radius,
        ..settings.clone()
    };
    assert_eq!(fog.shape, FogShape::of(&boxed, true));
    assert_eq!(*scales.last().unwrap(), 1.0, "{fog:?}");
    // The wider box is the client's: a chunk six columns off.
    let far_off = ChunkCoord::split(IVec3::new(8 + 6 * 16, -60, 8)).0;
    assert!(app.world().resource::<ChunkMap>().get(far_off).is_some());
    // Out under the sky again, it narrows once it's been there a while,
    // and no sooner: by the server's count, as the land there can take
    // longer than that to load.
    run_checking(&mut app, "camera 8.5 90 8.5 0 0\nwait 2\n");
    assert!(under_the_sky(&mut app) < 1.0, "just out");
    let mut checks = 0;
    while under_the_sky(&mut app) < LINGER_SECONDS {
        assert_eq!(players_reach(&mut app), settings.reach_underground());
        run_checking(&mut app, "wait 1\n");
        checks += 1;
        assert!(checks < 400, "never under the sky long enough");
    }
    assert_eq!(players_reach(&mut app), settings.reach());
}

/// Settling underground waits for the fog to open out to the wider box
/// too, even where it was fully open to the narrow one before the ring
/// between them came: so what's looked at (or asserted, or in a
/// screenshot) then is the world as it stays.
#[test]
fn settling_underground_waits_for_the_fog_to_widen() {
    let mut app = test_game(Script::parse("wait 1\n").unwrap());
    let narrow = StreamingSettings {
        far: 0,
        underground: 4,
        ..StreamingSettings::out_to(8)
    };
    assert_eq!(narrow.radius, narrow.underground);
    app.insert_resource(narrow.clone());
    run_more(&mut app, "camera 8.5 -60 8.5 0 0\nsettle\n");
    let fog = *app.world().resource::<ChunkFog>();
    assert_eq!((fog.scale, fog.under, fog.boxed), (1.0, 1.0, 4.0));
    // The box widens only now.
    let widen = |world: &mut World| world.resource_mut::<StreamingSettings>().underground = 7;
    widen(app.world_mut());
    widen(server(&mut app));
    run_more(&mut app, "wait 1\nsettle\n");
    let fog = *app.world().resource::<ChunkFog>();
    assert_eq!(fog.shape, FogShape::underground(&narrow, 7.0), "{fog:?}");
    assert_eq!(fog.scale, 1.0);
}

/// Sinking through the ground into the rock, a block at a time as noclip
/// does, the fog narrows to the box smoothly as the eyes go under, rather
/// than snapping in while the wider box loads, and opens out to that once
/// it has.
#[test]
fn sinking_into_the_ground_the_fog_narrows_smoothly() {
    let mut app = test_game(Script::parse("wait 1\n").unwrap());
    let settings = StreamingSettings {
        far: 0,
        underground: 7,
        ..StreamingSettings::out_to(8)
    };
    app.insert_resource(settings.clone());
    run_more(&mut app, "camera 8.5 60 8.5 0 0\nsettle\n");
    let mut script = String::new();
    for y in (0..60).rev() {
        script.push_str(&format!("camera 8.5 {y} 8.5 0 0\nwait 2\n"));
    }
    script.push_str("settle\n");
    let scales = run_keeping_up(&mut app, &script);
    let fog = *app.world().resource::<ChunkFog>();
    assert_eq!(fog.under, 1.0);
    // It narrows by its shape, not by snapping in.
    assert_stays_open(&scales);
    assert_eq!(*scales.last().unwrap(), 1.0);
    assert_eq!(fog.boxed, settings.underground as f32, "{fog:?}");
}

/// Shut in where it stands (no other chunk), the player goes underground
/// and the server widens its box: the fog never opens over the ring that's
/// still coming, though the word on the narrow box said it was all there
/// (`run_checking` checks each frame that nothing in the box the fog goes
/// by is undrawn inside it).
#[test]
fn shut_in_where_it_stands_the_fog_waits_for_the_wider_box() {
    let mut app = test_game(Script::parse("wait 1\n").unwrap());
    let settings = StreamingSettings {
        far: 0,
        underground: 7,
        ..StreamingSettings::out_to(8)
    };
    app.insert_resource(settings.clone());
    run_more(&mut app, "camera 8.5 45 8.5 0 0\nsettle\n");
    let scales = run_checking(
        &mut app,
        "fill 5 41 5 12 50 12 stone\nfill 6 42 6 11 49 11 air\nwait 240\n",
    );
    assert_eq!(players_reach(&mut app), settings.reach_underground());
    assert_eq!(app.world().resource::<ChunkFog>().under, 1.0);
    assert_eq!(*scales.last().unwrap(), 1.0);
}

/// With distant land, a jump past it closes the fog in until the new
/// place's distant land has come, then opens it out to it.
#[test]
fn a_jump_past_the_distant_land_closes_the_fog() {
    let mut app = test_game(Script::parse("wait 1\n").unwrap());
    run_more(&mut app, "distant-land 2\ncamera 8.5 60 8.5 0 0\nsettle\n");
    let settings = StreamingSettings {
        far: app.world().resource::<defaria_client::far::FarLevels>().0,
        ..app.world().resource::<StreamingSettings>().clone()
    };
    assert_eq!(settings.far, 2);
    let scales = run_checking(&mut app, "camera 20000.5 90 -230.5 0 0\nsettle\n");
    assert!(
        scales[..3].iter().all(|&s| s < 1.0),
        "it stayed open over the new place: {scales:?}"
    );
    // Settled, with the last of the distant land's tiles meshing: the fog
    // opens out to it once they're drawn.
    let mut frames = 0;
    while !app.world().resource::<ChunkFog>().far && frames < 600 {
        run_more(&mut app, "wait 1\n");
        frames += 1;
    }
    run_more(&mut app, "settle\n");
    let fog = *app.world().resource::<ChunkFog>();
    // What the fog went by, if it didn't open out to the distant land.
    let loaded = *app.world().resource::<defaria_client::fog::LoadedLand>();
    let meshing = app
        .world_mut()
        .query_filtered::<(), (
            With<defaria_client::far::FarTile>,
            Without<defaria_client::far::FarPieces>,
        )>()
        .iter(app.world())
        .count();
    let mut far_lands = server(&mut app).query::<&defaria_server::far::FarLand>();
    let server = server(&mut app);
    let far: Vec<(bool, u8)> = far_lands
        .iter(server)
        .map(|far| (far.done(), far.levels()))
        .collect();
    let why = format!("{fog:?}, {loaded:?}, {meshing} tiles not drawn yet, server's {far:?}");
    assert_eq!(fog.scale, 1.0, "{why}");
    assert_eq!(fog.shape, FogShape::new(&settings), "{why}");
}
