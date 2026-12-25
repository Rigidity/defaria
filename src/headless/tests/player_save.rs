//! The player saved with the world, by their install's id.

use bevy::prelude::*;
use defaria_client::{chat::ChatLog, session::GameState};
use defaria_core::{
    content::{Content, fixture},
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    inventory::Inventory,
    player::{LocalPlayer, Look, START_POSITION, START_TARGET},
    save::{DataFolder, WorldFolder},
    streaming::StreamingSettings,
    testing::{MAX_WEIGHT, temp_folder},
};
use defaria_server::{inventory::player::KeepSavedPlayer, save::player as file};

use crate::{
    headless::{HeadlessPlugin, Script, default_plugins, run_more, server, settle, test_game},
    identity::LocalIdentity,
};

/// Through the real game, in a world on disk: the active slot is saved
/// when the game exits, and the next run, by the same install, starts
/// with it.
#[test]
fn the_player_is_saved_with_the_world() {
    let folder = temp_folder("player-inventory");
    let data = temp_folder("player-inventory-data");
    let run = |script: &str| {
        let mut app = App::new();
        app.insert_resource(WorldFolder(folder.clone()))
            .insert_resource(DataFolder(data.clone()))
            .insert_resource(defaria_core::content::ModsFolder::test())
            .add_plugins((
                default_plugins(false).disable::<bevy::log::LogPlugin>(),
                crate::GamePlugin,
                HeadlessPlugin {
                    script: Script::parse(script).unwrap(),
                    rendering: false,
                },
            ));
        app.insert_resource(StreamingSettings {
            radius: 2,
            ..default()
        });
        app.finish();
        app.cleanup();
        for _ in 0..crate::headless::SETTLE_TIMEOUT_FRAMES {
            app.update();
            if app.should_exit().is_some() {
                break;
            }
        }
        let mut players = app
            .world_mut()
            .query_filtered::<(&Inventory, &Hotbar, &ActiveSlot, &GameMode, &Look), With<LocalPlayer>>(
            );
        let (inventory, hotbar, active, mode, look) = players.single(app.world()).unwrap();
        (inventory.clone(), hotbar.clone(), *active, *mode, *look)
    };
    // Slot 3, survival (C, with the cursor locked to play), and turned.
    let first =
        run("hold Digit3 1\nwait 1\nhold MouseLeft 1\nwait 1\nhold KeyC 1\nmouse 300 -120\nwait 2");
    assert_eq!(first.2, ActiveSlot(2));
    assert_eq!(first.3, GameMode::Survival);
    let start = Transform::from_translation(START_POSITION).looking_at(START_TARGET, Vec3::Y);
    let start = Look::from_rotation(start.rotation);
    assert!((first.4.yaw - start.yaw).abs() > 0.1, "the mouse turned it");
    let second = run("wait 1");
    assert_eq!(
        (&second.0, &second.1, second.2, second.3),
        (&first.0, &first.1, first.2, first.3)
    );
    // Looking the same way.
    assert!(
        (second.4.yaw - first.4.yaw).abs() < 1e-5,
        "{:?} {:?}",
        second.4,
        first.4
    );
    assert!(
        (second.4.pitch - first.4.pitch).abs() < 1e-5,
        "{:?} {:?}",
        second.4,
        first.4
    );
    // Back in survival, with survival's weight limit.
    assert_eq!(second.0.max_weight, Some(MAX_WEIGHT));
    let id = LocalIdentity::load(Some(&data)).identity.id;
    assert!(file::path(&folder, id).exists());
}

/// A player's file the game can't read (here, from a newer build) is
/// left as it is: the player starts new, and nothing saves over it.
#[test]
fn an_unreadable_player_file_is_kept() {
    let folder = temp_folder("player-newer-kept");
    let data = temp_folder("player-newer-kept-data");
    let id = LocalIdentity::load(Some(&data)).identity.id;
    let path = file::path(&folder, id);
    let newer = "{ format: 99, active_slot: 0, hotbar: [], inventory: [] }";
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, newer).unwrap();
    let mut app = App::new();
    app.insert_resource(WorldFolder(folder.clone()))
        .insert_resource(DataFolder(data))
        .insert_resource(defaria_core::content::ModsFolder::test())
        .add_plugins((
            default_plugins(false).disable::<bevy::log::LogPlugin>(),
            crate::GamePlugin,
            HeadlessPlugin {
                script: Script::parse("wait 1").unwrap(),
                rendering: false,
            },
        ));
    app.insert_resource(StreamingSettings {
        radius: 2,
        autosave_seconds: 0.0,
        ..default()
    });
    app.finish();
    app.cleanup();
    for _ in 0..crate::headless::SETTLE_TIMEOUT_FRAMES {
        app.update();
        if app.should_exit().is_some() {
            break;
        }
    }
    let server = crate::headless::server(&mut app);
    let mut kept = server.query_filtered::<(), With<KeepSavedPlayer>>();
    assert_eq!(kept.iter(server).count(), 1);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
}

/// Nor does going to another planet, or anything there: they're told as
/// they join, go on as they are, and leaving still leaves the file alone.
#[test]
fn an_unreadable_player_file_is_kept_across_planets() {
    let folder = temp_folder("player-newer-travels");
    let data = temp_folder("player-newer-travels-data");
    let id = LocalIdentity::load(Some(&data)).identity.id;
    let path = file::path(&folder, id);
    let newer = "{ format: 99, active_slot: 0, hotbar: [], inventory: [] }";
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, newer).unwrap();
    let mut app = test_game(Script::parse("wait 1").unwrap());
    app.insert_resource(WorldFolder(folder.clone()))
        .insert_resource(DataFolder(data));
    settle(&mut app);
    let told = |app: &App| {
        let log = app.world().resource::<ChatLog>();
        let lines = log.lines.iter().map(|(line, _)| line.text.as_str());
        lines.filter(|text| text.contains("saved of you")).count()
    };
    assert_eq!(told(&app), 1);
    for planet in ["fixture:masses", "fixture:home"] {
        run_more(
            &mut app,
            &format!("give glass 3\nwait 1\nplanet {planet}\nwait 5\nsettle\nsave\nwait 5"),
        );
        let server = server(&mut app);
        assert_eq!(server.resource::<Content>().planet().unwrap().id, planet);
        let mut kept = server.query_filtered::<&Inventory, With<KeepSavedPlayer>>();
        let glass = fixture().default_item("fixture:glass").unwrap();
        assert!(kept.single(server).unwrap().count(glass) >= 3);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer, "{planet}");
    }
    assert_eq!(told(&app), 1, "not again on another planet");
    app.world_mut()
        .resource_mut::<NextState<GameState>>()
        .set(GameState::Menu);
    app.update();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
}
