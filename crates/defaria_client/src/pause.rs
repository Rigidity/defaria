//! The pause menu: Escape while playing, with no screen open, opens it
//! (a screen, so the cursor's free); Escape again or **Resume** closes it,
//! and **Main menu** leaves the world (the server saves it) for the main
//! menu, or on a server **Disconnect** leaves it for the Multiplayer
//! screen. The pause key (Escape unless rebound) opens it.
//!
//! **Settings** (`settings_screen`) and **Controls** (`controls_screen`)
//! open in its place. They're [`FromPauseMenu`]: closing one, by its
//! button, Escape or the pause key, goes back to it ([`GoBack`]).
//!
//! While any of them is open the player is [`Paused`], which the server is
//! told: a server in the game's own process pauses the game while every
//! player is (see `defaria_server::server::PauseWithPlayers`).

use bevy::{
    picking::{events::PointerClick, pointer::PointerButton},
    prelude::*,
    ui_widgets::Activate,
};
use defaria_core::{net::ClientMessage, settings::Action};

use crate::{
    connecting::ConnectStatus,
    controls_screen::{Rebinding, spawn_controls_screen},
    frame::CloseButton,
    input::actions::Actions,
    net::ToServer,
    session::GameState,
    settings::PlayerSettings,
    settings_screen::spawn_settings_screen,
    ui::{
        UiScreen, UiTheme, button, playing,
        screen::{CloseOnEscapeSystems, StaysOnEscape},
        typing,
    },
};

pub struct PausePlugin;

impl Plugin for PausePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Paused>()
            .register_type::<PauseMenu>()
            .register_type::<FromPauseMenu>()
            .add_observer(go_back)
            .add_observer(go_back_on_the_close_button)
            .add_systems(
                Update,
                (
                    // Before Escape closes screens, so the Escape that
                    // closes one doesn't open this too; and without a sync
                    // point between, so the same Escape doesn't close it.
                    open_pause_menu
                        .run_if(in_state(GameState::Playing))
                        .run_if(playing)
                        .run_if(not(typing))
                        .before_ignore_deferred(CloseOnEscapeSystems),
                    // Before opening, without a sync point, so the press
                    // that closes it doesn't open it again.
                    (close_with_the_pause_key, go_back_on_a_key)
                        // Closing first, so the press that goes back to
                        // it doesn't close it.
                        .chain_ignore_deferred()
                        .run_if(not(typing))
                        .before_ignore_deferred(open_pause_menu)
                        .before_ignore_deferred(CloseOnEscapeSystems),
                    note_paused.after(CloseOnEscapeSystems),
                ),
            )
            .add_systems(OnExit(GameState::Playing), stop_pausing);
    }
}

/// The pause menu's root.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
#[require(UiScreen)]
pub struct PauseMenu;

/// A screen opened from the pause menu, in its place: the game stays
/// paused, and leaving it goes back there.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
#[require(UiScreen, StaysOnEscape)]
pub struct FromPauseMenu;

/// Goes back to the pause menu from the screen opened from it.
#[derive(Event, Debug, Clone, Copy)]
pub struct GoBack;

/// Whether the player is paused: the pause menu, or a screen from it, is
/// open.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Paused(pub bool);

fn open_pause_menu(
    actions: Actions,
    mut commands: Commands,
    theme: Res<UiTheme>,
    status: Option<Res<ConnectStatus>>,
) {
    if actions.just_pressed(Action::Pause) {
        let on_a_server = status.is_some_and(|status| status.is_on_a_server());
        spawn_pause_menu(&mut commands, &theme, on_a_server);
    }
}

/// The pause key closes the pause menu, as Escape does: so a pause key
/// other than Escape opens and closes it alike.
fn close_with_the_pause_key(
    actions: Actions,
    mut commands: Commands,
    open: Query<Entity, With<PauseMenu>>,
) {
    if actions.just_pressed(Action::Pause) {
        for menu in &open {
            // Escape may close it this frame too.
            commands.entity(menu).try_despawn();
        }
    }
}

/// Escape and the pause key go back to the pause menu. (While the Controls
/// screen waits for a key, the key is used up before this.)
fn go_back_on_a_key(
    actions: Actions,
    keys: Res<ButtonInput<KeyCode>>,
    mut commands: Commands,
    open: Query<(), With<FromPauseMenu>>,
) {
    let pressed = keys.just_pressed(KeyCode::Escape) || actions.just_pressed(Action::Pause);
    if pressed && !open.is_empty() {
        commands.trigger(GoBack);
    }
}

