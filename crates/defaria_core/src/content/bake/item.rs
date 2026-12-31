//! Items: each block's, and those from their own files.

use std::collections::BTreeMap;

use bevy::platform::collections::HashMap;

use super::{
    Def, Defs,
    categories::category,
    fill::{fill_description, fill_name, in_state, template_props, title_case},
    material::{check_amount, check_tool_kind, hex_color},
    mix::{Attributes, Numbers},
    property::{check_count, combinations, properties},
    state::check_light,
    texture::Textures,
    when::{When, all_whens},
};
use crate::content::{
    Block, BlockState, Content, FULL_FLUID, Food, Item, ItemBar, ItemStateInfo, Property, State,
    TOOL_COOLING, TOOL_DAMAGE, TOOL_DURABILITY, TOOL_HEATING, TOOL_INTERVAL, TOOL_LEVEL, Tool,
    ToolHeating, check_name,
    heat::bake_look,
    qualify,
    schema::{
        Attribute, BlockDef, FluidContainerDef, ItemAction, ItemBarDef, ItemDef, ItemToolDef,
        TextureRef, ToolHeatDef,
    },
    sound::{ItemSounds, item_sounds},
    stat::bake_food,
};

/// The least and most seconds between a tool's hits: quicker than a few
/// frames, some would be lost.
const MIN_INTERVAL: f32 = 0.05;
const MAX_INTERVAL: f32 = 5.0;

/// Gives each block an item, unless it opts out, then adds the item files.
/// An item file with a block's id changes that block's item.
pub(super) fn add_items(
    defs: &Defs,
    content: &mut Content,
    textures: &Textures,
    report: &mut impl FnMut(&str, Result<(), String>),
) {
    let overrides: HashMap<&str, &Def<ItemDef>> = defs
        .items
        .iter()
        .map(|def| (def.id.as_str(), def))
        .collect();
    for def in &defs.blocks {
        if !def.def.item || content.block(&def.id).is_none() {
            continue;
        }
        let file = overrides.get(def.id.as_str()).copied();
        let result = block_item(def, file, content, textures);
        // A mistake in the item file is that file's.
        report(file.map_or(&def.file, |file| &file.file), result);
    }
    for def in &defs.items {
        let is_block_item = defs
            .blocks
            .iter()
            .any(|block| block.id == def.id && block.def.item);
        if !is_block_item {
            report(&def.file, standalone_item(def, content, textures));
        } else if content.block(&def.id).is_none() {
            report(
                &def.file,
                Err(format!(
                    "block `{}` didn't load, so it has no item to change",
                    def.id
                )),
            );
        }
    }
}

