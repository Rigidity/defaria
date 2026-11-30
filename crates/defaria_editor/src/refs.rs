//! References between mod files: every string a field marked `x-ref`
//! holds (see `schema.rs` in core), resolved to the file that defines it,
//! so the editor can offer what fits a field, go to what it names, list
//! what uses a file, rename one everywhere, and mark what's missing.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use defaria_core::content::{DefKind, qualify, shaped_parts};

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
            return Some((RefKind::Image, name));
        }
        let name = path.strip_prefix("scripts/")?.strip_suffix(".luau")?;
        Some((RefKind::Script, name))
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
        let mut schemas = HashMap::new();
        for file in project.files() {
            let kind = file.kind();
            if !kind.is_form() {
                continue;
            }
            let value = match docs.get(&file) {
                Some(doc) => doc.value.clone().ok(),
                None => std::fs::read_to_string(project.path_of(&file))
                    .ok()
                    .and_then(|text| Json::parse(&text).ok()),
            };
            let Some(value) = value else { continue };
            let Some(schema) = schemas
                .entry(kind)
                .or_insert_with(|| Editor::schema_of(&file))
                .as_ref()
            else {
                continue;
            };
            let mut found = Vec::new();
            references(
                Node::root(schema.as_value()),
                &value,
                &mut |kind, path, text| {
                    found.push(Use {
                        file: file.clone(),
                        path: path.to_vec(),
                        text: text.to_string(),
                        kind,
                    });
                },
            );
            for reference in found {
                match index.resolve(reference.kind, &reference.text, &file.module) {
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

    /// What `text`, a reference to a `kind` in mod folder `module`, names.
    pub fn resolve(&self, kind: RefKind, text: &str, module: &str) -> Resolved {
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

/// Calls `found` with each reference in `value` (written to `schema`): its
/// kind, where it is and what it says.
pub fn references(schema: Node, value: &Json, found: &mut impl FnMut(RefKind, &[Step], &str)) {
    walk(schema, value, None, &mut Vec::new(), found);
}

fn walk(
    schema: Node,
    value: &Json,
    inherited: Option<RefKind>,
    path: &mut Vec<Step>,
    found: &mut impl FnMut(RefKind, &[Step], &str),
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
            for (key, member) in members {
                path.push(Step::Key(key.clone()));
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
                found(kind, path, text);
            }
        }
        _ => {}
    }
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
        let index = RefIndex::build(&Project::scan(&mods_dir()), &BTreeMap::new());
        let stone = FileRef::new("defaria", "blocks/stone.json5");
        assert_eq!(
            index.resolve(RefKind::Def(DefKind::Blocks), "stone", "defaria"),
            Resolved::Found(stone.clone())
        );
        assert_eq!(
            index.resolve(RefKind::Def(DefKind::Blocks), "defaria:stone", "anything"),
            Resolved::Found(stone.clone())
        );
        // A block's item is named by the block.
        assert_eq!(
            index.resolve(RefKind::Def(DefKind::Items), "stone", "defaria"),
            Resolved::Found(stone.clone())
        );
        assert_eq!(
            index.resolve(RefKind::Def(DefKind::Blocks), "nothing", "defaria"),
            Resolved::Missing("defaria:nothing".into())
        );
        for other in ["#wood", "$wood", "{wood}_log", "stairs(stone)"] {
            assert_eq!(
                index.resolve(RefKind::Def(DefKind::Blocks), other, "defaria"),
                Resolved::Other
            );
        }
        assert!(
            index
                .choices(RefKind::Def(DefKind::Models), "defaria")
                .contains(&"cube".to_string())
        );
        assert_eq!(index.id_of(&stone).as_deref(), Some("defaria:stone"));
        // The log block's textures name the log_side texture, which names
        // an image.
        let log_side = FileRef::new("defaria", "textures/log_side.json5");
        let uses = &index.uses[&log_side];
        assert!(
            uses.iter()
                .any(|u| u.file == FileRef::new("defaria", "blocks/log.json5")
                    && path_text(&u.path) == ".textures.side.texture"),
            "{uses:#?}"
        );
        let image = FileRef::new("defaria", "images/log_side.png");
        assert!(index.uses.contains_key(&image), "{:#?}", index.uses.keys());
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
