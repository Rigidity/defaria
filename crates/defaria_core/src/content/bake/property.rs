//! A block's or item's properties, and the states their values make.

use std::collections::{BTreeMap, BTreeSet};

use crate::content::{
    CORNERS, Content, Corners, Direction, NONE, Placement, Property, Rule,
    bake::Def,
    connect::side_properties,
    index_of, qualify,
    schema::{BlockDef, ConnectionsDef, PropertyDef, PropertySpec},
    state_count,
};

/// Most states one block or item may have.
const MAX_STATES: usize = 4096;

/// Resolves a block's or item's properties, sorted by name. Materials are
/// listed by id, `#tag` by every material with the tag, in order of id.
pub(super) fn properties(
    defs: &BTreeMap<String, PropertyDef>,
    namespace: &str,
    content: &Content,
    for_block: bool,
) -> Result<Vec<Property>, String> {
    let mut out = Vec::new();
    for (name, def) in defs {
        check_state_text("its name", name)
            .map_err(|error| format!("property `{name}`: {error}"))?;
        let made = match def {
            PropertyDef::Full(spec) if spec.connections.is_some() => {
                connection_properties(spec, for_block)
            }
            PropertyDef::Full(spec) if spec.corners.is_some() => {
                corner_property(name, spec, for_block).map(|p| vec![p])
            }
            _ => property(name, def, namespace, content, for_block).map(|mut p| {
                if let PropertyDef::Full(spec) = def {
                    p.label.clone_from(&spec.name);
                }
                vec![p]
            }),
        };
        out.extend(made.map_err(|error| format!("property `{name}`: {error}"))?);
    }
    // A connections property's sides sort in among the others.
    out.sort_by(|a, b| a.name.cmp(&b.name));
    if let Some(pair) = out.windows(2).find(|pair| pair[0].name == pair[1].name) {
        return Err(format!(
            "there are two properties called `{}`: a `connections` property makes `north`, \
             `south`, `east`, `west`, `up` and `down`",
            pair[0].name
        ));
    }
    Ok(out)
}

/// The six side properties a `connections` property becomes.
fn connection_properties(spec: &PropertySpec, for_block: bool) -> Result<Vec<Property>, String> {
    if !for_block {
        return Err("`connections` is only for block properties".into());
    }
    if !alone(spec) || spec.corners.is_some() {
        return Err("`connections` goes alone: the engine sets its values".into());
    }
    Ok(side_properties().collect())
}

/// Whether `spec` has nothing but what makes it an engine-set property.
fn alone(spec: &PropertySpec) -> bool {
    spec.values.is_none()
        && spec.materials.is_none()
        && spec.fluids.is_none()
        && !spec.optional
        && spec.default.is_none()
        && spec.item.is_none()
        && spec.place.is_none()
}

/// The property a `corners` property is: the values of [`CORNERS`].
fn corner_property(name: &str, spec: &PropertySpec, for_block: bool) -> Result<Property, String> {
    if !for_block {
        return Err("`corners` is only for block properties".into());
    }
    if !alone(spec) || spec.connections.is_some() {
        return Err("`corners` goes alone: the engine sets its values".into());
    }
    Ok(Property {
        name: name.into(),
        values: CORNERS.map(String::from).to_vec(),
        materials: false,
        fluids: false,
        item: false,
        place: None,
        label: None,
    })
}

