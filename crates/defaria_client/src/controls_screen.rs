//! The Controls screen, from the pause menu's **Controls** button and the
//! Settings screen's **Controls** group: every
//! gameplay action (`defaria_core::settings::Action`) with the key or
//! button it's bound to. Clicking one's binding waits for the next key
//! or mouse button pressed and binds the action to it (Escape gives up
//! waiting; function keys, Enter and keys with no name aren't taken, and
//! the line at the bottom says why).
//! Bindings two actions share are shown in red, and said at the bottom.
//! **Default**, beside an action that isn't on its own, puts it back, and
//! **Reset all** every one. The bindings are the player's settings, saved
//! as they change (`settings`).
//!
//! It's in the frame every menu opens in, and one of the screens
//! menus open (`pause::SubMenu`): playing, the game stays paused, and
//! leaving it goes back to what opened it.

use bevy::{
    input::InputSystems,
    picking::{events::PointerClick, pointer::PointerButton},
    prelude::*,
};
use defaria_core::settings::{Action, Binding, Bindings};

use crate::{
    frame::{FrameTitle, frame, frame_root},
    input::actions::note_typed_keys,
    pause::SubMenu,
    session::GameState,
    settings::PlayerSettings,
    ui::{UiButton, UiTheme, button, button_node, scroll_panel},
};

/// How wide a binding's button is.
const BINDING_WIDTH: f32 = 148.0;
/// How far a turn of the wheel scrolls: a row.
const LINE: f32 = 46.0;

/// The actions as they're listed, under headings: in the left half, and in
/// the right.
const LEFT: [(&str, &[Action]); 2] = [
    (
        "Moving",
        &[
            Action::Forward,
            Action::Back,
            Action::Left,
            Action::Right,
            Action::Jump,
            Action::Sneak,
            Action::Sprint,
            Action::Noclip,
        ],
    ),
    (
        "Hands",
        &[Action::Mine, Action::Use, Action::Drop, Action::GameMode],
    ),
];
const RIGHT: [(&str, &[Action]); 2] = [
    (
        "Menus",
        &[
            Action::Inventory,
            Action::RecipeBook,
            Action::Quests,
            Action::Journal,
            Action::Map,
            Action::Waypoint,
            Action::Chat,
            Action::Command,
            Action::Pause,
        ],
    ),
    (
        "Hotbar",
        &[
            Action::Hotbar1,
            Action::Hotbar2,
            Action::Hotbar3,
            Action::Hotbar4,
            Action::Hotbar5,
            Action::Hotbar6,
            Action::Hotbar7,
            Action::Hotbar8,
            Action::Hotbar9,
        ],
    ),
];

pub struct ControlsScreenPlugin;

impl Plugin for ControlsScreenPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Rebinding>()
            .register_type::<ControlsScreen>()
            .register_type::<BindingLabel>()
            .register_type::<ControlsStatus>()
            // Before anything reads this frame's keys, so the key bound
            // does nothing else: Escape closes no screen, a digit picks
            // no hotbar slot.
            .add_systems(
                PreUpdate,
                take_the_next_press
                    .after(InputSystems)
                    .after(note_typed_keys),
            )
            .add_systems(Update, (stop_swallowing, show_the_bindings));
    }
}

/// The Controls screen's root.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
#[require(SubMenu)]
pub struct ControlsScreen;

/// The text on an action's binding button.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct BindingLabel(pub Action);

/// The button that puts an action back on its own binding, hidden while
/// it's on it.
#[derive(Component, Debug, Clone, Copy)]
struct DefaultButton(Action);

/// The line at the bottom: which bindings are shared, or why a key
/// wasn't taken.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct ControlsStatus;

/// What the Controls screen is doing.
#[derive(Resource, Debug, Default, Clone, PartialEq, Eq)]
pub struct Rebinding {
    /// The action waiting for a key or button, if any.
    pub waiting: Option<Action>,
    /// A mouse button just bound, whose click (on its release) isn't one
    /// on the screen's buttons.
    swallow: Option<MouseButton>,
    /// Why the last key pressed wasn't taken.
    refused: Option<&'static str>,
}

impl Rebinding {
    /// Whether the mouse button held was just bound, so its click isn't one
    /// on the screen.
    pub fn is_swallowing(&self) -> bool {
        self.swallow.is_some()
    }
}

