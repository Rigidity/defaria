//! The kinds of definition file, each in its own folder of a mod, and the
//! JSON Schema each is written in.
//!
//! The loader sorts files by this, and `cargo content-schema` and the
//! content editor describe them by it, so the three can't disagree about
//! which folder holds what.

use schemars::{JsonSchema, Schema, generate::SchemaSettings};

use super::schema::*;

/// A kind of definition, kept in a folder of its own in a mod
/// (`blocks/<name>.json5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DefKind {
    Categories,
    Networks,
    Sounds,
    Materials,
    Textures,
    Models,
    Blocks,
    Shapes,
    Items,
    Recipes,
    Reactions,
    Structures,
    Particles,
    Features,
    Biomes,
    Planets,
    Systems,
    Themes,
    Kits,
    Players,
    Cracks,
    Stats,
    Quests,
    Clues,
}

impl DefKind {
    /// Every kind, in the order the loader parses them.
    pub const ALL: [DefKind; 24] = [
        DefKind::Categories,
        DefKind::Networks,
        DefKind::Sounds,
        DefKind::Materials,
        DefKind::Textures,
        DefKind::Models,
        DefKind::Blocks,
        DefKind::Shapes,
        DefKind::Items,
        DefKind::Recipes,
        DefKind::Reactions,
        DefKind::Structures,
        DefKind::Particles,
        DefKind::Features,
        DefKind::Biomes,
        DefKind::Planets,
        DefKind::Systems,
        DefKind::Themes,
        DefKind::Kits,
        DefKind::Players,
        DefKind::Cracks,
        DefKind::Stats,
        DefKind::Quests,
        DefKind::Clues,
    ];

    /// The folder of a mod its files are in.
    pub fn folder(self) -> &'static str {
        match self {
            DefKind::Categories => "categories",
            DefKind::Networks => "networks",
            DefKind::Sounds => "sounds",
            DefKind::Materials => "materials",
            DefKind::Textures => "textures",
            DefKind::Models => "models",
            DefKind::Blocks => "blocks",
            DefKind::Shapes => "shapes",
            DefKind::Items => "items",
            DefKind::Recipes => "recipes",
            DefKind::Reactions => "reactions",
            DefKind::Structures => "structures",
            DefKind::Particles => "particles",
            DefKind::Features => "features",
            DefKind::Biomes => "biomes",
            DefKind::Planets => "planets",
            DefKind::Systems => "systems",
            DefKind::Themes => "themes",
            DefKind::Kits => "kits",
            DefKind::Players => "players",
            DefKind::Cracks => "cracks",
            DefKind::Stats => "stats",
            DefKind::Quests => "quests",
            DefKind::Clues => "clues",
        }
    }

    /// The kind whose folder is `folder`.
    pub fn from_folder(folder: &str) -> Option<DefKind> {
        Self::ALL.into_iter().find(|kind| kind.folder() == folder)
    }

    /// The kind of the file at `path` in a mod (`blocks/stone.json5`), and
    /// its name (`stone`). `None` for a file that isn't a definition (the
    /// manifest, an image, a script, one in the wrong folder).
    pub fn of_path(path: &str) -> Option<(DefKind, &str)> {
        let (folder, rest) = path.split_once('/')?;
        let name = rest.strip_suffix(".json5")?;
        Some((Self::from_folder(folder)?, super::file_name(name)))
    }

    /// One of its kind, in the singular: `block`, `category`.
    pub fn singular(self) -> &'static str {
        match self {
            DefKind::Categories => "category",
            DefKind::Networks => "network",
            DefKind::Sounds => "sound",
            DefKind::Materials => "material",
            DefKind::Textures => "texture",
            DefKind::Models => "model",
            DefKind::Blocks => "block",
            DefKind::Shapes => "shape",
            DefKind::Items => "item",
            DefKind::Recipes => "recipe",
            DefKind::Reactions => "reaction",
            DefKind::Structures => "structure",
            DefKind::Particles => "particles",
            DefKind::Features => "feature",
            DefKind::Biomes => "biome",
            DefKind::Planets => "planet",
            DefKind::Systems => "system",
            DefKind::Themes => "theme",
            DefKind::Kits => "kit",
            DefKind::Players => "player",
            DefKind::Cracks => "cracks",
            DefKind::Stats => "stat",
            DefKind::Quests => "quest",
            DefKind::Clues => "clue",
        }
    }

    /// The JSON Schema its files are written in.
    pub fn schema(self) -> Schema {
        match self {
            DefKind::Categories => schema_of::<CategoryDef>(),
            DefKind::Networks => schema_of::<NetworkDef>(),
            DefKind::Sounds => schema_of::<SoundDef>(),
            DefKind::Materials => schema_of::<MaterialDef>(),
            DefKind::Textures => schema_of::<TextureDef>(),
            DefKind::Models => schema_of::<ModelDef>(),
            DefKind::Blocks => schema_of::<BlockDef>(),
            DefKind::Shapes => schema_of::<BlockShapeDef>(),
            DefKind::Items => schema_of::<ItemDef>(),
            DefKind::Recipes => schema_of::<RecipeDef>(),
            DefKind::Reactions => schema_of::<ReactionDef>(),
            DefKind::Structures => schema_of::<StructureDef>(),
            DefKind::Particles => schema_of::<ParticlesDef>(),
            DefKind::Features => schema_of::<FeatureDef>(),
            DefKind::Biomes => schema_of::<BiomeDef>(),
            DefKind::Planets => schema_of::<PlanetDef>(),
            DefKind::Systems => schema_of::<SystemDef>(),
            DefKind::Themes => schema_of::<ThemeDef>(),
            DefKind::Kits => schema_of::<KitDef>(),
            DefKind::Players => schema_of::<PlayerDef>(),
            DefKind::Cracks => schema_of::<CracksDef>(),
            DefKind::Stats => schema_of::<StatDef>(),
            DefKind::Quests => schema_of::<QuestDef>(),
            DefKind::Clues => schema_of::<ClueDef>(),
        }
    }
}

