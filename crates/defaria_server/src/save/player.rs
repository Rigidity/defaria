//! Players' files, `players/<id>.json5`: one per player who has played
//! in the world, named by their id (`defaria_core::identity::PlayerId`),
//! with what they carry, their hotbar, game mode, stats, quests, clues and
//! where they were. See
//! `docs/world-format.md`.
//!
//! Items are saved by name (`defaria:stone`,
//! `defaria:pickaxe[handle=defaria:oak,head=defaria:iron]`), like blocks in
//! chunks, since an [`ItemState`]'s number changes whenever a mod adds,
//! removes or reorders items.

use std::{io, path::Path};

use bevy::platform::collections::HashMap;
use serde::{Deserialize, Serialize};

use super::write_atomically;
use defaria_core::{
    clue::ClueLog,
    content::{Content, ItemState, StateName},
    game_mode::GameMode,
    identity::PlayerId,
    player::{Look, MAX_PITCH},
    quest::QuestLog,
    recipe_knowledge::RecipeKnowledge,
};

/// The player file format this build writes. 2 added the fluid in a
/// container (`fluid` on a stack); 3 moved the file to `players/<id>.json5`
/// and added the name and position; 4 added which way they looked; 5
/// added their stats; 6 what scripts keep for them; 7 a unique item's
/// data; 8 their quests; 9 their respawn point; 10 a tool's wear; 11
/// what they've carried and learned, for the recipes they know; 12 the
/// clues they've found; 13 the planet they're on, and the one their
/// respawn point is on; 14 counts a tool's wear in thousandths of a use.
pub const PLAYER_FORMAT: u32 = 14;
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
    #[serde(default)]
    pub name: String,
    /// The planet they're on, by id: they join there, and `position` is
    /// on it. None in a file from before format 13: the planet the world
    /// starts on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planet: Option<String>,
    /// Where they were, if they've been anywhere (and been put on the
    /// ground at the start): otherwise they start where new players do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<SavedPosition>,
    /// Creative or survival: what they play in when they come back.
    /// Every file this build writes has it.
    #[serde(default)]
    pub game_mode: GameMode,
    /// The hotbar slot in hand, from 0.
    pub active_slot: usize,
    /// Each hotbar slot's item, by name, or `None` for an empty one.
    pub hotbar: Vec<Option<String>>,
    /// What the inventory holds.
    pub inventory: Vec<SavedStack>,
    /// Their stats (`health`, and mods' by id), by id; one not saved is at
    /// its `start` (health, full). At no health they're dead, and join dead.
    #[serde(default)]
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
    /// The planet `respawn` is on, by id: it counts only there. None in a
    /// file from before format 13: the planet the world starts on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub respawn_planet: Option<String>,
    /// What they've carried and learned, which decides the recipes they
    /// know (`recipe_knowledge`).
    #[serde(default, skip_serializing_if = "RecipeKnowledge::is_empty")]
    pub recipes: RecipeKnowledge,
    /// The clues they've found, by id (`clue`).
    #[serde(default, skip_serializing_if = "ClueLog::is_empty")]
    pub clues: ClueLog,
}

/// Where a saved player was: their feet, whether they were flying and
/// which way they looked.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPosition {
    pub feet: [f64; 3],
    #[serde(default)]
    pub flying: bool,
    /// Which way they looked; `None` in a format 3 file, which didn't
    /// save it (they look where new players do).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<SavedLook>,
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

/// Reads player `id`'s file in the world in `folder`: `None` if there
/// isn't one yet (they've never played here), and an error if it can't be
/// read or is newer than this build.
pub fn read(folder: &Path, id: PlayerId) -> Result<Option<PlayerFile>, String> {
    let path = path(folder, id);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("can't read {}: {error}", path.display())),
    };
    let file: PlayerFile =
        json5::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    if file.format > PLAYER_FORMAT {
        return Err(format!(
            "{} is player format {}, newer than this build's {PLAYER_FORMAT}",
            path.display(),
            file.format
        ));
    }
    Ok(Some(file))
}

/// Writes player `id`'s file in the world in `folder`, replacing the old
/// one whole.
pub fn write(folder: &Path, id: PlayerId, file: &PlayerFile) -> Result<(), String> {
    let path = path(folder, id);
    if let Some(players) = path.parent() {
        std::fs::create_dir_all(players)
            .map_err(|error| format!("can't create {}: {error}", players.display()))?;
    }
    let text = json5::to_string(file).map_err(|error| format!("{}: {error}", path.display()))?;
    let text = format!("// A player in a Defaria world; see docs/world-format.md.\n{text}\n");
    write_atomically(&path, text.as_bytes())
        .map_err(|error| format!("can't write {}: {error}", path.display()))
}