/// A block's `corners` property, if it has one: its rule, with its mod,
/// and the properties it reads, among the block's `properties` (sorted,
/// as they're made).
pub(super) fn corner_rule(
    defs: &BTreeMap<String, PropertyDef>,
    namespace: &str,
    properties: &[Property],
) -> Result<Option<Corners>, String> {
    let mut found = defs.iter().filter_map(|(name, def)| match def {
        PropertyDef::Full(spec) => spec.corners.as_ref().map(|corners| (name, corners)),
        PropertyDef::Values(_) => None,
    });
    let Some((name, def)) = found.next() else {
        return Ok(None);
    };
    if found.next().is_some() {
        return Err("a block has at most one `corners` property".into());
    }
    let at = |property: &str| {
        properties
            .iter()
            .position(|p| p.name == property)
            .ok_or_else(|| {
                format!("property `{name}`: `corners` names `{property}`, which isn't a property")
            })
    };
    let facing = at(&def.facing)?;
    let sides = Direction::ALL.map(Direction::name);
    if let Some(value) = properties[facing]
        .values
        .iter()
        .find(|value| !sides[2..].contains(&value.as_str()))
    {
        return Err(format!(
            "property `{name}`: `{}` is the way it faces, `north`, `south`, `east` or `west`, \
             not `{value}`",
            def.facing
        ));
    }
    let half = def.half.as_deref().map(at).transpose()?;
    let rule =
        qualify(&def.rule, namespace).map_err(|error| format!("property `{name}`: {error}"))?;
    Ok(Some(Corners {
        rule,
        shape: at(name)?,
        facing,
        half,
    }))
}

/// What a block's `connections` property connects by: a rule, with its
/// mod, or its conduit. A conduit must connect by its conduit, and only a
/// conduit can.
pub(super) fn connection_rule(
    defs: &BTreeMap<String, PropertyDef>,
    namespace: &str,
    conduit: bool,
) -> Result<Option<Rule>, String> {
    let found = defs.iter().find_map(|(name, def)| match def {
        PropertyDef::Full(spec) => spec.connections.as_ref().map(|rule| (name, rule)),
        PropertyDef::Values(_) => None,
    });
    match (found, conduit) {
        (None, false) => Ok(None),
        (None, true) => Err(
            "a conduit needs a property with `connections: true`, to join \
             the conduits next to it"
                .into(),
        ),
        (Some((_, ConnectionsDef::Conduit)), true) => Ok(Some(Rule::Conduit)),
        (Some((name, ConnectionsDef::Conduit)), false) => Err(format!(
            "property `{name}`: `connections: true` connects by the block's `conduit`, and it \
             has none"
        )),
        (Some((name, ConnectionsDef::Rule(_))), true) => Err(format!(
            "property `{name}`: a conduit connects by its network kind and group: write \
             `connections: true`"
        )),
        (Some((name, ConnectionsDef::Rule(rule))), false) => qualify(rule, namespace)
            .map(|rule| Some(Rule::Named(rule)))
            .map_err(|error| format!("property `{name}`: {error}")),
    }
}

fn property(
    name: &str,
    def: &PropertyDef,
    namespace: &str,
    content: &Content,
    for_block: bool,
) -> Result<Property, String> {
    let mut property = listed_property(name, def, namespace, content, for_block)?;
    let PropertyDef::Full(spec) = def else {
        return Ok(property);
    };
    if spec.shaped.is_some() && !for_block {
        return Err("`shaped` is only for block properties".into());
    }
    if let Some(default) = &spec.default {
        let default = property.qualified(default, namespace)?;
        let at = property
            .values
            .iter()
            .position(|value| *value == default)
            .ok_or_else(|| format!("the default `{default}` isn't one of its values"))?;
        // The default is the first value: a block's default state has every
        // property at its first.
        let value = property.values.remove(at);
        property.values.insert(0, value);
    }
    // Placement refers to values by position, so it's worked out from the
    // final order.
    if let Some(place) = &spec.place {
        property.place = Some(Placement::new(
            place.from,
            &property.values,
            place.values.as_ref(),
        )?);
    }
    Ok(property)
}

