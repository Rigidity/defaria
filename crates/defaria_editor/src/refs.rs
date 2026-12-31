//! References between mod files: every string a field marked `x-ref`
//! holds (see `schema.rs` in core), resolved to the file that defines it,
//! so the editor can offer what fits a field, go to what it names, list
//! what uses a file, rename one everywhere, and mark what's missing.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use defaria_core::content::{DefKind, file_name, qualify, shaped_parts};

use crate::{
    editor::{Document, Editor},
    project::{FileKind, FileRef, Project},
    schema::{Node, Shape},
    value::{Json, Step},
};

/// What a reference names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RefKind {
    Def(DefKind),
    /// An image, `images/<name>.png`.
    Image,
    /// A script, `scripts/<name>.luau`.
    Script,
}

impl RefKind {
    /// From an `x-ref`: a kind's folder, or `images` or `scripts`.
    pub fn parse(text: &str) -> Option<RefKind> {
        match text {
            "images" => Some(RefKind::Image),
            "scripts" => Some(RefKind::Script),
            folder => DefKind::from_folder(folder).map(RefKind::Def),
        }
    }

    /// One of it, in the singular: `block`, `image`.
    pub fn singular(self) -> &'static str {
        match self {
            RefKind::Def(kind) => kind.singular(),
            RefKind::Image => "image",
            RefKind::Script => "script",
        }
    }

    /// The kind and name of the file at `path` in a mod, if it's one a
    /// reference can name.
    pub fn of_path(path: &str) -> Option<(RefKind, &str)> {
        if let Some((kind, name)) = DefKind::of_path(path) {
            return Some((RefKind::Def(kind), name));
        }
        if let Some(name) = path
            .strip_prefix("images/")
            .and_then(|p| p.strip_suffix(".png"))
        {
            return Some((RefKind::Image, file_name(name)));
        }
        let name = path.strip_prefix("scripts/")?.strip_suffix(".luau")?;
        Some((RefKind::Script, file_name(name)))
    }

    /// The folder of a mod its files are in.
    pub fn folder(self) -> &'static str {
        match self {
            RefKind::Def(kind) => kind.folder(),
            RefKind::Image => "images",
            RefKind::Script => "scripts",
        }
    }

    /// The file `name` of this kind would be, in a mod.
    pub fn path_of(self, name: &str) -> String {
        match self {
            RefKind::Def(kind) => format!("{}/{name}.json5", kind.folder()),
            RefKind::Image => format!("images/{name}.png"),
            RefKind::Script => format!("scripts/{name}.luau"),
        }
    }
}

/// A string that names a definition, somewhere in a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Use {
    pub file: FileRef,
    pub path: Vec<Step>,
    /// What it says, as written (`stone`, `defaria:stone`).
    pub text: String,
    pub kind: RefKind,
    /// Where in `text` the name is, when it's only part of it: the block
    /// or the shape of a block a shape makes (`stairs(stone)`).
    pub span: Option<(usize, usize)>,
    /// Whether it's a map's key (a food's stat), not a value: `path` is
    /// then the entry's.
    pub key: bool,
    /// Whether it's a patch's file itself, which another mod's
    /// definition names by its path (`patches/<mod>/<kind>/<name>.json5`):
    /// renaming the definition moves the patch.
    pub patch: bool,
}

impl Use {
    /// The name it gives, in `text`.
    pub fn name(&self) -> &str {
        match self.span {
            Some((start, end)) => &self.text[start..end],
            None => &self.text,
        }
    }

    /// Its text once what it names is renamed to `new_name`, in mod
    /// `namespace`: only its part of a shaped block's id changes.
    pub fn renamed(&self, new_name: &str, namespace: &str) -> String {
        let name = renamed_text(self.name(), new_name, namespace);
        match self.span {
            Some((start, end)) => format!("{}{name}{}", &self.text[..start], &self.text[end..]),
            None => name,
        }
    }
}

/// What a reference comes to.
#[derive(Debug, Clone, PartialEq)]
pub enum Resolved {
    /// The file that defines it.
    Found(FileRef),
    /// Nothing defines it: the full id it should have.
    Missing(String),
    /// Not one to follow: a `#tag`, a `$input`, a `{property}` filled in
    /// later, or a block a shape makes.
    Other,
}

