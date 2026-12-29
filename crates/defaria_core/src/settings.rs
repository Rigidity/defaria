//! The player's settings: `settings.json5` in the game's data folder
//! ([`DataFolder`](crate::save::DataFolder)), which the client reads as
//! it starts and writes when they change. The format is in
//! `docs/world-format.md`.

pub mod bindings;

use std::{io, ops::RangeInclusive, path::Path};

use bevy::reflect::Reflect;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

use crate::save::write_replacing;

pub use bindings::{Action, Binding, Bindings};

/// The settings, in the data folder.
pub const SETTINGS_FILE: &str = "settings.json5";

/// `settings.json5`. What it leaves out is the default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Reflect)]
#[serde(deny_unknown_fields, default)]
pub struct Settings {
    /// How loud everything is, 0 (silent) to 1.
    pub volume: f32,
    /// How loud music is, 0 (none) to 1, on top of `volume`.
    pub music: f32,
    /// Whether the game has a window or the whole screen.
    pub window: WindowKind,
    /// Whether a frame is drawn for each time the screen shows one, so
    /// motion is even and nothing tears, rather than as many as can be.
    pub vsync: bool,
    /// The most frames drawn a second ([`FRAME_RATE_LIMITS`]); 0 for as
    /// many as can be.
    pub frame_rate_limit: u32,
    /// How bright the world is drawn, times the usual ([`BRIGHTNESSES`]).
    pub brightness: f32,
    /// Whether the edges of blocks are smoothed.
    pub smooth_edges: bool,
    /// How much of the world is seen, up and down, in degrees
    /// ([`FIELDS_OF_VIEW`]).
    pub field_of_view: f32,
    /// How much of the widening of the view as the player sprints or flies
    /// is shown, 0 (none) to 1.
    pub speed_widening: f32,
    /// How much of the view's sway as the player walks is shown, 0 (none)
    /// to 1.
    pub view_bob: f32,
    /// How strongly the screen flashes as the player's hurt or a stat
    /// warns, 0 (not at all) to 1.
    pub screen_flashes: f32,
    /// How far the view turns as the mouse moves, times the usual
    /// ([`MOUSE_SENSITIVITIES`]).
    pub mouse_sensitivity: f32,
    /// Whether moving the mouse up looks down.
    pub invert_mouse: bool,
    /// Levels of distant land drawn beyond the loaded chunks (see
    /// [`crate::far`]), 0 (none, the default) to [`crate::far::MAX_LEVELS`].
    pub distant_land: u8,
    /// How far out the land is loaded and drawn in full, in chunks
    /// sideways, in single player ([`RENDER_DISTANCES`]); beyond it is
    /// distant land, if any.
    pub render_distance: i32,
    /// How far out the world is simulated in single player, in chunks
    /// sideways ([`SIMULATION_DISTANCES`]): fluid flows and machines run
    /// only so near the player. At most the render distance.
    pub simulation_distance: i32,
    /// Whether mining a block that what's in hand can't damage switches to
    /// the first item in the hotbar that can (see [`crate::mining`]).
    pub switch_tools: ToolSwitch,
    /// How big the interface is.
    pub interface_size: InterfaceSize,
    /// How what the player carries is sorted.
    pub sort_items: SortItems,
    /// Whether the HUD shows the frames drawn a second.
    pub show_frame_rate: bool,
    /// Whether the frame profiler is shown, and frames timed.
    pub show_profiler: bool,
    /// Whether the HUD shows where the player is, as the voxel its feet
    /// are in.
    pub show_coordinates: bool,
    /// Whether the HUD shows which way the player faces, to the nearest
    /// eighth of a turn.
    pub show_direction: bool,
    /// Whether the HUD shows the minimap.
    pub show_minimap: bool,
    /// Whether waypoints show in the world and on the minimap; the map
    /// screen always has them.
    pub show_waypoints: bool,
    /// Whether the HUD says what the player looks at.
    pub show_looked_at: bool,
    /// The keys and buttons the player has rebound (see [`bindings`]):
    /// only those, the rest are the defaults.
    pub bindings: Bindings,
}

