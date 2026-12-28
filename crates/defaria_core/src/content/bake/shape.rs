//! Shapes: the blocks each `shapes/` file makes from the blocks it names,
//! a slab or stairs of each. They're made as block definitions, from the
//! block's and the shape's, and then baked as any block is, so they get
//! items, recipes can name them, and so on. A shape with a `recipe` makes
//! those that cut them too.

use std::collections::BTreeMap;

use super::{Def, Defs, fill::title_case};
use crate::content::{
    Content, qualify,
    recipe::{bake_shape_recipes, check_shape_recipe},
    schema::{
        Attribute, BlockDef, BlockShapeDef, ConnectionsDef, MixedAttribute, PropertyDef,
        PropertySpec, VariantDef,
    },
};

/// The id of the block shape `shape` makes from block `block`:
/// `defaria:slab(defaria:stone)`.
pub fn shaped_id(shape: &str, block: &str) -> String {
    format!("{shape}({block})")
}

/// The shape and block a [`shaped_id`] is made of, if `id` is one: `slab`
/// and `stone` for `slab(stone)`, each with its mod if it's given one.
pub fn shaped_parts(id: &str) -> Option<(&str, &str)> {
    let (shape, rest) = id.split_once('(')?;
    Some((shape, rest.strip_suffix(')')?))
}

/// Adds the blocks every shape makes, after the blocks from files: for
/// each shape, in load order, one for each block it names, in load order.
/// A block a shape can't be made from is reported, and left out.
pub(super) fn add_shaped_blocks(
    defs: &mut Defs,
    report: &mut impl FnMut(&str, Result<(), String>),
) {
    let shape_ids: Vec<&str> = defs.shapes.iter().map(|shape| shape.id.as_str()).collect();
    let mut made = Vec::new();
    for shape in &defs.shapes {
        let picks = match picks(shape) {
            Ok(picks) => picks,
            Err(error) => {
                report(&shape.file, Err(error));
                continue;
            }
        };
        // Ids it names must be blocks a shape can be made from; a tag may
        // have none.
        for id in &picks.ids {
            let shaped = shaped_parts(id).is_some_and(|(of, _)| shape_ids.contains(&of));
            let error = if shaped {
                format!("`blocks`: `{id}` is a shape's block, and shapes aren't made from shapes")
            } else if !defs.blocks.iter().any(|block| block.id == *id) {
                format!("`blocks`: no block `{id}`")
            } else {
                continue;
            };
            report(&shape.file, Err(error));
        }
        for block in defs.blocks.iter().filter(|block| picks.takes(block)) {
            match shaped(shape, block) {
                Ok(def) => made.push(def),
                Err(error) => report(
                    &shape.file,
                    Err(format!("can't make it from `{}`: {error}", block.id)),
                ),
            }
        }
    }
    defs.blocks.extend(made);
}

/// Adds the recipes of every shape with a `recipe`, for each block it
/// made, once the recipes from files are in, as those replace them. A
/// mistake in one is reported once, not for every block.
pub(super) fn add_shape_recipes(
    defs: &Defs,
    content: &mut Content,
    report: &mut impl FnMut(&str, Result<(), String>),
) {
    let mut made = Vec::new();
    for shape in &defs.shapes {
        let Some(recipe) = &shape.def.recipe else {
            continue;
        };
        let mut result = check_shape_recipe(recipe);
        if result.is_ok() {
            for def in defs.blocks.iter().filter(|def| def.def.cut) {
                let Some((of, block)) = shaped_parts(&def.id) else {
                    continue;
                };
                if of != shape.id {
                    continue;
                }
                match bake_shape_recipes(recipe, &shape.def, block, &def.id, content) {
                    Ok(recipes) => made.extend(recipes),
                    Err(error) => result = result.and(Err(format!("for `{block}`: {error}"))),
                }
            }
        }
        report(
            &shape.file,
            result.map_err(|error| format!("`recipe`: {error}")),
        );
    }
    content.add_recipes(made);
}

/// The blocks a shape's `blocks` names: by id, and by tag.
struct Picks {
    ids: Vec<String>,
    tags: Vec<String>,
}

impl Picks {
    fn takes(&self, block: &Def<BlockDef>) -> bool {
        !block.def.cut
            && (self.ids.contains(&block.id)
                || block.def.tags.iter().any(|tag| self.tags.contains(tag)))
    }
}

fn picks(shape: &Def<BlockShapeDef>) -> Result<Picks, String> {
    let mut picks = Picks {
        ids: Vec::new(),
        tags: Vec::new(),
    };
    for value in shape.def.blocks.values() {
        match value.strip_prefix('#') {
            Some(tag) => picks.tags.push(tag.to_owned()),
            None => picks.ids.push(
                qualify(value, &shape.namespace).map_err(|error| format!("`blocks`: {error}"))?,
            ),
        }
    }
    Ok(picks)
}

/// `name` with no mod given `namespace`'s, left as it is otherwise: a
/// model's name, which may hold `{property}`s that aren't an id's
/// letters until they're filled in.
fn in_mod(name: &str, namespace: &str) -> String {
    if name.contains(':') {
        name.to_owned()
    } else {
        format!("{namespace}:{name}")
    }
}

