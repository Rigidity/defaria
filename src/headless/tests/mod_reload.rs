//! Hot reloading mods while a world is played (`mod_reload`).

use bevy::prelude::*;
use defaria_client::{chat::ChatLog, session::GameState};
use defaria_core::{
    content::{BlockState, Content},
    player::{LocalPlayer, Look},
    save::{DataFolder, WorldFolder},
    testing::{temp_folder, test_mods},
    world::{Chunk, ChunkCoord},
};

use crate::{
    headless::{Script, run_more, runner::ScriptRunner, server, test_game},
    mod_reload::reload_content,
};

const STONE: &str = "fixture:stone";
/// Where the test puts its stone: in the air, near the camera.
const POS: IVec3 = IVec3::new(8, 95, 12);

/// The block at `pos` in `world`'s chunks (the client's or the server's).
fn voxel(world: &mut World, pos: IVec3) -> BlockState {
    let (coord, local) = ChunkCoord::split(pos);
    let mut chunks = world.query::<(&ChunkCoord, &Chunk)>();
    chunks
        .iter(world)
        .find(|(c, _)| **c == coord)
        .map_or(BlockState::AIR, |(_, chunk)| chunk.at(local))
}

/// The test mods without the bluebell, which comes before stone, so
/// stone and everything after it are numbered one state lower.
fn without_the_bluebell() -> Content {
    let mut mods = test_mods(&[]);
    let fixture = mods
        .iter_mut()
        .find(|m| m.dir.ends_with("fixture"))
        .unwrap();
    for file in ["blocks/bluebell.json5", "items/bluebell.json5"] {
        assert!(fixture.files.remove(file).is_some(), "no {file}");
    }
    let content = Content::from_mods(mods);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    content
}

/// Where the local player's feet are, and which way it looks.
fn local_feet(app: &mut App) -> (Vec3, Look) {
    let mut players = app
        .world_mut()
        .query_filtered::<(&Transform, &Look), With<LocalPlayer>>();
    let (transform, look) = players.single(app.world()).unwrap();
    (transform.translation, *look)
}

/// In a world on disk: new content restarts the world with it, where the
/// player was. The block placed before comes back as the same block,
/// numbered as the new content numbers it, on both sides.
#[test]
fn reloading_restarts_the_world_with_the_new_content() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    app.insert_resource(WorldFolder(temp_folder("mod-reload")))
        .insert_resource(DataFolder(temp_folder("mod-reload-data")));
    run_more(
        &mut app,
        &format!(
            "camera 8.5 100.5 8.5 70 -40\nsettle\nfill {x} {y} {z} {x} {y} {z} stone\nwait 2",
            x = POS.x,
            y = POS.y,
            z = POS.z,
        ),
    );
    let old = app
        .world()
        .resource::<Content>()
        .default_state(STONE)
        .unwrap();
    assert_eq!(voxel(server(&mut app), POS), old);
    assert_eq!(voxel(app.world_mut(), POS), old);
    let feet = local_feet(&mut app);

    let content = without_the_bluebell();
    let new = content.default_state(STONE).unwrap();
    assert_ne!(new, old, "the test needs stone to be numbered differently");
    reload_content(app.world_mut(), content).unwrap();
    run_more(&mut app, "wait 1\nsettle\nwait 2");

    assert_eq!(
        *app.world().resource::<State<GameState>>().get(),
        GameState::Playing
    );
    for content in [
        app.world().resource::<Content>(),
        crate::headless::server_world(&app).resource::<Content>(),
    ] {
        assert_eq!(content.default_state(STONE), Some(new));
        assert_eq!(content.block_state("fixture:bluebell", &[]), None);
    }
    assert_eq!(voxel(server(&mut app), POS), new);
    assert_eq!(voxel(app.world_mut(), POS), new);
    // Back where it was (it was flying, so it hasn't fallen), looking
    // the same way.
    let (after, look) = local_feet(&mut app);
    assert!(after.distance(feet.0) < 0.5);
    assert!(
        (look.yaw - feet.1.yaw).abs() < 1e-5,
        "{look:?} {:?}",
        feet.1
    );
    assert!(
        (look.pitch - feet.1.pitch).abs() < 1e-5,
        "{look:?} {:?}",
        feet.1
    );
    let log = app.world().resource::<ChatLog>();
    assert!(
        log.lines
            .iter()
            .any(|(line, _)| line.text == "Mods reloaded"),
        "{:?}",
        log.lines
    );
}