/// The JSON Schema `mod.json5` is written in.
pub fn manifest_schema() -> Schema {
    schema_of::<Manifest>()
}

/// `T`'s schema, as draft 2020-12, with every type it uses in its `$defs`.
fn schema_of<T: JsonSchema>() -> Schema {
    SchemaSettings::draft2020_12()
        .into_generator()
        .into_root_schema_for::<T>()
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    use serde_json::Value;

    use super::*;
    use crate::content::{assets_dir, load::MANIFEST};

    #[test]
    fn paths_name_their_kind() {
        assert_eq!(
            DefKind::of_path("blocks/stone.json5"),
            Some((DefKind::Blocks, "stone"))
        );
        assert_eq!(DefKind::of_path("mod.json5"), None);
        assert_eq!(DefKind::of_path("images/stone.png"), None);
        assert_eq!(DefKind::of_path("nonsense/stone.json5"), None);
        for kind in DefKind::ALL {
            assert_eq!(DefKind::from_folder(kind.folder()), Some(kind));
        }
    }

    /// Every definition file under `assets/` (the base game, the test
    /// mods) is valid by its kind's schema, so the schema says what the
    /// loader reads.
    #[test]
    fn every_mod_file_fits_its_schema() {
        let mut checked = 0;
        let mut failures = Vec::new();
        for (path, schema) in mod_files(&assets_dir()) {
            let text = fs::read_to_string(&path).unwrap();
            let value: Value = json5::from_str(&text).unwrap();
            let validator = jsonschema::validator_for(schema.as_value()).unwrap();
            for error in validator.iter_errors(&value) {
                failures.push(format!(
                    "{}: {error} at {}",
                    path.display(),
                    error.instance_path()
                ));
            }
            checked += 1;
        }
        assert!(checked > 100, "only {checked} files found");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// A misspelt key fails the schema, as it fails the loader.
    #[test]
    fn unknown_keys_fail_the_schema() {
        let schema = DefKind::Materials.schema();
        let validator = jsonschema::validator_for(schema.as_value()).unwrap();
        let good: Value =
            json5::from_str(r##"{ name: "Stone", palette: ["#000"], hardness: 1, weight: 1 }"##)
                .unwrap();
        let bad: Value =
            json5::from_str(r##"{ name: "Stone", pallete: ["#000"], hardness: 1, weight: 1 }"##)
                .unwrap();
        assert!(validator.is_valid(&good));
        assert!(!validator.is_valid(&bad));
    }

    /// Each mod's definitions and manifest under `root`, with their schema.
    fn mod_files(root: &Path) -> Vec<(PathBuf, Schema)> {
        let mut files = Vec::new();
        for mods in [root.join("mods"), root.join("test-mods")] {
            for entry in fs::read_dir(mods).unwrap().filter_map(Result::ok) {
                let folder = entry.path();
                if folder.join(MANIFEST).exists() {
                    files.push((folder.join(MANIFEST), manifest_schema()));
                    walk(&folder, &folder, &mut files);
                }
            }
        }
        files
    }

    fn walk(root: &Path, folder: &Path, files: &mut Vec<(PathBuf, Schema)>) {
        for entry in fs::read_dir(folder).unwrap().filter_map(Result::ok) {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, files);
            } else {
                let relative = path.strip_prefix(root).unwrap().to_string_lossy();
                if let Some((kind, _)) = DefKind::of_path(&relative.replace('\\', "/")) {
                    files.push((path.clone(), kind.schema()));
                }
            }
        }
    }
}
