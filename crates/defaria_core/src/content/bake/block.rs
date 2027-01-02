//! Blocks: checking one, and baking and adding all its states.

use std::collections::{BTreeSet, HashMap};

use bevy::prelude::*;

use super::{
    Def,
    conduit::ConduitMix,
    fill::{fill, fill_name, in_state, template_props, title_case},
    fluid::fluid_box,
    look::look,
    material::{HAND, check_amount, needed_tool},
    mix::{Attributes, Numbers},
    parts::{Part, parts},
    property::{check_count, combinations, connection_rule, corner_rule, properties},
    state::bake_state,
    texture::Textures,
    when::all_whens,
};
use crate::content::{
    Block, BlockTool, Connections, Content, Material, check_name,
    machine::MachineMix,
    qualify,
    schema::{BlockDef, BlockToolDef, Render},
    ship::{LaunchPad, ShipMix},
};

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
        .map(|machine| {
            let loads = block.loads_chunks.is_some_and(|loads| loads.while_active);
            MachineMix::new(machine, loads, &def.namespace, &properties, content)
        })
        .transpose()?;
    let script = block
        .script
        .as_ref()
        .map(|script| qualify(script, &def.namespace))
        .transpose()
        .map_err(|error| format!("`script`: {error}"))?;
    use crate::streaming::MAX_LOADER_RADIUS;
    let loads_chunks = match block.loads_chunks {
        Some(loads) if !(0..=MAX_LOADER_RADIUS).contains(&loads.radius) => {
            return Err(format!(
                "`loads_chunks.radius` must be 0 to {MAX_LOADER_RADIUS}, not {}",
                loads.radius
            ));
        }
        Some(loads) if loads.while_active && machine.is_none() => {
            return Err("`loads_chunks.while_active` is only for a block with a `machine`".into());
        }
        Some(loads) => Some(crate::content::LoadsChunks {
            reach: crate::streaming::Reach::round(loads.radius),
            while_active: loads.while_active,
        }),
        None => None,
    };
    let ship = (block.ship.as_ref())
        .map(|ship| ShipMix::new(ship, &def.namespace, &properties, content))
        .transpose()
        .map_err(|error| format!("`ship`: {error}"))?;
    let launch_pad = (block.launch_pad.as_ref())
        .map(LaunchPad::bake)
        .transpose()
        .map_err(|error| format!("`launch_pad`: {error}"))?;
    if launch_pad.is_some() && (ship.is_some() || machine.is_some()) {
        return Err("a `launch_pad` can't be a `ship` part or a `machine`".into());
    }
    if block.launch_control && (launch_pad.is_some() || ship.is_some() || machine.is_some()) {
        // It's never part of a ship, and using it can only open one screen.
        return Err(
            "a block with `launch_control` can't be a `launch_pad`, a `ship` part or a `machine`"
                .into(),
        );
    }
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
        if block.gives_off.is_some() || block.variants.iter().any(|v| v.gives_off.is_some()) {
            return Err("a fluid can't have `gives_off`".into());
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
        .chain(block.variants.iter().flat_map(|v| v.textures.keys()))
        .chain(block.glows.iter().flat_map(|glows| glows.keys()))
        .chain(
            (block.variants.iter())
                .flat_map(|v| v.glows.iter())
                .flat_map(|glows| glows.keys()),
        );
    if let Some(slot) = named
        .into_iter()
        .find(|slot| !slots.contains(slot.as_str()))
    {
        return Err(format!("no model this block uses has a slot `{slot}`"));
    }
    if block.grave && block.mineable {
        return Err("a `grave` needs `mineable: false`: mining it would lose what it holds".into());
    }
    for (is, what) in [
        (block.support.is_some(), "have `support`"),
        (block.replaceable, "be `replaceable`"),
    ] {
        if block.grave && is {
            return Err(format!(
                "a `grave` can't {what}: it would lose what it holds"
            ));
        }
    }
    if block.laid_item && block.item {
        return Err(
            "a `laid_item` needs `item: false`: putting an item down is what places it".into(),
        );
    }
    check_amount("fall_damage", block.fall_damage)?;
    if block.drops_unsupported && block.support.is_none() {
        return Err("`drops_unsupported` is for a block with `support`".into());
    }
    let index = content.blocks.len();
    let first_state = content.states.len() as u16;
    let own_sounds = (block.sounds.as_ref())
        .map(|sounds| crate::content::sound::block_sounds(sounds, &def.namespace, content))
        .transpose()?
        .unwrap_or_default();
    let own_particles =
        crate::content::particles::block_particles(&block.particles, &def.namespace, content)?;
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
                let (made_of, any_of) = (block.made_of.as_ref())
                    .map(|made_of| made_of_materials(made_of, values, &def.namespace, content))
                    .transpose()
                    .map_err(|error| format!("`made_of`: {error}"))?
                    .unzip();
                let any_of = any_of.unwrap_or_default();
                // What it's made of, the most of it first.
                let mut made: Vec<&str> = any_of.clone();
                made.extend(attributes.hardness_materials(&properties, value_index));
                state.material = made_of.or_else(|| made.first().map(|&id| id.to_owned()));
                state.tool = tool_needed(block.tool.as_ref(), &made, content)?;
                let materials = (properties.iter().zip(values))
                    .filter(|(property, _)| property.materials)
                    .map(|(_, (_, value))| value.as_str());
                // What the block leaves out, its materials', in the order
                // of its properties, after what it's `made_of`.
                (state.sounds, state.particles) = (any_of.into_iter())
                    .chain(materials)
                    .filter_map(|value| content.materials.get(value))
                    .fold(
                        (own_sounds, own_particles),
                        |(sounds, particles), material| {
                            (sounds.or(material.sounds), particles.or(material.particles))
                        },
                    );
                state.conduit = conduit
                    .as_ref()
                    .map(|conduit| conduit.value(&properties, value_index, values, content))
                    .transpose()?;
                if let Some(spans) = (state.conduit.as_mut()).and_then(|own| own.spans.as_mut())
                    && let Some(own) = block.conduit.as_ref().and_then(|own| own.spans.as_ref())
                {
                    spans.texture = textures
                        .bake_ref(&own.texture, values, &def.namespace, content)
                        .map_err(|error| format!("conduit `spans`: {error}"))?;
                }
                state.machine = machine
                    .as_ref()
                    .map(|machine| {
                        machine.value(&properties, value_index, look.rotate, first_state, content)
                    })
                    .transpose()?
                    .map(Box::new);
                state.ship = (ship.as_ref())
                    .map(|ship| Box::new(ship.value(&properties, value_index, content)));
                Ok(state)
            })
            .map_err(|error| in_state(values, error))?;
        states.push(state);
    }

    if let Some(first) = states.first().and_then(|state| state.machine.as_ref()) {
        let sources: Vec<_> = first
            .ports
            .iter()
            .map(|p| first.local_face(p.face))
            .collect();
        for machine in states.iter_mut().filter_map(|s| s.machine.as_mut()) {
            machine.sources.clone_from(&sources);
        }
    }

    let baked = Block {
        id: def.id.clone(),
        properties,
        first_state,
        state_count: count as u16,
        connections,
        corners,
        // A machine keeps what it holds in its block entity, and a conduit
        // what it carries; a chunk loader's says where it is, and a
        // gravestone's and a laid item's hold what they hold.
        block_entity: block.block_entity.clone().or_else(|| {
            (block.machine.is_some()
                || block.conduit.is_some()
                || block.loads_chunks.is_some()
                || block.grave
                || block.laid_item)
                .then(default)
        }),
        loads_chunks,
        grave: block.grave,
        laid_item: block.laid_item,
        mineable: block.mineable,
        fall_damage: block.fall_damage,
        drops_unsupported: block.drops_unsupported,
        respawn: block.respawn,
        launch_pad,
        launch_control: block.launch_control,
        // Once the stats it names are in.
        contact: None,
        script,
        // Filled in once every block is in, as it names other blocks.
        support: None,
        next: Vec::new(),
        tags: block.tags.clone(),
    };
    if block.surface_detail
        && (baked.has_block_entity()
            || block.fluid.is_some()
            || block.script.is_some()
            || block.item
            || block.drops.as_ref().is_some_and(|drops| !drops.is_empty())
            || block.support.is_none()
            || block.contact.is_some()
            || block.ship.is_some()
            || block.launch_pad.is_some()
            || block.launch_control
            || block.respawn)
    {
        return Err("`surface_detail: true` needs support and no item, drops, fluid, script, block entity, contact, ship function or respawn point".into());
    }
    content.blocks.push(baked);
    content.block_index.insert(def.id.clone(), index);
    for state in states.iter().filter(|s| s.render == Render::Cutout) {
        for face in state.faces.iter().chain(&state.next_faces) {
            content.textures[face.layer as usize].cutout = true;
        }
    }
    content.states.extend(states);
    Ok(())
}

