//! Saved worlds' folders: where they live on disk, the world list and
//! each world's `world.json5`. What's in them (regions of chunks, the
//! players) is the server's to read and write (`defaria_server::save`).
//! The file formats are in `docs/world-format.md`.
//!
//! The game's own folder is [`data_dir`]: `Defaria` in Application Support
//! on macOS (`%APPDATA%` on Windows, `$XDG_DATA_HOME` on Linux), which
//! also holds the install's identity (`defaria::identity`). Each world is
//! a folder in its `worlds` folder holding `world.json5` (the seed,
//! format version and time), a `planets` folder with a folder for each
//! planet played (its `planet.json5` and a `regions` folder of region
//! files) and a `players` folder of players' files.

use std::{
    io,
    path::{Path, PathBuf},
};

use bevy::prelude::*;
use serde::Deserialize;

use crate::content::Content;

pub use files::{SaveFailure, WorldFiles};
pub use lock::{LOCK_FILE, WorldLock};

mod files;
mod lock;

/// The `world.json5` format this build writes. 2 keeps players by id, in
/// `players/` (a format 1 world's `player.json5` is left alone, unread);
/// 3 keeps the world's time; 4 the sea's balance; 5 names the world's
/// planet; 6 the terrain generator's version; 7 keeps the weather; 8
/// holds several planets, each in its own folder in `planets/` with its
/// own regions, sea and weather ([`PlanetInfo`]), and names the one it
/// starts on.
pub const WORLD_FORMAT: u32 = 8;
/// The version of the terrain generator (the server's `worldgen`) this
/// build generates new worlds with. A world records the version that
/// made it, and a world made by a newer one than this build knows isn't
/// opened, as one of a newer format isn't. Bumped whenever a planet
/// would generate differently: see "The generator's version" in
/// `docs/decisions.md`. 2 added caves; 3 biomes; 4 rivers and plateaus; 5 biomes' features.
/// 6 adds biome landmarks and clears pools and rocks around the actual start.
/// 7 gives planets separate biome and placement lists for older worlds.
/// 8 leaves seas and pools short of the brim, as their `fill` says.
pub const GENERATOR: u32 = 8;
/// The world's settings file, in its folder.
pub const WORLD_FILE: &str = "world.json5";
/// The folder of region files, in each planet's ([`planet_folder`]).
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
    /// The planet the world starts on, by id, picked when it's made: new
    /// players arrive there. A world saved before format 5 has none, and
    /// is put on the first planet loaded when it's next played.
    #[serde(default)]
    pub planet: Option<String>,
    /// The world's time (`day::WorldTime`), shared by its planets, once
    /// it's been played: a world not yet played, or saved before format
    /// 3, starts at its first planet's `start`.
    #[serde(default)]
    pub time: Option<u64>,
    /// The version of the generator that made it ([`GENERATOR`]): 1 for a
    /// world saved before format 6, whose terrain was the heightmap that
    /// version 1 still generates. Every planet of the world is generated
    /// by it.
    #[serde(default)]
    pub generator: Option<u32>,
    /// The sea's balance of a world saved before format 8, which had one
    /// planet: moved to that planet's `planet.json5` ([`PlanetInfo`]) as
    /// the world opens, and never written here again.
    #[serde(default)]
    pub sea: Option<i64>,
    /// The weather of a world saved before format 8: moved as `sea` is.
    #[serde(default)]
    pub weather: Option<crate::weather::Weather>,
}

impl WorldInfo {
    fn to_json5(&self) -> String {
        let time = self
            .time
            .map_or(String::new(), |time| format!("  time: {time},\n"));
        let planet = self.planet.as_ref().map_or(String::new(), |planet| {
            // Ids are letters, digits and `_:-./()`: nothing to escape.
            format!("  planet: \"{planet}\",\n")
        });
        let generator = self.generator.map_or(String::new(), |generator| {
            format!("  generator: {generator},\n")
        });
        format!(
            "// A Defaria world. Each planet's chunks are in planets/; see docs/world-format.md.\n\
             {{\n  format: {},\n  seed: {},\n{generator}{planet}{time}}}\n",
            self.format, self.seed
        )
    }