/// Converts between item states and the names they're saved under.
#[derive(Debug, Clone)]
pub struct ItemNames {
    /// By state index.
    names: Vec<String>,
    by_name: HashMap<String, ItemState>,
    /// Each item's default state, by item id, for a saved state whose
    /// properties don't exist any more.
    by_item: HashMap<String, ItemState>,
}

impl ItemNames {
    pub fn new(content: &Content) -> Self {
        let names: Vec<String> = (0..content.item_states.len())
            .map(|i| {
                content
                    .saved_item_name(ItemState(i as u32))
                    .expect("every state has a name")
            })
            .collect();
        let by_name = names
            .iter()
            .enumerate()
            .map(|(i, name)| (name.clone(), ItemState(i as u32)))
            .collect();
        let by_item = content
            .items
            .iter()
            .map(|item| (item.id.clone(), item.default_state()))
            .collect();
        Self {
            names,
            by_name,
            by_item,
        }
    }

    /// The name `item` is saved under. `None` for a state that doesn't
    /// exist.
    pub fn name(&self, item: ItemState) -> Option<&str> {
        self.names.get(item.0 as usize).map(String::as_str)
    }

    /// The state saved as `name`. An item whose properties changed comes
    /// back as its default state; one that's gone (its mod was removed)
    /// doesn't come back.
    pub fn item(&self, name: &str) -> Option<ItemState> {
        if let Some(&item) = self.by_name.get(name) {
            return Some(item);
        }
        self.by_item.get(StateName::id_of(name)).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::block_entity::Value;
    use defaria_core::{content::fixture, testing::temp_folder};

    #[test]
    fn items_are_named_with_their_properties() {
        let content = fixture();
        let names = ItemNames::new(content);
        let lamp = content.default_item("fixture:lamp").unwrap();
        assert_eq!(names.name(lamp), Some("fixture:lamp"));
        assert_eq!(names.item("fixture:lamp"), Some(lamp));
        let pickaxe = content.default_item("fixture:pickaxe").unwrap();
        let name = names.name(pickaxe).unwrap();
        assert!(name.starts_with("fixture:pickaxe["), "{name}");
        assert_eq!(names.item(name), Some(pickaxe));
        // Properties that changed: the default state. Gone: nothing.
        assert_eq!(names.item("fixture:pickaxe[head=nope]"), Some(pickaxe));
        assert_eq!(names.item("gone:thing"), None);
    }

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
                look: Some(SavedLook {
                    yaw: -2.5,
                    pitch: 0.75,
                }),
            }),
            game_mode: GameMode::Survival,
            active_slot: 3,
            hotbar: vec![Some("fixture:lamp".into()), None],
            inventory: vec![
                SavedStack {
                    item: "fixture:stone".into(),
                    count: 12,
                    fluid: None,
                    data: None,
                    wear: 0,
                },
                SavedStack {
                    item: "fixture:pickaxe".into(),
                    count: 1,
                    fluid: None,
                    data: Some([("worn".to_string(), Value::Float(0.25))].into()),
                    wear: 7,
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
            clues: ClueLog(["fixture:plaque".to_string()].into()),
        };
        write(&folder, id, &file).unwrap();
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

    /// A format 3 file didn't save the look: it reads without one.
    #[test]
    fn a_format_3_file_has_no_look() {
        let folder = temp_folder("player-format-3");
        let id = PlayerId([3; 32]);
        std::fs::create_dir_all(folder.join(PLAYERS_DIR)).unwrap();
        std::fs::write(
            path(&folder, id),
            "{ format: 3, position: { feet: [1, 2, 3], flying: true }, \
             active_slot: 0, hotbar: [], inventory: [] }",
        )
        .unwrap();
        let position = read(&folder, id).unwrap().unwrap().position.unwrap();
        assert_eq!(position.look, None);
        assert!(position.flying);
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

    #[test]
    fn a_newer_file_isnt_read() {
        let folder = temp_folder("player-newer");
        let id = PlayerId([3; 32]);
        std::fs::create_dir_all(folder.join(PLAYERS_DIR)).unwrap();
        std::fs::write(
            path(&folder, id),
            "{ format: 99, active_slot: 0, hotbar: [], inventory: [] }",
        )
        .unwrap();
        assert!(read(&folder, id).unwrap_err().contains("newer"));
    }
}
