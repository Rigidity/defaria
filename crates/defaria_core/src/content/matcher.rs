//! Matchers: the one way mod files and scripts say which blocks or items
//! something takes (a plant's `support`, a part's `next`, an item port's
//! `filter`, a recipe's item inputs, a script's `block:is`). A
//! [`MatcherDef`] is worked out, once every block and item is in, into
//! the states it matches, sorted, so matching a state is a binary search.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    Block, BlockState, Content, Item, ItemState, Property,
    bake::pattern_matches,
    index_of, qualify,
    schema::{Condition, MatchFields, MatcherDef, OneOrMany},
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

impl<'a> From<&'a Block> for Entry<'a> {
    fn from(block: &'a Block) -> Self {
        Entry {
            id: &block.id,
            tags: &block.tags,
            properties: &block.properties,
            first: block.first_state as u32,
            count: block.state_count as u32,
        }
    }
}

impl<'a> From<&'a Item> for Entry<'a> {
    fn from(item: &'a Item) -> Self {
        Entry {
            id: &item.id,
            tags: &item.tags,
            properties: &item.properties,
            first: item.first_state,
            count: item.state_count,
        }
    }
}

fn entries(kind: Kind, content: &Content) -> Vec<Entry<'_>> {
    match kind {
        Kind::Block => content.blocks.iter().map(Entry::from).collect(),
        Kind::Item => content.items.iter().map(Entry::from).collect(),
    }
}