    /// Writes it as `folder`'s `world.json5`, at once.
    fn write(&self, folder: &Path) -> Result<(), String> {
        let path = folder.join(WORLD_FILE);
        write_atomically(&path, self.to_json5().as_bytes())
            .map_err(|error| format!("can't write {}: {error}", path.display()))
    }
}

/// Writes the world's `world.json5`, as this build's format, keeping the
/// world's `seed`, `generator`, the planet it starts on and its `time`
/// (the server's, as it saves), with `files`.
pub fn save_world_info(
    files: &WorldFiles,
    folder: &Path,
    seed: u64,
    generator: u32,
    planet: &str,
    time: u64,
) {
    let info = WorldInfo {
        format: WORLD_FORMAT,
        seed,
        planet: Some(planet.into()),
        time: Some(time),
        generator: Some(generator),
        sea: None,
        weather: None,
    };
    files.put(folder.join(WORLD_FILE), info.to_json5());
}

/// Why a world, or a planet of one, wasn't opened ([`check_world`]): put in
/// a server app that refused to, which then stops, having written nothing.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct WorldRefused(pub String);

/// What of the world just left couldn't be saved, for the menu to say.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct WorldUnsaved(pub String);

/// Checks that the world in `folder` can be opened, and planet `playing`
/// of it (or, with none, the one it starts on: `first` for a new world, if
/// a mod has it), with `content`: its files can be read, this build knows
/// their formats and a mod has the planet. A world or planet not made yet
/// can. Writes nothing. The error says why, to show the player.
pub fn check_world(
    folder: &Path,
    content: &Content,
    first: Option<&str>,
    playing: Option<&str>,
) -> Result<(), String> {
    let has = |planet: &str| content.planets.iter().any(|known| known.id == planet);
    let starts_on = read_world(folder)?.and_then(|info| info.planet);
    let planet = playing
        .or(starts_on.as_deref())
        .or(first.filter(|first| has(first)))
        .or_else(|| content.planets.first().map(|planet| planet.id.as_str()))
        .ok_or("no mod that loaded has a planet to play on")?;
    if !has(planet) {
        return Err(format!(
            "it's on the planet `{planet}`, which no mod that loaded has"
        ));
    }
    read_planet(folder, planet).map(|_| ())
}

/// The format of a file, read by itself: a newer build's may have fields
/// this one doesn't know, but says it's newer all the same.
#[derive(Deserialize)]
struct FormatOnly {
    format: u32,
}

/// Reads the JSON5 file at `path`, of a format (`what`'s) no newer than
/// `newest`: none if there's no file.
fn read_format<T: serde::de::DeserializeOwned>(
    path: &Path,
    what: &str,
    newest: u32,
) -> Result<Option<T>, String> {
    let shown = path.display();
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("can't read {shown}: {error}")),
    };
    if let Ok(FormatOnly { format }) = json5::from_str(&text)
        && format > newest
    {
        return Err(format!(
            "it was saved by a newer version of the game ({shown} is {what} format {format}, \
             and this one reads up to {newest})"
        ));
    }
    json5::from_str(&text)
        .map(Some)
        .map_err(|error| format!("can't read {shown}: {error}"))
}

/// Reads the `world.json5` in `folder`, if there is one, without writing
/// anything. An error if this build can't open the world.
fn read_world(folder: &Path) -> Result<Option<WorldInfo>, String> {
    let path = folder.join(WORLD_FILE);
    let info: Option<WorldInfo> = read_format(&path, "world", WORLD_FORMAT)?;
    let generator = info.as_ref().and_then(|info| info.generator).unwrap_or(1);
    if generator > GENERATOR {
        return Err(format!(
            "it was made by a newer version of the game ({} names terrain generator \
             {generator}, and this one has up to {GENERATOR})",
            path.display()
        ));
    }
    Ok(info)
}