/// Adds the item that places block `id`: one state per combination of the
/// block's item properties, each placing the block with those values and
/// the rest at their defaults. `file` is an item file changing it.
fn block_item(
    block_def: &Def<BlockDef>,
    file: Option<&Def<ItemDef>>,
    content: &mut Content,
    textures: &Textures,
) -> Result<(), String> {
    let id = block_def.id.as_str();
    if file.is_some_and(|file| file.def.tool.is_some()) {
        return Err("a block's item can't be a `tool`; give the tool an item of its own".into());
    }
    let block = content.block(id).unwrap().clone();
    let category = match file.and_then(|file| file.def.category.as_ref()) {
        Some(reference) => category(Some(reference), &file.unwrap().namespace, content)?,
        None => category(
            block_def.def.category.as_ref(),
            &block_def.namespace,
            content,
        )?,
    };
    if let Some(file) = file {
        if !file.def.parts.is_empty() {
            return Err("a block's item can't have `parts`; they're a tool's".into());
        }
        if !file.def.properties.is_empty() {
            return Err("a block's item has the block's properties; it can't add its own".into());
        }
        if file.def.block.is_some() {
            return Err("a block's item places that block; leave out `block`".into());
        }
    }
    let properties: Vec<Property> = block
        .properties
        .iter()
        .filter(|p| p.item)
        .cloned()
        .collect();
    let count = check_count(&properties)?;
    let no_stats = BTreeMap::new();
    let attributes = Attributes::new(
        file.and_then(|f| f.def.hardness.as_ref()),
        file.and_then(|f| f.def.weight.as_ref()),
        file.map_or(&no_stats, |f| &f.def.stats),
        &properties,
        Some(&block.properties),
        content,
    )?;
    let whens = match file {
        Some(file) => item_whens(file, &properties, content)?,
        None => Vec::new(),
    };
    let item = content.items.len();
    // An item file's, or else its block's.
    let description = file
        .and_then(|file| file.def.description.as_ref())
        .or(block_def.def.description.as_ref());
    let mut states = Vec::with_capacity(count);
    for (index, values) in combinations(&properties) {
        let info = (|| {
            let state = placed_state(&block, &values)?;
            let placed = content.state(state);
            let numbers = attributes.values(&placed_numbers(placed), &properties, &index, content);
            let mut info = ItemStateInfo {
                item,
                values: values.clone(),
                name: placed.name.clone(),
                named: placed.named.clone(),
                description: description
                    .map(|text| fill_description(text, &properties, &index, content))
                    .transpose()?,
                texture: None,
                block: Some(state),
                hardness: numbers.hardness,
                weight: numbers.weight,
                stats: numbers.stats,
            };
            if let Some(file) = file {
                let (name, texture) = item_look(&file.def, &whens, &index);
                if let Some(name) = name {
                    info.name = fill_name(name, &properties, &index, content)?;
                    info.named = template_props(name);
                }
                if let Some(texture) = texture {
                    info.texture =
                        Some(textures.bake_ref(texture, &values, &file.namespace, content)?);
                }
            }
            Ok::<_, String>(info)
        })()
        .map_err(|error| in_state(&values, error))?;
        states.push(info);
    }
    let unique = file.and_then(|file| file.def.unique).unwrap_or(false);
    let data = item_data(unique, file.and_then(|file| file.def.data.clone()))?;
    let bar = (file.and_then(|file| file.def.bar.as_ref()))
        .map(|bar| item_bar(bar, &data))
        .transpose()?;
    let script = file
        .and_then(|file| Some((file.def.script.as_ref()?, &file.namespace)))
        .map(|(script, namespace)| qualify(script, namespace))
        .transpose()
        .map_err(|error| format!("`script`: {error}"))?;
    let action = file.and_then(|file| file.def.action);
    let fluid_capacity = fluid_capacity(file.and_then(|file| file.def.fluid_container))?;
    let food = file
        .and_then(|file| Some((file.def.food.as_ref()?, &file.namespace)))
        .map(|(food, namespace)| bake_food(food, namespace, content))
        .transpose()?;
    let sounds = file
        .map(|file| {
            let sounds = &file.def.sounds;
            item_sounds(sounds, food.as_ref(), None, false, &file.namespace, content)
        })
        .transpose()?
        .unwrap_or_default();
    let file_tags = file.map_or(&[][..], |file| &file.def.tags[..]);
    let tags = item_tags(block_def.def.tags.iter().chain(file_tags))?;
    push_item(
        id,
        properties,
        unique,
        data,
        bar,
        action,
        category,
        script,
        file.is_some_and(|file| file.def.uses_shift),
        file.is_some_and(|file| file.def.place_on_fluid),
        fluid_capacity,
        water_to(file.and_then(|file| file.def.fluid_container))?,
        file.and_then(|file| file.def.light)
            .map(check_light)
            .transpose()?,
        file.and_then(|file| file.def.extended_light)
            .unwrap_or_default(),
        file.is_some_and(|file| file.def.flip_in_hand),
        file.and_then(|file| file.def.upright_in_hand)
            .unwrap_or(true),
        food,
        None,
        sounds,
        tags,
        states,
        content,
    );
    Ok(())
}

