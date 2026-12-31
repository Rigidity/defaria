//! Players' files, `players/<id>.json5`: one per player who has played
//! in the world, named by their id (`defaria_core::identity::PlayerId`),
//! with what they carry, their hotbar, game mode, stats, quests, clues and
//! where they were. See
//! `docs/world-format.md`.
//!
//! Items are saved by name (`defaria:stone`,
//! `defaria:pickaxe[handle=defaria:sailwood,head=defaria:brindle]`), like blocks in
//! chunks, since an `ItemState`'s number changes whenever a mod adds,
//! removes or reorders items.

use std::{io, path::Path};

use serde::{Deserialize, Serialize};

use defaria_core::{
    clue::ClueLog,
    game_mode::GameMode,
    identity::PlayerId,
    player::{Look, MAX_PITCH},
    quest::QuestLog,
    recipe_knowledge::RecipeKnowledge,
    save::WorldFiles,
};

/// The player file format this build reads and writes. A file of any other
/// is left as it is, unread.
pub const PLAYER_FORMAT: u32 = 23;
/// The folder of players' files, in the world's folder.
pub const PLAYERS_DIR: &str = "players";

/// Where player `id`'s file is, in the world in `folder`.
pub fn path(folder: &Path, id: PlayerId) -> std::path::PathBuf {
    folder.join(PLAYERS_DIR).join(format!("{id}.json5"))
}

/// `players/<id>.json5`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayerFile {
    pub format: u32,
    /// What they were called when they were last saved: only for people
    /// reading the file (who they are is the file's name).
    pub name: String,
    /// The planet they're on, by id: they join there, and `position` is
    /// on it. None only where no mod has a planet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planet: Option<String>,
    /// Where they were, if they've been anywhere (and been put on the
    /// ground at the start): otherwise they start where new players do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<SavedPosition>,
    /// Creative or survival: what they play in when they come back.
    pub game_mode: GameMode,
    /// The hotbar slot in hand, from 0.
    pub active_slot: usize,
    /// Each hotbar slot's item, by name, or `None` for an empty one.
    pub hotbar: Vec<Option<String>>,
    /// For each hotbar slot that names one copy of a unique item, which of
    /// `inventory` it is, from 0. Empty while no slot does; a slot that
    /// names none takes up any there is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hotbar_copies: Vec<Option<usize>>,
    /// What the inventory holds.
    pub inventory: Vec<SavedStack>,
    /// What they wear, by the slot it's in: one in each.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub worn: std::collections::BTreeMap<String, SavedStack>,
    /// Their stats (`health`, and mods' by id), by id; one not saved is at
    /// its `start` (health, full). At no health they're dead, and join dead.
    pub stats: std::collections::BTreeMap<String, f32>,
    /// What mods' scripts keep for them (`player.data`), by mod id.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub script_data: std::collections::BTreeMap<String, crate::script::storage::Table>,
    /// The quests they've done, and how far the goals of those open are.
    #[serde(default, skip_serializing_if = "QuestLog::is_empty")]
    pub quests: QuestLog,
    /// The block they come back to when they die, while it stands, if
    /// they've set one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub respawn: Option<[i32; 3]>,
    /// The planet `respawn` is on, by id: it counts only there. None
    /// without a `respawn`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub respawn_planet: Option<String>,
    /// What they've carried and learned, which decides the recipes they
    /// know (`recipe_knowledge`).
    #[serde(default, skip_serializing_if = "RecipeKnowledge::is_empty")]
    pub recipes: RecipeKnowledge,
    /// The clues they've found, by id (`clue`).
    #[serde(default, skip_serializing_if = "ClueLog::is_empty")]
    pub clues: ClueLog,
    pub visits: crate::location::Visits,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checking_air: Option<crate::respawn_point::CheckAir>,
}

/// Where a saved player was: their feet, whether they were flying and
/// which way they looked.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPosition {
    pub feet: [f64; 3],
    pub flying: bool,
    pub lift_airborne: bool,
    pub look: SavedLook,
}