/// Reads the world's `world.json5`, or writes a new one with `seed` for a
/// new world. A world that names no planet is put on `planet`. Returns
/// what it says. A world of a format before 8, which had one planet, has
/// that planet's files moved into its folder in `planets/` first.
pub fn open_world(folder: &Path, seed: u64, planet: &str) -> Result<WorldInfo, String> {
    let Some(info) = read_world(folder)? else {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("can't create {}: {error}", folder.display()))?;
        let info = WorldInfo {
            format: WORLD_FORMAT,
            seed,
            planet: Some(planet.into()),
            time: None,
            generator: Some(GENERATOR),
            sea: None,
            weather: None,
        };
        info.write(folder)?;
        return Ok(info);
    };
    let planet = info.planet.clone().unwrap_or_else(|| planet.into());
    if info.format < 8 {
        move_into_planet(folder, &planet, &info)?;
    }
    // Written again, so when it was last written is when the world
    // was last played (see `list_worlds`), and as this build's
    // format, which it's now played as.
    let info = WorldInfo {
        format: WORLD_FORMAT,
        planet: Some(planet),
        generator: Some(info.generator.unwrap_or(1)),
        sea: None,
        weather: None,
        ..info
    };
    info.write(folder)?;
    Ok(info)
}

/// What the `world.json5` of the world in `folder` says, which another
/// planet's server has open: as [`open_world`], but that nothing is written,
/// as that server writes the file. None if it isn't as `open_world` leaves
/// it.
pub fn read_open_world(folder: &Path) -> Result<Option<WorldInfo>, String> {
    let info = read_world(folder)?;
    Ok(info.filter(|info| info.format == WORLD_FORMAT && info.planet.is_some()))
}

/// What the `world.json5` in `folder` says, without writing it: none if
/// there's none, or it can't be read.
pub fn read_world_info(folder: &Path) -> Option<WorldInfo> {
    let text = std::fs::read_to_string(folder.join(WORLD_FILE)).ok()?;
    json5::from_str(&text).ok()
}

/// What a world kept in its own folder before format 8, when it had one
/// planet, and keeps in each planet's since: the regions, and the
/// server's `loaders.json5`, `built.json5` and `conduits.json5`.
const PLANET_FILES: [&str; 4] = [
    REGIONS_DIR,
    "loaders.json5",
    "built.json5",
    "conduits.json5",
];

/// Moves what a world of a format before 8 kept for its one planet into
/// that planet's folder, with the sea's balance and the weather its
/// `world.json5` held. What's there already is left as it is.
fn move_into_planet(folder: &Path, planet: &str, info: &WorldInfo) -> Result<(), String> {
    let target = planet_folder(folder, planet);
    std::fs::create_dir_all(&target)
        .map_err(|error| format!("can't create {}: {error}", target.display()))?;
    for name in PLANET_FILES {
        let (from, to) = (folder.join(name), target.join(name));
        if from.exists() && !to.exists() {
            std::fs::rename(&from, &to)
                .map_err(|error| format!("can't move {}: {error}", from.display()))?;
        }
    }
    if !target.join(PLANET_FILE).exists() {
        PlanetInfo {
            format: PLANET_FORMAT,
            planet: planet.into(),
            sea: info.sea,
            weather: info.weather,
            soaked: None,
        }
        .write(&target)?;
    }
    Ok(())
}

/// The folder of a world's planets, each in a folder of its own
/// ([`planet_folder`]).
pub const PLANETS_DIR: &str = "planets";
/// A planet's file, in its folder: [`PlanetInfo`].
pub const PLANET_FILE: &str = "planet.json5";
/// The `planet.json5` format this build writes.
pub const PLANET_FORMAT: u32 = 2;

/// The planet a server app plays, of its world's (`defaria::planets`
/// runs one app a planet). Without it, the world's own: the planet it
/// starts on.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct PlanetToPlay(pub String);

/// The folder in `world`'s where `planet` (an id) is kept: its regions,
/// its `planet.json5` and the rest of what's saved of it alone.
pub fn planet_folder(world: &Path, planet: &str) -> PathBuf {
    world.join(PLANETS_DIR).join(planet_folder_name(planet))
}

/// The name of `planet`'s folder: its id, with `.` for the `:` between
/// its mod and its name, and `_` for anything else folder names can't
/// have everywhere.
pub fn planet_folder_name(planet: &str) -> String {
    planet
        .chars()
        .map(|c| match c {
            ':' => '.',
            c if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '(' | ')') => c,
            _ => '_',
        })
        .collect()
}

