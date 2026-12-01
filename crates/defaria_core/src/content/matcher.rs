//! Matchers: the one way mod files and scripts say which blocks or items
//! something takes (a plant's `support`, a part's `next`, an item port's
//! `filter`, a recipe's item inputs, a script's `block:is`). A
//! [`MatcherDef`] is worked out, once every block and item is in, into
//! the states it matches, sorted, so matching a state is a binary search.

use std::collections::BTreeSet;

use super::{
    BlockState, Content, ItemState, Property,
    bake::When,
    index_of, qualify,
    schema::{MatchFields, MatcherDef, OneOrMany},
};

/// What a matcher matches: blocks or items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Block,
    Item,
}

impl Kind {
    fn noun(self) -> &'static str {
        match self {
            Kind::Block => "block",
            Kind::Item => "item",
        }
    }
}

/// A block or an item, as a matcher sees it.
struct Entry<'a> {
    id: &'a str,
    tags: &'a [String],
    properties: &'a [Property],
    first: u32,
    count: u32,
}

impl Entry<'_> {
    fn states(&self) -> std::ops::Range<u32> {
        self.first..self.first + self.count
    }
}

fn entries(kind: Kind, content: &Content) -> Vec<Entry<'_>> {
    match kind {
        Kind::Block => content
            .blocks
            .iter()
            .map(|block| Entry {
                id: &block.id,
                tags: &block.tags,
                properties: &block.properties,
                first: block.first_state as u32,
                count: block.state_count as u32,
            })
            .collect(),
        Kind::Item => content
            .items
            .iter()
            .map(|item| Entry {
                id: &item.id,
                tags: &item.tags,
                properties: &item.properties,
                first: item.first_state,
                count: item.state_count,
            })
            .collect(),
    }
}

fn entry<'a>(kind: Kind, id: &str, content: &'a Content) -> Option<Entry<'a>> {
    match kind {
        Kind::Block => content.block(id).map(|block| Entry {
            id: &block.id,
            tags: &block.tags,
            properties: &block.properties,
            first: block.first_state as u32,
            count: block.state_count as u32,
        }),
        Kind::Item => content.item(id).map(|item| Entry {
            id: &item.id,
            tags: &item.tags,
            properties: &item.properties,
            first: item.first_state,
            count: item.state_count,
        }),
    }
}

/// How many states of `kind` there are.
fn total(kind: Kind, content: &Content) -> u32 {
    match kind {
        Kind::Block => content.states.len() as u32,
        Kind::Item => content.item_states.len() as u32,
    }
}

/// The block states `def` matches, sorted. Ids without a mod are
/// `namespace`'s.
pub fn block_states(
    def: &MatcherDef,
    namespace: &str,
    content: &Content,
) -> Result<Vec<BlockState>, String> {
    Ok(states(def, Kind::Block, namespace, content)?
        .into_iter()
        .map(|state| BlockState(state as u16))
        .collect())
}

/// The item states `def` matches, sorted.
pub fn item_states(
    def: &MatcherDef,
    namespace: &str,
    content: &Content,
) -> Result<Vec<ItemState>, String> {
    Ok(states(def, Kind::Item, namespace, content)?
        .into_iter()
        .map(ItemState)
        .collect())
}

/// The states of `kind` that `def` matches, sorted. Anything that names
/// something that isn't there, or a part of it that matches nothing, is
/// an error, so a mistake never quietly matches nothing.
pub fn states(
    def: &MatcherDef,
    kind: Kind,
    namespace: &str,
    content: &Content,
) -> Result<Vec<u32>, String> {
    match def {
        MatcherDef::Id(id) => named(id, kind, namespace, content),
        MatcherDef::Any(list) => {
            if list.is_empty() {
                return Err("an empty list matches nothing".into());
            }
            let mut out = BTreeSet::new();
            for def in list {
                out.extend(states(def, kind, namespace, content)?);
            }
            Ok(out.into_iter().collect())
        }
        MatcherDef::Not(def) => {
            let not = states(def, kind, namespace, content)?;
            Ok((0..total(kind, content))
                .filter(|state| not.binary_search(state).is_err())
                .collect())
        }
        MatcherDef::Fields(fields) => narrowed(fields, kind, namespace, content),
    }
}