/// A property with its values in the order they're listed, and no
/// placement yet.
fn listed_property(
    name: &str,
    def: &PropertyDef,
    namespace: &str,
    content: &Content,
    for_block: bool,
) -> Result<Property, String> {
    let spec = match def {
        PropertyDef::Values(values) => {
            return plain_property(name, values, false);
        }
        PropertyDef::Full(spec) => spec,
    };
    if spec.item.is_some() && !for_block {
        return Err("`item` is only for block properties".into());
    }
    if spec.place.is_some() && !for_block {
        return Err("`place` is only for block properties".into());
    }
    if let Some(fluids) = &spec.fluids {
        if spec.values.is_some() || spec.materials.is_some() {
            return Err("give one of `values`, `materials` and `fluids`".into());
        }
        if !for_block {
            return Err("`fluids` is only for block properties".into());
        }
        if spec.optional || spec.item == Some(true) || spec.place.is_some() {
            return Err(
                "`optional`, `item` and `place` don't go with `fluids`: they're for a \
                 machine's `gauge` to set"
                    .into(),
            );
        }
        let mut values = fluids_named(fluids.values(), namespace, content)?;
        // Those a tag finds are other files', maybe other mods': one that
        // can't be colored doesn't break this block (see
        // `report_undrawn_fluids`).
        let own = (fluids.values().iter())
            .filter(|entry| !entry.starts_with('#'))
            .map(|entry| qualify(entry, namespace))
            .collect::<Result<Vec<_>, _>>()?;
        values.retain(|id| own.contains(id) || content.materials.contains_key(id));
        if values.is_empty() {
            return Err("it lists no fluids that have a material of the same id".into());
        }
        return Ok(Property {
            name: name.into(),
            values,
            materials: false,
            fluids: true,
            item: false,
            place: None,
            label: None,
        });
    }
    match (&spec.values, &spec.materials) {
        (Some(values), None) if !spec.optional => {
            let property = plain_property(name, values, spec.item.unwrap_or(false))?;
            if spec.place.is_some() && property.item {
                return Err("a property set by `place` can't be part of the item".into());
            }
            Ok(property)
        }
        (Some(_), None) => Err("`optional` is for material properties".into()),
        (None, Some(_)) if spec.place.is_some() => {
            Err("`place` is only for plain values, not materials".into())
        }
        (None, Some(materials)) => {
            let mut values: Vec<String> = Vec::new();
            if spec.optional {
                values.push(NONE.into());
            }
            for entry in materials.values() {
                let found: Vec<String> = match entry.strip_prefix('#') {
                    Some(tag) => {
                        let tagged: Vec<String> = content
                            .materials
                            .values()
                            .filter(|m| m.has_tag(tag))
                            .map(|m| m.id.clone())
                            .collect();
                        if tagged.is_empty() {
                            return Err(format!("no material has tag `{tag}`"));
                        }
                        tagged
                    }
                    None => {
                        let id = qualify(entry, namespace)?;
                        if !content.materials.contains_key(&id) {
                            return Err(format!("no material `{id}`"));
                        }
                        vec![id]
                    }
                };
                for id in found {
                    if !values.contains(&id) {
                        values.push(id);
                    }
                }
            }
            if values.iter().all(|v| v == NONE) {
                return Err("it lists no materials".into());
            }
            Ok(Property {
                name: name.into(),
                values,
                materials: true,
                fluids: false,
                item: spec.item.unwrap_or(true),
                place: None,
                label: None,
            })
        }
        _ => Err("give one of `values`, `materials` and `fluids`".into()),
    }
}

/// Reports each fluid that a property picks by a tag and that has no
/// material of its id, on the fluid's own file: the property leaves it
/// out, since a texture couldn't be colored by it.
pub(super) fn report_undrawn_fluids(
    blocks: &[Def<BlockDef>],
    content: &Content,
    report: &mut impl FnMut(&str, Result<(), String>),
) {
    // A block that shows the fluids of each tag.
    let mut shown: BTreeMap<&str, &str> = BTreeMap::new();
    for def in blocks {
        for property in def.def.properties.values() {
            let PropertyDef::Full(spec) = property else {
                continue;
            };
            for entry in spec.fluids.iter().flat_map(|fluids| fluids.values()) {
                if let Some(tag) = entry.strip_prefix('#') {
                    shown.entry(tag).or_insert(&def.id);
                }
            }
        }
    }
    for def in blocks {
        if def.def.fluid.is_none() || content.materials.contains_key(&def.id) {
            continue;
        }
        let by = (def.def.tags.iter()).find_map(|tag| Some((tag, shown.get(tag.as_str())?)));
        if let Some((tag, block)) = by {
            report(
                &def.file,
                Err(format!(
                    "it's tagged `{tag}`, whose fluids `{block}` shows, but there's no material \
                     `{}` to color it by, so it isn't shown",
                    def.id
                )),
            );
        }
    }
}

