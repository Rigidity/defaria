//! Tools put together from parts, each an item of its own (an item's
//! `parts`): which items they are, and what a tool with others would be.
//!
//! A tool stays one item, with a material for each part, and everything
//! about it still comes from those. This only says how its states and its
//! parts' go together: the part `bit` of a drill whose `bit` is iron is the
//! item its `parts` name for it, of iron. Taking tools apart and changing
//! their parts is `tool_parts`.

use bevy::platform::collections::HashMap;

use super::{Content, ItemState, TOOL_DURABILITY, bake::in_state, qualify, schema::ItemPartDef};

/// One of the parts an item is made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemPart {
    /// The item's property that says which it has, which the part's called
    /// by.
    pub name: String,
    /// The part's own item: an index into [`Content::items`].
    pub item: usize,
    /// The one property that item has, of the same values.
    pub property: String,
    /// Whether the item wears out by this part: its wear is the part's.
    /// One of them is, if the item wears.
    pub wears: bool,
}

impl Content {
    /// The parts `item` is made of, in order; none for most items.
    pub fn parts(&self, item: ItemState) -> &[ItemPart] {
        self.item_of(item).map_or(&[], |item| &item.parts)
    }

    /// What `part` of `tool`'s parts is called: its property's label.
    pub fn part_name(&self, tool: ItemState, part: usize) -> Option<String> {
        let part = self.parts(tool).get(part)?;
        let properties = &self.item_of(tool)?.properties;
        let property = properties.iter().find(|p| p.name == part.name)?;
        Some(property.display_name())
    }

    /// The item that `part` of `tool`'s parts is.
    pub fn part(&self, tool: ItemState, part: usize) -> Option<ItemState> {
        let part = self.parts(tool).get(part)?;
        let value = self.item_value(tool, &part.name)?;
        self.items[part.item].state(&[(&part.property, value)])
    }

    /// `tool` with `with` as `part` of its parts: `None` if it doesn't fit
    /// there, being another item or of a material the tool doesn't come in.
    pub fn with_part(&self, tool: ItemState, part: usize, with: ItemState) -> Option<ItemState> {
        let part = self.parts(tool).get(part)?;
        if self.item_state(with)?.item != part.item {
            return None;
        }
        let mut values: Vec<(&str, &str)> = (self.item_state(tool)?.values.iter())
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        let value = self.item_value(with, &part.property)?;
        (values.iter_mut().find(|(name, _)| *name == part.name)?).1 = value;
        self.item_of(tool)?.state(&values)
    }

    /// Which of `tool`'s parts it wears out by, if it has parts.
    pub fn wearing_part(&self, tool: ItemState) -> Option<usize> {
        self.parts(tool).iter().position(|part| part.wears)
    }

    /// The items `part` is a part of, each at its defaults but for that, with
    /// which of its parts it is.
    pub fn part_of(&self, part: ItemState) -> impl Iterator<Item = (ItemState, usize)> + '_ {
        self.items.iter().flat_map(move |item| {
            let tool = item.default_state();
            (0..item.parts.len())
                .filter_map(move |index| Some((self.with_part(tool, index, part)?, index)))
        })
    }

    /// Every tool that wears out by `part`: those that have it fitted.
    pub fn worn_by(&self, part: ItemState) -> Vec<ItemState> {
        if !self.item_of(part).is_some_and(|item| item.wears) {
            return Vec::new();
        }
        (self.items.iter())
            .filter(|item| !item.parts.is_empty())
            .flat_map(|item| (item.first_state..item.first_state + item.state_count).map(ItemState))
            .filter(|&tool| {
                (self.wearing_part(tool)).is_some_and(|index| self.part(tool, index) == Some(part))
            })
            .collect()
    }

    /// The tool `item` is one state of, of just these `parts`, in
    /// the order of its own: `None` unless each fits.
    pub fn assembled(&self, item: ItemState, parts: &[ItemState]) -> Option<ItemState> {
        if parts.is_empty() || parts.len() != self.parts(item).len() {
            return None;
        }
        (parts.iter().enumerate()).try_fold(item, |tool, (index, &part)| {
            self.with_part(tool, index, part)
        })
    }

    fn item_value(&self, item: ItemState, property: &str) -> Option<&str> {
        let values = &self.item_state(item)?.values;
        let (_, value) = values.iter().find(|(name, _)| name == property)?;
        Some(value)
    }
}

