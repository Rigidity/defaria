//! Parses the definition files and resolves the references between them,
//! in dependency order: categories, network kinds, materials, textures,
//! models, blocks (the shapes' with them), items, recipes, reactions, features, planets,
//! kits and stats.
//!
//! Each definition that fails is reported once, naming its file, and left
//! out; definitions referring to it then fail with "no such …".
//!
//! Textures with `$inputs` are templates: each combination of materials a
//! block state or item uses is baked into its own tile, once, when the
//! first user asks for it. Textures with `#tag` inputs are baked for every
//! combination of tagged materials as they load.

mod block;
mod categories;
mod conduit;
mod fill;
mod fluid;
mod item;
mod look;
mod material;
mod mix;
mod model;
mod parse;
mod parts;
mod property;
mod shape;
mod state;
mod texture;
mod when;

#[cfg(test)]
mod test_util;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use bevy::{platform::collections::HashMap, prelude::*};

use super::{
    AIR, Block, Content, FULL_FLUID, ModInfo, State, combine, drops,
    feature::bake_feature,
    kit::bake_kit,
    load::LoadedMod,
    machine::{bake_machine_items, check_tank_fluids},
    next,
    planet::bake_planet,
    reaction::bake_reaction,
    recipe::bake_recipe,
    schema::*,
    stat::bake_stat,
    support,
};
use block::add_block;
use categories::add_categories;
use conduit::add_networks;
use item::add_items;
use material::material;
use model::model;
use parse::parse_file;
pub use texture::MAX_TILES;
use texture::{Textures, image_path, template};

pub use fill::title_case;
pub(super) use mix::Mix;
pub(super) use model::rotation;
pub use shape::{shaped_id, shaped_parts};
pub(super) use when::{When, pattern_matches};

/// A parsed definition and where it came from.
struct Def<T> {
    id: String,
    /// The mod's namespace, for its references.
    namespace: String,
    /// The file's asset path, for errors.
    file: String,
    def: T,
}

#[derive(Default)]
struct Defs {
    categories: Vec<Def<CategoryDef>>,
    networks: Vec<Def<NetworkDef>>,
    materials: Vec<Def<MaterialDef>>,
    textures: Vec<Def<TextureDef>>,
    models: Vec<Def<ModelDef>>,
    blocks: Vec<Def<BlockDef>>,
    shapes: Vec<Def<BlockShapeDef>>,
    items: Vec<Def<ItemDef>>,
    recipes: Vec<Def<RecipeDef>>,
    reactions: Vec<Def<ReactionDef>>,
    features: Vec<Def<FeatureDef>>,
    planets: Vec<Def<PlanetDef>>,
    kits: Vec<Def<KitDef>>,
    stats: Vec<Def<StatDef>>,
}