/// Which way a saved player looked, in radians, as [`Look`] has it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedLook {
    pub yaw: f32,
    pub pitch: f32,
}

impl From<Look> for SavedLook {
    fn from(look: Look) -> Self {
        Self {
            yaw: look.yaw,
            pitch: look.pitch,
        }
    }
}

impl SavedLook {
    /// The look it saved, its pitch kept within what a player may look;
    /// `None` if it isn't a look at all (not finite).
    pub fn look(self) -> Option<Look> {
        (self.yaw.is_finite() && self.pitch.is_finite()).then(|| Look {
            yaw: self.yaw,
            pitch: self.pitch.clamp(-MAX_PITCH, MAX_PITCH),
        })
    }
}

/// Some number of one item in a saved inventory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedStack {
    pub item: String,
    pub count: u32,
    /// What each of them holds, for a fluid container that isn't empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fluid: Option<SavedFluid>,
    /// A unique item's data, once a script has changed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<std::collections::BTreeMap<String, defaria_core::block_entity::Value>>,
    /// How much of its durability a tool has spent, in thousandths of a
    /// use, once it's worn.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub wear: u32,
    /// What the block it places held when it was broken, `{ block, parts }`,
    /// for an item that has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub packed: Option<defaria_core::block_entity::Value>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// Some amount of one fluid, in a saved fluid container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedFluid {
    /// The fluid's block id.
    pub fluid: String,
    /// In thousandths of a block.
    pub amount: u64,
}

/// The one thing every player file has said since the first.
#[derive(Deserialize)]
struct Format {
    format: u32,
}

/// Reads player `id`'s file in the world in `folder`: `None` if there
/// isn't one yet (they've never played here), and an error if it can't be
/// read or is of another format than this build's.
pub fn read(folder: &Path, id: PlayerId) -> Result<Option<PlayerFile>, String> {
    let path = path(folder, id);
    parse(&path, std::fs::read_to_string(&path))
}

/// [`read`], as it was last put in `files` if it isn't written yet.
pub fn read_latest(
    files: &WorldFiles,
    folder: &Path,
    id: PlayerId,
) -> Result<Option<PlayerFile>, String> {
    let path = path(folder, id);
    parse(&path, files.read(&path))
}

fn parse(path: &Path, text: io::Result<String>) -> Result<Option<PlayerFile>, String> {
    let text = match text {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("can't read {}: {error}", path.display())),
    };
    let bad = |error: json5::Error| format!("{}: {error}", path.display());
    // First, as what it says about the rest may be nothing this build knows.
    let Format { format } = json5::from_str(&text).map_err(bad)?;
    if format != PLAYER_FORMAT {
        let age = if format > PLAYER_FORMAT {
            "newer"
        } else {
            "older"
        };
        return Err(format!(
            "{} is player format {format}, {age} than this build's {PLAYER_FORMAT}",
            path.display()
        ));
    }
    let file: PlayerFile = json5::from_str(&text).map_err(bad)?;
    Ok(Some(file))
}

