//! The main menu, the world list, new worlds and the pause menu, in the
//! game.

use bevy::{ecs::system::RunSystemOnce, prelude::*, ui::UiGlobalTransform, window::CursorOptions};
use defaria_client::{
    controls_screen::ControlsScreen,
    menu::{MenuPage, NameField, SeedField},
    pause::{PauseMenu, Paused},
    session::{GameState, WorldsFolder},
    settings_screen::SettingsScreen,
    star_chart::{StarChart, StarSky},
};
use defaria_core::{
    content::{Content, block},
    player::LocalPlayer,
    save::WorldFolder,
    testing::temp_folder,
    world::{ChunkMap, Voxels},
};

use crate::headless::{Script, run_more, settle, test_game};

/// A game whose world list is in a folder of its own, playing.
pub(super) fn game(name: &str) -> (App, std::path::PathBuf) {
    let worlds = temp_folder(name);
    let mut app = test_game(Script::parse("wait 1").unwrap());
    app.insert_resource(WorldsFolder(worlds.clone()));
    settle(&mut app);
    // Lock the cursor, playing.
    run_more(&mut app, "hold MouseLeft 1\nwait 1");
    (app, worlds)
}

/// Where the UI node named `name` is on screen.
pub(super) fn at(app: &mut App, name: &str) -> Vec2 {
    let mut nodes = app.world_mut().query::<(&Name, &UiGlobalTransform)>();
    nodes
        .iter(app.world())
        .find(|(node, _)| node.as_str() == name)
        .unwrap_or_else(|| panic!("nothing named {name}"))
        .1
        .translation
}

/// Clicks the button named `name`, a moment after its page opened (menu
/// buttons don't take clicks before: see `menu::MenuClick`).
pub(super) fn click(app: &mut App, name: &str) {
    let at = at(app, name);
    run_more(
        app,
        &format!(
            "cursor {} {}\nwait 30\nhold MouseLeft 1\nwait 3",
            at.x, at.y
        ),
    );
}

/// Clicks a text field and types `text` into it.
pub(super) fn type_into<F: Component>(app: &mut App, text: &str) {
    let mut fields = app
        .world_mut()
        .query_filtered::<&UiGlobalTransform, With<F>>();
    let at = fields.single(app.world()).unwrap().translation;
    run_more(
        app,
        &format!(
            "cursor {} {}\nwait 1\nhold MouseLeft 1\nwait 1\ntype {text}\nwait 2",
            at.x, at.y
        ),
    );
}

pub(super) fn state(app: &App) -> GameState {
    *app.world().resource::<State<GameState>>().get()
}

pub(super) fn count<T: Component>(app: &mut App) -> usize {
    let mut query = app.world_mut().query_filtered::<(), With<T>>();
    query.iter(app.world()).count()
}

pub(super) fn page(app: &mut App) -> Option<MenuPage> {
    let mut pages = app.world_mut().query::<&MenuPage>();
    pages.iter(app.world()).next().copied()
}

/// Escape opens the pause menu, which frees the cursor and pauses the
/// game (the server's time and the client's); Escape again closes it.
#[test]
fn escape_pauses_and_resumes() {
    let (mut app, _) = game("menus-pause");
    run_more(&mut app, "hold Escape 1\nwait 3");
    assert_eq!(count::<PauseMenu>(&mut app), 1);
    let mut cursors = app.world_mut().query::<&CursorOptions>();
    let cursor = cursors.single(app.world()).unwrap().grab_mode;
    assert_eq!(cursor, bevy::window::CursorGrabMode::None);
    assert!(app.world().resource::<Time<Virtual>>().is_paused());
    let server_paused = crate::headless::server_world(&app)
        .resource::<Time<Virtual>>()
        .is_paused();
    assert!(server_paused);

    run_more(&mut app, "hold Escape 1\nwait 3");
    assert_eq!(count::<PauseMenu>(&mut app), 0);
    assert!(!app.world().resource::<Time<Virtual>>().is_paused());
    // Still in the world: Escape closed the menu, nothing left it.
    assert_eq!(state(&app), GameState::Playing);
}

/// The words on screen.
fn words(app: &mut App) -> Vec<String> {
    let mut texts = app.world_mut().query::<&Text>();
    texts.iter(app.world()).map(|text| text.0.clone()).collect()
}

