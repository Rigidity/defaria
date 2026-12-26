//! Gameplay actions as the player has bound them: every gameplay key or
//! button is read through [`Actions`], which looks the action up in the
//! player's settings (`defaria_core::settings::bindings`), so rebinding
//! one rebinds it everywhere. Escape and the UI's own keys (Enter,
//! Shift-click, the wheel) aren't actions. Nothing in the game reads a
//! function key, developer tools included.

use bevy::{
    ecs::system::SystemParam,
    input::{
        InputSystems,
        keyboard::{Key, KeyboardInput},
    },
    prelude::*,
};
use defaria_core::settings::{Action, Binding, Bindings};

use crate::settings::PlayerSettings;

pub struct ActionsPlugin;

impl Plugin for ActionsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TypedKeys>()
            .add_systems(PreUpdate, note_typed_keys.after(InputSystems));
    }
}

/// The keys held that typed a character when pressed, for actions bound
/// to whichever key types one ([`Binding::Typed`]). Read from the presses
/// themselves, not `ButtonInput<Key>`: where the character takes Shift,
/// its release can come as another character (Shift let go first), which
/// would leave it held there for good.
#[derive(Resource, Debug, Default)]
pub struct TypedKeys {
    held: Vec<(KeyCode, char)>,
    just_pressed: Vec<char>,
}

impl TypedKeys {
    fn pressed(&self, character: char) -> bool {
        self.held.iter().any(|&(_, typed)| typed == character)
    }

    fn just_pressed(&self, character: char) -> bool {
        self.just_pressed.contains(&character)
    }

    /// Uses up this frame's press of the key that types `character`, so
    /// nothing after reads it as just pressed.
    pub fn use_up(&mut self, character: char) {
        self.just_pressed.retain(|&typed| typed != character);
    }
}

/// Notes which keys pressed this frame typed a character, and forgets
/// those let go.
pub fn note_typed_keys(
    keys: Res<ButtonInput<KeyCode>>,
    mut presses: MessageReader<KeyboardInput>,
    mut typed: ResMut<TypedKeys>,
) {
    typed.just_pressed.clear();
    for press in presses.read() {
        // A press read late isn't this frame's, nor is a key repeating.
        if !press.state.is_pressed() || press.repeat || !keys.just_pressed(press.key_code) {
            continue;
        }
        let Key::Character(text) = &press.logical_key else {
            continue;
        };
        let mut characters = text.chars();
        if let (Some(character), None) = (characters.next(), characters.next()) {
            typed.held.retain(|&(key, _)| key != press.key_code);
            typed.held.push((press.key_code, character));
            typed.just_pressed.push(character);
        }
    }
    typed.held.retain(|&(key, _)| keys.pressed(key));
}

/// The gameplay actions' keys and buttons, as the player has bound them.
/// Without the input resources (a test of one system), nothing's pressed.
#[derive(SystemParam)]
pub struct Actions<'w> {
    keys: Option<Res<'w, ButtonInput<KeyCode>>>,
    mouse: Option<Res<'w, ButtonInput<MouseButton>>>,
    typed: Option<Res<'w, TypedKeys>>,
    settings: Option<Res<'w, PlayerSettings>>,
}