/// Leaves out of `entries` those that aren't a `T` on their own, and notes
/// each in `left_out`, `under` what it's in.
fn keep_readable<T: DeserializeOwned>(
    entries: &mut Map<String, Value>,
    under: &str,
    left_out: &mut Vec<String>,
) {
    entries.retain(|name, value| {
        let alone = Map::from_iter([(name.clone(), value.clone())]);
        let readable = serde_json::from_value::<T>(Value::Object(alone)).is_ok();
        if !readable {
            left_out.push(format!("{under}{name}"));
        }
        readable
    });
}

/// When mining may select a different tool from the hotbar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[serde(rename_all = "snake_case")]
pub enum ToolSwitch {
    /// Only when the player is already holding a tool.
    #[default]
    ToolsOnly,
    Always,
    Never,
}

/// How big the interface is: it grows with the window, to a share of what
/// fits in it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceSize {
    /// As big as fits.
    #[default]
    Large,
    Medium,
    Small,
}

impl InterfaceSize {
    /// The sizes, smallest first.
    pub const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];
}

/// Whether the game has a window or the whole screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[serde(rename_all = "snake_case")]
pub enum WindowKind {
    #[default]
    Windowed,
    Fullscreen,
}

/// How what the player carries is sorted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[serde(rename_all = "snake_case")]
pub enum SortItems {
    /// By category, each under its heading.
    #[default]
    Kind,
    /// The stacks that weigh the most first.
    Heaviest,
    /// The kinds that arrived last first.
    Newest,
}

impl SortItems {
    pub const ALL: [Self; 3] = [Self::Kind, Self::Heaviest, Self::Newest];
}

/// The frame rate limits a player may pick, but for none.
pub const FRAME_RATE_LIMITS: RangeInclusive<u32> = 30..=240;
/// The brightnesses a player may pick, times the usual.
pub const BRIGHTNESSES: RangeInclusive<f32> = 0.5..=2.0;
/// The fields of view a player may pick, in degrees up and down.
pub const FIELDS_OF_VIEW: RangeInclusive<f32> = 50.0..=110.0;
/// The mouse sensitivities a player may pick, times the usual.
pub const MOUSE_SENSITIVITIES: RangeInclusive<f32> = 0.1..=4.0;
/// The render distances a player may pick, in chunks.
pub const RENDER_DISTANCES: RangeInclusive<i32> = 6..=48;
/// The simulation distances a player may pick, in chunks.
pub const SIMULATION_DISTANCES: RangeInclusive<i32> = 2..=32;

impl Default for Settings {
    fn default() -> Self {
        Self {
            volume: 0.8,
            music: 0.5,
            window: WindowKind::default(),
            vsync: true,
            frame_rate_limit: 0,
            brightness: 1.0,
            smooth_edges: true,
            field_of_view: 70.0,
            speed_widening: 1.0,
            view_bob: 1.0,
            screen_flashes: 1.0,
            mouse_sensitivity: 1.0,
            invert_mouse: false,
            distant_land: 0,
            render_distance: crate::streaming::StreamingSettings::default().surface,
            simulation_distance: crate::streaming::StreamingSettings::default().simulation,
            switch_tools: ToolSwitch::default(),
            interface_size: InterfaceSize::default(),
            sort_items: SortItems::default(),
            show_frame_rate: false,
            show_profiler: false,
            show_coordinates: true,
            show_direction: true,
            show_minimap: true,
            show_waypoints: true,
            show_looked_at: true,
            bindings: Bindings::default(),
        }
    }
}

