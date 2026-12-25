//! The player's controls: which key or mouse button does each gameplay
//! [`Action`], saved in `settings.json5` as `bindings`. Only the actions
//! the player has rebound are saved; the rest follow the defaults
//! ([`Action::default_binding`]), so a change to a default reaches every
//! player who hasn't chosen otherwise.
//!
//! Function keys are never bound: they're for developer tools; nor are
//! Enter (the chat line and text fields take it) or a key with no name,
//! which couldn't be saved ([`Binding::refusal`]). Escape and the UI's
//! own keys (Shift-click, the wheel) aren't actions; they're the UI's.

use std::{collections::BTreeMap, fmt};

use bevy::{
    input::{keyboard::KeyCode, mouse::MouseButton},
    reflect::{
        FromReflect, Reflect,
        enums::{DynamicEnum, DynamicVariant},
    },
};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

/// What the player does with a key or button.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Reflect,
)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Forward,
    Back,
    Left,
    Right,
    /// Jump; pressed twice quickly, start or stop flying.
    Jump,
    Sneak,
    Sprint,
    /// Fly through blocks, while flying in creative.
    Noclip,
    /// Mine, or break, what's under the crosshair.
    Mine,
    /// Use what's under the crosshair, or what's in hand.
    Use,
    /// Throw one of what's in hand (with Ctrl, the stack).
    Drop,
    Inventory,
    RecipeBook,
    Quests,
    Journal,
    Map,
    /// Mark where the player is on the map.
    Waypoint,
    Chat,
    /// Open the chat line with a `/` typed, for a command.
    Command,
    GameMode,
    Pause,
    #[serde(rename = "hotbar_1")]
    Hotbar1,
    #[serde(rename = "hotbar_2")]
    Hotbar2,
    #[serde(rename = "hotbar_3")]
    Hotbar3,
    #[serde(rename = "hotbar_4")]
    Hotbar4,
    #[serde(rename = "hotbar_5")]
    Hotbar5,
    #[serde(rename = "hotbar_6")]
    Hotbar6,
    #[serde(rename = "hotbar_7")]
    Hotbar7,
    #[serde(rename = "hotbar_8")]
    Hotbar8,
    #[serde(rename = "hotbar_9")]
    Hotbar9,
}

impl Action {
    /// Every action, in the order the Controls screen lists them.
    pub const ALL: [Action; 30] = [
        Action::Forward,
        Action::Back,
        Action::Left,
        Action::Right,
        Action::Jump,
        Action::Sneak,
        Action::Sprint,
        Action::Noclip,
        Action::Mine,
        Action::Use,
        Action::Drop,
        Action::Inventory,
        Action::RecipeBook,
        Action::Quests,
        Action::Journal,
        Action::Map,
        Action::Waypoint,
        Action::Chat,
        Action::Command,
        Action::GameMode,
        Action::Pause,
        Action::Hotbar1,
        Action::Hotbar2,
        Action::Hotbar3,
        Action::Hotbar4,
        Action::Hotbar5,
        Action::Hotbar6,
        Action::Hotbar7,
        Action::Hotbar8,
        Action::Hotbar9,
    ];

    /// The hotbar's slots' actions, slot 0 first.
    pub const HOTBAR: [Action; crate::hotbar::HOTBAR_SLOTS] = [
        Action::Hotbar1,
        Action::Hotbar2,
        Action::Hotbar3,
        Action::Hotbar4,
        Action::Hotbar5,
        Action::Hotbar6,
        Action::Hotbar7,
        Action::Hotbar8,
        Action::Hotbar9,
    ];