/// Every definition and every reference between them.
#[derive(Debug, Default)]
pub struct RefIndex {
    /// Each mod's id, by its folder.
    pub namespaces: HashMap<String, String>,
    /// Each definition's file, by kind and full id.
    pub defs: BTreeMap<(RefKind, String), FileRef>,
    /// What refers to each file.
    pub uses: BTreeMap<FileRef, Vec<Use>>,
    /// References to nothing, with the full id they name.
    pub broken: Vec<(Use, String)>,
}

impl RefIndex {
    /// Indexes the project's files, reading those open in `docs` as they
    /// are there and the rest from disk.
    pub fn build(project: &Project, docs: &BTreeMap<FileRef, Document>) -> RefIndex {
        Self::build_with_sources(project, docs, |_, _| {})
    }

    /// During rename, stage edits against exactly the text we indexed.
    pub fn build_with_sources(
        project: &Project,
        docs: &BTreeMap<FileRef, Document>,
        mut remember: impl FnMut(&FileRef, String),
    ) -> RefIndex {
        let mut index = RefIndex::default();
        for module in &project.mods {
            let namespace = module.id.clone().unwrap_or_else(|| module.folder.clone());
            for path in &module.files {
                if let Some((kind, name)) = RefKind::of_path(path) {
                    index.defs.insert(
                        (kind, format!("{namespace}:{name}")),
                        FileRef::new(&module.folder, path),
                    );
                }
            }
            index.namespaces.insert(module.folder.clone(), namespace);
        }
        let mut schemas: HashMap<String, Option<schemars::Schema>> = HashMap::new();
        // An externally deleted file may still have unsaved edits.
        // Include its references so a rename can't strand those edits.
        let deleted = docs
            .iter()
            .filter(|(file, doc)| doc.dirty() && !project.contains(file))
            .map(|(file, _)| file.clone());
        for file in project.files().chain(deleted) {
            // A definition, read with its kind's schema; or another mod's
            // patch of one, read with the patched kind's, its bare ids the
            // patched mod's.
            let (schema_key, resolve_in) = if file.kind().is_form() {
                (format!("{:?}", file.kind()), file.module.clone())
            } else if let Some((target, kind, name)) = patch_of(&file.path) {
                let id = format!("{target}:{name}");
                if let Resolved::Found(patched) =
                    index.resolve(RefKind::Def(kind), &id, &file.module)
                {
                    index.uses.entry(patched).or_default().push(Use {
                        file: file.clone(),
                        path: Vec::new(),
                        text: name.to_string(),
                        kind: RefKind::Def(kind),
                        span: None,
                        key: false,
                        patch: true,
                    });
                }
                let resolve_in = index
                    .namespaces
                    .iter()
                    .find(|(_, namespace)| **namespace == target)
                    .map_or_else(|| file.module.clone(), |(folder, _)| folder.clone());
                (kind.folder().to_string(), resolve_in)
            } else {
                continue;
            };
            let value = match docs.get(&file) {
                Some(doc) => doc.value.clone().ok(),
                None => std::fs::read_to_string(project.path_of(&file))
                    .ok()
                    .and_then(|text| {
                        let value = Json::parse(&text).ok();
                        remember(&file, text);
                        value
                    }),
            };
            let Some(value) = value else { continue };
            let Some(schema) = schemas
                .entry(schema_key)
                .or_insert_with(|| match patch_of(&file.path) {
                    Some((_, kind, _)) => Some(kind.schema()),
                    None => Editor::schema_of(&file),
                })
                .as_ref()
            else {
                continue;
            };
            let found = uses_in(&file, Node::root(schema.as_value()), &value);
            for reference in found {
                match index.resolve(reference.kind, reference.name(), &resolve_in) {
                    Resolved::Found(target) => {
                        index.uses.entry(target).or_default().push(reference)
                    }
                    Resolved::Missing(id) => index.broken.push((reference, id)),
                    Resolved::Other => {}
                }
            }
        }
        index
    }

    /// How `file`'s contents are read for references: with its kind's
    /// schema, its bare ids its own mod's; or, for another mod's patch,
    /// with the patched kind's, its bare ids the patched mod's.
    pub fn reading(&self, file: &FileRef) -> Option<(schemars::Schema, String)> {
        if file.kind().is_form() {
            return Some((Editor::schema_of(file)?, file.module.clone()));
        }
        let (target, kind, _) = patch_of(&file.path)?;
        let resolve_in = self
            .namespaces
            .iter()
            .find(|(_, namespace)| **namespace == target)
            .map_or_else(|| file.module.clone(), |(folder, _)| folder.clone());
        Some((kind.schema(), resolve_in))
    }

