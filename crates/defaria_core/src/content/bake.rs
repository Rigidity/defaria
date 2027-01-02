//! Parses the definition files and resolves the references between them,
//! in dependency order: categories, network kinds, materials, textures,
//! models, blocks (the shapes' with them), items, recipes, reactions,
//! features, biomes, players, planets, kits, stats, themes, clues and quests.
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

/// Item `id`'s `teaches`: the recipes of each recipe file it names (in
/// mod `namespace`), or shape's block (`slab(stone)`), each of which must
/// be one. Using an item that
/// teaches analyses it, so it can't also place a block, be eaten, or have
/// a script or an action of its own on use.
fn teaches(
    id: &str,
    namespace: &str,
    files: &[String],
    content: &mut Content,
) -> Result<(), String> {
    if files.is_empty() {
        return Ok(());
    }
    let mut taught = Vec::new();
    for file in files {
        let file =
            super::qualify(file, namespace).map_err(|error| format!("`teaches`: {error}"))?;
        let before = taught.len();
        for recipe in &content.recipes {
            if recipe.is_named(&file) && !taught.contains(&recipe.id) {
                taught.push(recipe.id.clone());
            }
        }
        if taught.len() == before {
            return Err(format!("`teaches` names `{file}`, which isn't a recipe"));
        }
    }
    if let Some(&index) = content.item_index.get(id) {
        if let Some(does) = used_otherwise(content, index) {
            return Err(format!(
                "an item that `teaches` is analysed when used, but this one also {does}"
            ));
        }
        content.items[index].teaches = taught;
    }
    Ok(())
}

/// Item `id`'s `food.leaves`, from mod `namespace`, now every item is
/// loaded. Does nothing for one with no such food, or that didn't load.
fn food_leaves(
    id: &str,
    namespace: &str,
    food: Option<&FoodDef>,
    content: &mut Content,
) -> Result<(), String> {
    let (Some(leaves), Some(&index)) = (
        food.and_then(|food| food.leaves.as_ref()),
        content.item_index.get(id),
    ) else {
        return Ok(());
    };
    let leaves =
        super::qualify(leaves, namespace).map_err(|error| format!("`food.leaves`: {error}"))?;
    let item = (content.default_item(&leaves))
        .ok_or_else(|| format!("`food.leaves`: no item `{leaves}`"))?;
    if let Some(food) = &mut content.items[index].food {
        food.leaves = Some(item);
    }
    Ok(())
}

/// What item `index` does when used that analysing it would take the
/// place of (or that would take analysing's), if anything: an item
/// analysed (one that `teaches`, or a clue's `analyse`) can't also place
/// a block, be eaten, hold fluid, or have a script or an action.
pub(super) fn used_otherwise(content: &Content, index: usize) -> Option<&'static str> {
    let item = &content.items[index];
    let states = item.first_state..item.first_state + item.state_count;
    let places = states
        .filter_map(|state| content.item_states.get(state as usize))
        .any(|info| info.block.is_some());
    [
        (places, "places a block"),
        (item.food.is_some(), "is food"),
        (item.fluid_capacity.is_some(), "holds fluid"),
        (item.script.is_some(), "has a script"),
        (item.action.is_some(), "has an action"),
    ]
    .into_iter()
    .find(|(does, _)| *does)
    .map(|(_, does)| does)
}

#[cfg(test)]
mod test_util;
/// Bakes every sound file into [`Content::sounds`], reporting what's
/// wrong in each by its file.
fn add_sounds(
    defs: &[Def<SoundDef>],
    dirs: &HashMap<String, String>,
    files: &HashMap<String, String>,
    content: &mut Content,
    report: &mut impl FnMut(&str, Result<(), String>),
) {
    for def in defs {
        match super::sound::bake_sound(&def.id, &def.def, &def.namespace, dirs, files) {
            Ok((sound, problems)) => {
                for problem in problems {
                    report(&def.file, Err(problem));
                }
                let index = content.sounds.len() as u32;
                (content.sound_index).insert(def.id.clone(), index);
                for &event in &def.def.plays {
                    content.game_sounds.insert(event, index);
                }
                content.sounds.push(sound);
            }
            Err(error) => report(&def.file, Err(error)),
        }
    }
}

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use bevy::{platform::collections::HashMap, prelude::*};