    /// What it does, as the Controls screen names it.
    pub fn name(self) -> &'static str {
        match self {
            Action::Forward => "Walk forward",
            Action::Back => "Walk back",
            Action::Left => "Walk left",
            Action::Right => "Walk right",
            Action::Jump => "Jump (twice: fly)",
            Action::Sneak => "Sneak",
            Action::Sprint => "Sprint",
            Action::Noclip => "Fly through blocks",
            Action::Mine => "Mine",
            Action::Use => "Use",
            Action::Drop => "Drop (Ctrl: stack)",
            Action::Inventory => "Inventory",
            Action::RecipeBook => "Recipe book",
            Action::Quests => "Quests",
            Action::Journal => "Journal",
            Action::Map => "Map",
            Action::Waypoint => "Mark a waypoint",
            Action::Chat => "Chat",
            Action::Command => "Command",
            Action::GameMode => "Creative/survival",
            Action::Pause => "Pause",
            Action::Hotbar1 => "Hotbar 1",
            Action::Hotbar2 => "Hotbar 2",
            Action::Hotbar3 => "Hotbar 3",
            Action::Hotbar4 => "Hotbar 4",
            Action::Hotbar5 => "Hotbar 5",
            Action::Hotbar6 => "Hotbar 6",
            Action::Hotbar7 => "Hotbar 7",
            Action::Hotbar8 => "Hotbar 8",
            Action::Hotbar9 => "Hotbar 9",
        }
    }

    /// The key or button it has unless the player rebinds it.
    pub fn default_binding(self) -> Binding {
        use Binding::{Key, Mouse, Typed};
        match self {
            Action::Forward => Key(KeyCode::KeyW),
            Action::Back => Key(KeyCode::KeyS),
            Action::Left => Key(KeyCode::KeyA),
            Action::Right => Key(KeyCode::KeyD),
            Action::Jump => Key(KeyCode::Space),
            Action::Sneak => Key(KeyCode::ShiftLeft),
            Action::Sprint => Key(KeyCode::KeyF),
            Action::Noclip => Key(KeyCode::KeyN),
            Action::Mine => Mouse(MouseButton::Left),
            Action::Use => Mouse(MouseButton::Right),
            Action::Drop => Key(KeyCode::KeyQ),
            Action::Inventory => Key(KeyCode::KeyE),
            Action::RecipeBook => Key(KeyCode::KeyR),
            Action::Quests => Key(KeyCode::KeyJ),
            Action::Journal => Key(KeyCode::KeyL),
            Action::Map => Key(KeyCode::KeyM),
            Action::Waypoint => Key(KeyCode::KeyP),
            Action::Chat => Key(KeyCode::KeyT),
            // Whichever key types a slash on the player's layout.
            Action::Command => Typed('/'),
            Action::GameMode => Key(KeyCode::KeyC),
            Action::Pause => Key(KeyCode::Escape),
            Action::Hotbar1 => Key(KeyCode::Digit1),
            Action::Hotbar2 => Key(KeyCode::Digit2),
            Action::Hotbar3 => Key(KeyCode::Digit3),
            Action::Hotbar4 => Key(KeyCode::Digit4),
            Action::Hotbar5 => Key(KeyCode::Digit5),
            Action::Hotbar6 => Key(KeyCode::Digit6),
            Action::Hotbar7 => Key(KeyCode::Digit7),
            Action::Hotbar8 => Key(KeyCode::Digit8),
            Action::Hotbar9 => Key(KeyCode::Digit9),
        }
    }
}

/// A key or mouse button an [`Action`] is bound to. Saved as a name:
/// a [`KeyCode`]'s (`"KeyW"`, `"ShiftLeft"`), `"MouseLeft"`,
/// `"MouseRight"`, `"MouseMiddle"`, `"MouseBack"`, `"MouseForward"`, or a
/// single character for the key that types it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
pub enum Binding {
    /// A key, wherever it is: on any layout, the same place on the
    /// keyboard. Either Shift, Ctrl, Alt or Super is the left one's.
    Key(KeyCode),
    Mouse(MouseButton),
    /// Whichever key types this character on the player's layout.
    Typed(char),
}

impl Binding {
    /// The binding a press of `key` makes: either side's modifier the
    /// left's, as both sides do the same.
    pub fn key(key: KeyCode) -> Self {
        Binding::Key(match key {
            KeyCode::ShiftRight => KeyCode::ShiftLeft,
            KeyCode::ControlRight => KeyCode::ControlLeft,
            KeyCode::AltRight => KeyCode::AltLeft,
            KeyCode::SuperRight => KeyCode::SuperLeft,
            key => key,
        })
    }