fn entry<'a>(kind: Kind, id: &str, content: &'a Content) -> Option<Entry<'a>> {
    match kind {
        Kind::Block => content.block(id).map(Entry::from),
        Kind::Item => content.item(id).map(Entry::from),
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
    check_key(fields, kind)?;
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
    // Each `when` value that some block or item has.
    let mut hit = BTreeSet::new();
    for entry in entries(kind, content) {
        let range = entry.states();
        if let Some(of) = &of {
            let start = of.partition_point(|&state| state < range.start);
            if of.get(start).is_none_or(|&state| state >= range.end) {
                continue;
            }
        }
        let when = match entry_when(&fields.when, &entry, namespace, content, &mut hit)? {
            Ok(when) => when,
            Err(reason) => {
                why.get_or_insert(reason);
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
    // A value no block or item it looked at has is a mistake, even in a
    // list where others match.
    for (name, condition) in &fields.when {
        for pattern in patterns(condition).0.values() {
            if !hit.contains(&(name.as_str(), pattern.as_str())) {
                return Err(format!(
                    "`when`: no {noun} it takes has a `{name}` of `{pattern}`"
                ));
            }
        }
    }
    Ok(out)
}

/// Whether a matcher's object form names its blocks or items by the right
/// key: `block` for blocks, `item` for items.
fn check_key(fields: &MatchFields, kind: Kind) -> Result<(), String> {
    if fields.of.is_some() && fields.item != (kind == Kind::Item) {
        let (wrong, right) = match kind {
            Kind::Block => ("item", "block"),
            Kind::Item => ("block", "item"),
        };
        return Err(format!(
            "a matcher of {}s names them with `{right}`, not `{wrong}`",
            kind.noun()
        ));
    }
    Ok(())
}

fn patterns(condition: &Condition) -> (&OneOrMany, bool) {
    match condition {
        Condition::Is(patterns) => (patterns, false),
        Condition::Not(not) => (&not.not, true),
    }
}

/// `when` worked out for one block or item: for each property it names,
/// which of its values match. Lenient, as one of many a matcher looks
/// at: values it doesn't have are left out of a list or a `not`. `Ok(Err)`
/// says why none of its states can match (it lacks a property, or has
/// none of the values asked for); `Err` is a mistake whatever it is (a
/// material that isn't one). `hit` gets each value it has.
fn entry_when<'a>(
    when: &'a BTreeMap<String, Condition>,
    entry: &Entry,
    namespace: &str,
    content: &Content,
    hit: &mut BTreeSet<(&'a str, &'a str)>,
) -> Result<Result<EntryWhen, String>, String> {
    let mut out = Vec::new();
    // Every property is looked at, so `hit` has each value it has, even
    // past one that rules it out.
    let mut why = None;
    for (name, condition) in when {
        let Some(p) = entry.properties.iter().position(|q| &q.name == name) else {
            why.get_or_insert_with(|| format!("`{}` has no property `{name}`", entry.id));
            continue;
        };
        let property = &entry.properties[p];
        let (patterns, negate) = patterns(condition);
        if patterns.values().is_empty() {
            return Err(format!("`when`: `{name}` lists no values"));
        }
        let mut mask = vec![false; property.values.len()];
        for pattern in patterns.values() {
            let hits = pattern_matches(property, pattern, namespace, content)
                .map_err(|error| format!("`when`: `{name}`: {error}"))?;
            if hits.iter().any(|&h| h) {
                hit.insert((name.as_str(), pattern.as_str()));
            }
            for (m, h) in mask.iter_mut().zip(hits) {
                *m |= h;
            }
        }
        if negate {
            mask.iter_mut().for_each(|m| *m = !*m);
        }
        if !mask.contains(&true) {
            why.get_or_insert_with(|| {
                format!(
                    "`{}` has no `{name}` of `{}`",
                    entry.id,
                    patterns.values().join("`, `")
                )
            });
        }
        out.push((p, mask));
    }
    Ok(match why {
        Some(why) => Err(why),
        None => Ok(EntryWhen(out)),
    })
}

/// A `when` for one block or item: property index and which of its
/// values match.
struct EntryWhen(Vec<(usize, Vec<bool>)>);

impl EntryWhen {
    fn matches(&self, index: &[usize]) -> bool {
        self.0.iter().all(|(p, values)| values[index[*p]])
    }
}

/// Whether block state `state` is one `def` matches, worked out for that
/// state alone (as a script asks): unlike [`block_states`], naming a
/// block, tag or value no one has isn't an error, it just doesn't match.
pub fn block_matches(
    def: &MatcherDef,
    namespace: &str,
    content: &Content,
    state: BlockState,
) -> Result<bool, String> {
    matches(def, Kind::Block, namespace, content, state.0 as u32)
}

/// Whether item state `item` is one `def` matches, as [`block_matches`].
pub fn item_matches(
    def: &MatcherDef,
    namespace: &str,
    content: &Content,
    item: ItemState,
) -> Result<bool, String> {
    matches(def, Kind::Item, namespace, content, item.0)
}

fn entry_of_state(kind: Kind, state: u32, content: &Content) -> Option<Entry<'_>> {
    Some(match kind {
        Kind::Block => Entry::from(&content.blocks[content.states.get(state as usize)?.block]),
        Kind::Item => Entry::from(&content.items[content.item_states.get(state as usize)?.item]),
    })
}

fn matches(
    def: &MatcherDef,
    kind: Kind,
    namespace: &str,
    content: &Content,
    state: u32,
) -> Result<bool, String> {
    let Some(entry) = entry_of_state(kind, state, content) else {
        return Ok(false);
    };
    Ok(match def {
        MatcherDef::Id(id) => match id.strip_prefix('#') {
            Some(tag) => entry.tags.iter().any(|t| t == tag),
            None => qualify(id, namespace)? == entry.id,
        },
        MatcherDef::Any(list) => {
            for def in list {
                if matches(def, kind, namespace, content, state)? {
                    return Ok(true);
                }
            }
            false
        }
        MatcherDef::Not(def) => !matches(def, kind, namespace, content, state)?,
        MatcherDef::Fields(fields) => {
            check_key(fields, kind)?;
            if let Some(of) = &fields.of
                && !matches(of, kind, namespace, content, state)?
            {
                return Ok(false);
            }
            let Ok(when) = entry_when(
                &fields.when,
                &entry,
                namespace,
                content,
                &mut BTreeSet::new(),
            )?
            else {
                return Ok(false);
            };
            let index = index_of(entry.properties, (state - entry.first) as usize);
            // A material no mod has is one nothing's made of.
            let made_of = match &fields.materials {
                Some(materials) => Materials::lenient(materials, namespace)?.any_of(
                    entry.properties,
                    &index,
                    content,
                ),
                None => true,
            };
            when.matches(&index) && made_of
        }
    })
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

    /// The materials named, whether any mod has them or not.
    fn lenient(materials: &OneOrMany, namespace: &str) -> Result<Self, String> {
        let (mut ids, mut tags) = (Vec::new(), Vec::new());
        for entry in materials.values() {
            match entry.strip_prefix('#') {
                Some(tag) => tags.push(tag.to_owned()),
                None => ids.push(qualify(entry, namespace)?),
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