/// Adds an item from its own file.
fn standalone_item(
    def: &Def<ItemDef>,
    content: &mut Content,
    textures: &Textures,
) -> Result<(), String> {
    let item_def = &def.def;
    let category = category(item_def.category.as_ref(), &def.namespace, content)?;
    let properties = properties(&item_def.properties, &def.namespace, content, false)?;
    let count = check_count(&properties)?;
    let block = match &item_def.block {
        Some(block) => {
            let id = qualify(block, &def.namespace)?;
            let block = content
                .block(&id)
                .ok_or_else(|| format!("no block `{id}`"))?;
            // Even a separately defined placement item would become the
            // mark's default drop when its support is mined.
            if content.state(block.default_state()).surface_detail {
                return Err(format!("an item can't place a surface detail (`{id}`)"));
            }
            Some(block.clone())
        }
        None => None,
    };
    let whens = item_whens(def, &properties, content)?;
    let stats = tool_stats(item_def)?;
    let attributes = Attributes::new(
        item_def.hardness.as_ref(),
        item_def.weight.as_ref(),
        &stats,
        &properties,
        None,
        content,
    )
    // Tool attributes are worked out as stats, but written in `tool`.
    .map_err(|error| {
        error
            .replace(&format!("stats.{TOOL_DAMAGE}"), "tool.damage")
            .replace(&format!("stats.{TOOL_INTERVAL}"), "tool.interval")
            .replace(&format!("stats.{TOOL_LEVEL}"), "tool.level")
            .replace(&format!("stats.{TOOL_DURABILITY}"), "tool.durability")
            .replace(&format!("stats.{TOOL_HEATING}"), "tool.heat.heating")
            .replace(&format!("stats.{TOOL_COOLING}"), "tool.heat.cooling")
    })?;
    let item = content.items.len();
    let mut states = Vec::with_capacity(count);
    for (index, values) in combinations(&properties) {
        let info = (|| {
            let (name, texture) = item_look(item_def, &whens, &index);
            let template = name;
            let name = match name {
                Some(name) => fill_name(name, &properties, &index, content)?,
                None => title_case(&def.id),
            };
            let texture = match texture {
                Some(texture) => {
                    Some(textures.bake_ref(texture, &values, &def.namespace, content)?)
                }
                None => None,
            };
            let block = match &block {
                Some(block) => Some(placed_state(block, &values)?),
                None => None,
            };
            // Left out, it's as hard and heavy as the block it places, with
            // its stats.
            let fallback = block.map_or_else(Numbers::default, |state| {
                placed_numbers(content.state(state))
            });
            let mut numbers = attributes.values(&fallback, &properties, &index, content);
            if let Some(&capacity) = numbers.stats.get(crate::portable::CAPACITY) {
                let life = numbers.stats.get(TOOL_DURABILITY).copied().unwrap_or_default();
                if item_def.unique != Some(true) || !(1.0..=u32::MAX as f32).contains(&capacity)
                    || !(capacity..=u32::MAX as f32).contains(&(life * crate::durability::WEAR_PER_USE as f32)) {
                    return Err("cell_capacity needs a unique item and at least one full discharge of tool_durability (kJ)".into());
                }
            }
            if let Some(tool) = &item_def.tool {
                let damage = numbers.stats[TOOL_DAMAGE];
                if !(damage.is_finite() && damage > 0.0) {
                    return Err(format!("`tool.damage` must be more than 0, not {damage}"));
                }
                if tool.interval.is_some() {
                    check_interval("tool.interval", numbers.stats[TOOL_INTERVAL])?;
                } else {
                    // Omission means the current planet's hand, even for a
                    // tool placing a block with a stat of the same name.
                    numbers.stats.remove(TOOL_INTERVAL);
                }
            }
            let description = (item_def.description.as_ref())
                .map(|text| fill_description(text, &properties, &index, content))
                .transpose()?;
            Ok::<_, String>(ItemStateInfo {
                item,
                values: values.clone(),
                named: template
                    .map(|name| template_props(name))
                    .unwrap_or_default(),
                name,
                description,
                texture,
                block,
                hardness: numbers.hardness,
                weight: numbers.weight,
                stats: numbers.stats,
            })
        })()
        .map_err(|error| in_state(&values, error))?;
        states.push(info);
    }
    let unique = item_def.unique.unwrap_or(false);
    let data = item_data(unique, item_def.data.clone())?;
    let bar = (item_def.bar.as_ref())
        .map(|bar| item_bar(bar, &data))
        .transpose()?;
    let script = item_def
        .script
        .as_ref()
        .map(|script| qualify(script, &def.namespace))
        .transpose()
        .map_err(|error| format!("`script`: {error}"))?;
    let food = (item_def.food.as_ref())
        .map(|food| bake_food(food, &def.namespace, content))
        .transpose()?;
    let tool = (item_def.tool.as_ref())
        .map(|tool| bake_tool(tool, &def.namespace, content))
        .transpose()?;
    let sounds = item_sounds(
        &item_def.sounds,
        food.as_ref(),
        tool.as_ref(),
        (item_def.tool.as_ref()).is_some_and(|tool| tool.durability.is_some()),
        &def.namespace,
        content,
    )?;
    push_item(
        &def.id,
        properties,
        unique,
        data,
        bar,
        item_def.action,
        category,
        script,
        item_def.uses_shift,
        item_def.place_on_fluid,
        fluid_capacity(item_def.fluid_container)?,
        water_to(item_def.fluid_container)?,
        item_def.light.map(check_light).transpose()?,
        item_def.extended_light.unwrap_or_default(),
        item_def.flip_in_hand,
        item_def.upright_in_hand.unwrap_or(item_def.block.is_some()),
        food,
        tool,
        sounds,
        item_tags(&item_def.tags)?,
        states,
        content,
    );
    Ok(())
}

/// An item file's variants' conditions, over the item's properties.
fn item_whens(
    def: &Def<ItemDef>,
    properties: &[Property],
    content: &Content,
) -> Result<Vec<When>, String> {
    all_whens(
        "variant",
        def.def.variants.iter().map(|variant| &variant.when),
        properties,
        &def.namespace,
        content,
    )
}

