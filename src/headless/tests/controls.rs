//! The Controls screen, from the pause menu: rebinding an action by
//! pressing a key, shared bindings, putting one back, and the game
//! following the new binding.

use bevy::prelude::*;
use defaria_client::{
    controls_screen::{ControlsScreen, ControlsStatus, Rebinding},
    pause::PauseMenu,
    session::GameState,
    settings::PlayerSettings,
    settings_screen::SettingsScreen,
};
use defaria_core::{
    player::{Controls, LocalPlayer},
    settings::{Action, Binding},
};

use super::menus::{at, click, count, game, state};
use crate::headless::run_more;

fn binding(app: &App, action: Action) -> Binding {
    app.world()
        .resource::<PlayerSettings>()
        .0
        .bindings
        .get(action)
}

fn waiting(app: &App) -> Option<Action> {
    app.world().resource::<Rebinding>().waiting
}

fn status(app: &mut App) -> String {
    let mut lines = app
        .world_mut()
        .query_filtered::<&Text, With<ControlsStatus>>();
    lines.single(app.world()).unwrap().0.clone()
}

fn jumping(app: &mut App) -> bool {
    let mut players = app
        .world_mut()
        .query_filtered::<&Controls, With<LocalPlayer>>();
    players.single(app.world()).unwrap().jump
}

/// **Controls** on the pause menu opens the Controls screen, the game
/// still paused. Clicking an action's binding and pressing a key binds
/// it; a key another action has shows as shared; **Default** puts an
/// action back; Escape gives up waiting without closing the screen; and
/// the button on its frame returns to the pause menu. Playing again, the new key does
/// the action and the old one doesn't.
#[test]
fn actions_are_rebound_on_the_controls_screen() {
    let (mut app, _) = game("controls-rebind");
    run_more(&mut app, "hold Escape 1\nwait 2");
    click(&mut app, "Controls");
    assert_eq!(count::<ControlsScreen>(&mut app), 1);
    assert_eq!(count::<PauseMenu>(&mut app), 0);
    assert!(app.world().resource::<Time<Virtual>>().is_paused());

    click(&mut app, "Bind Jump (twice: fly)");
    assert_eq!(waiting(&app), Some(Action::Jump));
    run_more(&mut app, "hold KeyV 1\nwait 2");
    assert_eq!(waiting(&app), None);
    assert_eq!(binding(&app, Action::Jump), Binding::Key(KeyCode::KeyV));
    assert_eq!(status(&mut app), "");

    // Sneak on V too: shared, and said.
    click(&mut app, "Bind Sneak");
    run_more(&mut app, "hold KeyV 1\nwait 2");
    assert_eq!(binding(&app, Action::Sneak), Binding::Key(KeyCode::KeyV));
    assert!(
        status(&mut app).starts_with("V does"),
        "{}",
        status(&mut app)
    );
    // Only an action that isn't on its own binding has the button.
    let has_default = |app: &mut App, action: &str| {
        let name = format!("Default {action}");
        let world = app.world_mut();
        let mut nodes = world.query::<(&Name, &Node)>();
        let (_, node) = (nodes.iter(world))
            .find(|(of, _)| of.as_str() == name)
            .unwrap();
        node.display != Display::None
    };
    assert!(has_default(&mut app, "Sneak"));
    assert!(!has_default(&mut app, "Sprint"));
    click(&mut app, "Default Sneak");
    assert!(!has_default(&mut app, "Sneak"));
    assert_eq!(
        binding(&app, Action::Sneak),
        Binding::Key(KeyCode::ShiftLeft)
    );
    assert_eq!(status(&mut app), "");

    // A mouse button binds too: left click over the binding itself,
    // whose release then clicks nothing (it doesn't wait again).
    click(&mut app, "Bind Walk right");
    run_more(&mut app, "hold MouseLeft 1\nwait 3");
    assert_eq!(waiting(&app), None);
    assert_eq!(
        binding(&app, Action::Right),
        Binding::Mouse(MouseButton::Left)
    );
    click(&mut app, "Default Walk right");
    assert_eq!(
        binding(&app, Action::Right),
        Action::Right.default_binding()
    );

    // Enter isn't taken (the chat line's), and the line says why.
    click(&mut app, "Bind Sprint");
    run_more(&mut app, "hold Enter 1\nwait 2");
    assert_eq!(waiting(&app), Some(Action::Sprint));
    assert!(
        status(&mut app).starts_with("Enter is"),
        "{}",
        status(&mut app)
    );

    // Escape gives up waiting, and the screen stays.
    run_more(&mut app, "hold Escape 1\nwait 2");
    assert_eq!(waiting(&app), None);
    assert_eq!(
        binding(&app, Action::Sprint),
        Action::Sprint.default_binding()
    );
    assert_eq!(count::<ControlsScreen>(&mut app), 1);
    assert_eq!(status(&mut app), "");

    click(&mut app, "Close");
    assert_eq!(count::<ControlsScreen>(&mut app), 0);
    assert_eq!(count::<PauseMenu>(&mut app), 1);
    run_more(&mut app, "hold Escape 1\nwait 2");
    assert_eq!(state(&app), GameState::Playing);
    assert_eq!(count::<PauseMenu>(&mut app), 0);

    run_more(&mut app, "press Space\nwait 2");
    assert!(!jumping(&mut app), "Space no longer jumps");
    run_more(&mut app, "release Space\npress KeyV\nwait 2");
    assert!(jumping(&mut app), "V jumps");
    run_more(&mut app, "release KeyV\nwait 1");
}