/// The block shape `shape` makes of `block`: the block's look, weight
/// and item, with the shape's properties and models. References in it are
/// the block's mod's, but the shape's models and rules, which are given
/// their mod here.
fn shaped(shape: &Def<BlockShapeDef>, block: &Def<BlockDef>) -> Result<Def<BlockDef>, String> {
    let base = &block.def;
    let unshapeable = [
        (base.fluid.is_some(), "`fluid`"),
        (base.conduit.is_some(), "`conduit`"),
        (base.machine.is_some(), "`machine`"),
        (base.block_entity.is_some(), "`block_entity`"),
        (base.loads_chunks.is_some(), "`loads_chunks`"),
        (base.grave, "`grave`"),
        (base.laid_item, "`laid_item`"),
        (base.respawn, "`respawn`"),
        (base.ship.is_some(), "`ship`"),
        (base.launch_pad.is_some(), "`launch_pad`"),
        (base.launch_control, "`launch_control`"),
        (base.script.is_some(), "`script`"),
        (base.support.is_some(), "`support`"),
        (!base.parts.is_empty(), "`parts`"),
        (base.replaceable, "`replaceable`"),
    ];
    if let Some((_, what)) = unshapeable.iter().find(|(has, _)| *has) {
        return Err(format!(
            "it has a {what}, and a shape is only a plain block's"
        ));
    }
    // The block's properties, but those its shapes leave out.
    let mut properties: BTreeMap<String, PropertyDef> = BTreeMap::new();
    for (name, def) in &base.properties {
        if let PropertyDef::Full(spec) = def {
            if spec.connections.is_some() || spec.corners.is_some() {
                return Err(format!(
                    "its property `{name}` is set by the engine, and a shape is only a plain \
                     block's"
                ));
            }
            if spec.shaped == Some(false) {
                continue;
            }
        }
        properties.insert(name.clone(), def.clone());
    }
    let kept: Vec<String> = properties.keys().cloned().collect();
    for (name, def) in &shape.def.properties {
        if properties.contains_key(name) {
            return Err(format!("it has a property `{name}`, as the shape does"));
        }
        properties.insert(name.clone(), shape_property(name, def, &shape.namespace)?);
    }
    let block_name = base.name.clone().unwrap_or_else(|| title_case(&block.id));
    let name = |of: &str| shape.def.name.replace("{block}", of);
    // The block's variants that only read the properties it keeps, as to
    // how it looks but its shape: textures, name, light and render. One
    // that turns it or changes its model would be lost, so the properties
    // it reads must be left out.
    let kept_variants = base
        .variants
        .iter()
        .enumerate()
        .filter(|(_, variant)| variant.when.keys().all(|property| kept.contains(property)));
    let mut variants = Vec::new();
    for (i, variant) in kept_variants {
        if variant.model.is_some() || variant.rotate.is_some() {
            return Err(format!(
                "its variant {} changes its model or turns it, which a shape can't; mark the \
                 properties it reads `shaped: false`",
                i + 1
            ));
        }
        variants.push(VariantDef {
            name: variant.name.as_deref().map(name),
            ..variant.clone()
        });
    }
    variants.extend(shape.def.variants.iter().map(|variant| {
        VariantDef {
            name: variant
                .name
                .as_deref()
                .map(|own| own.replace("{block}", &block_name)),
            model: (variant.model.as_deref()).map(|model| in_mod(model, &shape.namespace)),
            ..variant.clone()
        }
    }));
    let category = match &shape.def.category {
        Some(category) => Some(
            qualify(category, &shape.namespace).map_err(|error| format!("`category`: {error}"))?,
        ),
        None => base.category.clone(),
    };
    // What it's as hard and heavy as, of the materials it keeps.
    let keep = |attribute: &Attribute| match attribute {
        Attribute::Mixed(mixed) => Attribute::Mixed(MixedAttribute {
            materials: (mixed.materials.iter())
                .filter(|(property, _)| kept.contains(property))
                .map(|(property, &share)| (property.clone(), share))
                .collect(),
            ..mixed.clone()
        }),
        fixed => fixed.clone(),
    };
    Ok(Def {
        id: shaped_id(&shape.id, &block.id),
        namespace: block.namespace.clone(),
        file: format!("{} (made from {})", shape.file, block.id),
        def: BlockDef {
            name: Some(name(&block_name)),
            properties,
            model: Some(in_mod(&shape.def.model, &shape.namespace)),
            rotate: shape.def.rotate,
            variants,
            hardness: base.hardness.as_ref().map(keep),
            weight: base.weight.as_ref().map(keep),
            stats: (base.stats.iter())
                .map(|(name, stat)| (name.clone(), keep(stat)))
                .collect(),
            category,
            fluid_room: None,
            tags: Vec::new(),
            // A shaped block drops its own item: its block's drops name
            // the block's.
            drops: None,
            cut: true,
            ..base.clone()
        },
    })
}

/// One of a shape's own properties, with the rules it names given the
/// shape's mod. It can't be a material property: the block it's made from
/// has the materials.
fn shape_property(name: &str, def: &PropertyDef, namespace: &str) -> Result<PropertyDef, String> {
    let PropertyDef::Full(spec) = def else {
        return Ok(def.clone());
    };
    if spec.fluids.is_some() {
        return Err(format!(
            "the shape's property `{name}` has `fluids`, which are for machines"
        ));
    }
    if spec.materials.is_some() || spec.optional {
        return Err(format!(
            "the shape's property `{name}` has materials; the block a shape is made from has \
             those"
        ));
    }
    let mut spec: PropertySpec = (**spec).clone();
    if let Some(ConnectionsDef::Rule(rule)) = &mut spec.connections {
        *rule = qualify(rule, namespace)?;
    }
    if let Some(corners) = &mut spec.corners {
        corners.rule = qualify(&corners.rule, namespace)?;
    }
    Ok(PropertyDef::Full(Box::new(spec)))
}

#[cfg(test)]
mod tests;