/// The name and icon an item file gives the state at `index`: its own,
/// then each matching variant's, a later one winning.
fn item_look<'d>(
    def: &'d ItemDef,
    whens: &[When],
    index: &[usize],
) -> (Option<&'d String>, Option<&'d TextureRef>) {
    let mut name = def.name.as_ref();
    let mut texture = def.texture.as_ref();
    for (variant, when) in def.variants.iter().zip(whens) {
        if when.matches(index) {
            name = variant.name.as_ref().or(name);
            texture = variant.texture.as_ref().or(texture);
        }
    }
    (name, texture)
}

/// The numbers of a block state, which an item placing it falls back to.
fn placed_numbers(state: &State) -> Numbers {
    Numbers {
        hardness: state.hardness,
        weight: state.weight,
        stats: state.stats.clone(),
    }
}

/// The state of `block` an item with these values places: its default,
/// with each property the item shares set to the item's value.
fn placed_state(block: &Block, values: &[(String, String)]) -> Result<BlockState, String> {
    let shared: Vec<(&str, &str)> = values
        .iter()
        .filter(|(name, _)| block.properties.iter().any(|p| &p.name == name))
        .map(|(n, v)| (n.as_str(), v.as_str()))
        .collect();
    block.state(&shared).ok_or_else(|| {
        let (name, value) = shared
            .iter()
            .find(|(n, v)| block.state(&[(n, v)]).is_none())
            .copied()
            .unwrap_or_default();
        format!("block `{}` has no `{name}` value `{value}`", block.id)
    })
}

fn water_to(def: Option<FluidContainerDef>) -> Result<Option<u64>, String> {
    let Some(level) = def.and_then(|def| def.water_to) else {
        return Ok(None);
    };
    let units = (level * FULL_FLUID as f32).round();
    if !units.is_finite() || units < 1.0 {
        return Err("fluid_container.water_to must be a positive fluid amount".into());
    }
    Ok(Some(units as u64))
}

/// A `fluid_container`'s capacity in [`FULL_FLUID`] units: at least one.
fn fluid_capacity(def: Option<FluidContainerDef>) -> Result<Option<u64>, String> {
    let Some(def) = def else {
        return Ok(None);
    };
    let units = (def.capacity * FULL_FLUID as f32).round();
    if !units.is_finite() || units < 1.0 {
        return Err(format!(
            "`fluid_container.capacity` must hold some fluid, not {}",
            def.capacity
        ));
    }
    Ok(Some(units as u64))
}

/// An item's tags, each once, checked to be names.
fn item_tags<'a>(tags: impl IntoIterator<Item = &'a String>) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for tag in tags {
        check_name(tag).map_err(|error| format!("tag {error}"))?;
        if !out.contains(tag) {
            out.push(tag.clone());
        }
    }
    Ok(out)
}

/// Include the tool's attributes so they're worked out per item state.
fn tool_stats(def: &ItemDef) -> Result<BTreeMap<String, Attribute>, String> {
    let mut stats = def.stats.clone();
    let Some(tool) = &def.tool else {
        return Ok(stats);
    };
    for name in [
        TOOL_DAMAGE,
        TOOL_INTERVAL,
        TOOL_LEVEL,
        TOOL_DURABILITY,
        TOOL_HEATING,
        TOOL_COOLING,
    ] {
        if stats.contains_key(name) {
            return Err(format!("`stats.{name}` is the tool's: set it in `tool`"));
        }
    }
    stats.insert(TOOL_DAMAGE.into(), tool.damage.clone());
    if let Some(interval) = &tool.interval {
        stats.insert(TOOL_INTERVAL.into(), interval.clone());
    }
    stats.insert(
        TOOL_LEVEL.into(),
        tool.level.clone().unwrap_or(Attribute::Fixed(0.0)),
    );
    if let Some(durability) = &tool.durability {
        if !def.unique.unwrap_or(false) {
            return Err("`tool.durability` is for unique items: each copy wears on its own".into());
        }
        stats.insert(TOOL_DURABILITY.into(), durability.clone());
    }
    if let Some(heat) = &tool.heat {
        stats.insert(TOOL_HEATING.into(), heat.heating.clone());
        stats.insert(TOOL_COOLING.into(), heat.cooling.clone());
    }
    Ok(stats)
}