    /// What `text`, a reference to a `kind` in mod folder `module`, names.
    pub fn resolve(&self, kind: RefKind, text: &str, module: &str) -> Resolved {
        let Some(text) = reference_id(kind, text) else {
            return Resolved::Other;
        };
        // Health is the engine's, not a file's.
        if kind == RefKind::Def(DefKind::Stats) && text == "health" {
            return Resolved::Other;
        }
        if text.is_empty()
            || text.starts_with('#')
            || text.starts_with('$')
            || text.contains('{')
            || shaped_parts(text).is_some()
        {
            return Resolved::Other;
        }
        let namespace = self.namespaces.get(module).map_or(module, String::as_str);
        let Ok(id) = qualify(text, namespace) else {
            return Resolved::Missing(text.to_string());
        };
        let find = |kind| self.defs.get(&(kind, id.clone())).cloned();
        // A block's item is named by the block's id.
        let found = match kind {
            RefKind::Def(DefKind::Items) => {
                find(kind).or_else(|| find(RefKind::Def(DefKind::Blocks)))
            }
            _ => find(kind),
        };
        found.map_or(Resolved::Missing(id), Resolved::Found)
    }

    /// Every id a reference to a `kind` can name, as written from mod
    /// folder `module` (its own without their mod).
    pub fn choices(&self, kind: RefKind, module: &str) -> Vec<String> {
        let kinds: &[RefKind] = match kind {
            RefKind::Def(DefKind::Items) => {
                &[RefKind::Def(DefKind::Items), RefKind::Def(DefKind::Blocks)]
            }
            _ => std::slice::from_ref(&kind),
        };
        let namespace = self.namespaces.get(module).map(String::as_str);
        let mut choices: BTreeSet<String> = BTreeSet::new();
        for (def_kind, id) in self.defs.keys() {
            if !kinds.contains(def_kind) {
                continue;
            }
            let short = id
                .split_once(':')
                .filter(|(ns, _)| Some(*ns) == namespace)
                .map(|(_, name)| name.to_string());
            choices.insert(short.unwrap_or_else(|| id.clone()));
        }
        choices.into_iter().collect()
    }

    /// The full id of the definition in `file`, if it's one references
    /// name.
    pub fn id_of(&self, file: &FileRef) -> Option<String> {
        let (_, name) = RefKind::of_path(&file.path)?;
        Some(format!("{}:{name}", self.namespaces.get(&file.module)?))
    }
}

/// Structure palettes can store block properties after the id. Air is built in.
fn reference_id(kind: RefKind, text: &str) -> Option<&str> {
    if kind != RefKind::Def(DefKind::Blocks) {
        return Some(text);
    }
    let id = text.split_once('[').map_or(text, |(id, _)| id);
    (id != "air").then_some(id)
}

/// Every reference in `value`, the contents of `file` (written to
/// `schema`): a block a shape makes (`stairs(stone)`) is a use of its
/// shape and of its block, each of its part of the text.
pub fn uses_in(file: &FileRef, schema: Node, value: &Json) -> Vec<Use> {
    let mut found = Vec::new();
    references(schema, value, &mut |kind, path, text, key| {
        let mut reference = Use {
            file: file.clone(),
            path: path.to_vec(),
            text: text.to_string(),
            kind,
            span: None,
            key,
            patch: false,
        };
        // Structure keys can include a saved state. Rename only its id.
        let Some(text) = reference_id(kind, text) else {
            return;
        };
        if reference.text.len() != text.len() {
            reference.span = Some((0, text.len()));
        }
        // A recipe a shape makes has the id of the block it gives.
        let shaped = matches!(
            kind,
            RefKind::Def(DefKind::Blocks | DefKind::Items | DefKind::Recipes)
        );
        match shaped_parts(text).filter(|_| shaped) {
            Some((shape, block)) => {
                let span = |part: &str| {
                    let start = part.as_ptr() as usize - text.as_ptr() as usize;
                    Some((start, start + part.len()))
                };
                found.push(Use {
                    kind: RefKind::Def(DefKind::Shapes),
                    span: span(shape),
                    ..reference.clone()
                });
                reference.kind = RefKind::Def(DefKind::Blocks);
                reference.span = span(block);
                found.push(reference);
            }
            None => found.push(reference),
        }
    });
    found
}