/// A block's `made_of` for a state: the material's id, or the `#tag` of
/// those it might be, and the materials that is, which all need the same
/// kind of tool.
fn made_of_materials<'a>(
    made_of: &str,
    values: &[(String, String)],
    namespace: &str,
    content: &'a Content,
) -> Result<(String, Vec<&'a str>), String> {
    let Some(tag) = made_of.strip_prefix('#') else {
        let id = qualify(&fill(made_of, values)?, namespace)?;
        let (known, _) =
            (content.materials.get_key_value(&id)).ok_or_else(|| format!("no material `{id}`"))?;
        return Ok((id, vec![known]));
    };
    let tagged: Vec<&Material> = (content.materials.values())
        .filter(|material| material.has_tag(tag))
        .collect();
    let kind = |material: &Material| material.tool.as_ref().map(|tool| tool.kind.clone());
    let Some(first) = tagged.first() else {
        return Err(format!("no material is tagged `{tag}`"));
    };
    if let Some(other) = tagged.iter().find(|other| kind(other) != kind(first)) {
        return Err(format!(
            "`{}` and `{}`, both `{made_of}`, need different tools",
            first.id, other.id
        ));
    }
    Ok((
        made_of.to_owned(),
        tagged.iter().map(|material| material.id.as_str()).collect(),
    ))
}

