//! Starting definitions. A schema describes a field's type, but cannot
//! tell us which models, items or pairs of fluids the mods provide.

use defaria_core::content::{Content, DefKind, HAND, load, title_case};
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
    let module = project
        .module(&file.module)
        .and_then(|entry| entry.id.as_deref())
        .ok_or("Fix the mod's manifest before adding files")?;
    let value = definition(&content, module, kind, file.name())?;
    let text = write::to_json5(&value);
    let proposed = check::load_caught(project, &[(file.clone(), text.clone())], &[]);
    if let Some(error) = proposed.errors.iter().find(|e| !content.errors.contains(e)) {
        return Err(format!("Can't create {file}: {error}"));
    }
    Ok(text)
}

fn definition(content: &Content, module: &str, kind: DefKind, name: &str) -> Result<Json, String> {
    use DefKind::*;
    let title = title_case(name);
    let prefix = format!("{module}:");
    let local = |id: &str| id.strip_prefix(&prefix).unwrap_or(id).to_owned();
    let solid = || {
        content
            .blocks
            .iter()
            .skip(1)
            .filter(|b| {
                !content.state(b.default_state()).is_fluid()
                    && !b.has_block_entity()
                    && !content.state(b.default_state()).collision.is_empty()
            })
            .max_by_key(|b| {
                (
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
            .filter(|m| !m.slots.is_empty())
            .max_by_key(|m| {
                (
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
            .find(|t| t.id == t.template)
            .map(|t| local(&t.id))
            .ok_or("Add a texture with no material inputs first")
    };
    let image = || {
        for source in &*content.sources {
            for path in &source.files.images {
                if source.files.image_bytes.get(path).is_some_and(|bytes| {
                    matches!(
                        load::check_png(bytes),
                        Ok((load::IMAGE_SIZE, load::IMAGE_SIZE))
                    )
                }) && let Some(id) = path
                    .strip_prefix("images/")
                    .and_then(|s| s.strip_suffix(".png"))
                {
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
                .find(|i| i.properties.is_empty())
                .ok_or("Add an item first")?;
            let item = local(&item.id);
            json!({"tags":HAND,"inputs":[{"item":item}],"outputs":[{"item":item}],"time":1,"hidden":true})
        }
        Reactions => {
            let fluids: Vec<_> = content
                .blocks
                .iter()
                .filter(|b| content.state(b.default_state()).is_fluid())
                .collect();
            let (a, b) = fluids
                .iter()
                .enumerate()
                .find_map(|(i, a)| {
                    fluids[..i]
                        .iter()
                        .find(|b| {
                            content
                                .reaction(a.default_state(), b.default_state())
                                .is_none()
                        })
                        .map(|b| (a, b))
                })
                .ok_or("A reaction needs two fluids that don't already react")?;
            json!({"fluid":local(&a.id),"with":local(&b.id),"makes":solid()?,"at_least":1,"uses":1})
        }
        Structures => json!({"key":{"X":solid()?},"layers":[["X"]]}),
        Particles => json!({"count":1,"life":1,"size":0.1}),
        Features => json!({"type":"block","block":solid()?}),
        Biomes => json!({"climate":{}}),
        Planets => {
            let player = content.players.keys().next().ok_or("Add a player first")?;
            let ground = json!({"block":solid()?});
            let sea = content
                .blocks
                .iter()
                .find(|b| content.state(b.default_state()).is_fluid())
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