    /// The keys that press it: both sides of a modifier, else the one
    /// key; none for a mouse button or a typed character.
    pub fn keys(self) -> impl Iterator<Item = KeyCode> {
        let pair = match self {
            Binding::Key(key) => match Binding::key(key) {
                Binding::Key(KeyCode::ShiftLeft) => {
                    [Some(KeyCode::ShiftLeft), Some(KeyCode::ShiftRight)]
                }
                Binding::Key(KeyCode::ControlLeft) => {
                    [Some(KeyCode::ControlLeft), Some(KeyCode::ControlRight)]
                }
                Binding::Key(KeyCode::AltLeft) => [Some(KeyCode::AltLeft), Some(KeyCode::AltRight)],
                Binding::Key(KeyCode::SuperLeft) => {
                    [Some(KeyCode::SuperLeft), Some(KeyCode::SuperRight)]
                }
                _ => [Some(key), None],
            },
            _ => [None, None],
        };
        pair.into_iter().flatten()
    }

    /// Why `action` can't be bound to it, if it can't: see
    /// [`Binding::refusal`]; and left click doesn't pause, since it works
    /// the menus (the pause menu could never be used, nor the Controls
    /// screen reached to put it back).
    pub fn refusal_for(self, action: Action) -> Option<&'static str> {
        if action == Action::Pause && self == Binding::Mouse(MouseButton::Left) {
            return Some("Left click works the menus, so it can't pause.");
        }
        self.refusal()
    }

    /// Why it can't be bound, if it can't: a function key (F1 and up)
    /// is for developer tools; Enter is the chat line's and text
    /// fields'; a key with no name couldn't be saved.
    pub fn refusal(self) -> Option<&'static str> {
        match self {
            Binding::Key(KeyCode::Enter | KeyCode::NumpadEnter) => {
                Some("Enter is for the chat line and text fields.")
            }
            Binding::Key(KeyCode::Unidentified(_)) => Some("That key has no name to save."),
            _ if self.is_function_key() => Some("Function keys are for developer tools."),
            _ => None,
        }
    }

    /// Whether it's a function key (F1 and up), which gameplay never
    /// binds: they're for developer tools.
    pub fn is_function_key(self) -> bool {
        let Binding::Key(key) = self else {
            return false;
        };
        let name = format!("{key:?}");
        name.strip_prefix('F')
            .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
    }

    /// How it's shown: `W`, `Space`, `Shift`, `Left click`, `/`.
    pub fn label(self) -> String {
        match self {
            Binding::Typed(character) => character.to_string(),
            Binding::Mouse(button) => match button {
                MouseButton::Left => "Left click".into(),
                MouseButton::Right => "Right click".into(),
                MouseButton::Middle => "Middle click".into(),
                MouseButton::Back => "Mouse back".into(),
                MouseButton::Forward => "Mouse forward".into(),
                MouseButton::Other(n) => format!("Mouse {n}"),
            },
            Binding::Key(key) => match Binding::key(key) {
                Binding::Key(KeyCode::ShiftLeft) => "Shift".into(),
                Binding::Key(KeyCode::ControlLeft) => "Ctrl".into(),
                Binding::Key(KeyCode::AltLeft) => "Alt".into(),
                Binding::Key(KeyCode::SuperLeft) => "Super".into(),
                Binding::Key(KeyCode::Escape) => "Esc".into(),
                _ => {
                    let name = format!("{key:?}");
                    for prefix in ["Key", "Digit", "Arrow"] {
                        if let Some(rest) = name.strip_prefix(prefix) {
                            return rest.into();
                        }
                    }
                    match name.strip_prefix("Numpad") {
                        Some(rest) => format!("Num {rest}"),
                        None => name,
                    }
                }
            },
        }
    }

    /// The name it's saved as.
    pub fn name(self) -> String {
        match self {
            Binding::Typed(character) => character.to_string(),
            Binding::Mouse(MouseButton::Other(n)) => format!("Mouse{n}"),
            Binding::Mouse(button) => format!("Mouse{button:?}"),
            Binding::Key(key) => format!("{key:?}"),
        }
    }

    /// The binding saved as `name` (see [`Binding`]).
    pub fn parse(name: &str) -> Result<Self, String> {
        let mut characters = name.chars();
        if let (Some(character), None) = (characters.next(), characters.next()) {
            // A letter or digit is its key, whatever case: an upper-case
            // letter typed would take Shift.
            let key = if character.is_ascii_alphabetic() {
                format!("Key{}", character.to_ascii_uppercase())
            } else if character.is_ascii_digit() {
                format!("Digit{character}")
            } else {
                return Ok(Binding::Typed(character));
            };
            return Binding::parse(&key);
        }
        let mouse = match name {
            "MouseLeft" => Some(MouseButton::Left),
            "MouseRight" => Some(MouseButton::Right),
            "MouseMiddle" => Some(MouseButton::Middle),
            "MouseBack" => Some(MouseButton::Back),
            "MouseForward" => Some(MouseButton::Forward),
            _ => name
                .strip_prefix("Mouse")
                .and_then(|n| n.parse().ok())
                .map(MouseButton::Other),
        };
        if let Some(button) = mouse {
            return Ok(Binding::Mouse(button));
        }
        // Any unit variant of KeyCode, by name, via reflection.
        KeyCode::from_reflect(&DynamicEnum::new(name, DynamicVariant::Unit))
            .map(Binding::Key)
            .ok_or_else(|| {
                format!(
                    "unknown key or button `{name}` (use KeyCode names like `KeyW`, `MouseLeft`, \
                     or a character)"
                )
            })
    }

    /// Whether two bindings are pressed by the same key or button.
    pub fn overlaps(self, other: Binding) -> bool {
        self.canonical() == other.canonical()
    }

    fn canonical(self) -> Self {
        match self {
            Binding::Key(key) => Binding::key(key),
            other => other,
        }
    }
}