/// The tool a state made of the materials `made`, the most of it first,
/// needs: the kind its main material does, at the highest level any of
/// them needs of that kind (an ore can need a better pickaxe than the rock
/// it's in); either as the block's own `tool` says, if it does.
fn tool_needed(
    own: Option<&BlockToolDef>,
    made: &[&str],
    content: &Content,
) -> Result<Option<BlockTool>, String> {
    let needs = |id: &&str| content.materials.get(*id)?.tool.as_ref();
    let kind = match own.and_then(|own| own.kind.as_deref()) {
        Some(HAND) if own.is_some_and(|own| own.level.is_some()) => {
            return Err("`tool.level` is for a tool, not a hand".into());
        }
        Some(HAND) => return Ok(None),
        Some(kind) => kind,
        None => match made.first().and_then(needs) {
            Some(tool) => &tool.kind,
            None if own.is_some() => {
                return Err(
                    "`tool` has no `kind`, and neither does the material it's made \
                     of"
                    .into(),
                );
            }
            None => return Ok(None),
        },
    };
    let level = own.and_then(|own| own.level).unwrap_or_else(|| {
        (made.iter().filter_map(needs))
            .filter(|tool| tool.kind == kind)
            .fold(0.0, |most, tool| tool.level.max(most))
    });
    needed_tool(kind, level).map(Some)
}

/// The highest level any item has of each kind of tool.
pub(super) fn best_tools(content: &Content) -> HashMap<String, f32> {
    let mut best = HashMap::new();
    for tool in (0..content.item_states.len() as u32)
        .filter_map(|item| content.tool(crate::content::ItemState(item)))
    {
        for kind in tool.kinds {
            let level = best.entry(kind.clone()).or_insert(tool.level);
            *level = level.max(tool.level);
        }
    }
    best
}

/// Checks that some item is the tool `needs` says, going by
/// [`best_tools`].
pub(in crate::content) fn check_some_tool(
    needs: &BlockTool,
    best: &HashMap<String, f32>,
) -> Result<(), String> {
    if (best.get(&needs.kind)).is_some_and(|&level| level >= needs.level) {
        return Ok(());
    }
    Err(format!(
        "no item is a `{}` of level {} or more",
        needs.kind, needs.level
    ))
}

/// Checks that some tool can mine every state of block `id`, going by
/// [`best_tools`]: one that needs a kind or level no item has could never
/// be broken.
pub(super) fn check_minable(
    id: &str,
    content: &Content,
    best: &HashMap<String, f32>,
) -> Result<(), String> {
    let Some(block) = content.block(id).filter(|block| block.mineable) else {
        return Ok(());
    };
    let first = block.first_state as usize;
    for state in &content.states[first..first + block.state_count as usize] {
        let Some(needs) = &state.tool else {
            continue;
        };
        if let Err(error) = check_some_tool(needs, best) {
            return Err(in_state(
                &state.values,
                format!("it can't be mined: {error}"),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