/// The fluids `entries` name, in their order, each once: a fluid's id, or
/// `#tag` for every fluid with the tag, in order of id.
pub(in crate::content) fn fluids_named(
    entries: &[String],
    namespace: &str,
    content: &Content,
) -> Result<Vec<String>, String> {
    let mut fluids: Vec<String> = Vec::new();
    for entry in entries {
        let found: Vec<String> = match entry.strip_prefix('#') {
            Some(tag) => {
                let tagged = (content.fluids.iter())
                    .filter(|(_, fluid)| fluid.has_tag(tag))
                    .map(|(id, _)| id.clone())
                    .collect::<Vec<_>>();
                if tagged.is_empty() {
                    return Err(format!("no fluid has tag `{tag}`"));
                }
                tagged
            }
            None => {
                let id = qualify(entry, namespace)?;
                if !content.fluids.contains_key(&id) {
                    return Err(format!("`{id}` isn't a fluid"));
                }
                vec![id]
            }
        };
        for id in found {
            if !fluids.contains(&id) {
                fluids.push(id);
            }
        }
    }
    Ok(fluids)
}

fn plain_property(name: &str, values: &[String], item: bool) -> Result<Property, String> {
    if values.is_empty() {
        return Err("it has no values".into());
    }
    if values.iter().collect::<BTreeSet<_>>().len() != values.len() {
        return Err("it lists a value twice".into());
    }
    for value in values {
        check_state_text(&format!("value `{value}`"), value)?;
    }
    Ok(Property {
        name: name.into(),
        values: values.to_vec(),
        materials: false,
        fluids: false,
        item,
        place: None,
        label: None,
    })
}

/// Checks that a property's name or value can be written in a state's
/// name (`id[name=value,…]`, see `StateName`, or two of them joined by
/// a `+` for a voxel of two halves) and read back.
fn check_state_text(what: &str, text: &str) -> Result<(), String> {
    match text
        .chars()
        .find(|c| matches!(c, '[' | ']' | '=' | ',' | '+'))
    {
        Some(c) => Err(format!("{what} has a `{c}`, which state names use")),
        None if text.is_empty() => Err(format!("{what} is empty")),
        None => Ok(()),
    }
}

/// Checks the number of states properties make.
pub(super) fn check_count(properties: &[Property]) -> Result<usize, String> {
    let count = state_count(properties);
    if count > MAX_STATES {
        return Err(format!(
            "{count} states is too many; a block or item may have {MAX_STATES}"
        ));
    }
    Ok(count)
}

/// Every combination of the properties' values, in state order (the last
/// property fastest): each one's value indices, and names and values.
pub(super) fn combinations(
    properties: &[Property],
) -> impl Iterator<Item = (Vec<usize>, Vec<(String, String)>)> + '_ {
    (0..state_count(properties)).map(|offset| {
        let index = index_of(properties, offset);
        let values = named_values(properties, &index);
        (index, values)
    })
}

/// Each state's property names and values, by value index.
fn named_values(properties: &[Property], index: &[usize]) -> Vec<(String, String)> {
    properties
        .iter()
        .zip(index)
        .map(|(p, &i)| (p.name.clone(), p.values[i].clone()))
        .collect()
}

#[cfg(test)]
mod tests;