/// The pause menu says where the player is and when, on the chart of the
/// star system their planet's in, and its stars stay behind the settings.
/// On a planet in no system there's no chart.
#[test]
fn the_pause_menu_charts_the_star_system() {
    let (mut app, _) = game("menus-chart");
    run_more(&mut app, "time set sunset\nwait 2\nhold Escape 1\nwait 3");
    let said = words(&mut app);
    let count_of = |text: &str| said.iter().filter(|said| *said == text).count();
    assert_eq!(count_of("You are here"), 1);
    assert_eq!(count_of("Not visited"), 2, "the orbits with no planet");
    assert_eq!(count_of("Day 1, 18:00"), 1, "{said:?}");
    assert_eq!(count::<StarSky>(&mut app), 1);

    click(&mut app, "Settings");
    assert_eq!(count::<PauseMenu>(&mut app), 0);
    assert_eq!(count::<StarSky>(&mut app), 1);
    run_more(&mut app, "hold Escape 1\nwait 2\nhold Escape 1\nwait 2");
    assert_eq!(count::<StarSky>(&mut app), 0);

    let mut content = app.world_mut().resource_mut::<Content>();
    content.set_planet("fixture:pools").unwrap();
    run_more(&mut app, "hold Escape 1\nwait 3");
    assert_eq!(count::<PauseMenu>(&mut app), 1);
    assert!(!words(&mut app).contains(&"You are here".to_string()));
}

/// The main menu has the chart too, but says nothing on it of where the
/// player is, who's nowhere yet. Its pages keep the stars, without the
/// chart.
#[test]
fn the_main_menu_charts_the_system_with_nobody_in_it() {
    let (mut app, _) = game("menus-main-chart");
    run_more(&mut app, "hold Escape 1\nwait 3");
    click(&mut app, "Save and leave");
    assert_eq!(page(&mut app), Some(MenuPage::Main));
    assert_eq!(count::<StarChart>(&mut app), 1);
    assert_eq!(count::<StarSky>(&mut app), 1);
    let said = words(&mut app);
    for text in ["You are here", "Not visited"] {
        assert!(!said.contains(&text.to_string()), "{said:?}");
    }

    click(&mut app, "Singleplayer");
    assert_eq!(page(&mut app), Some(MenuPage::Worlds));
    assert_eq!(count::<StarChart>(&mut app), 0);
    assert_eq!(count::<StarSky>(&mut app), 1);
}

/// The main menu has the settings too, and going back from them, or from
/// the key bindings by way of them, ends up there, with nothing paused.
#[test]
fn the_main_menu_has_the_settings() {
    let (mut app, _) = game("menus-main-settings");
    run_more(&mut app, "hold Escape 1\nwait 3");
    click(&mut app, "Save and leave");
    click(&mut app, "Settings");
    assert_eq!(count::<SettingsScreen>(&mut app), 1);
    assert_eq!(page(&mut app), None);
    assert_eq!(count::<StarSky>(&mut app), 1);

    click(&mut app, "Controls");
    click(&mut app, "Key bindings");
    assert_eq!(count::<ControlsScreen>(&mut app), 1);
    run_more(&mut app, "hold Escape 1\nwait 3");
    assert_eq!(count::<SettingsScreen>(&mut app), 1);
    run_more(&mut app, "hold Escape 1\nwait 3");
    assert_eq!(count::<SettingsScreen>(&mut app), 0);
    assert_eq!(page(&mut app), Some(MenuPage::Main));
    assert_eq!(count::<PauseMenu>(&mut app), 0);
    assert!(!app.world().resource::<Paused>().0);
}

/// **Save and leave** leaves the world for the main menu: the client keeps
/// nothing of it, and its server goes. A new world, named and seeded on
/// its screen, is created in the world list's folder and played; leaving
/// it saves it, and playing it again from the list finds it as it was.
#[test]
fn worlds_are_created_left_and_played_again() {
    let (mut app, worlds) = game("menus-worlds");
    run_more(&mut app, "hold Escape 1\nwait 2");
    // Paused a while, still in the world, until the click leaves it.
    run_more(&mut app, "wait 40");
    assert_eq!(state(&app), GameState::Playing);
    assert_eq!(count::<PauseMenu>(&mut app), 1);
    let clicks = |app: &App| {
        (app.world().resource::<defaria_client::sound::SoundLog>()).count("fixture:click")
    };
    click(&mut app, "Save and leave");
    assert_eq!(state(&app), GameState::Menu);
    let before = clicks(&app);
    assert_eq!(page(&mut app), Some(MenuPage::Main));
    assert_eq!(count::<LocalPlayer>(&mut app), 0);
    assert_eq!(app.world().resource::<ChunkMap>().len(), 0);
    assert!(
        app.world()
            .get_non_send::<crate::IntegratedServer>()
            .is_none()
    );

    click(&mut app, "Singleplayer");
    assert_eq!(page(&mut app), Some(MenuPage::Worlds));
    assert_eq!(clicks(&app), before + 1, "a button clicks");
    click(&mut app, "New world");
    type_into::<NameField>(&mut app, "Alps");
    type_into::<SeedField>(&mut app, "42");
    click(&mut app, "Create");
    assert_eq!(state(&app), GameState::Playing);
    let folder = worlds.join("Alps");
    assert_eq!(
        app.world().resource::<WorldFolder>(),
        &WorldFolder(folder.clone())
    );
    let info = std::fs::read_to_string(folder.join("world.json5")).unwrap();
    assert!(info.contains("seed: 42"), "{info}");

    // Build something, and leave.
    settle(&mut app);
    run_more(&mut app, "fill 64 70 64 64 70 64 glass\nwait 2");
    run_more(&mut app, "hold MouseLeft 1\nwait 1\nhold Escape 1\nwait 2");
    assert_eq!(state(&app), GameState::Playing);
    click(&mut app, "Save and leave");
    assert_eq!(state(&app), GameState::Menu);

    // Back in from the list: it's still there.
    click(&mut app, "Singleplayer");
    click(&mut app, "World: Alps");
    assert_eq!(state(&app), GameState::Playing);
    settle(&mut app);
    let there = app
        .world_mut()
        .run_system_once(|voxels: Voxels| voxels.get(IVec3::new(64, 70, 64)))
        .unwrap();
    assert_eq!(there, Some(block("glass")));
}