fn go_back_on_the_close_button(
    pressed: On<Activate>,
    mut commands: Commands,
    buttons: Query<(), With<CloseButton>>,
    parents: Query<&ChildOf>,
    screens: Query<(), With<FromPauseMenu>>,
) {
    if buttons.contains(pressed.entity)
        && (parents.iter_ancestors(pressed.entity)).any(|entity| screens.contains(entity))
    {
        commands.trigger(GoBack);
    }
}

fn go_back(
    _: On<GoBack>,
    mut commands: Commands,
    theme: Res<UiTheme>,
    status: Option<Res<ConnectStatus>>,
    rebinding: Option<Res<Rebinding>>,
    screens: Query<Entity, With<FromPauseMenu>>,
) {
    // Not on the click that bound an action to a mouse button.
    if screens.is_empty() || rebinding.is_some_and(|rebinding| rebinding.is_swallowing()) {
        return;
    }
    // The pause menu first, so no frame is without a screen (which would
    // lock the cursor) or unpaused.
    let on_a_server = status.is_some_and(|status| status.is_on_a_server());
    spawn_pause_menu(&mut commands, &theme, on_a_server);
    for screen in &screens {
        commands.entity(screen).try_despawn();
    }
}

/// Spawns the pause menu: leaving says **Disconnect** `on_a_server`.
pub fn spawn_pause_menu(commands: &mut Commands, theme: &UiTheme, on_a_server: bool) {
    let leave_label = if on_a_server {
        "Disconnect"
    } else {
        "Main menu"
    };
    commands
        .spawn((
            Name::new("Pause menu"),
            PauseMenu,
            DespawnOnExit(GameState::Playing),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(theme.backdrop),
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Stretch,
                    padding: UiRect::all(px(theme.panel_padding)),
                    border: UiRect::all(px(theme.panel_edge)),
                    border_radius: BorderRadius::all(px(theme.panel_radius)),
                    row_gap: px(10),
                    min_width: px(220),
                    ..default()
                },
                BackgroundColor(theme.panel),
                BorderColor::all(theme.panel_border),
            ))
            .with_children(|panel| {
                panel.spawn((
                    Text::new("Paused"),
                    theme.title_font(),
                    TextColor(theme.text),
                    Node {
                        align_self: AlignSelf::Center,
                        ..default()
                    },
                ));
                panel
                    .spawn((Name::new("Resume"), button(theme, "Resume")))
                    .observe(resume);
                panel
                    .spawn((Name::new("Settings"), button(theme, "Settings")))
                    .observe(open_settings);
                panel
                    .spawn((Name::new("Controls"), button(theme, "Controls")))
                    .observe(open_controls);
                panel
                    .spawn((Name::new(leave_label), button(theme, leave_label)))
                    .observe(leave);
            });
        });
}

fn resume(click: On<PointerClick>, mut commands: Commands, menus: Query<Entity, With<PauseMenu>>) {
    // The left button only (Bevy's buttons take any).
    if click.button != PointerButton::Primary {
        return;
    }
    for menu in &menus {
        commands.entity(menu).try_despawn();
    }
}

/// Opens the Settings screen in the pause menu's place.
fn open_settings(
    click: On<PointerClick>,
    mut commands: Commands,
    theme: Res<UiTheme>,
    settings: Res<PlayerSettings>,
    menus: Query<Entity, With<PauseMenu>>,
) {
    if click.button != PointerButton::Primary {
        return;
    }
    // The new screen first, as for the Controls screen.
    spawn_settings_screen(&mut commands, &theme, &settings.0);
    for menu in &menus {
        commands.entity(menu).try_despawn();
    }
}

/// Opens the Controls screen in the pause menu's place.
fn open_controls(
    click: On<PointerClick>,
    mut commands: Commands,
    theme: Res<UiTheme>,
    menus: Query<Entity, With<PauseMenu>>,
) {
    if click.button != PointerButton::Primary {
        return;
    }
    // The new screen first, so no frame is without one (which would lock
    // the cursor) or unpaused.
    spawn_controls_screen(&mut commands, &theme);
    for menu in &menus {
        commands.entity(menu).try_despawn();
    }
}

fn leave(click: On<PointerClick>, mut next: ResMut<NextState<GameState>>) {
    if click.button == PointerButton::Primary {
        next.set(GameState::Menu);
    }
}

/// The player's paused while the pause menu's open, or a screen from it;
/// the server is told when that changes.
fn note_paused(
    menus: Query<(), Or<(With<PauseMenu>, With<FromPauseMenu>)>>,
    mut paused: ResMut<Paused>,
    mut to_server: MessageWriter<ToServer>,
) {
    let now = Paused(!menus.is_empty());
    if *paused != now {
        *paused = now;
        to_server.write(ToServer(ClientMessage::Paused(now.0)));
    }
}

fn stop_pausing(mut paused: ResMut<Paused>) {
    *paused = Paused(false);
}