use super::{
    AIR, Block, Content, FULL_FLUID, FluidKind, ModInfo, State,
    clue::bake_clues,
    combine, drops,
    feature::bake_feature,
    item_parts::bake_parts,
    kit::bake_kit,
    load::LoadedMod,
    machine::bake_machine_items,
    next,
    planet::{bake_biome, bake_planet},
    player::{check_player, laid_block},
    quest::bake_quests,
    reaction::bake_reaction,
    recipe::{bake_recipe, bake_shaped},
    schema::*,
    stat::bake_stat,
    support,
    system::bake_system,
    theme::bake_theme,
    wear::bake_wear,
};
use block::add_block;
pub(super) use block::check_some_tool;
use categories::add_categories;
use conduit::add_networks;
use item::add_items;
pub(super) use item::check_interval;
use material::material;
pub(super) use material::needed_tool;
pub(super) use material::{check_amount, check_tool_kind, hex_color};
use model::model;
use parse::{Patches, is_patch, parse_file, read_patch};
pub(super) use state::check_light;
pub use texture::MAX_TILES;
use texture::{Textures, image_path, template};

pub(super) use fill::in_state;
pub use fill::{title_case, with_article};
pub(super) use mix::Mix;
pub(super) use model::rotation;
pub(super) use property::fluids_named;
use property::report_undrawn_fluids;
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
    sounds: Vec<Def<SoundDef>>,
    materials: Vec<Def<MaterialDef>>,
    textures: Vec<Def<TextureDef>>,
    models: Vec<Def<ModelDef>>,
    blocks: Vec<Def<BlockDef>>,
    shapes: Vec<Def<BlockShapeDef>>,
    items: Vec<Def<ItemDef>>,
    recipes: Vec<Def<RecipeDef>>,
    reactions: Vec<Def<ReactionDef>>,
    structures: Vec<Def<StructureDef>>,
    particles: Vec<Def<ParticlesDef>>,
    features: Vec<Def<FeatureDef>>,
    biomes: Vec<Def<BiomeDef>>,
    planets: Vec<Def<PlanetDef>>,
    systems: Vec<Def<SystemDef>>,
    themes: Vec<Def<ThemeDef>>,
    kits: Vec<Def<KitDef>>,
    players: Vec<Def<PlayerDef>>,
    cracks: Vec<Def<CracksDef>>,
    stats: Vec<Def<StatDef>>,
    quests: Vec<Def<QuestDef>>,
    clues: Vec<Def<ClueDef>>,
}

