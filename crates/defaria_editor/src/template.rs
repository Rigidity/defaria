//! Starting definitions. A schema describes a field's type, but cannot
//! tell us which models, items or pairs of fluids the mods provide.

use defaria_core::content::{Content, DefKind, HAND, check_name, load, shaped_parts, title_case};
use serde_json::json;

use crate::{
    check,
    project::{FileRef, Project},
    value::Json,
    write,
};

/// Check the proposed file alongside what's actually on disk before
/// creating it. Unrelated errors shouldn't prevent fixing a missing file.
pub fn starter(project: &Project, file: &FileRef, kind: DefKind) -> Result<String, String> {
    let content = check::load_caught(project, &[], &[]);
    let dir = format!("{}/{}", project.label, file.module);
    let source = content
        .sources
        .iter()
        .find(|source| source.files.dir == dir)
        .ok_or_else(|| {
            format!("Fix this mod's manifest or missing dependencies before adding {file}")
        })?;
    // A third mod can patch a block to give it an item. Don't make a
    // recipe depend on that patch just because the item has a local id.
    // Sources are in dependency order, so one backwards pass suffices.
    let mut needed = std::collections::BTreeSet::from([source.manifest.id.as_str()]);
    for other in content.sources.iter().rev() {
        if needed.contains(other.manifest.id.as_str()) {
            needed.extend(other.manifest.dependencies.iter().map(String::as_str));
        }
    }
    let isolated;
    let candidates = if needed.len() == content.sources.len() {
        &content
    } else {
        let mods = content
            .sources
            .iter()
            .filter(|m| needed.contains(m.manifest.id.as_str()))
            .map(|m| m.files.clone())
            .collect();
        isolated = std::panic::catch_unwind(|| Content::from_mods(mods))
            .map_err(|_| "Could not load this mod with its dependencies")?;
        &isolated
    };
    let value = definition(candidates, &content, &source.manifest, kind, file.name())?;
    let text = write::to_json5(&value);
    let proposed = check::load_caught(project, &[(file.clone(), text.clone())], &[]);
    if let Some(error) = proposed.errors.iter().find(|e| !content.errors.contains(e)) {
        return Err(format!("Can't create {file}: {error}"));
    }
    if !proposed
        .sources
        .iter()
        .any(|source| source.files.dir == dir && source.files.files.contains_key(&file.path))
    {
        return Err(format!(
            "The loader skipped {file}. Check the mod's manifest."
        ));
    }
    Ok(text)
}

// A shape can pick up blocks from unrelated mods by tag. Both halves
// of its id must be available when only the dependencies are installed.
fn available(id: &str, module: &str, dependencies: &[String]) -> bool {
    let allowed = |name: &str| {
        name.split_once(':')
            .is_some_and(|(owner, _)| owner == module || dependencies.iter().any(|d| d == owner))
    };
    match shaped_parts(id) {
        Some((shape, block)) => allowed(shape) && allowed(block),
        None => allowed(id),
    }
}