impl fmt::Display for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label())
    }
}

impl Serialize for Binding {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.name())
    }
}

impl<'de> Deserialize<'de> for Binding {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Binding::parse(&name).map_err(de::Error::custom)
    }
}

/// The actions the player has bound away from their defaults. Saved as
/// a map of action to binding: `{ jump: "KeyV", use: "MouseLeft" }`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[serde(transparent)]
pub struct Bindings(BTreeMap<Action, Binding>);

impl Bindings {
    /// What `action` is bound to.
    pub fn get(&self, action: Action) -> Binding {
        self.0
            .get(&action)
            .copied()
            .unwrap_or_else(|| action.default_binding())
    }

    /// Binds `action` to `binding`: either side's modifier as the left's.
    /// What can't be bound isn't (see [`Binding::refusal`]).
    pub fn set(&mut self, action: Action, binding: Binding) {
        let binding = binding.canonical();
        if binding.refusal_for(action).is_some() {
            return;
        }
        if binding == action.default_binding() {
            self.0.remove(&action);
        } else {
            self.0.insert(action, binding);
        }
    }

    /// Puts `action` back on its default.
    pub fn reset(&mut self, action: Action) {
        self.0.remove(&action);
    }

    /// Puts every action back on its default.
    pub fn reset_all(&mut self) {
        self.0.clear();
    }

    /// Whether `action` is on its default.
    pub fn is_default(&self, action: Action) -> bool {
        !self.0.contains_key(&action)
    }

    /// The other actions bound to what `action` is.
    pub fn conflicts(&self, action: Action) -> Vec<Action> {
        let binding = self.get(action);
        Action::ALL
            .into_iter()
            .filter(|&other| other != action && self.get(other).overlaps(binding))
            .collect()
    }

