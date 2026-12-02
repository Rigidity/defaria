//! Saved worlds' folders: where they live on disk, the world list and
//! each world's `world.json5`. What's in them (regions of chunks, the
//! players) is the server's to read and write (`defaria_server::save`).
//! The file formats are in `docs/world-format.md`.
//!
//! The game's own folder is [`data_dir`]: `Defaria` in Application Support
//! on macOS (`%APPDATA%` on Windows, `$XDG_DATA_HOME` on Linux), which
//! also holds the install's identity (`defaria::identity`). Each world is
//! a folder in its `worlds` folder holding `world.json5` (the seed and
//! format version), a `regions` folder of region files and a `players`
//! folder of players' files.

use std::{
    io,
    path::{Path, PathBuf},
};

use bevy::prelude::*;
use serde::Deserialize;

/// The `world.json5` format this build writes. 2 keeps players by id, in
/// `players/` (a format 1 world's `player.json5` is left alone, unread);
/// 3 keeps the world's time; 4 the sea's balance; 5 names the world's
/// planet; 6 the terrain generator's version; 7 keeps the weather.
pub const WORLD_FORMAT: u32 = 7;
/// The version of the terrain generator (the server's `worldgen`) this
/// build generates new worlds with. A world records the version that
/// made it, and a world made by a newer one than this build knows is
/// played without saving, as a newer format is. Bumped whenever a planet
/// would generate differently: see "The generator's version" in
/// `docs/decisions.md`. 2 added caves; 3 biomes; 4 rivers and plateaus; 5 biomes' features.
pub const GENERATOR: u32 = 5;
/// The world's settings file, in its folder.
pub const WORLD_FILE: &str = "world.json5";
/// The folder of region files, in the world's.
pub const REGIONS_DIR: &str = "regions";

/// The game's folder for saves and settings, or `None` if the system
/// doesn't say where home is.
pub fn data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")?;
        Some(PathBuf::from(home).join("Library/Application Support/Defaria"))
    }
    #[cfg(windows)]
    {
        Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Defaria"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?;
        Some(data.join("defaria"))
    }
}

/// The game's data folder ([`data_dir`], or `--data`): where the
/// install's identity, profile and saved servers are kept (and, for the
/// game itself, its worlds). Without it, they're kept in memory.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct DataFolder(pub PathBuf);

/// The planet a new world is put on, by id, rather than the first
/// loaded (a scenario's `planet`). A saved world stays on its own.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct NewWorldPlanet(pub String);

/// The folder of the world to load and save. Without this resource the
/// world is kept in memory only.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct WorldFolder(pub PathBuf);

/// `world.json5`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldInfo {
    pub format: u32,
    pub seed: u64,
    /// The planet the world is on, by id, picked when it's made. A world
    /// saved before format 5 has none, and is put on the first planet
    /// loaded when it's next played.
    #[serde(default)]
    pub planet: Option<String>,
    /// The world's time (`day::WorldTime`), once it's been played: a world
    /// not yet played, or saved before format 3, starts at its planet's
    /// `start`.
    #[serde(default)]
    pub time: Option<u64>,
    /// What the sea has taken in, less what it's given, in thousandths of
    /// a block (`fluid::SeaBalance`), once it's moved any: it sets the
    /// sea's level. None for a world saved before format 4, whose sea
    /// starts where its planet says.
    #[serde(default)]
    pub sea: Option<i64>,
    /// The version of the generator that made it ([`GENERATOR`]): 1 for a
    /// world saved before format 6, whose terrain was the heightmap that
    /// version 1 still generates.
    #[serde(default)]
    pub generator: Option<u32>,
    /// The weather (`weather::Weather`), once it's been played: a world
    /// not yet played, or saved before format 7, starts dry.
    #[serde(default)]
    pub weather: Option<crate::weather::Weather>,
}