/// A world kept in memory has nowhere to come back from: it plays on
/// with the content it has.
#[test]
fn a_world_in_memory_keeps_its_content() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    run_more(&mut app, "wait 1");
    let before = app.world().resource::<Content>().fingerprint();
    assert!(reload_content(app.world_mut(), without_the_bluebell()).is_err());
    run_more(&mut app, "wait 2");
    assert_eq!(app.world().resource::<Content>().fingerprint(), before);
    assert_eq!(server(&mut app).resource::<Content>().fingerprint(), before);
}

/// At the menu, the new content just takes the old one's place.
#[test]
fn at_the_menu_the_content_is_replaced() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    run_more(&mut app, "wait 1");
    app.world_mut()
        .resource_mut::<NextState<GameState>>()
        .set(GameState::Menu);
    app.update();
    let content = without_the_bluebell();
    let fingerprint = content.fingerprint();
    reload_content(app.world_mut(), content).unwrap();
    assert_eq!(app.world().resource::<Content>().fingerprint(), fingerprint);
}

/// Copies the folder `from` into `to`, as it is.
fn copy_folder(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Runs `script` on `app`, then steps it until `done`, for at most ten
/// seconds of real time (the watcher looks at the files by the clock, not
/// by frames), its script waiting meanwhile: one that ends exits the
/// game, stopping its server.
fn play_until(app: &mut App, script: &str, mut done: impl FnMut(&mut App) -> bool) {
    let script = Script::parse(&format!("{script}\nwait 1000000")).unwrap();
    app.world_mut()
        .resource_mut::<ScriptRunner>()
        .commands
        .extend(script.commands);
    let start = std::time::Instant::now();
    while !done(app) {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(10),
            "it never happened"
        );
        app.update();
    }
}

fn chat_says(app: &App, start: &str) -> bool {
    app.world()
        .resource::<ChatLog>()
        .lines
        .iter()
        .any(|(line, _)| line.text.starts_with(start))
}

/// Through the watcher, on a copy of the test mods: a broken file is
/// reported and changes nothing; fixing it and removing a block reloads
/// the world with the block gone.
#[test]
fn editing_the_mods_on_disk_reloads_them() {
    let mods = temp_folder("mod-reload-watched").join("mods");
    copy_folder(
        &defaria_core::content::assets_dir().join(defaria_core::content::TEST_MODS_DIR),
        &mods,
    );
    let mut app = test_game(Script::parse("wait 1").unwrap());
    // An absolute folder reads as it is, wherever `assets/` is.
    app.insert_resource(defaria_core::content::ModsFolder(
        mods.to_string_lossy().into_owned(),
    ))
    .insert_resource(crate::mod_reload::WatchMods)
    .insert_resource(WorldFolder(temp_folder("mod-reload-watched-world")))
    .insert_resource(DataFolder(temp_folder("mod-reload-watched-data")));
    let fill = format!(
        "camera 8.5 100.5 8.5 0 -60\nsettle\nfill {x} {y} {z} {x} {y} {z} stone",
        x = POS.x,
        y = POS.y,
        z = POS.z,
    );
    let old = app
        .world()
        .resource::<Content>()
        .default_state(STONE)
        .unwrap();
    play_until(&mut app, &fill, |app| voxel(app.world_mut(), POS) == old);
    let before = app.world().resource::<Content>().fingerprint();

    let block = mods.join("fixture/blocks/bluebell.json5");
    std::fs::write(&block, "{ this isn't json5").unwrap();
    play_until(&mut app, "", |app| chat_says(app, "Mods not reloaded"));
    assert_eq!(app.world().resource::<Content>().fingerprint(), before);

    std::fs::remove_file(&block).unwrap();
    std::fs::remove_file(mods.join("fixture/items/bluebell.json5")).unwrap();
    let new = without_the_bluebell().default_state(STONE).unwrap();
    assert_ne!(new, old);
    // The stone comes back, as the new content numbers it.
    play_until(&mut app, "", |app| {
        chat_says(app, "Mods reloaded") && voxel(app.world_mut(), POS) == new
    });
    assert_eq!(voxel(server(&mut app), POS), new);
    for content in [
        app.world().resource::<Content>(),
        crate::headless::server_world(&app).resource::<Content>(),
    ] {
        assert_eq!(content.block_state("fixture:bluebell", &[]), None);
        assert_eq!(content.default_state(STONE), Some(new));
    }
}
