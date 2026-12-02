//! The player's settings: `settings.json5` in the game's data folder
//! ([`DataFolder`](crate::save::DataFolder)), which the client reads as
//! it starts and writes when they change. The format is in
//! `docs/world-format.md`.

use std::{io, path::Path};

use bevy::reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::save::write_replacing;

/// The settings, in the data folder.
pub const SETTINGS_FILE: &str = "settings.json5";

/// `settings.json5`. What it leaves out is the default.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Reflect)]
#[serde(deny_unknown_fields, default)]
pub struct Settings {
    /// How loud everything is, 0 (silent) to 1.
    pub volume: f32,
    /// Levels of distant land drawn beyond the loaded chunks (see
    /// [`crate::far`]), 0 (none, the default) to [`crate::far::MAX_LEVELS`].
    pub distant_land: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            volume: 0.8,
            distant_land: 0,
        }
    }
}

impl Settings {
    /// The settings in `folder`: the defaults when there's no file, and
    /// when it can't be read (said in the error, which the caller logs).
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
        match json5::from_str::<Settings>(&text) {
            Ok(settings) => (settings.checked(), None),
            Err(error) => (
                Self::default(),
                Some(format!("{}: {error}", path.display())),
            ),
        }
    }

    /// Writes them to `folder`, replacing what was there.
    pub fn save(&self, folder: &Path) -> io::Result<()> {
        std::fs::create_dir_all(folder)?;
        let text = json5::to_string(self).map_err(io::Error::other)?;
        write_replacing(&folder.join(SETTINGS_FILE), text.as_bytes())
    }

    /// With every value in its range.
    pub fn checked(self) -> Self {
        Self {
            volume: if self.volume.is_finite() {
                self.volume.clamp(0.0, 1.0)
            } else {
                Self::default().volume
            },
            distant_land: self.distant_land.min(crate::far::MAX_LEVELS),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Settings saved come back the same; a folder without them gives the
    /// defaults, and a file that doesn't parse gives them too, with an
    /// error; a volume or distant land out of range is brought into
    /// it.
    #[test]
    fn settings_round_trip_and_fall_back() {
        let folder = crate::testing::temp_folder("settings");
        assert_eq!(Settings::load(&folder), (Settings::default(), None));
        let quiet = Settings {
            volume: 0.25,
            distant_land: 2,
        };
        quiet.save(&folder).unwrap();
        assert_eq!(Settings::load(&folder), (quiet, None));
        std::fs::write(folder.join(SETTINGS_FILE), "{ volume: 7 }").unwrap();
        assert_eq!(Settings::load(&folder).0.volume, 1.0);
        std::fs::write(folder.join(SETTINGS_FILE), "{ distant_land: 9 }").unwrap();
        assert_eq!(
            Settings::load(&folder).0.distant_land,
            crate::far::MAX_LEVELS
        );
        std::fs::write(folder.join(SETTINGS_FILE), "{ loudness: 1 }").unwrap();
        let (settings, error) = Settings::load(&folder);
        assert_eq!(settings, Settings::default());
        assert!(error.unwrap().contains("settings.json5"));
        // Left out, the default.
        std::fs::write(folder.join(SETTINGS_FILE), "{}").unwrap();
        assert_eq!(Settings::load(&folder).0, Settings::default());
    }
}