impl WorldInfo {
    fn to_json5(&self) -> String {
        let time = self
            .time
            .map_or(String::new(), |time| format!("  time: {time},\n"));
        let sea = self
            .sea
            .map_or(String::new(), |sea| format!("  sea: {sea},\n"));
        let planet = self.planet.as_ref().map_or(String::new(), |planet| {
            // Ids are letters, digits and `_:-./()`: nothing to escape.
            format!("  planet: \"{planet}\",\n")
        });
        let generator = self.generator.map_or(String::new(), |generator| {
            format!("  generator: {generator},\n")
        });
        let weather = self.weather.map_or(String::new(), |weather| {
            let until = weather
                .until
                .map_or(String::new(), |until| format!(", until: {until}"));
            format!("  weather: {{ rain: {}{until} }},\n", weather.rain)
        });
        format!(
            "// A Defaria world. Its chunks are in regions/; see docs/world-format.md.\n\
             {{\n  format: {},\n  seed: {},\n{generator}{planet}{time}{sea}{weather}}}\n",
            self.format, self.seed
        )
    }

    /// Writes it as `folder`'s `world.json5`.
    fn write(&self, folder: &Path) -> Result<(), String> {
        let path = folder.join(WORLD_FILE);
        write_atomically(&path, self.to_json5().as_bytes())
            .map_err(|error| format!("can't write {}: {error}", path.display()))
    }
}

/// Writes the world's `world.json5`, as this build's format, keeping the
/// world's `seed`, `generator`, `planet`, `time`, `sea` balance and
/// `weather` (the server's, as it saves).
pub fn save_world_info(
    folder: &Path,
    seed: u64,
    generator: u32,
    planet: &str,
    time: u64,
    sea: i64,
    weather: crate::weather::Weather,
) -> Result<(), String> {
    WorldInfo {
        format: WORLD_FORMAT,
        seed,
        planet: Some(planet.into()),
        time: Some(time),
        sea: Some(sea),
        generator: Some(generator),
        weather: Some(weather),
    }
    .write(folder)
}

/// Reads the world's `world.json5`, or writes a new one with `seed` for a
/// new world. A world that names no planet is put on `planet`. Returns
/// what it says.
pub fn open_world(folder: &Path, seed: u64, planet: &str) -> Result<WorldInfo, String> {
    let path = folder.join(WORLD_FILE);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let info: WorldInfo =
                json5::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
            if info.format > WORLD_FORMAT {
                return Err(format!(
                    "{} is world format {}, newer than this build's {WORLD_FORMAT}",
                    path.display(),
                    info.format
                ));
            }
            let generator = info.generator.unwrap_or(1);
            if generator > GENERATOR {
                return Err(format!(
                    "{} was made by terrain generator {generator}, newer than this build's \
                     {GENERATOR}",
                    path.display()
                ));
            }
            // Written again, so when it was last written is when the world
            // was last played (see `list_worlds`), and as this build's
            // format, which it's now played as.
            let info = WorldInfo {
                format: WORLD_FORMAT,
                planet: info.planet.or_else(|| Some(planet.into())),
                generator: Some(generator),
                ..info
            };
            info.write(folder)?;
            Ok(info)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            std::fs::create_dir_all(folder.join(REGIONS_DIR))
                .map_err(|error| format!("can't create {}: {error}", folder.display()))?;
            let info = WorldInfo {
                format: WORLD_FORMAT,
                seed,
                planet: Some(planet.into()),
                time: None,
                sea: None,
                generator: Some(GENERATOR),
                weather: None,
            };
            info.write(folder)?;
            Ok(info)
        }
        Err(error) => Err(format!("can't read {}: {error}", path.display())),
    }
}

/// The folder of saved worlds, in the game's folder ([`data_dir`]).
pub fn worlds_dir() -> Option<PathBuf> {
    Some(data_dir()?.join("worlds"))
}

/// A saved world, as the world list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedWorld {
    pub folder: PathBuf,
    /// Its folder's name.
    pub name: String,
    pub seed: u64,
    /// When it was last played: when its `world.json5` was last written.
    pub last_played: std::time::SystemTime,
}