/// Gives item `id` the parts its file's `parts` name, once every item's in:
/// it weighs what they do, and the one that wears, if it does, has its
/// durability.
pub(super) fn bake_parts(
    id: &str,
    namespace: &str,
    parts: &std::collections::BTreeMap<String, ItemPartDef>,
    weight: bool,
    content: &mut Content,
) -> Result<(), String> {
    let Some(&index) = content.item_index.get(id) else {
        // It didn't load, which has been said.
        return Ok(());
    };
    let tool = &content.items[index];
    if !tool.unique {
        return Err("it has `parts`, so it must be `unique`: each copy has its own".into());
    }
    let worn = content.item_wears(tool.default_state());
    if weight {
        return Err("it weighs what its `parts` do: leave out `weight`".into());
    }
    if let Some(property) = (tool.properties.iter()).find(|p| !parts.contains_key(&p.name)) {
        return Err(format!(
            "`parts` has none for `{}`: each of its properties is a part's",
            property.name
        ));
    }
    let mut baked = Vec::with_capacity(parts.len());
    for (name, def) in parts {
        let part = bake_part(tool, name, def, namespace, content)
            .map_err(|error| format!("`parts.{name}`: {error}"))?;
        baked.push(part);
    }
    match (worn, baked.iter().filter(|part| part.wears).count()) {
        (true, 1) | (false, 0) => {}
        (true, _) => return Err("one of `parts`, and only one, `wears`".into()),
        (false, _) => {
            return Err(
                "it doesn't wear out (`tool.durability`), so none of its `parts` `wears`".into(),
            );
        }
    }
    let states: Vec<ItemState> = (tool.first_state..tool.first_state + tool.state_count)
        .map(ItemState)
        .collect();
    content.items[index].parts = baked;
    match fit(&states, content) {
        Ok((weights, durability)) => {
            for (state, weight) in states.into_iter().zip(weights) {
                content.item_states[state.0 as usize].weight = weight;
            }
            for (part, uses) in durability {
                let stats = &mut content.item_states[part.0 as usize].stats;
                stats.insert(TOOL_DURABILITY.into(), uses);
                let item = content.item_states[part.0 as usize].item;
                content.items[item].wears = true;
            }
            Ok(())
        }
        Err(error) => {
            content.items[index].parts.clear();
            Err(error)
        }
    }
}

fn bake_part(
    tool: &super::Item,
    name: &str,
    def: &ItemPartDef,
    namespace: &str,
    content: &Content,
) -> Result<ItemPart, String> {
    if !tool.properties.iter().any(|property| property.name == name) {
        return Err("the item has no property of that name".into());
    }
    let id = qualify(&def.item, namespace)?;
    let &item = (content.item_index.get(&id)).ok_or_else(|| format!("no item `{id}`"))?;
    let part = &content.items[item];
    let [property] = &part.properties[..] else {
        return Err(format!(
            "`{id}` must have one property, for the tool's `{name}`"
        ));
    };
    if !part.data.is_empty() || part.fluid_capacity.is_some() || part.tool.is_some() {
        return Err(format!(
            "`{id}` can't be a tool or have `data` or a `fluid_container`: there's no place \
             for them in what it's part of"
        ));
    }
    let block = content.item_states[part.first_state as usize].block;
    if def.wears && block.is_some() {
        return Err(format!(
            "`{id}` can't place a block that would lose its wear"
        ));
    }
    if block.is_some_and(|state| content.block_of(state).has_block_entity()) {
        return Err(format!(
            "`{id}` can't place a block with a block entity: the tool couldn't keep its contents"
        ));
    }
    match (def.wears, part.unique) {
        (true, false) => {
            return Err(format!(
                "`{id}` wears, so it must be `unique`: each copy wears on its own"
            ));
        }
        (false, true) => return Err(format!("`{id}` doesn't wear, so it can't be `unique`")),
        _ => {}
    }
    Ok(ItemPart {
        name: name.to_owned(),
        item,
        property: property.name.clone(),
        wears: def.wears,
    })
}

/// What each of `states`, one tool's, weighs with its parts, and how long
/// each part it wears by lasts.
fn fit(
    states: &[ItemState],
    content: &Content,
) -> Result<(Vec<f32>, HashMap<ItemState, f32>), String> {
    let mut weights = Vec::with_capacity(states.len());
    let mut durability: HashMap<ItemState, f32> = HashMap::default();
    for &state in states {
        let info = content.item_state(state).unwrap();
        let mut weight = 0.0;
        for (index, part) in content.parts(state).iter().enumerate() {
            let Some(item) = content.part(state, index) else {
                return Err(in_state(
                    &info.values,
                    format!("`{}` comes in no such part", content.items[part.item].id),
                ));
            };
            let made = content.item_state(item).unwrap();
            weight += made.weight;
            if part.wears {
                let uses = info.stats.get(TOOL_DURABILITY).copied().unwrap_or(0.0);
                // Another tool's, or this one's with other parts.
                let already = (made.stats.get(TOOL_DURABILITY).copied())
                    .or_else(|| durability.get(&item).copied());
                if already.is_some_and(|already| already != uses) {
                    return Err(in_state(
                        &info.values,
                        format!(
                            "`tool.durability` is only the part's that `wears`, so it's the \
                             same whatever `{}` is fitted to",
                            made.name
                        ),
                    ));
                }
                durability.insert(item, uses);
            }
        }
        weights.push(weight);
    }
    Ok((weights, durability))
}

#[cfg(test)]
mod tests;