impl Actions<'_> {
    /// The player's bindings.
    pub fn bindings(&self) -> &Bindings {
        static DEFAULTS: std::sync::LazyLock<Bindings> =
            std::sync::LazyLock::new(Bindings::default);
        match &self.settings {
            Some(settings) => &settings.0.bindings,
            None => &DEFAULTS,
        }
    }

    /// What `action` is bound to.
    pub fn binding(&self, action: Action) -> Binding {
        self.bindings().get(action)
    }

    /// Whether `action`'s key or button is held.
    pub fn pressed(&self, action: Action) -> bool {
        self.check(
            action,
            |keys, key| keys.pressed(key),
            |mouse, button| mouse.pressed(button),
            TypedKeys::pressed,
        )
    }

    /// Whether `action`'s key or button went down this frame.
    pub fn just_pressed(&self, action: Action) -> bool {
        self.check(
            action,
            |keys, key| keys.just_pressed(key),
            |mouse, button| mouse.just_pressed(button),
            TypedKeys::just_pressed,
        )
    }

    fn check(
        &self,
        action: Action,
        key: impl Fn(&ButtonInput<KeyCode>, KeyCode) -> bool,
        button: impl Fn(&ButtonInput<MouseButton>, MouseButton) -> bool,
        typed: impl Fn(&TypedKeys, char) -> bool,
    ) -> bool {
        let binding = self.binding(action);
        match binding {
            Binding::Key(_) => self
                .keys
                .as_ref()
                .is_some_and(|keys| binding.keys().any(|k| key(keys, k))),
            Binding::Mouse(b) => self.mouse.as_ref().is_some_and(|mouse| button(mouse, b)),
            Binding::Typed(c) => self.typed.as_ref().is_some_and(|keys| typed(keys, c)),
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::input::ButtonState;

    use super::*;

    fn press(key_code: KeyCode, character: &str, state: ButtonState) -> KeyboardInput {
        KeyboardInput {
            key_code,
            logical_key: Key::Character(character.into()),
            state,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        }
    }

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<PlayerSettings>()
            .add_message::<KeyboardInput>()
            .add_plugins(ActionsPlugin);
        app
    }

    fn just_pressed(app: &mut App, action: Action) -> bool {
        app.world_mut()
            .run_system_cached_with(
                |In(action), actions: Actions| actions.just_pressed(action),
                action,
            )
            .unwrap()
    }

    fn pressed(app: &mut App, action: Action) -> bool {
        app.world_mut()
            .run_system_cached_with(
                |In(action), actions: Actions| actions.pressed(action),
                action,
            )
            .unwrap()
    }

    /// Whichever key types a slash presses the command action, every
    /// time, even when the slash's release came as another character
    /// (Shift let go first, on a layout where `/` is Shift+7); a key
    /// repeating doesn't press it again.
    #[test]
    fn whichever_key_types_a_slash_presses_command() {
        let mut app = app();
        let shift_seven = press(KeyCode::Digit7, "/", ButtonState::Pressed);
        let step = |app: &mut App, message: KeyboardInput, down: bool| {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.clear();
            if down {
                keys.press(message.key_code);
            } else {
                keys.release(message.key_code);
            }
            app.world_mut().write_message(message);
            // Only the system under test: ButtonInput is set by hand.
            app.world_mut().run_system_cached(note_typed_keys).unwrap();
        };
        step(&mut app, shift_seven.clone(), true);
        assert!(just_pressed(&mut app, Action::Command));
        assert!(pressed(&mut app, Action::Command));
        step(
            &mut app,
            press(KeyCode::Digit7, "7", ButtonState::Released),
            false,
        );
        assert!(!pressed(&mut app, Action::Command));
        step(&mut app, shift_seven.clone(), true);
        assert!(just_pressed(&mut app, Action::Command));
        step(
            &mut app,
            KeyboardInput {
                repeat: true,
                ..shift_seven
            },
            true,
        );
        assert!(!just_pressed(&mut app, Action::Command));
    }

    /// An action follows its binding: rebound, the old key no longer
    /// does it and the new one, a mouse button here, does; either Shift
    /// presses a Shift binding.
    #[test]
    fn actions_follow_the_bindings() {
        let mut app = app();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Space);
        assert!(just_pressed(&mut app, Action::Jump));
        app.world_mut()
            .resource_mut::<PlayerSettings>()
            .0
            .bindings
            .set(Action::Jump, Binding::Mouse(MouseButton::Middle));
        assert!(!pressed(&mut app, Action::Jump));
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Middle);
        assert!(just_pressed(&mut app, Action::Jump));
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::ShiftRight);
        assert!(pressed(&mut app, Action::Sneak));
    }
}