/// Opens the Controls screen, with `extra` on it, while in `state`.
pub fn spawn_controls_screen(
    commands: &mut Commands,
    theme: &UiTheme,
    state: GameState,
    extra: impl Bundle,
) {
    let title = FrameTitle {
        name: "Controls".into(),
        back: true,
        close: "Esc".into(),
        ..default()
    };
    let left = |half: &mut ChildSpawnerCommands| {
        action_list(half, theme, &LEFT);
        half.spawn((
            Text::new("Click a binding, then press a key or button. Esc cancels."),
            theme.text_font(),
            TextColor(theme.text_dim),
        ));
    };
    let right = |half: &mut ChildSpawnerCommands| {
        action_list(half, theme, &RIGHT);
        half.spawn(Node {
            align_items: AlignItems::Center,
            justify_content: JustifyContent::SpaceBetween,
            column_gap: px(12),
            ..default()
        })
        .with_children(|row| {
            row.spawn((
                ControlsStatus,
                Text::default(),
                theme.text_font(),
                TextColor(theme.missing),
                Node {
                    flex_shrink: 1.0,
                    ..default()
                },
            ));
            // The button keeps its width beside a long line.
            row.spawn((Name::new("Reset all"), button(theme, "Reset all")))
                .insert(Node {
                    flex_shrink: 0.0,
                    ..button_node(theme)
                })
                .observe(reset_all);
        });
    };
    commands
        .spawn((
            Name::new("Controls screen"),
            ControlsScreen,
            DespawnOnExit(state),
            extra,
            frame_root(theme),
        ))
        .with_children(|root| frame(root, theme, title, (), left, right));
}

/// Actions under their headings, taking the room there is and scrolling.
fn action_list(
    half: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    groups: &[(&'static str, &'static [Action])],
) {
    let list = Node {
        flex_direction: FlexDirection::Column,
        flex_grow: 1.0,
        height: percent(100),
        row_gap: px(6),
        ..default()
    };
    scroll_panel(half, theme, list, LINE, Name::new("Actions"), |list| {
        for (index, &(name, actions)) in groups.iter().enumerate() {
            list.spawn((
                Text::new(name),
                theme.title_font(),
                TextColor(theme.text),
                Node {
                    margin: UiRect::vertical(px(4)).with_top(px(if index > 0 { 12 } else { 0 })),
                    ..default()
                },
            ));
            for &action in actions {
                action_row(list, theme, action);
            }
        }
    });
}

/// A row of the list: what `action` does, a button putting it back on its
/// own binding, and its binding.
fn action_row(list: &mut ChildSpawnerCommands, theme: &UiTheme, action: Action) {
    list.spawn(Node {
        align_items: AlignItems::Center,
        column_gap: px(8),
        flex_shrink: 0.0,
        ..default()
    })
    .with_children(|row| {
        row.spawn((
            Text::new(action.name()),
            theme.text_font(),
            TextColor(theme.text),
            Node {
                flex_grow: 1.0,
                ..default()
            },
        ));
        row.spawn((
            Name::new(format!("Default {}", action.name())),
            DefaultButton(action),
            button(theme, "Default"),
        ))
        .insert(Node {
            display: Display::None,
            flex_shrink: 0.0,
            ..button_node(theme)
        })
        .observe(
            move |click: On<PointerClick>,
                  rebinding: Res<Rebinding>,
                  mut settings: ResMut<PlayerSettings>| {
                if is_left_click(&click, &rebinding) && !settings.0.bindings.is_default(action) {
                    settings.0.bindings.reset(action);
                }
            },
        );
        let label = action.default_binding().label();
        row.spawn((
            Name::new(format!("Bind {}", action.name())),
            UiButton,
            Node {
                width: px(BINDING_WIDTH),
                flex_shrink: 0.0,
                ..button_node(theme)
            },
            BackgroundColor(theme.button),
            BorderColor::all(theme.button_edge),
        ))
        .with_children(|button| {
            // In a node of its own, so the button's styling leaves its
            // colour (red for a shared binding) alone.
            button
                .spawn((Node::default(), Pickable::IGNORE))
                .with_child((
                    BindingLabel(action),
                    Text::new(label),
                    theme.text_font(),
                    TextColor(theme.text),
                    Pickable::IGNORE,
                ));
        })
        .observe(
            move |click: On<PointerClick>, mut rebinding: ResMut<Rebinding>| {
                start_waiting(&click, &mut rebinding, action);
            },
        );
    });
}

/// Whether a click on one of the screen's buttons is a left click, and
/// not the end of a mouse button just bound.
fn is_left_click(click: &PointerClick, rebinding: &Rebinding) -> bool {
    click.button == PointerButton::Primary && rebinding.swallow.is_none()
}

