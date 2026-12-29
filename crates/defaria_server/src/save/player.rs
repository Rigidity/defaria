//! Players' files, `players/<id>.json5`: one per player who has played
//! in the world, named by their id (`defaria_core::identity::PlayerId`),
//! with what they carry, their hotbar, game mode, stats, quests, clues and
//! where they were. See
//! `docs/world-format.md`.
//!
//! Items are saved by name (`defaria:stone`,
//! `defaria:pickaxe[handle=defaria:oak,head=defaria:iron]`), like blocks in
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

/// The player file format this build writes. 2 added the fluid in a
/// container (`fluid` on a stack); 3 moved the file to `players/<id>.json5`
/// and added the name and position; 4 added which way they looked; 5
/// added their stats; 6 what scripts keep for them; 7 a unique item's
/// data; 8 their quests; 9 their respawn point; 10 a tool's wear; 11
/// what they've carried and learned, for the recipes they know; 12 the
/// clues they've found; 13 the planet they're on, and the one their
/// respawn point is on; 14 counts a tool's wear in thousandths of a use; 15 which copies
/// of unique items the hotbar names; 16 what a block held, in the item it was
/// broken into; 17 the places they've discovered, from before 15 and 16;
/// 18 what they wear, from before discoveries; 19 is 16 and 17 together; 20
/// remembers an unfinished respawn across transfers and reconnects; 22 has
/// all of them. Nothing wrote 21.
pub const PLAYER_FORMAT: u32 = 22;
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
    /// For each hotbar slot that names one copy of a unique item, which of
    /// `inventory` it is, from 0. Empty in a file from before format 15,
    /// and while no slot does: a slot then takes up any there is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hotbar_copies: Vec<Option<usize>>,
    /// What the inventory holds.
    pub inventory: Vec<SavedStack>,
    /// What they wear, by the slot it's in: one in each.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub worn: std::collections::BTreeMap<String, SavedStack>,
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
    #[serde(default)]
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
/// read or is newer than this build.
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
    match format {
        1..=20 | PLAYER_FORMAT => {}
        newer if newer > PLAYER_FORMAT => {
            return Err(format!(
                "{} is player format {format}, newer than this build's {PLAYER_FORMAT}",
                path.display()
            ));
        }
        _ => {
            return Err(format!(
                "{} has unsupported player format {format}",
                path.display()
            ));
        }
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
                look: Some(SavedLook {
                    yaw: -2.5,
                    pitch: 0.75,
                }),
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

    /// A format 14 file's hotbar named only kinds of items.
    #[test]
    fn a_format_14_file_names_no_copies() {
        let folder = temp_folder("player-format-14");
        let id = PlayerId([3; 32]);
        std::fs::create_dir_all(folder.join(PLAYERS_DIR)).unwrap();
        std::fs::write(
            path(&folder, id),
            r#"{ format: 14, active_slot: 0, hotbar: ["fixture:pickaxe"],
                 inventory: [{ item: "fixture:pickaxe", count: 1, wear: 9 }] }"#,
        )
        .unwrap();
        let file = read(&folder, id).unwrap().unwrap();
        assert!(file.hotbar_copies.is_empty());
        assert_eq!(file.inventory[0].wear, 9);
    }

    /// A format 15 file's items hold nothing, and are as they were otherwise.
    #[test]
    fn a_format_15_files_items_hold_nothing() {
        let folder = temp_folder("player-format-15");
        let id = PlayerId([3; 32]);
        std::fs::create_dir_all(folder.join(PLAYERS_DIR)).unwrap();
        std::fs::write(
            path(&folder, id),
            r#"{ format: 15, active_slot: 0, hotbar: ["fixture:crate"],
                 hotbar_copies: [null], inventory: [{ item: "fixture:crate", count: 4 }] }"#,
        )
        .unwrap();
        let file = read(&folder, id).unwrap().unwrap();
        assert_eq!(file.inventory[0].count, 4);
        assert_eq!(file.inventory[0].packed, None);
    }

    /// Files from before anything was worn read as wearing nothing, and one
    /// from before discoveries (18) keeps what it says is worn.
    #[test]
    fn a_file_from_before_gear_wears_nothing() {
        let path = Path::new("player.json5");
        let say = |format: u32, more: &str| {
            let text = format!(
                "{{ format: {format}, active_slot: 0, hotbar: [], \
                 inventory: [{{ item: \"fixture:stone\", count: 4 }}]{more} }}"
            );
            parse(path, Ok(text)).unwrap().unwrap()
        };
        for format in [14, 15, 16, 17, 19, 20] {
            let file = say(format, "");
            assert_eq!((file.inventory[0].count, file.worn.len()), (4, 0));
        }
        let worn = ", worn: { back: { item: \"fixture:pack\", count: 1, wear: 3 } }";
        let file = say(18, worn);
        assert_eq!(
            (file.worn["back"].item.as_str(), file.worn["back"].wear),
            ("fixture:pack", 3)
        );
        assert_eq!(file.visits, crate::location::Visits::default());
        assert_eq!(file.checking_air, None);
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

    /// A file of each format that came before this one, with all that its
    /// format had, reads as it was, and has room for the rest from then on.
    #[test]
    fn every_formats_things_survive_together() {
        use crate::respawn_point::CheckAir;
        let path = Path::new("player.json5");
        let visits: crate::location::Visits = json5::from_str(
            r#"{ planets: ["fixture:home"], regions: [["fixture:home", "fixture:desert"]],
                 last_planet: "fixture:home" }"#,
        )
        .unwrap();
        let packed = Value::Table([("parts".into(), Value::Int(3))].into());
        for format in 15..=20 {
            let text = format!(
                r#"{{ format: {format}, active_slot: 0, hotbar: ["fixture:pickaxe"],
                      inventory: [{{ item: "fixture:pickaxe", count: 1, wear: 1250 }}] }}"#
            );
            let mut file = parse(path, Ok(text)).unwrap().unwrap();
            // 17 came from before 15 and 16, and 18 from before 17.
            let add_portable = |file: &mut PlayerFile| {
                file.hotbar_copies = vec![Some(0)];
                file.inventory[0].packed = Some(packed.clone());
            };
            let add_worn = |file: &mut PlayerFile| {
                let pack = SavedStack {
                    item: "fixture:pack".into(),
                    ..file.inventory[0].clone()
                };
                file.worn = [("back".to_string(), pack)].into();
            };
            match format {
                15 => file.hotbar_copies = vec![Some(0)],
                17 => {}
                _ => add_portable(&mut file),
            }
            if [17, 19, 20].contains(&format) {
                file.visits = visits.clone();
            }
            if format == 18 {
                add_worn(&mut file);
            }
            if format == 20 {
                file.checking_air = Some(CheckAir::Bed);
            }
            let text = json5::to_string(&file).unwrap();
            let mut read = parse(path, Ok(text)).unwrap().unwrap();
            assert_eq!(read, file, "format {format}");

            add_portable(&mut read);
            add_worn(&mut read);
            read.visits = visits.clone();
            read.checking_air = Some(CheckAir::Start);
            read.format = PLAYER_FORMAT;
            let text = json5::to_string(&read).unwrap();
            assert_eq!(parse(path, Ok(text)), Ok(Some(read)), "format {format}");
        }
    }

    #[test]
    fn discovery_preserves_format_14_inventory_and_rejects_unknown_layouts() {
        let path = Path::new("player.json5");
        let old = r#"{format:14,active_slot:0,hotbar:["fixture:pickaxe"],
          inventory:[{item:"fixture:pickaxe",count:1,wear:1250},{item:"fixture:stone",count:8}]}"#;
        let mut file = parse(path, Ok(old.into())).unwrap().unwrap();
        assert_eq!(file.visits, crate::location::Visits::default());
        assert_eq!(file.inventory[0].wear, 1250);
        assert_eq!(file.inventory[1].count, 8);
        assert_eq!(file.hotbar[0].as_deref(), Some("fixture:pickaxe"));
        file.format = PLAYER_FORMAT;
        file.visits=json5::from_str(r#"{planets:["fixture:home"],regions:[["fixture:home","fixture:desert"]],last_planet:"fixture:home"}"#).unwrap();
        let saved = json5::to_string(&file).unwrap();
        assert_eq!(parse(path, Ok(saved)).unwrap(), Some(file));
        for format in [0, 21] {
            for input in [
                old.replace("format:14", &format!("format:{format}")),
                format!("{{format:{format},inventory:{{}}}}"),
            ] {
                let error = parse(path, Ok(input)).unwrap_err();
                assert!(
                    error.contains(&format!("unsupported player format {format}")),
                    "{error}"
                );
            }
        }
    }
}