/// The worlds in `worlds`, the most recently played first. Folders that
/// aren't worlds (no `world.json5`, or one this build can't read) are left
/// out.
pub fn list_worlds(worlds: &Path) -> Vec<SavedWorld> {
    let Ok(entries) = std::fs::read_dir(worlds) else {
        return Vec::new();
    };
    let mut found: Vec<SavedWorld> = entries
        .flatten()
        .filter_map(|entry| {
            let folder = entry.path();
            // One being deleted.
            if entry.file_name().to_string_lossy().starts_with(DELETING) {
                return None;
            }
            let path = folder.join(WORLD_FILE);
            let text = std::fs::read_to_string(&path).ok()?;
            let info: WorldInfo = json5::from_str(&text).ok()?;
            // A newer build's: it couldn't be played as it is.
            if info.format > WORLD_FORMAT {
                return None;
            }
            let last_played = std::fs::metadata(&path).ok()?.modified().ok()?;
            Some(SavedWorld {
                name: folder.file_name()?.to_string_lossy().into_owned(),
                folder,
                seed: info.seed,
                last_played,
            })
        })
        .collect();
    found.sort_by(|a, b| b.last_played.cmp(&a.last_played).then(a.name.cmp(&b.name)));
    found
}

/// Creates a new world named `name` in `worlds`, with `seed`, on `planet`,
/// and returns
/// its folder. The folder is the name with characters folder names can't
/// have left out, and a number after it if one of that name is there
/// already.
pub fn create_world(worlds: &Path, name: &str, seed: u64, planet: &str) -> Result<PathBuf, String> {
    let clean: String = name
        .chars()
        .filter(|c| {
            !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control()
        })
        .collect();
    let clean = clean.trim().trim_start_matches('.');
    let base = if clean.is_empty() { "New World" } else { clean };
    let folder = (1..)
        .map(|n| match n {
            1 => worlds.join(base),
            n => worlds.join(format!("{base} ({n})")),
        })
        .find(|folder| !folder.exists())
        .expect("some number is free");
    open_world(&folder, seed, planet)?;
    Ok(folder)
}

/// Deletes the saved world in `folder`, everything in it, as the world
/// list's **Delete** does. Only a world straight inside `worlds` (with its
/// `world.json5`) is deleted: anything else, or a link to a folder
/// elsewhere, is refused, so a wrong path can never take more than the
/// one world.
pub fn delete_world(worlds: &Path, folder: &Path) -> Result<(), String> {
    let shown = folder.display();
    let worlds = worlds
        .canonicalize()
        .map_err(|error| format!("can't find the worlds folder: {error}"))?;
    let meta = std::fs::symlink_metadata(folder)
        .map_err(|error| format!("can't find {shown}: {error}"))?;
    if !meta.is_dir() {
        return Err(format!("{shown} isn't a world's folder"));
    }
    let real = folder
        .canonicalize()
        .map_err(|error| format!("can't find {shown}: {error}"))?;
    if real.parent() != Some(worlds.as_path()) {
        return Err(format!("{shown} isn't in the worlds folder"));
    }
    if !real.join(WORLD_FILE).is_file() {
        return Err(format!("{shown} isn't a world (it has no {WORLD_FILE})"));
    }
    // Out of the list in one step, so a delete stopped partway (a file
    // held open) leaves no half a world there, and is finished next time.
    let name = real
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    let doomed = worlds.join(format!("{DELETING}{}", name.unwrap_or_default()));
    std::fs::rename(&real, &doomed).map_err(|error| format!("can't delete {shown}: {error}"))?;
    let removed = std::fs::remove_dir_all(&doomed);
    clear_deleted(&worlds);
    removed.map_err(|error| format!("can't delete all of {shown}: {error}"))
}

/// What a world's folder is renamed to start with while it's deleted.
const DELETING: &str = ".deleting-";