/// Writes player `id`'s file in the world in `folder`, with `files`.
pub fn write(files: &WorldFiles, folder: &Path, id: PlayerId, file: &PlayerFile) {
    files.put_json5(
        path(folder, id),
        "A player in a Defaria world; see docs/world-format.md.",
        file,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::block_entity::Value;
    use defaria_core::testing::temp_folder;

    #[test]
    fn the_file_round_trips() {
        let folder = temp_folder("player-file");
        let id = PlayerId([3; 32]);
        assert_eq!(read(&folder, id), Ok(None));
        let file = PlayerFile {
            format: PLAYER_FORMAT,
            name: "Ada".into(),
            planet: Some("fixture:masses".into()),
            position: Some(SavedPosition {
                feet: [1.5, -2.0, 1e9],
                flying: true,
                lift_airborne: false,
                look: SavedLook {
                    yaw: -2.5,
                    pitch: 0.75,
                },
            }),
            game_mode: GameMode::Survival,
            active_slot: 3,
            hotbar: vec![Some("fixture:lamp".into()), None],
            hotbar_copies: vec![None, Some(1)],
            inventory: vec![
                SavedStack {
                    item: "fixture:stone".into(),
                    count: 12,
                    fluid: None,
                    data: None,
                    wear: 0,
                    packed: None,
                },
                SavedStack {
                    item: "fixture:pickaxe".into(),
                    count: 1,
                    fluid: None,
                    data: Some([("worn".to_string(), Value::Float(0.25))].into()),
                    wear: 7,
                    packed: Some(Value::Table(
                        [
                            ("block".to_string(), Value::Text("fixture:forge".into())),
                            (
                                "parts".to_string(),
                                Value::List(vec![
                                    Value::Int(3),
                                    Value::Float(3.5),
                                    Value::Table([].into()),
                                    Value::Bool(true),
                                ]),
                            ),
                        ]
                        .into(),
                    )),
                },
            ],
            stats: [
                ("health".to_string(), 42.5),
                ("fixture:hunger".to_string(), 3.0),
            ]
            .into(),
            script_data: [(
                "quests".to_string(),
                [
                    ("found".to_string(), Value::Int(2)),
                    ("ratio".to_string(), Value::Float(0.5)),
                    (
                        "clues".to_string(),
                        Value::List(vec![Value::Text("x".into())]),
                    ),
                ]
                .into(),
            )]
            .into(),
            quests: QuestLog {
                done: ["fixture:waystone".to_string()].into(),
                progress: [("fixture:gather".to_string(), vec![1, 3])].into(),
            },
            respawn: Some([4, -70, 1_000_000]),
            respawn_planet: Some("fixture:home".into()),
            recipes: {
                let mut recipes = RecipeKnowledge::default();
                recipes
                    .carried
                    .insert("fixture:log[wood=fixture:oak]".to_string());
                (recipes.learned).insert(
                    "fixture:rock_pickaxe[rock=fixture:stone,wood=fixture:oak]".to_string(),
                );
                recipes
            },
            checking_air: None,
            visits: Default::default(),
            clues: ClueLog(["fixture:plaque".to_string()].into()),
            worn: [(
                "back".to_string(),
                SavedStack {
                    item: "fixture:pack".into(),
                    count: 1,
                    fluid: None,
                    data: None,
                    wear: 0,
                    packed: None,
                },
            )]
            .into(),
        };
        write(&WorldFiles::at_once(), &folder, id, &file);
        assert_eq!(read(&folder, id), Ok(Some(file)));
        assert!(
            folder
                .join(PLAYERS_DIR)
                .join(format!("{id}.json5"))
                .exists()
        );
        // Another player's is their own.
        assert_eq!(read(&folder, PlayerId([4; 32])), Ok(None));
    }

    /// A saved look comes back within what a player may look, and one
    /// that isn't a look at all doesn't.
    #[test]
    fn saved_looks_are_kept_in_bounds() {
        let look = |yaw, pitch| SavedLook { yaw, pitch }.look();
        assert_eq!(
            look(1.0, 0.5),
            Some(Look {
                yaw: 1.0,
                pitch: 0.5
            })
        );
        assert_eq!(look(1.0, 9.0).unwrap().pitch, MAX_PITCH);
        assert_eq!(look(f32::NAN, 0.0), None);
        assert_eq!(look(0.0, f32::INFINITY), None);
    }

    /// Whatever else it says, even what this build could make sense of.
    #[test]
    fn a_file_of_another_format_isnt_read() {
        let path = Path::new("player.json5");
        for (format, age) in [(0, "older"), (PLAYER_FORMAT - 1, "older"), (99, "newer")] {
            for more in ["active_slot: 0, hotbar: [], inventory: []", "inventory: {}"] {
                let error = parse(path, Ok(format!("{{ format: {format}, {more} }}"))).unwrap_err();
                assert!(
                    error.contains(&format!("player format {format}, {age}")),
                    "{error}"
                );
            }
        }
    }
}