pub fn bake(mods: Vec<LoadedMod>, errors: &mut Vec<String>) -> Content {
    let mut defs = Defs::default();
    // Every image, by asset path, and each mod's folder by namespace.
    let mut images = BTreeSet::new();
    let mut dirs = HashMap::new();
    for loaded in &mods {
        let dir = &loaded.files.dir;
        dirs.insert(loaded.manifest.id.clone(), dir.clone());
        images.extend(
            loaded
                .files
                .images
                .iter()
                .map(|path| format!("{dir}/{path}")),
        );
        for (path, text) in &loaded.files.files {
            if let Err(error) = parse_file(&loaded.manifest.id, dir, path, text, &mut defs) {
                errors.push(format!("{dir}/{path}: {error}"));
            }
        }
    }

    shape::add_shaped_blocks(&mut defs, &mut |file, result| {
        if let Err(error) = result {
            errors.push(format!("{file}: {error}"));
        }
    });

    let cracks = cracks(&mods, &images, &dirs, errors);

    let sources: std::sync::Arc<[LoadedMod]> = mods.clone().into();
    let image_bytes = mods
        .iter()
        .flat_map(|loaded| {
            let dir = &loaded.files.dir;
            (loaded.files.image_bytes.iter())
                .map(move |(path, bytes)| (format!("{dir}/{path}"), bytes.clone()))
        })
        .collect();
    let mut content = Content {
        sources,
        image_bytes,
        mods: mods
            .into_iter()
            .map(|loaded| ModInfo {
                id: loaded.manifest.id,
                name: loaded.manifest.name,
                version: loaded.manifest.version,
                description: loaded.manifest.description,
                authors: loaded.manifest.authors,
                dir: loaded.files.dir,
                side: loaded.manifest.side,
            })
            .collect(),
        materials: BTreeMap::new(),
        textures: Vec::new(),
        models: BTreeMap::new(),
        blocks: vec![Block {
            id: AIR.into(),
            properties: Vec::new(),
            first_state: 0,
            state_count: 1,
            connections: None,
            corners: None,
            block_entity: None,
            script: None,
            support: None,
            next: Vec::new(),
            tags: Vec::new(),
            tool: None,
        }],
        states: vec![State {
            name: "Air".into(),
            fluid_room: FULL_FLUID,
            replaceable: true,
            ..default()
        }],
        items: Vec::new(),
        item_states: Vec::new(),
        categories: Vec::new(),
        networks: Vec::new(),
        recipes: Vec::new(),
        reactions: Vec::new(),
        features: BTreeMap::new(),
        planets: Vec::new(),
        cracks,
        kit: None,
        stats: Vec::new(),
        errors: Vec::new(),
        category_index: HashMap::new(),
        network_index: HashMap::new(),
        texture_index: HashMap::new(),
        block_index: HashMap::new(),
        item_index: HashMap::new(),
        recipe_index: HashMap::new(),
        recipe_tags: HashMap::new(),
        recipe_items: HashMap::new(),
        reaction_index: HashMap::new(),
        combined: None,
    };
    content.block_index.insert(AIR.into(), 0);

    let mut report = |file: &str, result: Result<(), String>| {
        if let Err(error) = result {
            errors.push(format!("{file}: {error}"));
        }
    };
    add_categories(&defs.categories, &mut content);
    add_networks(&defs.networks, &mut content);
    for def in &defs.materials {
        let result = material(def).map(|material| {
            content.materials.insert(def.id.clone(), material);
        });
        report(&def.file, result);
    }
    let mut textures = Textures {
        images,
        dirs,
        ..default()
    };
    for def in &defs.textures {
        match template(def, &content, &textures) {
            Ok((template, problems)) => {
                for problem in problems {
                    report(&def.file, Err(problem));
                }
                // Textures without inputs, and those with `#tag` inputs in
                // every combination, are baked now, so every one is checked
                // and has a tile, used or not.
                textures.templates.insert(def.id.clone(), template);
                match textures.bake_all(&def.id, &mut content) {
                    Ok(missing) => {
                        for image in missing {
                            report(
                                &def.file,
                                Err(format!(
                                    "there's no {image}; the tiles that use it show a placeholder"
                                )),
                            );
                        }
                    }
                    Err(error) => {
                        textures.templates.remove(&def.id);
                        report(&def.file, Err(error));
                    }
                }
            }
            Err(error) => report(&def.file, Err(error)),
        }
    }
    for def in &defs.models {
        let result = model(def).map(|model| {
            content.models.insert(def.id.clone(), model);
        });
        report(&def.file, result);
    }
    for def in &defs.blocks {
        report(&def.file, add_block(def, &mut content, &textures));
    }
    for def in &defs.blocks {
        if let Some(machine) = &def.def.machine
            && content.block(&def.id).is_some()
        {
            report(
                &def.file,
                check_tank_fluids(machine, &def.namespace, &content),
            );
        }
    }
    for def in &defs.blocks {
        if let Some(rules) = &def.def.support
            && let Some(&index) = content.block_index.get(&def.id)
        {
            report(
                &def.file,
                support::bake(index, rules, &def.namespace, &mut content),
            );
        }
    }
    for def in &defs.blocks {
        if def.def.parts.iter().any(|part| !part.next.is_empty())
            && let Some(&index) = content.block_index.get(&def.id)
        {
            report(
                &def.file,
                next::bake(index, &def.def, &def.namespace, &mut content),
            );
        }
    }
    let mut problems = Vec::new();
    combine::add_combined(&mut content, &mut problems);
    for problem in problems {
        report("halves", Err(problem));
    }
    // Before items, whose food names them.
    for def in &defs.stats {
        match bake_stat(&def.id, &def.def) {
            Ok(stat) => content.stats.push(stat),
            Err(error) => report(&def.file, Err(error)),
        }
    }
    // Stable: those of one order stay in load order.
    content.stats.sort_by_key(|stat| stat.order);
    add_items(&defs, &mut content, &textures, &mut report);
    for def in &defs.blocks {
        if let Some(drops) = &def.def.drops
            && let Some(&index) = content.block_index.get(&def.id)
        {
            report(
                &def.file,
                drops::bake(index, drops, &def.namespace, &mut content),
            );
        }
    }
    for def in &defs.recipes {
        match bake_recipe(&def.id, &def.namespace, &def.def, &content) {
            Ok(recipes) => content.add_recipes(recipes),
            Err(error) => report(&def.file, Err(error)),
        }
    }
    for def in &defs.blocks {
        if let Some(machine) = &def.def.machine
            && let Some(&index) = content.block_index.get(&def.id)
        {
            report(
                &def.file,
                bake_machine_items(machine, index, &def.namespace, &mut content),
            );
        }
    }
    for def in &defs.reactions {
        let result = bake_reaction(&def.id, &def.namespace, &def.def, &content)
            .and_then(|reaction| content.add_reaction(reaction));
        report(&def.file, result);
    }
    for def in &defs.features {
        match bake_feature(&def.id, &def.def, &def.namespace, &content) {
            Ok(feature) => {
                content.features.insert(def.id.clone(), feature);
            }
            Err(error) => report(&def.file, Err(error)),
        }
    }
    for def in &defs.planets {
        match bake_planet(&def.id, &def.def, &def.namespace, &content) {
            Ok(planet) => content.planets.push(planet),
            Err(error) => report(&def.file, Err(error)),
        }
    }
    // The last kit loaded is the one used, so a mod's replaces those of
    // the mods it loads after.
    for def in &defs.kits {
        match bake_kit(&def.def, &def.namespace, &content) {
            Ok(kit) => content.kit = Some(kit),
            Err(error) => report(&def.file, Err(error)),
        }
    }
    content
}