/// A world's **Delete** asks first: **Cancel** keeps it, **Delete
/// forever** deletes its folder and nothing else (the other worlds, and
/// what's beside the worlds folder, stay), and the list no longer shows
/// it.
#[test]
fn worlds_are_deleted_after_asking() {
    let (mut app, worlds) = game("menus-delete");
    let beside = worlds.join("..").join("menus-delete-beside.txt");
    std::fs::write(&beside, "keep me").unwrap();
    for name in ["Alps", "Alpine", "Coast"] {
        defaria_core::save::create_world(&worlds, name, 1, "fixture:home").unwrap();
    }
    run_more(&mut app, "hold Escape 1\nwait 2");
    click(&mut app, "Save and leave");
    click(&mut app, "Singleplayer");
    // The current world (played from the temporary data folder) isn't in
    // this list: only these three.
    assert_eq!(count::<defaria_client::menu::WorldEntry>(&mut app), 3);

    click(&mut app, "Delete: Alps");
    assert_eq!(page(&mut app), Some(MenuPage::DeleteWorld));
    click(&mut app, "Cancel");
    assert_eq!(page(&mut app), Some(MenuPage::Worlds));
    assert!(worlds.join("Alps/world.json5").is_file(), "cancelled");

    click(&mut app, "Delete: Alps");
    click(&mut app, "Delete forever");
    assert_eq!(state(&app), GameState::Menu);
    assert_eq!(page(&mut app), Some(MenuPage::Worlds));
    assert!(!worlds.join("Alps").exists());
    assert!(worlds.join("Alpine/world.json5").is_file());
    assert!(worlds.join("Coast/world.json5").is_file());
    assert_eq!(std::fs::read_to_string(&beside).unwrap(), "keep me");
    let mut names = app.world_mut().query::<&Name>();
    let listed: Vec<String> = names
        .iter(app.world())
        .filter_map(|name| name.as_str().strip_prefix("World: ").map(str::to_string))
        .collect();
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert!(!listed.contains(&"Alps".to_string()));
    let _ = std::fs::remove_file(beside);
}

/// Escape on a menu page leaves it open (its **Back** goes back), and a
/// long world list scrolls rather than pushing its buttons off screen.
/// A quick second click on a button does nothing on the page it opened.
#[test]
fn the_menus_stay_usable() {
    let (mut app, worlds) = game("menus-usable");
    for n in 0..15 {
        defaria_core::save::create_world(&worlds, &format!("World {n}"), n, "fixture:home")
            .unwrap();
    }
    run_more(&mut app, "hold Escape 1\nwait 2");
    // Twice, quickly.
    let leave = at(&mut app, "Save and leave");
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 1\nhold MouseLeft 1\nwait 2\nhold MouseLeft 1\nwait 3",
            leave.x, leave.y
        ),
    );
    assert_eq!(page(&mut app), Some(MenuPage::Main));
    // Singleplayer twice, quickly: the second lands on a world, which
    // doesn't take it.
    let singleplayer = at(&mut app, "Singleplayer");
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 30\nhold MouseLeft 1\nwait 2\nhold MouseLeft 1\nwait 3",
            singleplayer.x, singleplayer.y
        ),
    );
    assert_eq!(state(&app), GameState::Menu);
    assert_eq!(page(&mut app), Some(MenuPage::Worlds));
    click(&mut app, "Back");
    // The right button does nothing.
    let singleplayer = at(&mut app, "Singleplayer");
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 30\nhold MouseRight 1\nwait 3",
            singleplayer.x, singleplayer.y
        ),
    );
    assert_eq!(page(&mut app), Some(MenuPage::Main));

    run_more(&mut app, "hold Escape 1\nwait 3");
    assert_eq!(page(&mut app), Some(MenuPage::Main));

    click(&mut app, "Singleplayer");
    run_more(&mut app, "hold Escape 1\nwait 3");
    assert_eq!(page(&mut app), Some(MenuPage::Worlds));
    let back = at(&mut app, "Back");
    assert!(back.y < 720.0, "Back is off screen, at {back}");
    click(&mut app, "Back");
    assert_eq!(page(&mut app), Some(MenuPage::Main));
}