impl Settings {
    /// The settings in `folder`: the defaults when there's no file, and
    /// when it can't be read. What of it was left out is said, as an error
    /// is, for the caller to log.
    pub fn load(folder: &Path) -> (Self, Option<String>) {
        let path = folder.join(SETTINGS_FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return (Self::default(), None);
            }
            Err(error) => {
                return (
                    Self::default(),
                    Some(format!("{}: {error}", path.display())),
                );
            }
        };
        let name = path.display();
        match Self::read(&text) {
            Ok((settings, left_out)) if left_out.is_empty() => (settings, None),
            Ok((settings, left_out)) => (
                settings,
                Some(format!("{name}: left out {}", left_out.join(", "))),
            ),
            Err(error) => (
                Self::default(),
                Some(format!("{name}: {error}; using the default settings")),
            ),
        }
    }

    /// The settings in `text`, and which of its entries were left out: those
    /// this version doesn't know (another's, say) or can't read, each a
    /// setting or a binding. The rest count all the same.
    fn read(text: &str) -> Result<(Self, Vec<String>), json5::Error> {
        let mut entries: Map<String, Value> = json5::from_str(text)?;
        let mut left_out = Vec::new();
        if let Some(Value::Object(bindings)) = entries.get_mut("bindings") {
            keep_readable::<Bindings>(bindings, "bindings.", &mut left_out);
        }
        keep_readable::<Self>(&mut entries, "", &mut left_out);
        let settings: Self = json5::from_str(&Value::Object(entries).to_string())?;
        Ok((settings.checked(), left_out))
    }

    /// Writes them to `folder`, replacing what was there.
    pub fn save(&self, folder: &Path) -> io::Result<()> {
        std::fs::create_dir_all(folder)?;
        let text = json5::to_string(self).map_err(io::Error::other)?;
        write_replacing(&folder.join(SETTINGS_FILE), text.as_bytes())
    }

    /// With every value in its range.
    pub fn checked(self) -> Self {
        let render_distance = self
            .render_distance
            .clamp(*RENDER_DISTANCES.start(), *RENDER_DISTANCES.end());
        let within = |value: f32, range: RangeInclusive<f32>, default: f32| {
            if value.is_finite() {
                value.clamp(*range.start(), *range.end())
            } else {
                default
            }
        };
        let level = |value: f32, default: f32| within(value, 0.0..=1.0, default);
        let defaults = Self::default();
        Self {
            volume: level(self.volume, defaults.volume),
            music: level(self.music, defaults.music),
            window: self.window,
            vsync: self.vsync,
            frame_rate_limit: match self.frame_rate_limit {
                0 => 0,
                limit => limit.clamp(*FRAME_RATE_LIMITS.start(), *FRAME_RATE_LIMITS.end()),
            },
            brightness: within(self.brightness, BRIGHTNESSES, defaults.brightness),
            smooth_edges: self.smooth_edges,
            field_of_view: within(self.field_of_view, FIELDS_OF_VIEW, defaults.field_of_view),
            speed_widening: level(self.speed_widening, defaults.speed_widening),
            view_bob: level(self.view_bob, defaults.view_bob),
            screen_flashes: level(self.screen_flashes, defaults.screen_flashes),
            mouse_sensitivity: within(
                self.mouse_sensitivity,
                MOUSE_SENSITIVITIES,
                defaults.mouse_sensitivity,
            ),
            invert_mouse: self.invert_mouse,
            distant_land: self.distant_land.min(crate::far::MAX_LEVELS),
            switch_tools: self.switch_tools,
            interface_size: self.interface_size,
            sort_items: self.sort_items,
            show_frame_rate: self.show_frame_rate,
            show_profiler: self.show_profiler,
            show_coordinates: self.show_coordinates,
            show_direction: self.show_direction,
            show_minimap: self.show_minimap,
            show_waypoints: self.show_waypoints,
            show_looked_at: self.show_looked_at,
            render_distance,
            simulation_distance: self
                .simulation_distance
                .clamp(*SIMULATION_DISTANCES.start(), *SIMULATION_DISTANCES.end())
                .min(render_distance),
            bindings: self.bindings.checked(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Settings saved come back the same; a folder without them gives the
    /// defaults, and a file that doesn't parse gives them too, with an
    /// error; a volume, music volume, distant land or distance out of
    /// range is brought into it.
    #[test]
    fn settings_round_trip_and_fall_back() {
        let folder = crate::testing::temp_folder("settings");
        assert_eq!(Settings::load(&folder), (Settings::default(), None));
        let mut quiet = Settings {
            volume: 0.25,
            music: 0.1,
            window: WindowKind::Fullscreen,
            vsync: false,
            frame_rate_limit: 120,
            brightness: 1.5,
            smooth_edges: false,
            field_of_view: 95.0,
            speed_widening: 0.25,
            view_bob: 0.0,
            screen_flashes: 0.5,
            mouse_sensitivity: 2.5,
            invert_mouse: true,
            distant_land: 2,
            switch_tools: ToolSwitch::Never,
            interface_size: InterfaceSize::Small,
            sort_items: SortItems::Newest,
            show_frame_rate: true,
            show_profiler: true,
            show_coordinates: false,
            show_direction: false,
            show_minimap: false,
            show_waypoints: false,
            show_looked_at: false,
            render_distance: 12,
            simulation_distance: 4,
            bindings: Bindings::default(),
        };
        quiet.bindings.set(
            Action::Jump,
            Binding::Mouse(bevy::input::mouse::MouseButton::Middle),
        );
        quiet.save(&folder).unwrap();
        assert_eq!(Settings::load(&folder), (quiet, None));
        std::fs::write(folder.join(SETTINGS_FILE), "{ volume: 7 }").unwrap();
        assert_eq!(Settings::load(&folder).0.volume, 1.0);
        std::fs::write(folder.join(SETTINGS_FILE), "{ music: -2 }").unwrap();
        assert_eq!(Settings::load(&folder).0.music, 0.0);
        std::fs::write(folder.join(SETTINGS_FILE), "{ distant_land: 9 }").unwrap();
        assert_eq!(
            Settings::load(&folder).0.distant_land,
            crate::far::MAX_LEVELS
        );
        // Distances in range, and simulated no further than drawn.
        std::fs::write(
            folder.join(SETTINGS_FILE),
            "{ render_distance: 1000, simulation_distance: 1 }",
        )
        .unwrap();
        let far = Settings::load(&folder).0;
        assert_eq!((far.render_distance, far.simulation_distance), (48, 2));
        std::fs::write(
            folder.join(SETTINGS_FILE),
            "{ render_distance: 8, simulation_distance: 20 }",
        )
        .unwrap();
        let near = Settings::load(&folder).0;
        assert_eq!((near.render_distance, near.simulation_distance), (8, 8));
        // Nothing but its own entry is lost to one that's unknown, or that
        // can't be read.
        std::fs::write(
            folder.join(SETTINGS_FILE),
            "{ loudness: 1, music: 0.2, volume: 'loud', interface_size: 'vast', bindings: { jump: 'KeyV' } }",
        )
        .unwrap();
        let (settings, error) = Settings::load(&folder);
        let mut expected = Settings {
            music: 0.2,
            ..Settings::default()
        };
        expected
            .bindings
            .set(Action::Jump, Binding::parse("KeyV").unwrap());
        assert_eq!(settings, expected);
        let error = error.unwrap();
        for name in ["settings.json5", "loudness", "volume", "interface_size"] {
            assert!(error.contains(name), "{error}");
        }
        assert!(!error.contains("music"), "{error}");
        // A file that isn't one at all gives the defaults.
        std::fs::write(folder.join(SETTINGS_FILE), "{ volume: ").unwrap();
        let (settings, error) = Settings::load(&folder);
        assert_eq!(settings, Settings::default());
        assert!(error.unwrap().contains("using the default settings"));
        // A function key, or a default, isn't kept as a binding; an
        // unknown key is an error.
        std::fs::write(
            folder.join(SETTINGS_FILE),
            "{ bindings: { jump: 'F3', sneak: 'ShiftRight', use: 'KeyV' } }",
        )
        .unwrap();
        let bindings = Settings::load(&folder).0.bindings;
        assert!(bindings.is_default(Action::Jump) && bindings.is_default(Action::Sneak));
        assert_eq!(
            bindings.get(Action::Use),
            Binding::Key(bevy::input::keyboard::KeyCode::KeyV)
        );
        // A binding that doesn't parse is left out, and said; the rest
        // of the file stays.
        std::fs::write(
            folder.join(SETTINGS_FILE),
            "{ volume: 0.3, bindings: { jump: 'Nope', fly: 'KeyX', use: 'KeyV' } }",
        )
        .unwrap();
        let (settings, error) = Settings::load(&folder);
        assert_eq!(settings.volume, 0.3);
        assert!(settings.bindings.is_default(Action::Jump));
        assert_eq!(
            settings.bindings.get(Action::Use),
            Binding::Key(bevy::input::keyboard::KeyCode::KeyV)
        );
        let error = error.unwrap();
        assert!(
            error.contains("left out bindings.fly, bindings.jump"),
            "{error}"
        );
        // Enter, or a key with no name, isn't kept.
        std::fs::write(
            folder.join(SETTINGS_FILE),
            "{ bindings: { chat: 'Enter', drop: 'NumpadEnter' } }",
        )
        .unwrap();
        assert_eq!(Settings::load(&folder).0.bindings, Bindings::default());
        // Left out, the default.
        std::fs::write(folder.join(SETTINGS_FILE), "{}").unwrap();
        assert_eq!(Settings::load(&folder).0, Settings::default());
    }
}