fn start_waiting(click: &PointerClick, rebinding: &mut Rebinding, action: Action) {
    if is_left_click(click, rebinding) {
        rebinding.waiting = Some(action);
        rebinding.refused = None;
    }
}

fn reset_all(
    click: On<PointerClick>,
    mut rebinding: ResMut<Rebinding>,
    mut settings: ResMut<PlayerSettings>,
) {
    if is_left_click(&click, &rebinding) {
        rebinding.waiting = None;
        if settings.0.bindings != Bindings::default() {
            settings.0.bindings.reset_all();
        }
    }
}

/// While an action waits, the next key or mouse button pressed is its
/// binding, used up so it does nothing else this frame. Escape gives up
/// waiting; what can't be bound (`Binding::refusal`) isn't taken.
fn take_the_next_press(
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut mouse: Option<ResMut<ButtonInput<MouseButton>>>,
    screens: Query<(), With<ControlsScreen>>,
    mut rebinding: ResMut<Rebinding>,
    mut settings: ResMut<PlayerSettings>,
) {
    let Some(action) = rebinding.waiting else {
        return;
    };
    if screens.is_empty() {
        rebinding.waiting = None;
        return;
    }
    let key = keys.get_just_pressed().next().copied();
    let button = mouse
        .as_ref()
        .and_then(|mouse| mouse.get_just_pressed().next().copied());
    let binding = match (key, button) {
        (Some(key), _) => {
            keys.clear_just_pressed(key);
            if key == KeyCode::Escape {
                rebinding.waiting = None;
                rebinding.refused = None;
                return;
            }
            Binding::key(key)
        }
        (None, Some(button)) => {
            if let Some(mouse) = &mut mouse {
                mouse.clear_just_pressed(button);
            }
            rebinding.swallow = Some(button);
            Binding::Mouse(button)
        }
        (None, None) => return,
    };
    if let Some(refusal) = binding.refusal_for(action) {
        rebinding.refused = Some(refusal);
        return;
    }
    rebinding.waiting = None;
    rebinding.refused = None;
    if settings.0.bindings.get(action) != binding {
        settings.0.bindings.set(action, binding);
    }
}

/// Once the mouse button just bound is let go, its click is over.
fn stop_swallowing(mouse: Option<Res<ButtonInput<MouseButton>>>, mut rebinding: ResMut<Rebinding>) {
    let Some(button) = rebinding.swallow else {
        return;
    };
    if mouse.is_none_or(|mouse| !mouse.pressed(button)) {
        rebinding.swallow = None;
    }
}