pub fn bake(mods: Vec<LoadedMod>, errors: &mut Vec<String>) -> Content {
    let mut defs = Defs::default();
    // Index assets by the flat path their id implies, retaining the real
    // path for loading, previews, multiplayer and hot reload.
    let mut images = HashMap::new();
    let mut sound_files = HashMap::new();
    let mut dirs = HashMap::new();
    for loaded in &mods {
        let dir = &loaded.files.dir;
        dirs.insert(loaded.manifest.id.clone(), dir.clone());
        for (folder, paths, index) in [
            ("images", &loaded.files.images, &mut images),
            ("sounds", &loaded.files.sounds, &mut sound_files),
        ] {
            for path in paths {
                if !path.starts_with(&format!("{folder}/")) {
                    continue;
                }
                let key = format!("{dir}/{folder}/{}", super::file_name(path));
                if let Some(other) = index.get(&key) {
                    errors.push(format!(
                        "{dir}/{path}: duplicate filename, also defined by {other}"
                    ));
                } else {
                    index.insert(key, format!("{dir}/{path}"));
                }
            }
        }
    }
    // Every mod's patches first, so each definition takes those to it,
    // in load order, as it's read.
    let mut patches = Patches::default();
    for loaded in &mods {
        let dir = &loaded.files.dir;
        let mut seen = BTreeMap::new();
        for (path, text) in &loaded.files.files {
            if !is_patch(path) {
                continue;
            }
            if let Some((target, rest)) = path["patches/".len()..].split_once('/')
                && let Some(key) = super::DefKind::of_path(rest)
                && let Some(other) = seen.insert((target, key), path)
            {
                errors.push(format!(
                    "{dir}/{path}: duplicate patch for {target}:{}, also defined by {dir}/{other}",
                    key.1
                ));
                continue;
            }
            let manifest = &loaded.manifest;
            let read = read_patch(
                &manifest.id,
                &manifest.dependencies,
                dir,
                path,
                text,
                &mut patches,
            );
            if let Err(error) = read {
                errors.push(format!("{dir}/{path}: {error}"));
            }
        }
    }
    for loaded in &mods {
        let dir = &loaded.files.dir;
        let mut seen = BTreeMap::new();
        for (path, text) in &loaded.files.files {
            if is_patch(path) {
                continue;
            }
            if let Some((kind, name)) = super::DefKind::of_path(path)
                && let Some(other) = seen.insert((kind, name), path)
            {
                errors.push(format!(
                    "{dir}/{path}: duplicate {} `{}:{name}`, also defined by {dir}/{other}",
                    kind.singular(),
                    loaded.manifest.id
                ));
                continue;
            }
            let parsed = parse_file(
                &loaded.manifest.id,
                dir,
                path,
                text,
                &mut defs,
                &mut patches,
            );
            if let Err(error) = parsed {
                errors.push(format!("{dir}/{path}: {error}"));
            }
        }
    }
    // A patch to what isn't there is a mistake: a misspelt name, or a
    // definition the patched mod dropped.
    for ((folder, id), list) in &patches.0 {
        for patch in list.iter().filter(|patch| !patch.applied) {
            errors.push(format!(
                "{}: it patches `{id}` in {folder}, which isn't there",
                patch.file
            ));
        }
    }

    shape::add_shaped_blocks(&mut defs, &mut |file, result| {
        if let Err(error) = result {
            errors.push(format!("{file}: {error}"));
        }
    });

    // Cracks name images, which go to the textures next.
    let mut crack_sets = BTreeMap::new();
    for def in &defs.cracks {
        match bake_cracks(&def.def, &def.namespace, &images, &dirs) {
            Ok(paths) => {
                crack_sets.insert(def.id.clone(), paths);
            }
            Err(error) => errors.push(format!("{}: {error}", def.file)),
        }
    }

    let sources: std::sync::Arc<[LoadedMod]> = mods.clone().into();
    let image_bytes = mods
        .iter()
        .flat_map(|loaded| {
            let dir = &loaded.files.dir;
            (loaded.files.image_bytes.iter())
                .map(move |(path, bytes)| (format!("{dir}/{path}"), bytes.clone()))
        })
        .collect();
    let sound_bytes = mods
        .iter()
        .flat_map(|loaded| {
            let dir = &loaded.files.dir;
            (loaded.files.sound_bytes.iter())
                .map(move |(path, bytes)| (format!("{dir}/{path}"), bytes.clone()))
        })
        .collect();
    let mut content = Content {
        sources,
        image_bytes,
        sound_bytes,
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
            loads_chunks: None,
            grave: false,
            laid_item: false,
            mineable: true,
            fall_damage: 1.0,
            drops_unsupported: false,
            respawn: false,
            launch_pad: None,
            launch_control: false,
            contact: None,
            script: None,
            support: None,
            next: Vec::new(),
            tags: Vec::new(),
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
        particles: Vec::new(),
        particle_index: HashMap::new(),
        sounds: Vec::new(),
        game_sounds: BTreeMap::new(),
        sound_index: HashMap::new(),
        features: BTreeMap::new(),
        biomes: BTreeMap::new(),
        structures: BTreeMap::new(),
        planets: Vec::new(),
        world_planet: 0,
        systems: Vec::new(),
        theme: None,
        crack_sets,
        cracks: Vec::new(),
        kits: BTreeMap::new(),
        players: BTreeMap::new(),
        stats: Vec::new(),
        quests: Vec::new(),
        clues: Vec::new(),
        clues_read: HashMap::new(),
        clues_analysed: HashMap::new(),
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
        quest_index: HashMap::new(),
        clue_index: HashMap::new(),
        combined: None,
        burnt_stats: (defs.blocks.iter())
            .filter_map(|def| Some(def.def.machine.as_ref()?.burns.as_ref()?.stat.clone()))
            .collect(),
        fluids: (defs.blocks.iter())
            .filter(|def| def.def.fluid.is_some())
            .map(|def| {
                let name = def.def.name.clone().unwrap_or_else(|| title_case(&def.id));
                let tags = def.def.tags.clone();
                (
                    def.id.clone(),
                    FluidKind {
                        name,
                        tags,
                        irrigates: false,
                    },
                )
            })
            .collect(),
    };
    content.block_index.insert(AIR.into(), 0);

    let mut report = |file: &str, result: Result<(), String>| {
        if let Err(error) = result {
            errors.push(format!("{file}: {error}"));
        }
    };
    add_categories(&defs.categories, &mut content);
    for (file, error) in add_networks(&defs.networks, &mut content) {
        report(&file, Err(error));
    }
    // Before materials and blocks, which name them.
    add_sounds(&defs.sounds, &dirs, &sound_files, &mut content, &mut report);
    // Before what they come off.
    for def in &defs.particles {
        match super::particles::bake_particles(&def.id, &def.def) {
            Ok(effect) => {
                content
                    .particle_index
                    .insert(def.id.clone(), content.particles.len());
                content.particles.push(effect);
            }
            Err(error) => report(&def.file, Err(error)),
        }
    }
    for def in &defs.materials {
        let result = material(def).and_then(|mut material| {
            if let Some(sounds) = &def.def.sounds {
                material.sounds = super::sound::block_sounds(sounds, &def.namespace, &content)?;
            }
            material.particles =
                super::particles::block_particles(&def.def.particles, &def.namespace, &content)?;
            content.materials.insert(def.id.clone(), material);
            Ok(())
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
                textures.templates.insert(def.id.clone(), template);
            }
            Err(error) => report(&def.file, Err(error)),
        }
    }
    // Before any texture is baked with them.
    for def in &defs.materials {
        if content.materials.contains_key(&def.id) {
            for problem in textures.add_own_images(def, &content) {
                report(&def.file, Err(problem));
            }
        }
    }
    // Textures without inputs, and those with `#tag` inputs in every
    // combination, are baked now, so every one is checked and has a tile,
    // used or not.
    for def in &defs.textures {
        if textures.templates.contains_key(&def.id)
            && let Err(error) = textures.bake_all(&def.id, &mut content)
        {
            textures.templates.remove(&def.id);
            report(&def.file, Err(error));
        }
    }
    for def in &defs.models {
        let result = model(def).map(|model| {
            content.models.insert(def.id.clone(), model);
        });
        report(&def.file, result);
    }
    report_undrawn_fluids(&defs.blocks, &content, &mut report);
    for def in &defs.blocks {
        report(&def.file, add_block(def, &mut content, &textures));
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
    // Connected textures' `with`, now the blocks it matches are in.
    for def in &defs.textures {
        report(
            &def.file,
            textures.resolve_with(&def.id, &def.namespace, &mut content),
        );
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
    // Blocks' `contact`, now the stats it names are in.
    for def in &defs.blocks {
        if let Some(contact) = &def.def.contact
            && let Some(&index) = content.block_index.get(&def.id)
        {
            let result = super::hazard::bake_contact(contact, &def.namespace, &content)
                .map(|contact| content.blocks[index].contact = Some(contact));
            report(&def.file, result);
        }
    }
    add_items(&defs, &mut content, &textures, &mut report);
    for def in &defs.items {
        let ItemDef { parts, weight, .. } = &def.def;
        if !parts.is_empty() {
            let weight = weight.is_some();
            let result = bake_parts(&def.id, &def.namespace, parts, weight, &mut content);
            report(&def.file, result);
        }
    }
    for def in &defs.items {
        let food = def.def.food.as_ref();
        report(
            &def.file,
            food_leaves(&def.id, &def.namespace, food, &mut content),
        );
    }
    let best = block::best_tools(&content);
    for def in &defs.blocks {
        report(&def.file, block::check_minable(&def.id, &content, &best));
    }
    for def in &defs.blocks {
        if let Some(drops) = &def.def.drops
            && let Some(&index) = content.block_index.get(&def.id)
        {
            report(
                &def.file,
                drops::bake(index, drops, &def.namespace, &best, &mut content),
            );
        }
    }
    for def in &defs.recipes {
        match bake_recipe(&def.id, &def.namespace, &def.def, &content) {
            Ok(recipes) => {
                let shapes = def.def.shapes.then(|| {
                    let shapes = defs.shapes.iter().map(|shape| (&*shape.id, &shape.def));
                    bake_shaped(&recipes, shapes, &content)
                });
                content.add_recipes(recipes);
                match shapes.transpose() {
                    Ok(shaped) => content.add_recipes(shaped.unwrap_or_default()),
                    Err(error) => report(&def.file, Err(error)),
                }
            }
            Err(error) => report(&def.file, Err(error)),
        }
    }
    shape::add_shape_recipes(&defs, &mut content, &mut report);
    for def in &defs.items {
        report(
            &def.file,
            teaches(&def.id, &def.namespace, &def.def.teaches, &mut content),
        );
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
    // Resolve this once, rather than searching all block states every
    // time a player dips a can into a pond or a tank.
    for machine in content.states.iter().filter_map(|s| s.machine.as_deref()) {
        if machine.irrigation == Some(super::Irrigation::Soil) {
            for (id, fluid) in &mut content.fluids {
                let accepts = &machine.tanks[0].accepts;
                fluid.irrigates |= accepts.is_empty() || accepts.contains(id);
            }
        }
    }
    for def in &defs.reactions {
        let result = bake_reaction(&def.id, &def.namespace, &def.def, &content)
            .and_then(|reaction| content.add_reaction(reaction));
        report(&def.file, result);
    }
    for def in &defs.structures {
        match super::structure::bake_structure(&def.id, &def.def, &def.namespace, &content) {
            Ok(structure) => {
                content.structures.insert(def.id.clone(), structure);
            }
            Err(error) => report(&def.file, Err(error)),
        }
    }
    for def in &defs.features {
        match bake_feature(&def.id, &def.def, &def.namespace, &content) {
            Ok(feature) => {
                content.features.insert(def.id.clone(), feature);
            }
            Err(error) => report(&def.file, Err(error)),
        }
    }
    for def in &defs.biomes {
        match bake_biome(&def.def, &def.namespace, &content) {
            Ok(biome) => {
                content.biomes.insert(def.id.clone(), biome);
            }
            Err(error) => report(&def.file, Err(error)),
        }
    }
    let mut baked_planets = Vec::new();
    for def in &defs.planets {
        match bake_planet(&def.id, &def.def, &def.namespace, &content) {
            Ok(planet) => {
                baked_planets.push(def.id.clone());
                content.planets.push(planet);
            }
            Err(error) => report(&def.file, Err(error)),
        }
    }
    for def in &defs.kits {
        match bake_kit(&def.def, &def.namespace, &content) {
            Ok(kit) => {
                content.kits.insert(def.id.clone(), kit);
            }
            Err(error) => report(&def.file, Err(error)),
        }
    }
    for def in &defs.players {
        let lays = check_player(&def.def).and_then(|()| {
            (def.def.lays.as_ref())
                .map(|lays| laid_block(lays, &def.namespace, &content))
                .transpose()
                .map_err(|error| format!("`lays`: {error}"))
        });
        match lays {
            Ok(lays) => {
                let rules = PlayerDef {
                    lays,
                    ..def.def.clone()
                };
                content.players.insert(def.id.clone(), rules);
            }
            Err(error) => report(&def.file, Err(error)),
        }
    }
    for def in &defs.items {
        if let Some(wear) = &def.def.wear {
            report(&def.file, bake_wear(&def.id, wear, &mut content));
        }
    }
    // A planet's kit, player and cracks load after it, so they're checked
    // now.
    let mut kept = Vec::new();
    for (planet, def) in std::mem::take(&mut content.planets).into_iter().zip(
        defs.planets
            .iter()
            .filter(|def| baked_planets.contains(&def.id)),
    ) {
        let missing = [
            (
                "kit",
                planet
                    .kit
                    .as_ref()
                    .filter(|id| !content.kits.contains_key(*id)),
            ),
            (
                "player",
                Some(&planet.player).filter(|id| !content.players.contains_key(*id)),
            ),
            (
                "cracks",
                planet
                    .cracks
                    .as_ref()
                    .filter(|id| !content.crack_sets.contains_key(*id)),
            ),
        ]
        .into_iter()
        .find_map(|(field, id)| Some((field, id?)));
        match missing {
            Some((field, id)) => report(&def.file, Err(format!("`{field}`: no {field} `{id}`"))),
            None => kept.push((planet, def)),
        }
    }
    // The planets in each one's sky are the others that loaded. (One
    // dropped for that leaves the others' skies as they are.)
    let loaded: Vec<String> = kept.iter().map(|(planet, _)| planet.id.clone()).collect();
    let mut shown = Vec::new();
    for (planet, def) in kept {
        let unknown = (planet.sky.bodies.planets.iter().enumerate())
            .find(|(_, other)| !loaded.contains(&other.planet));
        match unknown {
            Some((i, other)) => report(
                &def.file,
                Err(format!(
                    "`sky.planets` {}: `planet`: no planet `{}`",
                    i + 1,
                    other.planet
                )),
            ),
            None => shown.push(planet),
        }
    }
    content.planets = shown;
    content.cracks = content.planets_cracks();
    // After every planet that's left, which their orbits name.
    for def in &defs.systems {
        match bake_system(&def.id, &def.def, &def.namespace, &content) {
            Ok(system) => content.systems.push(system),
            Err(error) => report(&def.file, Err(error)),
        }
    }
    for def in &defs.themes {
        match bake_theme(&def.def) {
            // The first is the one used.
            Ok(theme) => _ = content.theme.get_or_insert(theme),
            Err(error) => report(&def.file, Err(error)),
        }
    }
    // Before quests, whose goals name them.
    bake_clues(
        (defs.clues.iter()).map(|def| {
            (
                def.id.as_str(),
                def.namespace.as_str(),
                def.file.as_str(),
                &def.def,
            )
        }),
        &mut content,
        &mut report,
    );
    bake_quests(
        (defs.quests.iter()).map(|def| {
            (
                def.id.as_str(),
                def.namespace.as_str(),
                def.file.as_str(),
                &def.def,
            )
        }),
        &mut content,
        &mut report,
    );
    content
}

/// A set of crack images' asset paths, each image there.
fn bake_cracks(
    def: &CracksDef,
    namespace: &str,
    images: &HashMap<String, String>,
    dirs: &HashMap<String, String>,
) -> Result<Vec<String>, String> {
    if def.images.is_empty() {
        return Err("`images` is empty".into());
    }
    def.images
        .iter()
        .map(|name| {
            let path = image_path(&super::qualify(name, namespace)?, dirs)?;
            if let Some(actual) = images.get(&path) {
                Ok(actual.clone())
            } else {
                Err(format!("no image `{name}`"))
            }
        })
        .collect()
}

#[cfg(test)]
mod crack_tests {
    use super::super::{Content, fixture};
    use crate::testing::test_mods;

    /// The world's planet picks its cracks by id; the fixture's home
    /// names the fixture's ten.
    #[test]
    fn the_planet_picks_its_cracks() {
        let content = fixture();
        assert_eq!(content.cracks.len(), 10);
        assert!(content.cracks[0].starts_with("test-mods/fixture/"));
    }

    /// Cracks naming an image that isn't there, or none, are an error.
    #[test]
    fn bad_cracks_are_errors() {
        for (text, error) in [
            (r#"{ images: ["one", "nope"] }"#, "no image `nope`"),
            ("{ images: [] }", "`images` is empty"),
        ] {
            let mut mods = test_mods(&[("cracks/mine.json5", text)]);
            let test = mods.iter_mut().find(|m| m.dir.ends_with("test")).unwrap();
            test.images.insert("images/one.png".into());
            let content = Content::from_mods(mods);
            let errors = content.errors.join("\n");
            assert!(errors.contains(error), "{text}: {errors}");
            assert!(!content.crack_sets.contains_key("test:mine"));
        }
    }
}