/// Finishes deleting worlds a delete left partway.
fn clear_deleted(worlds: &Path) {
    let Ok(entries) = std::fs::read_dir(worlds) else {
        return;
    };
    for entry in entries.flatten() {
        let deleting = entry.file_name().to_string_lossy().starts_with(DELETING);
        let folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if deleting && folder {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// The seed a new world's seed field means: a number as it is, other
/// text hashed (so a word makes the same world every time), and nothing
/// a random seed.
pub fn seed_from_text(text: &str) -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let text = text.trim();
    if text.is_empty() {
        return std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish();
    }
    if let Ok(seed) = text.parse::<u64>() {
        return seed;
    }
    if let Ok(seed) = text.parse::<i64>() {
        return seed as u64;
    }
    // FNV-1a: the same on every build and platform.
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ byte as u64).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Writes `data` to a temporary file next to `path`, then moves it over
/// `path`, so `path` is always either the old file or the new one.
pub fn write_atomically(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    let temp = PathBuf::from(temp);
    std::fs::write(&temp, data)?;
    std::fs::rename(&temp, path)
}

/// A temporary file's name next to `path`, unique to this process and
/// call, so two writers never share one.
fn temp_beside(path: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.subsec_nanos());
    let mut name = path.as_os_str().to_owned();
    name.push(format!(
        ".{}.{}.{nanos}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    PathBuf::from(name)
}

/// Writes `data` to a new temporary file next to `path`, of its own (no
/// other writer shares its name), synced to disk, and returns its path.
/// The folder it goes in is made if it isn't there yet (a data folder
/// before anything else has been saved in it).
/// A `secret` one is readable only by its owner from the start (on unix;
/// on Windows the data folder's own per-user permissions keep it).
pub fn write_temp(path: &Path, data: &[u8], secret: bool) -> io::Result<PathBuf> {
    use std::io::Write;
    if let Some(folder) = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    {
        std::fs::create_dir_all(folder)?;
    }
    let temp = temp_beside(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if secret {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = secret;
    let written = options.open(&temp).and_then(|mut file| {
        file.write_all(data)?;
        file.sync_all()
    });
    match written {
        Ok(()) => Ok(temp),
        Err(error) => {
            let _ = std::fs::remove_file(&temp);
            Err(error)
        }
    }
}

/// Writes `data` to `path` whole, through a temporary file of its own (so
/// two writers don't trip over each other's), replacing what's there.
pub fn write_replacing(path: &Path, data: &[u8]) -> io::Result<()> {
    let temp = write_temp(path, data, false)?;
    std::fs::rename(&temp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&temp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::temp_folder;

    fn seed(info: Result<WorldInfo, String>) -> Result<u64, String> {
        info.map(|info| info.seed)
    }

    /// Deleting a world takes its folder and everything in it, and
    /// nothing else: not the other worlds, nor what's beside the worlds
    /// folder; and it refuses what isn't a world in the worlds folder.
    #[test]
    fn deleting_a_world_takes_only_that_world() {
        let data = temp_folder("delete-world");
        let worlds = data.join("worlds");
        std::fs::create_dir_all(&worlds).unwrap();
        std::fs::write(data.join("identity.pem"), "key").unwrap();
        let doomed = create_world(&worlds, "Doomed", 1, "a:home").unwrap();
        let kept = create_world(&worlds, "Kept", 2, "a:home").unwrap();
        // A prefix of the doomed one's name, which a careless match
        // would take too.
        let prefix = create_world(&worlds, "Doom", 3, "a:home").unwrap();
        std::fs::create_dir_all(doomed.join("region")).unwrap();
        std::fs::write(doomed.join("region/r.0.0.0"), "chunks").unwrap();

        // A delete stopped partway is out of the list, and finished by
        // the next.
        let stopped = worlds.join(format!("{DELETING}Old"));
        std::fs::create_dir_all(stopped.join("region")).unwrap();
        std::fs::write(stopped.join(WORLD_FILE), "{ format: 1, seed: 5 }").unwrap();
        assert_eq!(list_worlds(&worlds).len(), 3);

        delete_world(&worlds, &doomed).unwrap();
        assert!(!doomed.exists());
        assert!(!stopped.exists());
        assert!(!worlds.join(format!("{DELETING}Doomed")).exists());
        assert!(kept.join(WORLD_FILE).is_file());
        assert!(prefix.join(WORLD_FILE).is_file());
        assert!(data.join("identity.pem").is_file());
        let left: Vec<String> = list_worlds(&worlds)
            .into_iter()
            .map(|world| world.name)
            .collect();
        assert_eq!(left.len(), 2, "{left:?}");

        // Gone already, the worlds folder itself, a folder outside it, a
        // folder in it that isn't a world, a path through `..`: refused,
        // and nothing touched.
        assert!(delete_world(&worlds, &doomed).is_err());
        assert!(delete_world(&worlds, &worlds).is_err());
        assert!(delete_world(&worlds, &data).is_err());
        let not_a_world = worlds.join("Notes");
        std::fs::create_dir_all(&not_a_world).unwrap();
        assert!(delete_world(&worlds, &not_a_world).is_err());
        assert!(not_a_world.exists());
        let outside = temp_folder("delete-world-outside");
        open_world(&outside, 1, "a:home").unwrap();
        assert!(
            delete_world(
                &worlds,
                &worlds
                    .join("..")
                    .join("..")
                    .join(outside.file_name().unwrap())
            )
            .is_err()
        );
        assert!(delete_world(&worlds, &outside).is_err());
        assert!(outside.join(WORLD_FILE).is_file());
        assert!(data.join("identity.pem").is_file());

        // A link in the worlds folder to a world elsewhere isn't deleted
        // through, nor is what it points at.
        #[cfg(unix)]
        {
            let link = worlds.join("Linked");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            assert!(delete_world(&worlds, &link).is_err());
            assert!(outside.join(WORLD_FILE).is_file());
        }
    }

    #[test]
    fn world_info_keeps_the_first_seed() {
        let folder = temp_folder("info");
        assert_eq!(seed(open_world(&folder, 42, "a:home")), Ok(42));
        assert_eq!(
            seed(open_world(&folder, 7, "a:home")),
            Ok(42),
            "the saved seed wins"
        );
        // An older world is played, and written back as this build's.
        std::fs::write(folder.join(WORLD_FILE), "{ format: 1, seed: 5 }").unwrap();
        assert_eq!(seed(open_world(&folder, 7, "a:home")), Ok(5));
        let text = std::fs::read_to_string(folder.join(WORLD_FILE)).unwrap();
        let info: WorldInfo = json5::from_str(&text).unwrap();
        assert_eq!(info.format, WORLD_FORMAT);
        std::fs::write(folder.join(WORLD_FILE), "{ format: 99, seed: 1 }").unwrap();
        assert!(
            open_world(&folder, 7, "a:home")
                .unwrap_err()
                .contains("newer")
        );
    }

    /// A world not yet played has no time, sea balance or weather; once
    /// saved with them, it opens with them, and keeps its seed.
    #[test]
    fn world_info_keeps_the_time_the_sea_and_the_weather() {
        let folder = temp_folder("info-time");
        let info = open_world(&folder, 42, "a:home").unwrap();
        assert_eq!((info.time, info.sea), (None, None));
        assert_eq!(info.weather, None);
        let rain = crate::weather::Weather {
            rain: 0.75,
            until: Some(20_000),
        };
        save_world_info(&folder, 42, 1, "a:mars", 12_345, -6_789, rain).unwrap();
        let info = open_world(&folder, 7, "a:home").unwrap();
        assert_eq!(
            (info.seed, info.time, info.sea),
            (42, Some(12_345), Some(-6_789))
        );
        assert_eq!(info.weather, Some(rain));
        let info = open_world(&folder, 7, "a:home").unwrap();
        assert_eq!((info.time, info.sea), (Some(12_345), Some(-6_789)));
        // The planet it was saved on wins over the one asked for.
        assert_eq!(info.planet.as_deref(), Some("a:mars"));
        // Undecided weather is kept as such.
        let dry = crate::weather::Weather::default();
        save_world_info(&folder, 42, 1, "a:mars", 12_345, 0, dry).unwrap();
        assert_eq!(open_world(&folder, 7, "a:home").unwrap().weather, Some(dry));
    }

    /// A new world records this build's generator; one saved before
    /// worlds recorded theirs was made by the first, and keeps it; one
    /// made by a newer generator isn't played as it is.
    #[test]
    fn world_info_records_the_generator() {
        let folder = temp_folder("info-generator");
        let info = open_world(&folder, 1, "a:home").unwrap();
        assert_eq!(info.generator, Some(GENERATOR));
        std::fs::write(folder.join(WORLD_FILE), "{ format: 5, seed: 5 }").unwrap();
        assert_eq!(open_world(&folder, 1, "a:home").unwrap().generator, Some(1));
        let text = std::fs::read_to_string(folder.join(WORLD_FILE)).unwrap();
        assert!(text.contains("generator: 1,"), "{text}");
        let newer = format!("{{ format: 6, seed: 5, generator: {} }}", GENERATOR + 1);
        std::fs::write(folder.join(WORLD_FILE), newer).unwrap();
        let error = open_world(&folder, 1, "a:home").unwrap_err();
        assert!(error.contains("generator"), "{error}");
    }

    /// A new world is on the planet asked for; one saved before worlds
    /// named theirs is put on it too, and keeps it.
    #[test]
    fn world_info_names_the_planet() {
        let folder = temp_folder("info-planet");
        let info = open_world(&folder, 1, "a:home").unwrap();
        assert_eq!(info.planet.as_deref(), Some("a:home"));
        std::fs::write(folder.join(WORLD_FILE), "{ format: 4, seed: 5 }").unwrap();
        let info = open_world(&folder, 1, "b:moon").unwrap();
        assert_eq!(info.planet.as_deref(), Some("b:moon"));
        let info = open_world(&folder, 1, "a:home").unwrap();
        assert_eq!(info.planet.as_deref(), Some("b:moon"));
    }

    #[test]
    fn the_data_folder_is_named_for_the_game() {
        let dir = data_dir().expect("tests run with a home folder");
        let name = dir.file_name().unwrap().to_string_lossy().to_lowercase();
        assert_eq!(name, "defaria");
        #[cfg(target_os = "macos")]
        assert!(dir.ends_with("Library/Application Support/Defaria"));
    }

    /// New worlds go in folders named after them (a number added when the
    /// name's taken, characters folders can't have left out), and the list
    /// shows them, the most recently played first.
    #[test]
    fn worlds_are_created_and_listed() {
        let worlds = temp_folder("world-list");
        let first = create_world(&worlds, "My World", 7, "a:home").unwrap();
        let second = create_world(&worlds, "My World", 8, "a:home").unwrap();
        let odd = create_world(&worlds, "  a/b:c  ", 9, "a:home").unwrap();
        let unnamed = create_world(&worlds, "", 10, "a:home").unwrap();
        assert_eq!(first, worlds.join("My World"));
        assert_eq!(second, worlds.join("My World (2)"));
        assert_eq!(odd, worlds.join("abc"));
        assert_eq!(unnamed, worlds.join("New World"));
        // Not a world, and a newer build's: left out.
        std::fs::create_dir_all(worlds.join("junk")).unwrap();
        let newer = worlds.join("newer");
        std::fs::create_dir_all(&newer).unwrap();
        std::fs::write(newer.join(WORLD_FILE), "{ format: 99, seed: 1 }").unwrap();
        // Played in this order, oldest first.
        let at = |seconds: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
        for (folder, seconds) in [(&odd, 100), (&first, 200), (&unnamed, 300), (&second, 400)] {
            std::fs::File::options()
                .write(true)
                .open(folder.join(WORLD_FILE))
                .unwrap()
                .set_modified(at(seconds))
                .unwrap();
        }
        let listed = list_worlds(&worlds);
        let names: Vec<&str> = listed.iter().map(|world| world.name.as_str()).collect();
        assert_eq!(names, ["My World (2)", "New World", "My World", "abc"]);
        assert_eq!(listed[0].seed, 8);
        // Opening one makes it the most recent.
        assert_eq!(seed(open_world(&first, 0, "a:home")), Ok(7));
        assert_eq!(list_worlds(&worlds)[0].name, "My World");
        assert!(list_worlds(&worlds.join("missing")).is_empty());
    }

    /// A seed field's text: numbers as they are, words hashed the same
    /// every time, nothing a random seed.
    #[test]
    fn seeds_come_from_text() {
        assert_eq!(seed_from_text(" 42 "), 42);
        assert_eq!(seed_from_text("-1"), u64::MAX);
        assert_eq!(seed_from_text("glacier"), seed_from_text("glacier"));
        assert_ne!(seed_from_text("glacier"), seed_from_text("Glacier"));
        assert_ne!(seed_from_text(""), seed_from_text(""));
    }
}