/// Calls `found` with each reference in `value` (written to `schema`): its
/// kind, where it is, what it says, and whether it's a map's key (a field
/// marked `x-ref-keys`) rather than a value.
pub fn references(
    schema: Node,
    value: &Json,
    found: &mut impl FnMut(RefKind, &[Step], &str, bool),
) {
    walk(schema, value, None, &mut Vec::new(), found);
}

fn walk(
    schema: Node,
    value: &Json,
    inherited: Option<RefKind>,
    path: &mut Vec<Step>,
    found: &mut impl FnMut(RefKind, &[Step], &str, bool),
) {
    let kind = schema.x_ref().and_then(RefKind::parse).or(inherited);
    match (schema.shape(), value) {
        (Shape::Variants(forms), value) => {
            let picked = Node::pick(&forms, value);
            walk(forms[picked], value, kind, path, found);
        }
        (Shape::Struct { .. }, Json::Object(members)) => {
            for (key, member) in members {
                if let Some(field) = schema.field(key) {
                    // An object's fields name what their own marks say,
                    // not what the object's field does (a matcher's
                    // `when` holds property values), but for a matcher
                    // nested in a matcher (`{ not: ... }`).
                    let nested = field.is_def("MatcherDef");
                    path.push(Step::Key(key.clone()));
                    walk(field, member, kind.filter(|_| nested), path, found);
                    path.pop();
                }
            }
        }
        (Shape::Map(values), Json::Object(members)) => {
            let key_kind = schema.x_ref_keys().and_then(RefKind::parse);
            for (key, member) in members {
                path.push(Step::Key(key.clone()));
                if let Some(key_kind) = key_kind {
                    found(key_kind, path, key, true);
                }
                walk(values, member, kind, path, found);
                path.pop();
            }
        }
        (Shape::List { items, .. }, Json::Array(list)) => {
            for (i, item) in list.iter().enumerate() {
                path.push(Step::Index(i));
                walk(items, item, kind, path, found);
                path.pop();
            }
        }
        (_, Json::String(text)) => {
            if let Some(kind) = kind {
                found(kind, path, text, false);
            }
        }
        _ => {}
    }
}

/// The mod, kind and name a patch file changes, if `path` (in a mod) is
/// one: `patches/<mod>/<kind>/<name>.json5`.
pub fn patch_of(path: &str) -> Option<(&str, DefKind, &str)> {
    let rest = path.strip_prefix("patches/")?;
    let (target, rest) = rest.split_once('/')?;
    let (folder, name) = rest.split_once('/')?;
    Some((
        target,
        DefKind::from_folder(folder)?,
        file_name(name.strip_suffix(".json5")?),
    ))
}

/// What a reference to `target` should say once it's renamed to
/// `new_name`, keeping the form `old` was written in (with its mod or
/// without).
pub fn renamed_text(old: &str, new_name: &str, namespace: &str) -> String {
    if old.contains(':') {
        format!("{namespace}:{new_name}")
    } else {
        new_name.to_string()
    }
}

/// Whether a file is one references name, and so can be renamed with them.
pub fn renamable(file: &FileRef) -> bool {
    matches!(
        file.kind(),
        FileKind::Def(_) | FileKind::Image | FileKind::Script
    )
}

#[cfg(test)]
mod tests {
    use defaria_core::content::{TEST_MODS_DIR, assets_dir, mods_dir};

    use super::*;
    use crate::value::path_text;

    #[test]
    fn the_shipped_mods_have_no_broken_references() {
        for root in [mods_dir(), assets_dir().join(TEST_MODS_DIR)] {
            let index = RefIndex::build(&Project::scan(&root), &BTreeMap::new());
            let broken: Vec<String> = index
                .broken
                .iter()
                .map(|(reference, id)| {
                    format!("{}{}: {id}", reference.file, path_text(&reference.path))
                })
                .collect();
            assert!(broken.is_empty(), "{broken:#?}");
            assert!(index.uses.len() > 10, "{}", index.uses.len());
        }
    }