    /// With what can't be bound ([`Binding::refusal`]) or needn't be saved
    /// (the defaults) left out.
    pub fn checked(self) -> Self {
        let mut checked = Bindings::default();
        for (action, binding) in self.0 {
            checked.set(action, binding);
        }
        checked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every saved name parses back to its binding, and the defaults
    /// are the keys the game has always had, none of them clashing and
    /// none a function key.
    #[test]
    fn bindings_save_by_name_and_the_defaults_dont_clash() {
        for binding in [
            Binding::Key(KeyCode::KeyW),
            Binding::Key(KeyCode::Space),
            Binding::Key(KeyCode::Numpad5),
            Binding::Mouse(MouseButton::Left),
            Binding::Mouse(MouseButton::Back),
            Binding::Mouse(MouseButton::Other(7)),
            Binding::Typed('/'),
            Binding::Typed('é'),
            Binding::Typed(';'),
        ] {
            assert_eq!(Binding::parse(&binding.name()), Ok(binding));
        }
        assert!(Binding::parse("KeyWW").is_err());
        // A letter or digit is its key, in either case.
        assert_eq!(Binding::parse("V"), Ok(Binding::Key(KeyCode::KeyV)));
        assert_eq!(Binding::parse("v"), Ok(Binding::Key(KeyCode::KeyV)));
        assert_eq!(Binding::parse("4"), Ok(Binding::Key(KeyCode::Digit4)));
        assert!(Binding::parse("").is_err());
        let bindings = Bindings::default();
        for action in Action::ALL {
            assert!(bindings.conflicts(action).is_empty(), "{action:?}");
            assert!(!bindings.get(action).is_function_key());
        }
        assert_eq!(bindings.get(Action::Jump), Binding::Key(KeyCode::Space));
        assert_eq!(bindings.get(Action::Command), Binding::Typed('/'));
    }

    /// Rebinding saves only what differs from the defaults; either
    /// side's modifier is one binding; function keys are refused; and
    /// two actions on one key are conflicts, both ways.
    #[test]
    fn rebinding_keeps_only_whats_changed() {
        let mut bindings = Bindings::default();
        bindings.set(Action::Sneak, Binding::Key(KeyCode::ShiftRight));
        assert!(bindings.is_default(Action::Sneak));
        bindings.set(Action::Jump, Binding::Key(KeyCode::F5));
        assert!(bindings.is_default(Action::Jump));
        // Left click never pauses; other actions may have it.
        bindings.set(Action::Pause, Binding::Mouse(MouseButton::Left));
        assert!(bindings.is_default(Action::Pause));
        bindings.set(Action::Jump, Binding::Key(KeyCode::KeyE));
        assert_eq!(bindings.get(Action::Jump), Binding::Key(KeyCode::KeyE));
        assert_eq!(bindings.conflicts(Action::Jump), [Action::Inventory]);
        assert_eq!(bindings.conflicts(Action::Inventory), [Action::Jump]);
        bindings.set(Action::Drop, Binding::Key(KeyCode::ControlRight));
        assert_eq!(
            bindings.get(Action::Drop),
            Binding::Key(KeyCode::ControlLeft)
        );
        assert_eq!(
            Binding::Key(KeyCode::ControlLeft)
                .keys()
                .collect::<Vec<_>>(),
            [KeyCode::ControlLeft, KeyCode::ControlRight]
        );
        assert_eq!(
            Binding::Key(KeyCode::KeyQ).keys().collect::<Vec<_>>(),
            [KeyCode::KeyQ]
        );
        assert_eq!(Binding::Typed('/').keys().count(), 0);
        assert_eq!(bindings.get(Action::Drop).label(), "Ctrl");
        bindings.set(Action::Hotbar2, Binding::Key(KeyCode::KeyZ));
        let text = json5::to_string(&bindings).unwrap();
        assert!(text.contains("hotbar_2: \"KeyZ\""), "{text}");
        assert_eq!(json5::from_str::<Bindings>(&text).unwrap(), bindings);
        bindings.reset(Action::Hotbar2);
        let text = json5::to_string(&bindings).unwrap();
        assert_eq!(text, "{\n  jump: \"KeyE\",\n  drop: \"ControlLeft\",\n}");
        assert_eq!(json5::from_str::<Bindings>(&text).unwrap(), bindings);
        bindings.reset(Action::Jump);
        assert!(bindings.conflicts(Action::Inventory).is_empty());
        bindings.reset_all();
        assert_eq!(bindings, Bindings::default());
    }

    #[test]
    fn bindings_show_short_names() {
        let label = |name: &str| Binding::parse(name).unwrap().label();
        assert_eq!(label("KeyW"), "W");
        assert_eq!(label("Digit3"), "3");
        assert_eq!(label("ShiftRight"), "Shift");
        assert_eq!(label("ArrowUp"), "Up");
        assert_eq!(label("Numpad4"), "Num 4");
        assert_eq!(label("Escape"), "Esc");
        assert_eq!(label("Space"), "Space");
        assert_eq!(label("MouseRight"), "Right click");
        assert_eq!(label("/"), "/");
        assert!(Binding::parse("F12").unwrap().is_function_key());
        assert!(!Binding::parse("Fn").unwrap().is_function_key());
    }
}