/// What the status line says: why a key wasn't taken, or each binding
/// that several actions share, and which.
pub fn status_text(bindings: &Bindings, refused: Option<&str>) -> String {
    if let Some(refused) = refused {
        return refused.into();
    }
    let mut shared: Vec<(Binding, Vec<Action>)> = Vec::new();
    for action in Action::ALL {
        let binding = bindings.get(action);
        match shared.iter_mut().find(|(other, _)| other.overlaps(binding)) {
            Some((_, actions)) => actions.push(action),
            None => shared.push((binding, vec![action])),
        }
    }
    shared
        .into_iter()
        .filter(|(_, actions)| actions.len() > 1)
        .map(|(binding, actions)| {
            let names: Vec<&str> = actions.iter().map(|action| action.name()).collect();
            format!("{} does {}", binding.label(), names.join(" and "))
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn show_the_bindings(
    theme: Res<UiTheme>,
    settings: Res<PlayerSettings>,
    rebinding: Res<Rebinding>,
    opened: Query<(), Added<ControlsScreen>>,
    mut labels: Query<(&BindingLabel, &mut Text, &mut TextColor)>,
    mut status: Query<&mut Text, (With<ControlsStatus>, Without<BindingLabel>)>,
    mut defaults: Query<(&DefaultButton, &mut Node)>,
) {
    if !settings.is_changed() && !rebinding.is_changed() && opened.is_empty() {
        return;
    }
    let bindings = &settings.0.bindings;
    for (&BindingLabel(action), mut text, mut color) in &mut labels {
        let (shown, tint) = if rebinding.waiting == Some(action) {
            ("Press a key".to_string(), theme.slot_selected)
        } else if !bindings.conflicts(action).is_empty() {
            (bindings.get(action).label(), theme.missing)
        } else {
            (bindings.get(action).label(), theme.text)
        };
        text.set_if_neq(Text::new(shown));
        color.set_if_neq(TextColor(tint));
    }
    for (&DefaultButton(action), mut node) in &mut defaults {
        // It takes no room while it's hidden, so the names have it.
        let display = if bindings.is_default(action) {
            Display::None
        } else {
            Display::Flex
        };
        if node.display != display {
            node.display = display;
        }
    }
    for mut text in &mut status {
        text.set_if_neq(Text::new(status_text(bindings, rebinding.refused)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::input::keyboard::KeyCode;

    /// The status line names each shared binding and the actions on it.
    #[test]
    fn the_status_names_shared_bindings() {
        let mut bindings = Bindings::default();
        assert_eq!(status_text(&bindings, None), "");
        bindings.set(Action::Jump, Binding::Key(KeyCode::KeyE));
        bindings.set(Action::Chat, Binding::Key(KeyCode::KeyE));
        assert_eq!(
            status_text(&bindings, None),
            "E does Jump (twice: fly) and Inventory and Chat"
        );
        assert_eq!(status_text(&bindings, Some("No")), "No");
    }

    /// Every action is on the screen, once.
    #[test]
    fn every_action_is_listed_once() {
        let mut listed: Vec<Action> = (LEFT.iter().chain(&RIGHT))
            .flat_map(|(_, actions)| actions.iter().copied())
            .collect();
        assert_eq!(listed.len(), Action::ALL.len());
        listed.sort_by_key(|&action| Action::ALL.iter().position(|&a| a == action));
        assert_eq!(listed, Action::ALL);
    }

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<PlayerSettings>()
            .init_resource::<UiTheme>()
            .add_plugins(ControlsScreenPlugin);
        app.world_mut().spawn(ControlsScreen);
        app
    }

    fn press(app: &mut App, key: KeyCode) {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release_all();
        keys.clear();
        keys.press(key);
        app.update();
    }

    /// A waiting action takes the next key, using it up; Escape gives
    /// up waiting and is used up too; a function key isn't taken; a mouse
    /// button is.
    #[test]
    fn a_waiting_action_takes_the_next_press() {
        let mut app = app();
        app.world_mut().resource_mut::<Rebinding>().waiting = Some(Action::Jump);
        press(&mut app, KeyCode::KeyV);
        let bindings =
            || move |app: &App| app.world().resource::<PlayerSettings>().0.bindings.clone();
        assert_eq!(
            bindings()(&app).get(Action::Jump),
            Binding::Key(KeyCode::KeyV)
        );
        assert!(
            !app.world()
                .resource::<ButtonInput<KeyCode>>()
                .just_pressed(KeyCode::KeyV)
        );
        assert_eq!(app.world().resource::<Rebinding>().waiting, None);

        app.world_mut().resource_mut::<Rebinding>().waiting = Some(Action::Jump);
        press(&mut app, KeyCode::Escape);
        assert_eq!(app.world().resource::<Rebinding>().waiting, None);
        assert!(
            !app.world()
                .resource::<ButtonInput<KeyCode>>()
                .just_pressed(KeyCode::Escape)
        );
        assert_eq!(
            bindings()(&app).get(Action::Jump),
            Binding::Key(KeyCode::KeyV)
        );

        app.world_mut().resource_mut::<Rebinding>().waiting = Some(Action::Use);
        press(&mut app, KeyCode::F3);
        assert_eq!(
            app.world().resource::<Rebinding>().waiting,
            Some(Action::Use)
        );
        assert!(app.world().resource::<Rebinding>().refused.is_some());
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Middle);
        app.update();
        assert_eq!(
            bindings()(&app).get(Action::Use),
            Binding::Mouse(MouseButton::Middle)
        );
        assert_eq!(
            app.world().resource::<Rebinding>().swallow,
            Some(MouseButton::Middle)
        );
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .release(MouseButton::Middle);
        app.update();
        assert_eq!(app.world().resource::<Rebinding>().swallow, None);
    }

    /// With the screen gone, nothing waits.
    #[test]
    fn closing_the_screen_stops_waiting() {
        let mut app = app();
        let screens: Vec<Entity> = app
            .world_mut()
            .query_filtered::<Entity, With<ControlsScreen>>()
            .iter(app.world())
            .collect();
        for screen in screens {
            app.world_mut().despawn(screen);
        }
        app.world_mut().resource_mut::<Rebinding>().waiting = Some(Action::Jump);
        press(&mut app, KeyCode::KeyV);
        assert_eq!(app.world().resource::<Rebinding>().waiting, None);
        assert!(
            app.world()
                .resource::<PlayerSettings>()
                .0
                .bindings
                .is_default(Action::Jump)
        );
    }
}