    #[test]
    fn references_resolve_to_their_files() {
        let mods = assets_dir().join(TEST_MODS_DIR);
        let index = RefIndex::build(&Project::scan(&mods), &BTreeMap::new());
        let stone = FileRef::new("fixture", "blocks/stone.json5");
        assert_eq!(
            index.resolve(RefKind::Def(DefKind::Blocks), "stone", "fixture"),
            Resolved::Found(stone.clone())
        );
        assert_eq!(
            index.resolve(RefKind::Def(DefKind::Blocks), "fixture:stone", "anything"),
            Resolved::Found(stone.clone())
        );
        let blocks = RefKind::Def(DefKind::Blocks);
        assert_eq!(index.resolve(blocks, "air", "fixture"), Resolved::Other);
        assert_eq!(
            index.resolve(blocks, "stone[ore=iron]", "fixture"),
            Resolved::Found(stone.clone())
        );
        // A block's item is named by the block.
        assert_eq!(
            index.resolve(RefKind::Def(DefKind::Items), "stone", "fixture"),
            Resolved::Found(stone.clone())
        );
        assert_eq!(
            index.resolve(RefKind::Def(DefKind::Blocks), "nothing", "fixture"),
            Resolved::Missing("fixture:nothing".into())
        );
        for other in ["#wood", "$wood", "{wood}_log", "stairs(stone)"] {
            assert_eq!(
                index.resolve(RefKind::Def(DefKind::Blocks), other, "fixture"),
                Resolved::Other
            );
        }
        assert!(
            index
                .choices(RefKind::Def(DefKind::Models), "fixture")
                .contains(&"cube".to_string())
        );
        assert_eq!(index.id_of(&stone).as_deref(), Some("fixture:stone"));
        // Health is the engine's stat, not a file's: not broken.
        assert_eq!(
            index.resolve(RefKind::Def(DefKind::Stats), "health", "fixture"),
            Resolved::Other
        );
        // An item's picker offers blocks, which name their items.
        assert!(
            index
                .choices(RefKind::Def(DefKind::Items), "fixture")
                .contains(&"stone".to_string())
        );
        // A reference in a list whose field is marked: a property's
        // materials.
        let red = FileRef::new("fixture", "materials/petals/red.json5");
        assert!(
            index.uses[&red]
                .iter()
                .any(|u| u.file == FileRef::new("fixture", "blocks/tulip.json5")
                    && path_text(&u.path) == ".properties.petals.materials[0]"),
            "{:#?}",
            index.uses.get(&red)
        );
        // The log block's textures name the log_side texture, which names
        // an image.
        let log_side = FileRef::new("fixture", "textures/log_side.json5");
        let uses = &index.uses[&log_side];
        assert!(
            uses.iter()
                .any(|u| u.file == FileRef::new("fixture", "blocks/log.json5")
                    && path_text(&u.path) == ".textures.side.texture"),
            "{uses:#?}"
        );
        let image = FileRef::new("fixture", "images/log_side.png");
        assert!(index.uses.contains_key(&image), "{:#?}", index.uses.keys());
    }

    /// Every `x-ref` in the mod formats' schemas names a kind of file a
    /// reference can name, so a misspelt one doesn't quietly do nothing.
    #[test]
    fn every_x_ref_names_a_kind() {
        fn check(value: &serde_json::Value, seen: &mut usize) {
            match value {
                serde_json::Value::Object(members) => {
                    for mark in ["x-ref", "x-ref-keys"] {
                        if let Some(target) = members.get(mark) {
                            let target = target.as_str().unwrap_or_default();
                            assert!(RefKind::parse(target).is_some(), "{mark} {target}");
                            *seen += 1;
                        }
                    }
                    members.values().for_each(|member| check(member, seen));
                }
                serde_json::Value::Array(items) => items.iter().for_each(|item| check(item, seen)),
                _ => {}
            }
        }
        let mut seen = 0;
        for kind in DefKind::ALL {
            check(kind.schema().as_value(), &mut seen);
        }
        check(
            defaria_core::content::manifest_schema().as_value(),
            &mut seen,
        );
        assert!(seen > 10, "only {seen}");
    }

