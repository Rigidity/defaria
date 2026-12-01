//! Blocks: checking one, and baking and adding all its states.

use std::collections::BTreeSet;

use bevy::prelude::*;

use super::{
    Def,
    conduit::ConduitMix,
    fill::{fill_name, in_state, template_props, title_case},
    fluid::fluid_box,
    look::look,
    mix::{Attributes, Numbers},
    parts::{Part, parts},
    property::{check_count, combinations, connection_rule, corner_rule, properties},
    state::bake_state,
    texture::Textures,
    when::all_whens,
};
use crate::content::{
    Block, Connections, Content, check_name,
    machine::MachineMix,
    qualify,
    schema::{BlockDef, Render},
};
use crate::content::{BlockTool, schema::BlockToolDef};

/// Checks a block, bakes every one of its states, and adds them all, or
/// nothing if any state fails.
pub(super) fn add_block(
    def: &Def<BlockDef>,
    content: &mut Content,
    textures: &Textures,
) -> Result<(), String> {
    let block = &def.def;
    for tag in &block.tags {
        check_name(tag).map_err(|error| format!("tag {error}"))?;
    }
    let properties = properties(&block.properties, &def.namespace, content, true)?;
    let connections = connection_rule(&block.properties, &def.namespace, block.conduit.is_some())?
        .and_then(|rule| Connections::new(rule, &properties));
    let corners = corner_rule(&block.properties, &def.namespace, &properties)?;
    let conduit = block
        .conduit
        .as_ref()
        .map(|conduit| ConduitMix::new(conduit, &def.namespace, &properties, content))
        .transpose()?;
    let machine = block
        .machine
        .as_ref()
        .map(|machine| MachineMix::new(machine, &def.namespace, &properties, content))
        .transpose()?;
    let script = block
        .script
        .as_ref()
        .map(|script| qualify(script, &def.namespace))
        .transpose()
        .map_err(|error| format!("`script`: {error}"))?;
    let tool = block.tool.as_ref().map(block_tool).transpose()?;
    use crate::streaming::MAX_LOADER_RADIUS;
    let loads_chunks = match block.loads_chunks {
        Some(loads) if !(0..=MAX_LOADER_RADIUS).contains(&loads.radius) => {
            return Err(format!(
                "`loads_chunks.radius` must be 0 to {MAX_LOADER_RADIUS}, not {}",
                loads.radius
            ));
        }
        Some(loads) => Some(crate::streaming::Reach::round(loads.radius)),
        None => None,
    };
    let count = check_count(&properties)?;
    if content.states.len() + count > u16::MAX as usize + 1 {
        return Err("out of block states: there are too many blocks".into());
    }
    let whens = all_whens(
        "variant",
        block.variants.iter().map(|variant| &variant.when),
        &properties,
        &def.namespace,
        content,
    )?;
    let part_whens = all_whens(
        "part",
        block.parts.iter().map(|part| &part.when),
        &properties,
        &def.namespace,
        content,
    )?;
    let attributes = Attributes::new(
        block.hardness.as_ref(),
        block.weight.as_ref(),
        &block.stats,
        &properties,
        None,
        content,
    )?;

    // A fluid is drawn as a box of its height, by the engine.
    if block.fluid.is_some() {
        let named = block.model.is_some() || block.variants.iter().any(|v| v.model.is_some());
        if named {
            return Err("a fluid has no `model`: it's drawn as a box as high as it's full".into());
        }
        if block.rotate.is_some() || block.variants.iter().any(|v| v.rotate.is_some()) {
            return Err("a fluid can't be rotated".into());
        }
        if !block.parts.is_empty() {
            return Err("a fluid has no `parts`: it's drawn as a box as high as it's full".into());
        }
    }

    // Each state's property values, look and parts, last property fastest.
    let mut looks = Vec::with_capacity(count);
    for (index, values) in combinations(&properties) {
        let look = look(block, &whens, &index);
        let parts = if block.fluid.is_some() {
            vec![Part {
                model: fluid_box().clone(),
                rotate: None,
                textures: None,
                next: None,
                reaches: None,
            }]
        } else {
            parts(
                block,
                &look,
                &part_whens,
                &index,
                &values,
                &def.namespace,
                content,
            )
            .map_err(|error| in_state(&values, error))?
        };
        looks.push((index, values, look, parts));
    }
    // A slot is skipped where the state's models don't have it, so a
    // variant can switch to a model with other slots; a slot no model has
    // is a mistake.
    let slots: BTreeSet<&str> = looks
        .iter()
        .flat_map(|(_, _, _, parts)| parts.iter())
        .flat_map(|part| part.model.slots.keys().map(String::as_str))
        .collect();
    let named = block
        .textures
        .keys()
        .chain(block.variants.iter().flat_map(|v| v.textures.keys()));
    if let Some(slot) = named
        .into_iter()
        .find(|slot| !slots.contains(slot.as_str()))
    {
        return Err(format!("no model this block uses has a slot `{slot}`"));
    }
    let index = content.blocks.len();
    let first_state = content.states.len() as u16;
    let own_sounds = (block.sounds.as_ref())
        .map(|sounds| crate::content::sound::block_sounds(sounds, &def.namespace, content))
        .transpose()?
        .unwrap_or_default();
    let mut states = Vec::with_capacity(count);
    for (value_index, values, look, parts) in &looks {
        let template = look.name.or(block.name.as_deref());
        let named = template.map(template_props).unwrap_or_default();
        let name = match template {
            Some(name) => fill_name(name, &properties, value_index, content),
            None => Ok(title_case(&def.id)),
        };
        let state = name
            .and_then(|name| {
                // Left out, they're 0.
                let numbers =
                    attributes.values(&Numbers::default(), &properties, value_index, content);
                bake_state(
                    look,
                    parts,
                    values,
                    name,
                    numbers,
                    &def.namespace,
                    index,
                    block,
                    content,
                    textures,
                )
            })
            .and_then(|mut state| {
                state.named = named;
                // What the block leaves out, its materials', in the order
                // of its properties.
                state.sounds = values
                    .iter()
                    .filter_map(|(_, value)| content.materials.get(value))
                    .fold(own_sounds, |sounds, material| sounds.or(material.sounds));
                state.conduit = conduit
                    .as_ref()
                    .map(|conduit| conduit.value(&properties, value_index, values, content))
                    .transpose()?;
                state.machine = machine
                    .as_ref()
                    .map(|machine| {
                        machine.value(&properties, value_index, look.rotate, first_state, content)
                    })
                    .transpose()?
                    .map(Box::new);
                Ok(state)
            })
            .map_err(|error| in_state(values, error))?;
        states.push(state);
    }

    content.blocks.push(Block {
        id: def.id.clone(),
        properties,
        first_state,
        state_count: count as u16,
        connections,
        corners,
        // A machine keeps what it holds in its block entity, and a conduit
        // what it carries; a chunk loader's says where it is, and a
        // gravestone's holds what it holds.
        block_entity: block.block_entity.clone().or_else(|| {
            (block.machine.is_some()
                || block.conduit.is_some()
                || block.loads_chunks.is_some()
                || block.grave)
                .then(default)
        }),
        loads_chunks,
        grave: block.grave,
        respawn: block.respawn,
        // Once the stats it names are in.
        contact: None,
        script,
        // Filled in once every block is in, as it names other blocks.
        support: None,
        next: Vec::new(),
        tags: block.tags.clone(),
        tool,
    });
    content.block_index.insert(def.id.clone(), index);
    for state in states.iter().filter(|s| s.render == Render::Cutout) {
        for face in state.faces.iter().chain(&state.next_faces) {
            content.textures[face.layer as usize].cutout = true;
        }
    }
    content.states.extend(states);
    Ok(())
}

/// A block's `tool`, checked.
fn block_tool(def: &BlockToolDef) -> Result<BlockTool, String> {
    check_name(&def.kind).map_err(|error| format!("`tool.kind` {error}"))?;
    if let Some(level) = def.level
        && !(level.is_finite() && level >= 0.0)
    {
        return Err(format!("`tool.level` must be 0 or more, not {level}"));
    }
    Ok(BlockTool {
        kind: def.kind.clone(),
        level: def.level,
    })
}

#[cfg(test)]
mod tests;