/// Checks the seconds between hits that `field` gives.
pub(in crate::content) fn check_interval(field: &str, interval: f32) -> Result<(), String> {
    if (MIN_INTERVAL..=MAX_INTERVAL).contains(&interval) {
        Ok(())
    } else {
        Err(format!(
            "`{field}` must be {MIN_INTERVAL} to {MAX_INTERVAL} seconds, not {interval}"
        ))
    }
}

/// A tool's kinds and wear, checked.
fn bake_tool(def: &ItemToolDef, namespace: &str, content: &Content) -> Result<Tool, String> {
    let kinds = def.kind.values().to_vec();
    if kinds.is_empty() {
        return Err("`tool.kind` lists no kinds".into());
    }
    for kind in &kinds {
        check_tool_kind("tool.kind", kind)?;
    }
    check_amount("tool.wear", def.wear)?;
    let heat = (def.heat.as_ref())
        .map(|heat| bake_heat(heat, namespace, content))
        .transpose()?;
    Ok(Tool {
        kinds,
        wear: def.wear,
        steady: def.steady,
        heat,
    })
}

/// How a tool that heats up works hot and looks, checked.
fn bake_heat(def: &ToolHeatDef, namespace: &str, content: &Content) -> Result<ToolHeating, String> {
    for (field, value, range) in [
        ("hot", def.hot, 0.0..=1.0),
        ("speed", def.speed, 1.0..=10.0),
        ("vent", def.vent, 0.1..=60.0),
    ] {
        if !range.contains(&value) {
            let (least, most) = range.into_inner();
            return Err(format!(
                "`tool.heat.{field}` of {value}: it's {least} to {most}"
            ));
        }
    }
    Ok(ToolHeating {
        hot: def.hot,
        speed: def.speed,
        vent: def.vent,
        look: bake_look(&def.look, &def.words, namespace, content)?,
    })
}

/// A unique item's starting data; any other item may not have any.
fn item_data(
    unique: bool,
    data: Option<std::collections::BTreeMap<String, crate::block_entity::Value>>,
) -> Result<std::collections::BTreeMap<String, crate::block_entity::Value>, String> {
    match data {
        Some(_) if !unique => {
            Err("`data` is for unique items: copies of others count together".into())
        }
        data => Ok(data.unwrap_or_default()),
    }
}

/// Bakes an item's `bar`, for a number its copies start with in `data`.
fn item_bar(
    def: &ItemBarDef,
    data: &std::collections::BTreeMap<String, crate::block_entity::Value>,
) -> Result<ItemBar, String> {
    let name = &def.data;
    match data.get(name) {
        Some(value) if value.as_number().is_some() => {}
        Some(_) => return Err(format!("`bar.data`: `{name}` in `data` isn't a number")),
        None => {
            return Err(format!(
                "`bar.data`: there's no `{name}` in the item's `data`"
            ));
        }
    }
    if !(def.max.is_finite() && def.max > 0.0) {
        return Err(format!("`bar.max` must be more than 0, not {}", def.max));
    }
    Ok(ItemBar {
        data: name.clone(),
        name: def.name.clone().unwrap_or_else(|| title_case(name)),
        max: def.max,
        color: hex_color("bar.color", &def.color)?,
    })
}

fn push_item(
    id: &str,
    properties: Vec<Property>,
    unique: bool,
    data: std::collections::BTreeMap<String, crate::block_entity::Value>,
    bar: Option<ItemBar>,
    action: Option<ItemAction>,
    category: Option<usize>,
    script: Option<String>,
    uses_shift: bool,
    place_on_fluid: bool,
    fluid_capacity: Option<u64>,
    water_to: Option<u64>,
    light: Option<[u8; 3]>,
    extended_light: bool,
    flip_in_hand: bool,
    upright_in_hand: bool,
    food: Option<Food>,
    tool: Option<Tool>,
    sounds: ItemSounds,
    tags: Vec<String>,
    states: Vec<ItemStateInfo>,
    content: &mut Content,
) {
    content.item_index.insert(id.into(), content.items.len());
    content.items.push(Item {
        id: id.into(),
        properties,
        first_state: content.item_states.len() as u32,
        state_count: states.len() as u32,
        unique,
        data,
        bar,
        category,
        action,
        script,
        uses_shift,
        place_on_fluid,
        fluid_capacity,
        water_to,
        light,
        extended_light,
        flip_in_hand,
        upright_in_hand,
        food,
        tool,
        sounds,
        tags,
        // Filled once every item is in (`item_parts`).
        parts: Vec::new(),
        wears: false,
        // Filled once recipes are baked (`teaches`).
        teaches: Vec::new(),
        // Filled once players are (`wear`).
        wear: None,
    });
    content.item_states.extend(states);
}

#[cfg(test)]
mod tests;