    /// References in every form of matcher, in drops and in an item
    /// port's filter are followed; property values in a matcher's `when`
    /// aren't references, though they name a block.
    #[test]
    fn matchers_and_drops_are_followed() {
        let root =
            std::env::temp_dir().join(format!("defaria-editor-matchers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::headless::copy_folder(&assets_dir().join(TEST_MODS_DIR), &root).unwrap();
        let blocks = root.join("fixture/blocks");
        std::fs::write(
            blocks.join("probe.json5"),
            r#"{
                name: "Probe",
                model: "cube",
                support: { not: "stone" },
                drops: [{ item: "stick", when: { soil: "stone" } }],
                parts: [{ model: "cube", next: { up: { not: "wire" } } }],
                machine: {
                    ports: [{ faces: ["up"], network: "item", role: "input", filter: "stick" }],
                    slots: { items: 1 },
                },
            }"#,
        )
        .unwrap();
        std::fs::write(
            blocks.join("probe2.json5"),
            r#"{
                name: "Probe",
                model: "cube",
                support: ["stone", { block: "soil", when: { rock: "stone" } }],
            }"#,
        )
        .unwrap();
        // The recipe a shape makes is a use of the shape and the block.
        std::fs::write(
            root.join("fixture/items/probe3.json5"),
            r#"{ texture: "stick", teaches: ["slab(stone)"] }"#,
        )
        .unwrap();
        let index = RefIndex::build(&Project::scan(&root), &BTreeMap::new());
        let paths = |file: &str, target: &str| -> Vec<String> {
            index
                .uses
                .get(&FileRef::new("fixture", target))
                .into_iter()
                .flatten()
                .filter(|u| u.file == FileRef::new("fixture", file))
                .map(|u| path_text(&u.path))
                .collect()
        };
        let probe = "blocks/probe.json5";
        let probe2 = "blocks/probe2.json5";
        assert_eq!(paths(probe, "blocks/stone.json5"), [".support.not"]);
        assert_eq!(
            paths(probe, "items/stick.json5"),
            [".drops[0].item", ".machine.ports[0].filter"]
        );
        assert_eq!(paths(probe, "blocks/wire.json5"), [".parts[0].next.up.not"]);
        assert_eq!(paths(probe2, "blocks/stone.json5"), [".support[0]"]);
        assert_eq!(paths(probe2, "blocks/soil.json5"), [".support[1].block"]);
        // An item's sounds and what a food leaves, and a quest's goals.
        assert_eq!(
            paths("items/skewer.json5", "sounds/wood.json5"),
            [".sounds.eat"]
        );
        assert_eq!(
            paths("items/skewer.json5", "items/stick.json5"),
            [".food.leaves"]
        );
        let prospect = "quests/prospect.json5";
        assert_eq!(
            paths(prospect, "blocks/stone.json5"),
            [".goals[0].mine.block"]
        );
        assert_eq!(paths(prospect, "clues/plaque.json5"), [".goals[1].clue"]);
        // What shapes a tree.
        assert_eq!(
            paths("features/bent_oak.json5", "structures/bent_oak.json5"),
            [".forms[0].structure"]
        );
        assert_eq!(
            paths("features/crooked_oak.json5", "scripts/crooked_oak.luau"),
            [".forms[0].script"]
        );
        let probe3 = "items/probe3.json5";
        assert_eq!(paths(probe3, "shapes/slab.json5"), [".teaches[0]"]);
        assert_eq!(paths(probe3, "blocks/stone.json5"), [".teaches[0]"]);
        // What comes off a tool that heats up.
        let drill = "items/drill.json5";
        assert_eq!(
            paths(drill, "particles/steam.json5"),
            [".tool.heat.look.overheats"]
        );
        assert_eq!(
            paths(drill, "particles/frost.json5"),
            [".tool.heat.look.vents.particles"]
        );
        // What comes off blocks, their states and their materials.
        assert_eq!(
            paths("blocks/mushroom.json5", "particles/spores.json5"),
            [".particles.break"]
        );
        assert_eq!(
            paths("blocks/combustion_generator.json5", "particles/smoke.json5"),
            [".variants[0].gives_off.particles"]
        );
        assert_eq!(
            paths("materials/white_glass.json5", "particles/shards.json5"),
            [".particles.break", ".particles.hit"]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn renaming_keeps_the_form() {
        assert_eq!(renamed_text("stone", "rock", "defaria"), "rock");
        assert_eq!(
            renamed_text("defaria:stone", "rock", "defaria"),
            "defaria:rock"
        );
    }
}