/// Every state of the block or item `id`, or of every one with tag
/// `#tag`.
fn named(id: &str, kind: Kind, namespace: &str, content: &Content) -> Result<Vec<u32>, String> {
    let noun = kind.noun();
    if let Some(tag) = id.strip_prefix('#') {
        let out: Vec<u32> = entries(kind, content)
            .iter()
            .filter(|entry| entry.tags.iter().any(|t| t == tag))
            .flat_map(Entry::states)
            .collect();
        if out.is_empty() {
            return Err(format!("no {noun} has tag `{tag}`"));
        }
        return Ok(out);
    }
    let id = qualify(id, namespace)?;
    let entry = entry(kind, &id, content).ok_or_else(|| format!("no {noun} `{id}`"))?;
    Ok(entry.states().collect())
}

/// The states `{ block/item, when, materials }` matches.
fn narrowed(
    fields: &MatchFields,
    kind: Kind,
    namespace: &str,
    content: &Content,
) -> Result<Vec<u32>, String> {
    let noun = kind.noun();
    if fields.of.is_some() && fields.item != (kind == Kind::Item) {
        let (wrong, right) = match kind {
            Kind::Block => ("item", "block"),
            Kind::Item => ("block", "item"),
        };
        return Err(format!(
            "a matcher of {noun}s names them with `{right}`, not `{wrong}`"
        ));
    }
    let of = fields
        .of
        .as_ref()
        .map(|of| states(of, kind, namespace, content))
        .transpose()?;
    let materials = fields
        .materials
        .as_ref()
        .map(|materials| Materials::new(materials, namespace, content))
        .transpose()?;
    let mut out = Vec::new();
    // Why the first block or item `of` takes, but `when` doesn't, didn't
    // match: an error if none does.
    let mut why = None;
    for entry in entries(kind, content) {
        let range = entry.states();
        if let Some(of) = &of {
            let start = of.partition_point(|&state| state < range.start);
            if of.get(start).is_none_or(|&state| state >= range.end) {
                continue;
            }
        }
        if let Some(name) = fields
            .when
            .keys()
            .find(|name| !entry.properties.iter().any(|p| &p.name == *name))
        {
            why.get_or_insert_with(|| format!("`{}` has no property `{name}`", entry.id));
            continue;
        }
        let when = match When::new(&fields.when, entry.properties, namespace, content) {
            Ok(when) => when,
            Err(error) => {
                why.get_or_insert_with(|| format!("`{}`: {error}", entry.id));
                continue;
            }
        };
        for state in range {
            if of
                .as_ref()
                .is_some_and(|of| of.binary_search(&state).is_err())
            {
                continue;
            }
            let index = index_of(entry.properties, (state - entry.first) as usize);
            let made_of = materials
                .as_ref()
                .is_none_or(|materials| materials.any_of(entry.properties, &index, content));
            if when.matches(&index) && made_of {
                out.push(state);
            }
        }
    }
    if out.is_empty() {
        return Err(match why {
            Some(why) => format!("matches no {noun}: {why}"),
            None => format!("matches no {noun}"),
        });
    }
    Ok(out)
}

/// A matcher's `materials`: ids and tags.
struct Materials {
    ids: Vec<String>,
    tags: Vec<String>,
}

impl Materials {
    fn new(materials: &OneOrMany, namespace: &str, content: &Content) -> Result<Self, String> {
        let (mut ids, mut tags) = (Vec::new(), Vec::new());
        if materials.values().is_empty() {
            return Err("`materials` lists none".into());
        }
        for entry in materials.values() {
            if let Some(tag) = entry.strip_prefix('#') {
                if !content.materials.values().any(|m| m.has_tag(tag)) {
                    return Err(format!("`materials`: no material has tag `{tag}`"));
                }
                tags.push(tag.to_owned());
            } else {
                let id =
                    qualify(entry, namespace).map_err(|error| format!("`materials`: {error}"))?;
                if !content.materials.contains_key(&id) {
                    return Err(format!("`materials`: no material `{id}`"));
                }
                ids.push(id);
            }
        }
        Ok(Self { ids, tags })
    }

    /// Whether one of the material properties at `index` is one of them.
    fn any_of(&self, properties: &[Property], index: &[usize], content: &Content) -> bool {
        properties
            .iter()
            .zip(index)
            .filter(|(property, _)| property.materials)
            .any(|(property, &i)| {
                let value = &property.values[i];
                self.ids.contains(value)
                    || content
                        .materials
                        .get(value)
                        .is_some_and(|m| self.tags.iter().any(|tag| m.has_tag(tag)))
            })
    }
}

#[cfg(test)]
mod tests;
