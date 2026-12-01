//! Sorting the definition files into their kinds, with the patches other
//! mods make to them merged in (`patches/<mod>/<kind>/<name>.json5`; see
//! "Patches" in `docs/modding.md`).

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{Def, Defs};
use crate::content::check_name;

/// The kinds of definition, each in its own folder.
#[derive(Debug, Clone, Copy)]
enum Kind {
    Categories,
    Networks,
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
    Planets,
    Kits,
    Cracks,
    Stats,
    Quests,
}

impl Kind {
    const ALL: [Kind; 18] = [
        Kind::Categories,
        Kind::Networks,
        Kind::Materials,
        Kind::Textures,
        Kind::Models,
        Kind::Blocks,
        Kind::Shapes,
        Kind::Items,
        Kind::Recipes,
        Kind::Reactions,
        Kind::Structures,
        Kind::Particles,
        Kind::Features,
        Kind::Planets,
        Kind::Kits,
        Kind::Cracks,
        Kind::Stats,
        Kind::Quests,
    ];

    fn folder(self) -> &'static str {
        match self {
            Kind::Categories => "categories",
            Kind::Networks => "networks",
            Kind::Materials => "materials",
            Kind::Textures => "textures",
            Kind::Models => "models",
            Kind::Blocks => "blocks",
            Kind::Shapes => "shapes",
            Kind::Items => "items",
            Kind::Recipes => "recipes",
            Kind::Reactions => "reactions",
            Kind::Structures => "structures",
            Kind::Particles => "particles",
            Kind::Features => "features",
            Kind::Planets => "planets",
            Kind::Kits => "kits",
            Kind::Cracks => "cracks",
            Kind::Stats => "stats",
            Kind::Quests => "quests",
        }
    }
}

/// One mod's patch to another mod's definition.
#[derive(Debug, Clone)]
pub(super) struct Patch {
    /// The patching mod's file, for errors.
    pub file: String,
    pub value: Value,
    /// Whether a definition took it.
    pub applied: bool,
}

/// The patches every mod makes, by the definition they change (its kind's
/// folder and its id), each definition's in load order.
#[derive(Debug, Default)]
pub(super) struct Patches(pub BTreeMap<(String, String), Vec<Patch>>);

/// Whether `path` (in a mod's folder) is a patch.
pub(super) fn is_patch(path: &str) -> bool {
    path.starts_with("patches/")
}

/// Reads patch file `path` of mod `namespace`, whose dependencies are
/// `dependencies`, into `patches`: `patches/<mod>/<kind>/<name>.json5`
/// changes `<mod>:<name>` of that kind, a mod it depends on.
pub(super) fn read_patch(
    namespace: &str,
    dependencies: &[String],
    dir: &str,
    path: &str,
    text: &str,
    patches: &mut Patches,
) -> Result<(), String> {
    let mut parts = path.splitn(4, '/');
    let (_, target, folder, rest) = (parts.next(), parts.next(), parts.next(), parts.next());
    let (Some(target), Some(folder), Some(name)) = (
        target,
        folder,
        rest.and_then(|rest| rest.strip_suffix(".json5")),
    ) else {
        return Err("a patch is patches/<mod>/<kind>/<name>.json5".into());
    };
    if !Kind::ALL.iter().any(|kind| kind.folder() == folder) {
        let folders: Vec<&str> = Kind::ALL.iter().map(|kind| kind.folder()).collect();
        return Err(format!(
            "a patch changes a definition in {}, not `{folder}`",
            folders.join(", ")
        ));
    }
    check_name(name)?;
    if target == namespace {
        return Err("a mod changes its own definitions in place, not with a patch".into());
    }
    if !dependencies.iter().any(|dep| dep == target) {
        return Err(format!(
            "it patches mod `{target}`, which this mod doesn't depend on: add it to \
             `dependencies`, so it loads first"
        ));
    }
    crate::content::load::check_nesting(text)?;
    let value: Value = json5::from_str(text).map_err(|error| error.to_string())?;
    if !value.is_object() {
        return Err("a patch is an object of the fields it changes".into());
    }
    patches
        .0
        .entry((folder.into(), format!("{target}:{name}")))
        .or_default()
        .push(Patch {
            file: format!("{dir}/{path}"),
            value,
            applied: false,
        });
    Ok(())
}