fn definition(
    content: &Content,
    installed: &Content,
    manifest: &defaria_core::content::schema::Manifest,
    kind: DefKind,
    name: &str,
) -> Result<Json, String> {
    use DefKind::*;
    let title = title_case(name);
    let module = manifest.id.as_str();
    let allowed = |id: &str| available(id, module, &manifest.dependencies);
    let prefix = format!("{module}:");
    let local = |id: &str| id.strip_prefix(&prefix).unwrap_or(id).to_owned();
    // A patch can also take an item away, or another mod can already
    // use a pair of fluids. Check both sets by id, not by state number.
    let fluid = |id: &str| {
        let state = installed.default_state(id)?;
        installed.state(state).is_fluid().then_some(state)
    };
    let solid = || {
        content
            .blocks
            .iter()
            .skip(1)
            .filter(|b| {
                allowed(&b.id)
                    && !content.state(b.default_state()).is_fluid()
                    && !b.has_block_entity()
                    && !content.state(b.default_state()).collision.is_empty()
                    && installed.block(&b.id).is_some_and(|other| {
                        let state = installed.state(other.default_state());
                        !state.is_fluid()
                            && !other.has_block_entity()
                            && !state.collision.is_empty()
                    })
            })
            .max_by_key(|b| {
                (
                    b.id.starts_with(&prefix),
                    content.state(b.default_state()).is_opaque(),
                    b.properties.is_empty(),
                )
            })
            .map(|b| local(&b.id))
            .ok_or("Add a plain, solid block first")
    };
    let model = || {
        content
            .models
            .values()
            .filter(|m| {
                allowed(&m.id)
                    && !m.slots.is_empty()
                    && installed.models.get(&m.id).is_some_and(|other| {
                        // A block fills the required slots. A patch can
                        // change fallbacks without changing those bindings.
                        kind == Shapes
                            || (m.slots.iter().all(|(key, fallback)| {
                                fallback.is_some() || other.slots.contains_key(key)
                            }) && other.slots.iter().all(|(key, fallback)| {
                                fallback.is_some() || m.slots.get(key) == Some(&None)
                            }))
                    })
            })
            .max_by_key(|m| {
                (
                    m.id.starts_with(&prefix),
                    m.occludes.len(),
                    std::cmp::Reverse(m.slots.values().filter(|v| v.is_none()).count()),
                )
            })
            .ok_or("Add a model with texture slots first")
    };
    let texture = || {
        content
            .textures
            .iter()
            .filter(|t| allowed(&t.id) && t.id == t.template && installed.texture(&t.id).is_some())
            .min_by_key(|t| !t.id.starts_with(&prefix))
            .map(|t| local(&t.id))
            .ok_or("Add a texture with no material inputs first")
    };
    let image = || {
        for owner in std::iter::once(&manifest.id).chain(&manifest.dependencies) {
            let Some(source) = content.sources.iter().find(|s| s.manifest.id == *owner) else {
                continue;
            };
            for path in &source.files.images {
                if source.files.image_bytes.get(path).is_some_and(|bytes| {
                    matches!(
                        load::check_png(bytes),
                        Ok((load::IMAGE_SIZE, load::IMAGE_SIZE))
                    )
                }) && let Some(id) = path
                    .strip_prefix("images/")
                    .and_then(|s| s.strip_suffix(".png"))
                    && check_name(id).is_ok()
                {
                    let id = defaria_core::content::file_name(id);
                    return Ok(local(&format!("{}:{id}", source.manifest.id)));
                }
            }
        }
        Err("Add a single-frame image first")
    };
    let palette = ["#303030", "#eeeeee"];
    let starter = match kind {
        Categories => json!({"name":title}),
        Networks => json!({"name":title,"solver":"energy"}),
        Sounds => json!({"files":[]}),
        Materials => json!({"name":title,"palette":palette,"hardness":1,"weight":1}),
        Textures => json!({"layers":[{"image":image()?,"palette":palette}]}),
        Models => json!({"boxes":[{"from":[0,0,0],"to":[1,1,1]}]}),
        Blocks => {
            let model = model()?;
            let texture = texture()?;
            let slots: serde_json::Map<_, _> = model
                .slots
                .iter()
                .filter(|(_, fallback)| fallback.is_none())
                .map(|(key, _)| (key.clone(), json!(texture)))
                .collect();
            json!({"name":title,"model":local(&model.id),"textures":slots})
        }
        Shapes => {
            json!({"name":format!("{{block}} {title}"),"blocks":[],"model":local(&model()?.id)})
        }
        Items => json!({"name":title}),
        Recipes => {
            let item = content
                .items
                .iter()
                .filter(|i| {
                    allowed(&i.id)
                        && i.properties.is_empty()
                        && installed
                            .item(&i.id)
                            .is_some_and(|other| other.properties.is_empty())
                })
                .min_by_key(|i| !i.id.starts_with(&prefix))
                .ok_or("Add an item first")?;
            let item = local(&item.id);
            json!({"tags":HAND,"inputs":[{"item":item}],"outputs":[{"item":item}],"time":1,"hidden":true})
        }
        Reactions => {
            let mut fluids: Vec<_> = content
                .blocks
                .iter()
                .filter(|b| allowed(&b.id) && content.state(b.default_state()).is_fluid())
                .filter_map(|b| Some((b, fluid(&b.id)?)))
                .collect();
            fluids.sort_by_key(|(b, _)| !b.id.starts_with(&prefix));
            let (a, b) = fluids
                .iter()
                .enumerate()
                .find_map(|(i, (a, installed_a))| {
                    fluids[..i]
                        .iter()
                        .find(|(b, installed_b)| {
                            installed.reaction(*installed_a, *installed_b).is_none()
                                && content
                                    .reaction(a.default_state(), b.default_state())
                                    .is_none()
                        })
                        .map(|(b, _)| (a, b))
                })
                .ok_or("A reaction needs two fluids that don't already react")?;
            json!({"fluid":local(&a.id),"with":local(&b.id),"makes":solid()?,"at_least":1,"uses":1})
        }
        Structures => json!({"key":{"X":solid()?},"layers":[["X"]]}),
        Particles => json!({"count":1,"life":1,"size":0.1}),
        Features => json!({"type":"block","block":solid()?}),
        Biomes => json!({"climate":{}}),
        Planets => {
            let player = content
                .players
                .keys()
                .filter(|id| allowed(id))
                .min_by_key(|id| !id.starts_with(&prefix))
                .ok_or("Add a player first")?;
            let ground = json!({"block":solid()?});
            let sea = content
                .blocks
                .iter()
                .filter(|b| {
                    allowed(&b.id)
                        && content.state(b.default_state()).is_fluid()
                        && fluid(&b.id).is_some()
                })
                .min_by_key(|b| !b.id.starts_with(&prefix))
                .ok_or("Add a fluid block first")?;
            json!({
                "player":local(player),
                "sky":{"colors":[{"time":0,"color":"#87bff2","light":"#ffffff"}]},
                "ground":{"top":ground,"soil":ground,"rock":ground,"shore":ground,"depth":1},
                "sea":{"fluid":{"block":local(&sea.id)},"level":0,"area":16777216},
                "shape":{"type":"masses","height":32,"noise":{"scale":64,"squash":1,"octaves":4},
                    "density":[[0,1.5,0],[64,-1.5,0]]}
            })
        }
        Themes => json!({
            "panel":"#20242c","raised":"#29303a","sunk":"#171a20","picked":"#385370",
            "line":"#99aabb","faint_line":"#555f72","text":"#ffffff","faint_text":"#bdc8d6",
            "accent":"#84ccff","good":"#86d896","partly":"#ffdd88","bad":"#ff7777",
            "energy":"#ffdd88","fire":"#ff9933","health":"#ff7777","grave":"#aaaaaa",
            "waypoints":["#84ccff"]
        }),
        Systems => json!({"star":"#ffffff","orbits":[{"at":0}]}),
        Kits => json!({"hotbar":[]}),
        Players => {
            json!({"health":{"max":100},"max_weight":500,"reach":6,"jump":{"height":1.5,"rise":0.3},"hand":{"damage":1,"interval":0.5}})
        }
        Cracks => json!({"images":[image()?]}),
        Stats => json!({"name":title,"max":100,"color":"#eeeeee"}),
        Quests => json!({"title":title,"goals":[{"reach":{"below":0}}]}),
        Clues => json!({"title":title}),
    };
    Ok(Json::from_serde(&starter))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_local_shape_matching_an_unrelated_mod_by_tag_is_not_a_starter() {
        let id = "demo:cut(other:rock)";
        assert!(!available(id, "demo", &[]));
        assert!(!available(id, "other", &[]));
        assert!(available(id, "demo", &["other".into()]));
        assert!(available("demo:cut(demo:rock)", "demo", &[]));
    }
}