/// **Settings** on the pause menu opens the Settings screen, the game
/// still paused: its slider is dragged and its toggle clicked, Escape goes
/// back to the pause menu rather than the game, and so does the button on
/// its frame. Its **Controls** lead on to the Controls screen.
#[test]
fn settings_are_changed_on_their_screen() {
    let (mut app, _) = game("settings-screen");
    run_more(&mut app, "hold Escape 1\nwait 2");
    click(&mut app, "Settings");
    assert_eq!(count::<SettingsScreen>(&mut app), 1);
    assert_eq!(count::<PauseMenu>(&mut app), 0);
    assert!(app.world().resource::<Time<Virtual>>().is_paused());

    let settings = |app: &App| app.world().resource::<PlayerSettings>().0.clone();
    assert_eq!(settings(&app).volume, 0.8);
    click(&mut app, "Sound");
    let middle = at(&mut app, "Volume");
    run_more(
        &mut app,
        &format!(
            "cursor {x} {y}\nwait 2\npress MouseLeft\nwait 2\ncursor {past} {y}\nwait 2\n\
             release MouseLeft\nwait 2",
            x = middle.x,
            y = middle.y,
            past = middle.x - 300.0,
        ),
    );
    assert_eq!(settings(&app).volume, 0.0, "dragged past the end");
    click(&mut app, "Volume");
    assert_eq!(settings(&app).volume, 0.5, "clicked in the middle");
    click(&mut app, "Reset these");
    assert_eq!(settings(&app).volume, 0.8, "put back");
    click(&mut app, "Controls");
    use defaria_core::settings::ToolSwitch;
    assert_eq!(settings(&app).switch_tools, ToolSwitch::ToolsOnly);
    click(&mut app, "Auto switch: Always");
    assert_eq!(settings(&app).switch_tools, ToolSwitch::Always);
    click(&mut app, "Auto switch: Never");
    assert_eq!(settings(&app).switch_tools, ToolSwitch::Never);
    click(&mut app, "Reset these");
    assert_eq!(settings(&app).switch_tools, ToolSwitch::ToolsOnly);

    run_more(&mut app, "hold Escape 1\nwait 3");
    assert_eq!(count::<SettingsScreen>(&mut app), 0);
    assert_eq!(count::<PauseMenu>(&mut app), 1);
    click(&mut app, "Settings");
    click(&mut app, "Close");
    assert_eq!(count::<PauseMenu>(&mut app), 1);
    click(&mut app, "Settings");
    click(&mut app, "Controls");
    click(&mut app, "Key bindings");
    assert_eq!(count::<ControlsScreen>(&mut app), 1);
    assert_eq!(count::<SettingsScreen>(&mut app), 0);
    // Back the way it came.
    run_more(&mut app, "hold Escape 1\nwait 3");
    assert_eq!(count::<SettingsScreen>(&mut app), 1);
    run_more(&mut app, "hold Escape 1\nwait 3\nhold Escape 1\nwait 3");
    assert_eq!(count::<PauseMenu>(&mut app), 0);
    assert!(!app.world().resource::<Time<Virtual>>().is_paused());
}

/// A pause key other than Escape opens the pause menu and closes it, as
/// Escape does; Escape still closes it.
#[test]
fn a_rebound_pause_key_opens_and_closes_the_menu() {
    let (mut app, _) = game("controls-pause");
    app.world_mut()
        .resource_mut::<PlayerSettings>()
        .0
        .bindings
        .set(Action::Pause, Binding::Key(KeyCode::KeyP));
    run_more(&mut app, "hold KeyP 1\nwait 3");
    assert_eq!(count::<PauseMenu>(&mut app), 1);
    run_more(&mut app, "hold KeyP 1\nwait 3");
    assert_eq!(count::<PauseMenu>(&mut app), 0);
    run_more(&mut app, "hold Escape 1\nwait 3");
    assert_eq!(count::<PauseMenu>(&mut app), 0, "Escape no longer pauses");
    run_more(&mut app, "hold KeyP 1\nwait 3\nhold Escape 1\nwait 3");
    assert_eq!(count::<PauseMenu>(&mut app), 0, "Escape still closes it");
    assert_eq!(state(&app), GameState::Playing);
}
