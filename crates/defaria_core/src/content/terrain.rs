//! The terrain as content: `terrains/<name>.json5`, the blocks the
//! engine's terrain generator builds the world of (see "Terrain" in
//! `docs/modding.md`). The generator is the server's `worldgen`.

use std::collections::BTreeMap;

use super::{
    BlockState, Content, NONE, Property, qualify,
    schema::{StateDef, TerrainDef, TreeDef},
};

/// The blocks the terrain is made of, baked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Terrain {
    pub grass: BlockState,
    pub dirt: BlockState,
    pub stone: BlockState,
    pub sand: BlockState,
    pub water: BlockState,
    pub tuft: BlockState,
    /// Each tree shape's blocks: broad, slender, conifer.
    pub trees: [TreeBlocks; 3],
}

/// One tree shape's blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeBlocks {
    pub log: BlockState,
    pub leaves: BlockState,
}

/// Bakes a terrain from mod `namespace`.
pub fn bake_terrain(
    def: &TerrainDef,
    namespace: &str,
    content: &Content,
) -> Result<Terrain, String> {
    let state = |field: &str, def: &StateDef| {
        block_state(def, namespace, content).map_err(|error| format!("`{field}`: {error}"))
    };
    let tree = |shape: &str, def: &TreeDef| {
        Ok::<_, String>(TreeBlocks {
            log: state(&format!("trees.{shape}.log"), &def.log)?,
            leaves: state(&format!("trees.{shape}.leaves"), &def.leaves)?,
        })
    };
    Ok(Terrain {
        grass: state("grass", &def.grass)?,
        dirt: state("dirt", &def.dirt)?,
        stone: state("stone", &def.stone)?,
        sand: state("sand", &def.sand)?,
        water: state("water", &def.water)?,
        tuft: state("tuft", &def.tuft)?,
        trees: [
            tree("broad", &def.trees.broad)?,
            tree("slender", &def.trees.slender)?,
            tree("conifer", &def.trees.conifer)?,
        ],
    })
}

/// The block state `def` names, from mod `namespace`.
fn block_state(def: &StateDef, namespace: &str, content: &Content) -> Result<BlockState, String> {
    let id = qualify(&def.block, namespace)?;
    let block = content
        .block(&id)
        .ok_or_else(|| format!("no block `{id}`"))?;
    let pairs = property_values(&block.properties, &def.properties, namespace)
        .map_err(|error| format!("block `{id}` {error}"))?;
    let pairs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    Ok(block.state(&pairs).expect("every value checked"))
}

/// `values`, each checked against `properties`, with material ids
/// qualified by `namespace`. An error says what's wrong after the block or
/// item's name (`has no property ...`).
pub(super) fn property_values(
    properties: &[Property],
    values: &BTreeMap<String, String>,
    namespace: &str,
) -> Result<Vec<(String, String)>, String> {
    values
        .iter()
        .map(|(name, value)| {
            let property = properties
                .iter()
                .find(|p| &p.name == name)
                .ok_or_else(|| format!("has no property `{name}`"))?;
            let value = if property.materials && value != NONE {
                qualify(value, namespace)?
            } else {
                value.clone()
            };
            if !property.values.contains(&value) {
                return Err(format!("has no `{name}` of `{value}`"));
            }
            Ok((name.clone(), value))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::{
        content::{block, block_with, fixture, grass},
        testing::test_mods,
    };

    use super::*;

    /// The test mods' terrain, its references qualified to work from
    /// another mod, with `field` replaced by `value`.
    fn terrain_with(field: &str, value: &str) -> String {
        let text = std::fs::read_to_string(
            crate::content::assets_dir().join("test-mods/fixture/terrains/terrain.json5"),
        )
        .unwrap();
        let mut text = text.replace(r#"block: ""#, r#"block: "fixture:"#);
        for property in ["soil", "wood"] {
            text = text.replace(
                &format!(r#"{property}: ""#),
                &format!(r#"{property}: "fixture:"#),
            );
        }
        let text = text.replace(r#"turf: "grass""#, r#"turf: "fixture:grass""#);
        let start = text.find(&format!("  {field}: ")).unwrap();
        let end = start + text[start..].find('\n').unwrap();
        format!("{}  {field}: {value},{}", &text[..start], &text[end..])
    }

    #[test]
    fn the_fixture_terrain_names_its_blocks() {
        let terrain = fixture().terrain.unwrap();
        assert_eq!(terrain.grass, grass());
        assert_eq!(terrain.stone, block("stone"));
        assert_eq!(terrain.water, block("water"));
        let spruce = [("wood", "fixture:spruce"), ("axis", "y")];
        assert_eq!(terrain.trees[2].log, block_with("log", &spruce));
    }

    /// A terrain loaded later, here a `test` mod's, replaces the earlier
    /// one, and a value with no mod is that mod's.
    #[test]
    fn the_last_terrain_loaded_is_the_one() {
        let text = terrain_with("stone", r#"{ block: "fixture:soil" }"#);
        let content = Content::from_mods(test_mods(&[("terrains/mine.json5", &text)]));
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        assert_eq!(content.terrain.unwrap().stone, block("soil"));
    }

    #[test]
    fn a_terrain_naming_what_isnt_there_fails_naming_the_field() {
        for (value, error) in [
            (
                r#"{ block: "nothing" }"#,
                "`stone`: no block `test:nothing`",
            ),
            (
                r#"{ block: "fixture:stone", properties: { colour: "red" } }"#,
                "`stone`: block `fixture:stone` has no property `colour`",
            ),
            (
                r#"{ block: "fixture:stone", properties: { rock: "cheese" } }"#,
                "`stone`: block `fixture:stone` has no `rock` of `test:cheese`",
            ),
        ] {
            let text = terrain_with("stone", value);
            let content = Content::from_mods(test_mods(&[("terrains/mine.json5", &text)]));
            assert!(
                content.errors.iter().any(|e| e.ends_with(error)),
                "{value}: {:#?}",
                content.errors
            );
            // The fixture's still stands.
            assert_eq!(content.terrain.unwrap().stone, block("stone"));
        }
    }
}
