//! The Controls screen, from the pause menu: rebinding an action by
//! pressing a key, shared bindings, putting one back, and the game
//! following the new binding.

use bevy::prelude::*;
use defaria_client::{
    controls_screen::{ControlsScreen, ControlsStatus, Rebinding},
    pause::PauseMenu,
    session::GameState,
    settings::PlayerSettings,
};
use defaria_core::{
    player::{Controls, LocalPlayer},
    settings::{Action, Binding},
};

use super::menus::{click, count, game, state};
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
/// **Back** returns to the pause menu. Playing again, the new key does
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
    click(&mut app, "Default Sneak");
    assert_eq!(
        binding(&app, Action::Sneak),
        Binding::Key(KeyCode::ShiftLeft)
    );
    assert_eq!(status(&mut app), "");

    // Escape gives up waiting, and the screen stays.
    click(&mut app, "Bind Use");
    run_more(&mut app, "hold Escape 1\nwait 2");
    assert_eq!(waiting(&app), None);
    assert_eq!(binding(&app, Action::Use), Action::Use.default_binding());
    assert_eq!(count::<ControlsScreen>(&mut app), 1);

    click(&mut app, "Back");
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