/// The crack images' asset paths: the first mod's, in load order, that
/// names any that are all there. A mod naming one that isn't is reported.
fn cracks(
    mods: &[LoadedMod],
    images: &BTreeSet<String>,
    dirs: &HashMap<String, String>,
    errors: &mut Vec<String>,
) -> Vec<String> {
    for loaded in mods {
        let namespace = &loaded.manifest.id;
        let paths: Result<Vec<String>, String> = (loaded.manifest.cracks.iter())
            .map(|name| {
                let path = image_path(&super::qualify(name, namespace)?, dirs)?;
                if images.contains(&path) {
                    Ok(path)
                } else {
                    Err(format!("`cracks`: no image `{name}`"))
                }
            })
            .collect();
        match paths {
            Ok(paths) if !paths.is_empty() => return paths,
            Ok(_) => {}
            Err(error) => errors.push(format!(
                "{}/{}: {error}",
                loaded.files.dir,
                super::load::MANIFEST
            )),
        }
    }
    Vec::new()
}

#[cfg(test)]
mod crack_tests {
    use super::super::{Content, TEST_MODS_DIR, assets_dir, load::ModFiles, load::read_mods};

    /// The test mods, with a mod `aaa` (which loads before `fixture`, its
    /// id sorting first) holding `files` and naming `cracks`.
    fn with_aaa(cracks: &str, files: &[(&str, &str)]) -> Content {
        let (mut mods, errors) = read_mods(&assets_dir().join(TEST_MODS_DIR), TEST_MODS_DIR);
        assert!(errors.is_empty(), "{errors:?}");
        let manifest = format!(r#"{{ id: "aaa", name: "A", cracks: {cracks} }}"#);
        mods.push(ModFiles::new("test-mods/aaa", &manifest, files));
        Content::from_mods(mods)
    }

    /// The first mod loaded that names cracks supplies them, all of them,
    /// in order; the fixture's, loaded after, aren't used.
    #[test]
    fn the_first_mods_cracks_are_used() {
        let content = with_aaa(
            r#"["one", "two"]"#,
            &[("images/one.png", ""), ("images/two.png", "")],
        );
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        assert_eq!(
            content.cracks,
            [
                "test-mods/aaa/images/one.png",
                "test-mods/aaa/images/two.png"
            ]
        );
    }

    /// A mod that names no cracks, loaded first, is passed over.
    #[test]
    fn a_mod_with_no_cracks_is_passed_over() {
        let content = with_aaa("[]", &[]);
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        assert_eq!(content.cracks.len(), 10);
        assert!(content.cracks[0].starts_with("test-mods/fixture/"));
    }

    /// A mod naming a crack image it doesn't have is reported, and the
    /// next mod with cracks supplies them.
    #[test]
    fn a_missing_crack_image_is_reported_and_passed_over() {
        let content = with_aaa(r#"["one", "nope"]"#, &[("images/one.png", "")]);
        assert_eq!(
            content.errors,
            ["test-mods/aaa/mod.json5: `cracks`: no image `nope`"]
        );
        assert_eq!(content.cracks.len(), 10);
        assert!(content.cracks[0].starts_with("test-mods/fixture/"));
    }
}