/// A planet's `planet.json5`: what's saved of it beside its chunks.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanetInfo {
    pub format: u32,
    /// The planet, by id.
    pub planet: String,
    /// What its sea has taken in, less what it's given, in thousandths of
    /// a block (`fluid::SeaBalance`), once it's moved any: it sets the
    /// sea's level.
    #[serde(default)]
    pub sea: Option<i64>,
    /// Its weather (`weather::Weather`), once it's been played: a planet
    /// not yet played starts dry.
    #[serde(default)]
    pub weather: Option<crate::weather::Weather>,
    /// How much rain its land has had (`weather::Soaked`), once it's been
    /// played: one not yet played, or saved before format 2, has had none.
    #[serde(default)]
    pub soaked: Option<crate::weather::Soaked>,
}

impl PlanetInfo {
    fn to_json5(&self) -> String {
        let sea = self
            .sea
            .map_or(String::new(), |sea| format!("  sea: {sea},\n"));
        let weather = self.weather.map_or(String::new(), |weather| {
            let until = weather
                .until
                .map_or(String::new(), |until| format!(", until: {until}"));
            format!("  weather: {{ rain: {}{until} }},\n", weather.rain)
        });
        let soaked = self.soaked.map_or(String::new(), |soaked| {
            format!(
                "  soaked: {{ fallen: {:.6}, wet: {:.6} }},\n",
                soaked.fallen, soaked.wet
            )
        });
        format!(
            "// A planet of a Defaria world. Its chunks are in regions/; see docs/world-format.md.\n\
             {{\n  format: {},\n  planet: \"{}\",\n{sea}{weather}{soaked}}}\n",
            self.format, self.planet
        )
    }

    /// Writes it as `folder`'s `planet.json5`, at once.
    fn write(&self, folder: &Path) -> Result<(), String> {
        let path = folder.join(PLANET_FILE);
        write_atomically(&path, self.to_json5().as_bytes())
            .map_err(|error| format!("can't write {}: {error}", path.display()))
    }
}

/// Reads `planet`'s `planet.json5` in the world in `world`, if it's been
/// played, without writing anything. An error if this build can't open it.
fn read_planet(world: &Path, planet: &str) -> Result<Option<PlanetInfo>, String> {
    let path = planet_folder(world, planet).join(PLANET_FILE);
    let info: Option<PlanetInfo> = read_format(&path, "planet", PLANET_FORMAT)?;
    if let Some(info) = &info
        && info.planet != planet
    {
        return Err(format!(
            "{} is planet `{}`'s, not `{planet}`'s",
            path.display(),
            info.planet
        ));
    }
    Ok(info)
}

/// Reads `planet`'s `planet.json5` in the world in `world`, or makes the
/// planet's folder (with its `regions`) and file the first time it's
/// played. Returns its folder and what the file says.
pub fn open_planet(world: &Path, planet: &str) -> Result<(PathBuf, PlanetInfo), String> {
    let folder = planet_folder(world, planet);
    if let Some(info) = read_planet(world, planet)? {
        return Ok((folder, info));
    }
    std::fs::create_dir_all(folder.join(REGIONS_DIR))
        .map_err(|error| format!("can't create {}: {error}", folder.display()))?;
    let info = PlanetInfo {
        format: PLANET_FORMAT,
        planet: planet.into(),
        sea: None,
        weather: None,
        soaked: None,
    };
    info.write(&folder)?;
    Ok((folder, info))
}

/// Writes the `planet.json5` of `planet` in its `folder`, with its sea's
/// balance, weather and how wet its land is (the server's, as it saves),
/// with `files`.
pub fn save_planet_info(
    files: &WorldFiles,
    folder: &Path,
    planet: &str,
    sea: i64,
    weather: crate::weather::Weather,
    soaked: crate::weather::Soaked,
) {
    let info = PlanetInfo {
        format: PLANET_FORMAT,
        planet: planet.into(),
        sea: Some(sea),
        weather: Some(weather),
        soaked: Some(soaked),
    };
    files.put(folder.join(PLANET_FILE), info.to_json5());
}

/// The planets of the world in `world` that have been played: those with
/// a folder and a readable `planet.json5`, by id, with their folders.
pub fn played_planets(world: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(world.join(PLANETS_DIR)) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let folder = entry.path();
            let text = std::fs::read_to_string(folder.join(PLANET_FILE)).ok()?;
            let info: PlanetInfo = json5::from_str(&text).ok()?;
            Some((info.planet, folder))
        })
        .collect();
    found.sort();
    found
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
    /// When it was last played: when its `world.json5` was last written.
    pub last_played: std::time::SystemTime,
}