/// A definition from its file's text, with `patches` merged in, in order.
/// A definition no patch changes is read straight from its text, as
/// JSON5 has; a patched one goes through JSON, as the patches do.
fn def_with<T: DeserializeOwned>(
    id: String,
    namespace: &str,
    file: String,
    text: &str,
    patches: Option<&mut Vec<Patch>>,
) -> Result<Def<T>, String> {
    let patches = patches.map(|patches| &*patches);
    crate::content::load::check_nesting(text)?;
    let def = match patches {
        None => json5::from_str(text).map_err(|error| error.to_string())?,
        Some(patches) => {
            let mut value: Value = json5::from_str(text).map_err(|error| error.to_string())?;
            let mut by = Vec::new();
            for patch in patches.iter() {
                merge(&mut value, &patch.value);
                by.push(patch.file.as_str());
            }
            serde_json::from_value(value)
                .map_err(|error| format!("as patched by {}: {error}", by.join(", ")))?
        }
    };
    Ok(Def {
        id,
        namespace: namespace.into(),
        file,
        def,
    })
}

/// Merges `patch` into `value`: objects key by key, a `null` removing the
/// field, and anything else (lists too) replacing what's there.
pub(super) fn merge(value: &mut Value, patch: &Value) {
    match (value, patch) {
        (Value::Object(fields), Value::Object(changes)) => {
            for (key, change) in changes {
                if change.is_null() {
                    fields.remove(key);
                } else if let Some(field) = fields.get_mut(key) {
                    merge(field, change);
                } else {
                    let mut field = Value::Null;
                    merge(&mut field, change);
                    fields.insert(key.clone(), field);
                }
            }
        }
        (value, patch) => {
            *value = without_nulls(patch);
        }
    }
}

/// `value` with the `null` fields of its objects left out, as a patch's
/// new object means them.
fn without_nulls(value: &Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .filter(|(_, field)| !field.is_null())
                .map(|(key, field)| (key.clone(), without_nulls(field)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Parses one file into its kind's list, with its id, and the patches to
/// it merged in.
pub(super) fn parse_file(
    namespace: &str,
    dir: &str,
    path: &str,
    text: &str,
    defs: &mut Defs,
    patches: &mut Patches,
) -> Result<(), String> {
    let (folder, rest) = path.split_once('/').unwrap_or(("", path));
    let kind = Kind::ALL.into_iter().find(|kind| kind.folder() == folder);
    let (Some(kind), Some(name)) = (kind, rest.strip_suffix(".json5")) else {
        let folders: Vec<&str> = Kind::ALL.iter().map(|kind| kind.folder()).collect();
        return Err(format!(
            "not a definition: files go in {}, named <name>.json5",
            folders.join(", ")
        ));
    };
    // Not `qualify`: a `:` in a file name mustn't reach another mod's ids.
    check_name(name)?;
    let id = format!("{namespace}:{name}");
    let mut these = patches.0.get_mut(&(folder.to_string(), id.clone()));
    // Found, even if it doesn't read: its patches aren't to nothing.
    if let Some(these) = these.as_deref_mut() {
        these.iter_mut().for_each(|patch| patch.applied = true);
    }
    let file = format!("{dir}/{path}");
    // Each kind read as its own type.
    macro_rules! push {
        ($list:ident) => {
            defs.$list.push(def_with(id, namespace, file, text, these)?)
        };
    }
    match kind {
        Kind::Categories => push!(categories),
        Kind::Networks => push!(networks),
        Kind::Materials => push!(materials),
        Kind::Textures => push!(textures),
        Kind::Models => push!(models),
        Kind::Blocks => push!(blocks),
        Kind::Shapes => push!(shapes),
        Kind::Items => push!(items),
        Kind::Recipes => push!(recipes),
        Kind::Reactions => push!(reactions),
        Kind::Structures => push!(structures),
        Kind::Particles => push!(particles),
        Kind::Features => push!(features),
        Kind::Planets => push!(planets),
        Kind::Kits => push!(kits),
        Kind::Cracks => push!(cracks),
        Kind::Stats => push!(stats),
        Kind::Quests => push!(quests),
    }
    Ok(())
}

#[cfg(test)]
mod tests;