/// The worlds in `worlds`, the most recently played first. Folders that
/// aren't worlds (no `world.json5`) are left out; a world whose
/// `world.json5` this build can't read is listed, and playing it says why
/// it can't be ([`check_world`]).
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
            let last_played = std::fs::metadata(&path).ok()?.modified().ok()?;
            Some(SavedWorld {
                name: folder.file_name()?.to_string_lossy().into_owned(),
                folder,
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
    // Not held while it goes: a folder with an open file in it can't be
    // renamed everywhere.
    WorldLock::check_free(&real)?;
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
///
/// It's synced to the disk before it's moved: otherwise a power cut just
/// after could leave `path` empty or cut short, as the move can reach the
/// disk before the data does. That takes the disk several milliseconds, so
/// what a server writes as it runs goes through [`WorldFiles`].
pub fn write_atomically(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    let temp = PathBuf::from(temp);
    let written = std::fs::File::create(&temp)
        .and_then(|file| write_synced(file, data))
        .and_then(|()| std::fs::rename(&temp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// Writes `data` to `file` and waits for the disk to have it.
fn write_synced(mut file: std::fs::File, data: &[u8]) -> io::Result<()> {
    use std::io::Write;
    file.write_all(data)?;
    match file.sync_all() {
        Err(error) if cant_sync(&error) => Ok(()),
        synced => synced,
    }
}

/// Whether `error`, of syncing a file, is that the volume it's on can't be
/// asked to, as some network ones can't, rather than that it failed to.
fn cant_sync(error: &io::Error) -> bool {
    // Those with no `ErrorKind`: `ENOTTY`, and Windows' `ERROR_INVALID_FUNCTION`
    // and `ERROR_NOT_SUPPORTED`.
    let raw = error.raw_os_error();
    (cfg!(target_os = "macos") && raw == Some(25))
        || (cfg!(windows) && matches!(raw, Some(1 | 50)))
        || matches!(
            error.kind(),
            io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput
        )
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
    let written = options
        .open(&temp)
        .and_then(|file| write_synced(file, data));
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

    /// A volume that can't sync files still takes them; a disk that fails
    /// to doesn't pass for one.
    #[test]
    fn only_a_volume_that_cant_sync_is_let_off() {
        assert!(cant_sync(&io::ErrorKind::Unsupported.into()));
        assert!(cant_sync(&io::ErrorKind::InvalidInput.into()));
        assert!(!cant_sync(&io::ErrorKind::StorageFull.into()));
        // `EIO`, everywhere but on Windows.
        assert!(!cant_sync(&io::Error::from_raw_os_error(5)));
        let os: &[i32] = match std::env::consts::OS {
            // `ENOTTY` and `ENOTSUP`.
            "macos" => &[25, 45],
            "windows" => &[1, 50],
            _ => &[],
        };
        for &code in os {
            assert!(cant_sync(&io::Error::from_raw_os_error(code)), "{code}");
        }
    }

    /// Another planet's server reads a world that's open, and writes
    /// nothing.
    #[test]
    fn an_open_world_is_read_as_it_is() {
        let folder = temp_folder("read-open-world");
        assert_eq!(read_open_world(&folder), Ok(None));
        let old = "{ format: 8, seed: 5 }";
        std::fs::write(folder.join(WORLD_FILE), old).unwrap();
        assert_eq!(read_open_world(&folder), Ok(None), "not opened yet");
        let opened = open_world(&folder, 0, "a:home").unwrap();
        let path = folder.join(WORLD_FILE);
        std::fs::create_dir(folder.join("world.json5.tmp")).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert_eq!(read_open_world(&folder), Ok(Some(opened)));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    /// Deleting a world takes its folder and everything in it, and
    /// nothing else: not the other worlds, nor what's beside the worlds
    /// folder; and it refuses what isn't a world in the worlds folder,
    /// and one being played.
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

        let playing = WorldLock::take(&doomed).unwrap();
        let refused = delete_world(&worlds, &doomed).unwrap_err();
        assert!(refused.contains("being played already"), "{refused}");
        assert!(doomed.join("region/r.0.0.0").is_file());
        drop(playing);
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

    /// A world not yet played has no time; once saved with it, it opens
    /// with it, and keeps its seed and the planet it starts on.
    #[test]
    fn world_info_keeps_the_time() {
        let folder = temp_folder("info-time");
        let info = open_world(&folder, 42, "a:home").unwrap();
        assert_eq!(info.time, None);
        save_world_info(&WorldFiles::at_once(), &folder, 42, 1, "a:mars", 12_345);
        let info = open_world(&folder, 7, "a:home").unwrap();
        assert_eq!((info.seed, info.time), (42, Some(12_345)));
        // The planet it was saved on wins over the one asked for.
        assert_eq!(info.planet.as_deref(), Some("a:mars"));
    }

    /// Each planet keeps its own sea balance and weather in its own
    /// folder: none until it's played, then what it was saved with.
    #[test]
    fn planets_keep_their_sea_and_weather() {
        let world = temp_folder("planet-info");
        open_world(&world, 1, "a:home").unwrap();
        let (folder, info) = open_planet(&world, "a:home").unwrap();
        assert_eq!(folder, world.join("planets").join("a.home"));
        assert!(folder.join(REGIONS_DIR).is_dir());
        assert_eq!((info.sea, info.weather), (None, None));
        let rain = crate::weather::Weather {
            rain: 0.75,
            until: Some(20_000),
        };
        let files = WorldFiles::at_once();
        let soaked = crate::weather::Soaked {
            fallen: 1.25,
            wet: 0.125,
        };
        save_planet_info(&files, &folder, "a:home", -6_789, rain, soaked);
        let (moon, _) = open_planet(&world, "b:moon").unwrap();
        save_planet_info(
            &files,
            &moon,
            "b:moon",
            5,
            crate::weather::Weather::default(),
            crate::weather::Soaked::default(),
        );
        let (_, info) = open_planet(&world, "a:home").unwrap();
        assert_eq!((info.sea, info.weather), (Some(-6_789), Some(rain)));
        assert_eq!(info.soaked, Some(soaked));
        let (_, info) = open_planet(&world, "b:moon").unwrap();
        assert_eq!(info.sea, Some(5));
        let played: Vec<String> = played_planets(&world)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(played, ["a:home", "b:moon"]);
        // A file of another planet's in a planet's folder isn't taken.
        std::fs::write(folder.join(PLANET_FILE), "{ format: 1, planet: \"c:x\" }").unwrap();
        assert!(open_planet(&world, "a:home").is_err());
    }

    /// A world of a format before 8, which had one planet, has that
    /// planet's regions, files, sea balance and weather moved into the
    /// planet's folder as it opens.
    #[test]
    fn an_older_world_moves_into_its_planet() {
        let world = temp_folder("info-move");
        std::fs::create_dir_all(world.join(REGIONS_DIR)).unwrap();
        std::fs::write(world.join(REGIONS_DIR).join("r.0.0.0.dfr"), "chunks").unwrap();
        std::fs::write(world.join("conduits.json5"), "conduits").unwrap();
        std::fs::write(
            world.join(WORLD_FILE),
            "{ format: 7, seed: 5, planet: \"a:home\", time: 9, sea: -3, \
             weather: { rain: 0.5, until: 70 } }",
        )
        .unwrap();
        let info = open_world(&world, 1, "b:other").unwrap();
        assert_eq!(
            (info.format, info.planet.as_deref(), info.time),
            (WORLD_FORMAT, Some("a:home"), Some(9))
        );
        let planet = planet_folder(&world, "a:home");
        assert!(planet.join(REGIONS_DIR).join("r.0.0.0.dfr").is_file());
        assert!(planet.join("conduits.json5").is_file());
        assert!(!world.join(REGIONS_DIR).exists());
        let (_, moved) = open_planet(&world, "a:home").unwrap();
        assert_eq!(moved.sea, Some(-3));
        assert_eq!(moved.weather.map(|weather| weather.until), Some(Some(70)));
        let text = std::fs::read_to_string(world.join(WORLD_FILE)).unwrap();
        assert!(!text.contains("sea"), "{text}");
    }

    /// Planets' folders are named for their ids, with nothing a folder
    /// name can't have.
    #[test]
    fn planet_folders_are_named_for_their_ids() {
        assert_eq!(planet_folder_name("fixture:rugged"), "fixture.rugged");
        assert_eq!(planet_folder_name("a:b/c d"), "a.b_c_d");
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
        // Not a world: left out. A newer build's, or a damaged one, isn't:
        // playing it says why it can't be.
        std::fs::create_dir_all(worlds.join("junk")).unwrap();
        let (newer, damaged) = (worlds.join("newer"), worlds.join("damaged"));
        for (folder, text) in [(&newer, "{ format: 99, seed: 1 }"), (&damaged, "")] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join(WORLD_FILE), text).unwrap();
        }
        // Played in this order, oldest first.
        let at = |seconds: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
        for (folder, seconds) in [
            (&newer, 50),
            (&damaged, 75),
            (&odd, 100),
            (&first, 200),
            (&unnamed, 300),
            (&second, 400),
        ] {
            std::fs::File::options()
                .write(true)
                .open(folder.join(WORLD_FILE))
                .unwrap()
                .set_modified(at(seconds))
                .unwrap();
        }
        let listed = list_worlds(&worlds);
        let names: Vec<&str> = listed.iter().map(|world| world.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "My World (2)",
                "New World",
                "My World",
                "abc",
                "damaged",
                "newer"
            ]
        );
        // Opening one makes it the most recent.
        assert_eq!(seed(open_world(&first, 0, "a:home")), Ok(7));
        assert_eq!(list_worlds(&worlds)[0].name, "My World");
        assert!(list_worlds(&worlds.join("missing")).is_empty());
    }

    /// Every file under `folder`, with what it holds.
    fn contents(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            match entry.path() {
                path if path.is_dir() => {
                    found.push((path.clone(), Vec::new()));
                    found.extend(contents(&path));
                }
                path => found.push((path.clone(), std::fs::read(&path).unwrap())),
            }
        }
        found.sort();
        found
    }

    /// A world this build can't open is refused, saying why, and checking
    /// it (or trying to open it) leaves its folder as it was.
    #[test]
    fn worlds_that_cant_be_opened_are_refused_untouched() {
        let content = crate::content::fixture();
        let home = content.planets[0].id.as_str();
        let worlds = temp_folder("refused");
        let on = |planet: &str| format!("{{ format: 8, seed: 1, planet: \"{planet}\" }}");
        let cases = [
            ("damaged", String::new(), "can't read"),
            ("cut", "{ format: 8, se".into(), "can't read"),
            // Fields this build doesn't know don't hide that it's newer.
            ("newer", "{ format: 99, moons: 3 }".into(), "newer version"),
            (
                "generator",
                "{ format: 8, seed: 1, generator: 999 }".into(),
                "newer version",
            ),
            ("gone", on("gone:planet"), "`gone:planet`"),
        ];
        for (name, text, why) in cases {
            let folder = worlds.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(WORLD_FILE), text).unwrap();
            let before = contents(&folder);
            let error = check_world(&folder, content, None, None).unwrap_err();
            assert!(error.contains(why), "{name}: {error}");
            assert_eq!(contents(&folder), before, "{name}");
        }
        // A planet of it that can't be read, played or not.
        let folder = worlds.join("planet");
        open_world(&folder, 1, home).unwrap();
        let (planet, _) = open_planet(&folder, home).unwrap();
        assert_eq!(check_world(&folder, content, None, None), Ok(()));
        for (text, why) in [
            ("{ format: 99 }", "newer version"),
            ("", "can't read"),
            ("{ format: 1, planet: \"a:b\" }", "`a:b`"),
        ] {
            std::fs::write(planet.join(PLANET_FILE), text).unwrap();
            let before = contents(&folder);
            for playing in [None, Some(home)] {
                let error = check_world(&folder, content, None, playing).unwrap_err();
                assert!(error.contains(why), "{error}");
            }
            assert!(open_planet(&folder, home).is_err());
            assert_eq!(contents(&folder), before);
        }
        // Another of its planets still can.
        let other = content.planets[1].id.as_str();
        assert_eq!(check_world(&folder, content, None, Some(other)), Ok(()));
        // A world not made yet can too, and isn't made by checking. One
        // put on a planet no mod has starts on the first.
        let new = worlds.join("new");
        assert_eq!(check_world(&new, content, None, None), Ok(()));
        assert_eq!(check_world(&new, content, Some("gone:p"), None), Ok(()));
        assert!(!new.exists());
        // No planet at all.
        let none = crate::content::test_mod(&[]);
        assert!(check_world(&new, &none, None, None).is_err());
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
