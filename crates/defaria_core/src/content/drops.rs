//! What breaking a block gives: its `drops`, items each with a count (or a
//! range) and a chance, in the states a `when` matches, some only with a
//! `tool` (see "Drops" in `docs/modding.md`). Worked out once every item is in, into each
//! state's [`State::drops`](super::State::drops); a block without `drops`
//! gives its own item, as [`item_for_block`](crate::game_mode::item_for_block)
//! finds it.

use std::collections::HashMap;

use bevy::reflect::Reflect;

use super::{
    BlockState, BlockTool, Content, Item, ItemState,
    bake::{When, check_some_tool, needed_tool},
    index_of, qualify,
    schema::{CountDef, DropDef},
};
use crate::{machine::SLOT_SIZE, perlin::splitmix64};

/// Some of an item, by chance: what a block drops (one of a state's
/// drops) or a recipe gives. `min` to `max` of `item`, `chance` of the
/// time.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ItemOutput {
    pub item: ItemState,
    pub min: u32,
    pub max: u32,
    /// Over 0, at most 1.
    pub chance: f32,
}

impl ItemOutput {
    /// Exactly `count` of `item`, always.
    pub fn exactly(item: ItemState, count: u32) -> Self {
        Self {
            item,
            min: count,
            max: count,
            chance: 1.0,
        }
    }

    /// How many it surely gives: its least, if it always comes.
    pub fn sure(&self) -> u32 {
        if self.chance >= 1.0 { self.min } else { 0 }
    }

    /// Whether it's always the same: no chance or range.
    pub fn is_fixed(&self) -> bool {
        self.chance >= 1.0 && self.min == self.max
    }

    /// How many it drops this time, rolled from `rng` (a SplitMix64
    /// state): none when the chance fails.
    pub fn roll(&self, rng: &mut u64) -> u32 {
        if self.chance < 1.0 {
            // 24 bits are as fine as an f32 tells apart.
            let roll = (splitmix64(rng) >> 40) as f32 / (1u64 << 24) as f32;
            if roll >= self.chance {
                return 0;
            }
        }
        if self.max > self.min {
            self.min + (splitmix64(rng) % (self.max - self.min + 1) as u64) as u32
        } else {
            self.min
        }
    }
}

/// One of a block's `drops`, in a state it drops in.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockDrop {
    pub output: ItemOutput,
    /// The tool it takes to get it, if any.
    pub tool: Option<BlockTool>,
    /// Skip the drop with this tool, instead of requiring it.
    pub unless_tool: Option<BlockTool>,
}

impl BlockDrop {
    /// Whether breaking the block with `held` in hand can give it.
    pub(super) fn comes_with(&self, content: &Content, held: Option<ItemState>) -> bool {
        let matches = |needs: &BlockTool| {
            held.and_then(|item| content.tool(item))
                .is_some_and(|tool| tool.works(needs))
        };
        self.tool.as_ref().is_none_or(matches) && !self.unless_tool.as_ref().is_some_and(matches)
    }
}

/// Why an item output names no state of its item.
pub(super) enum StateMiss {
    /// It names a property the item hasn't got.
    Property(String),
    /// It names a value the property hasn't got.
    Value(String),
}

impl StateMiss {
    pub(super) fn why(self) -> String {
        match self {
            StateMiss::Property(why) | StateMiss::Value(why) => why,
        }
    }
}

/// The state of `item` with these property values, the rest at their
/// defaults: what a block drops or a recipe gives. A material is named by
/// its id, which in `namespace`'s own files can leave out the mod.
pub(super) fn item_state(
    item: &Item,
    values: &[(&str, String)],
    namespace: &str,
) -> Result<ItemState, StateMiss> {
    let mut pairs = Vec::new();
    for (name, value) in values {
        let property = item
            .properties
            .iter()
            .find(|p| &p.name == name)
            .ok_or_else(|| {
                StateMiss::Property(format!("item `{}` has no property `{name}`", item.id))
            })?;
        let value = (property.qualified(value, namespace)).map_err(StateMiss::Property)?;
        if !property.values.contains(&value) {
            return Err(StateMiss::Value(format!(
                "item `{}` has no `{name}` of `{value}`",
                item.id
            )));
        }
        pairs.push((*name, value));
    }
    let pairs: Vec<(&str, &str)> = pairs.iter().map(|(n, v)| (*n, v.as_str())).collect();
    Ok(item.state(&pairs).expect("every value checked"))
}

/// A count's least and most: 1 to a slot's worth, a range's least maybe 0.
pub(super) fn count_range(count: Option<CountDef>) -> Result<(u32, u32), String> {
    let (min, max) = match count {
        None => (1, 1),
        Some(CountDef::Fixed(n)) => (n, n),
        Some(CountDef::Range(min, max)) => (min, max),
    };
    if max == 0 || max > SLOT_SIZE {
        return Err(format!("`count` is {max}; give 1 to {SLOT_SIZE}"));
    }
    if min > max {
        return Err(format!(
            "`count` is [{min}, {max}]: the least is more than the most"
        ));
    }
    Ok((min, max))
}

/// A chance: over 0 and at most 1, 1 if left out.
pub(super) fn chance(chance: Option<f32>) -> Result<f32, String> {
    let chance = chance.unwrap_or(1.0);
    if !(chance > 0.0 && chance <= 1.0) {
        return Err(format!("`chance` is {chance}; give one over 0, at most 1"));
    }
    Ok(chance)
}

/// Works out the `drops` of the block at `index` in [`Content::blocks`]
/// for each of its states, `best` being the highest level any item has of
/// each kind of tool. An error leaves it dropping its own item.
pub(super) fn bake(
    index: usize,
    defs: &[DropDef],
    namespace: &str,
    best: &HashMap<String, f32>,
    content: &mut Content,
) -> Result<(), String> {
    let block = &content.blocks[index];
    let mut whens = Vec::new();
    let mut rules = Vec::new();
    for (i, def) in defs.iter().enumerate() {
        let at = |error: String| format!("drop {}: {error}", i + 1);
        let id = qualify(&def.item, namespace).map_err(at)?;
        let item = content
            .item(&id)
            .ok_or_else(|| at(format!("no item `{id}`")))?;
        let when = When::new(&def.when, &block.properties, namespace, content)
            .map_err(|error| at(format!("`when`: {error}")))?;
        let (min, max) = count_range(def.count).map_err(at)?;
        let chance = chance(def.chance).map_err(at)?;
        if def.tool.is_some() && def.unless_tool.is_some() {
            return Err(at("choose either `tool` or `unless_tool`".into()));
        }
        let condition = |tool: &super::schema::MaterialToolDef, reason: &str| {
            let needs = needed_tool(&tool.kind, tool.level).map_err(at)?;
            check_some_tool(&needs, best).map_err(|error| at(format!("{reason}: {error}")))?;
            Ok::<_, String>(needs)
        };
        let tool = def
            .tool
            .as_ref()
            .map(|t| condition(t, "nothing gets it"))
            .transpose()?;
        let unless_tool = def
            .unless_tool
            .as_ref()
            .map(|t| condition(t, "unless_tool"))
            .transpose()?;
        whens.push(when);
        rules.push((item, min, max, chance, tool, unless_tool, i));
    }
    let mut per_state = Vec::with_capacity(block.state_count as usize);
    for offset in 0..block.state_count as usize {
        let index_values = index_of(&block.properties, offset);
        let values: Vec<(&str, &str)> = block
            .properties
            .iter()
            .zip(&index_values)
            .map(|(p, &v)| (p.name.as_str(), p.values[v].as_str()))
            .collect();
        let mut drops = Vec::new();
        for ((item, min, max, chance, tool, unless_tool, i), when) in rules.iter().zip(&whens) {
            if !when.matches(&index_values) {
                continue;
            }
            let def = &defs[*i];
            let mut pairs = Vec::new();
            for (name, value) in &def.properties {
                let value = match value.strip_prefix('{').and_then(|v| v.strip_suffix('}')) {
                    Some(property) => values
                        .iter()
                        .find(|(n, _)| *n == property)
                        .map(|(_, v)| v.to_string())
                        .ok_or_else(|| {
                            format!("drop {}: the block has no property `{property}`", i + 1)
                        })?,
                    None => value.clone(),
                };
                pairs.push((name.as_str(), value));
            }
            let state = item_state(item, &pairs, namespace)
                .map_err(|miss| format!("drop {}: {}", i + 1, miss.why()))?;
            drops.push(BlockDrop {
                output: ItemOutput {
                    item: state,
                    min: *min,
                    max: *max,
                    chance: *chance,
                },
                tool: tool.clone(),
                unless_tool: unless_tool.clone(),
            });
        }
        per_state.push(drops);
    }
    let first = content.blocks[index].first_state as usize;
    for (offset, drops) in per_state.into_iter().enumerate() {
        content.states[first + offset].drops = Some(drops);
    }
    Ok(())
}

impl Content {
    /// What breaking `state` with no tool gives, as when nobody mined it:
    /// [`Self::roll_drops_with`] nothing in hand.
    pub fn roll_drops(&self, state: BlockState, rng: &mut u64) -> Vec<(ItemState, u32)> {
        self.roll_drops_with(state, None, rng)
    }

    /// What breaking `state` with `held` in hand gives, rolled from `rng`:
    /// those of its `drops` whose tool conditions match, or its
    /// own item if it has none listed. Item and count, each item once.
    pub fn roll_drops_with(
        &self,
        state: BlockState,
        held: Option<ItemState>,
        rng: &mut u64,
    ) -> Vec<(ItemState, u32)> {
        self.drops_with(state, held, |drop| drop.roll(rng))
    }

    /// What the player must have room for even on the first hit. Optional
    /// drops and extra items in a range are rolled only on the final hit.
    pub fn guaranteed_drops(
        &self,
        state: BlockState,
        held: Option<ItemState>,
    ) -> Vec<(ItemState, u32)> {
        self.drops_with(state, held, ItemOutput::sure)
    }

    fn drops_with(
        &self,
        state: BlockState,
        held: Option<ItemState>,
        mut amount: impl FnMut(&ItemOutput) -> u32,
    ) -> Vec<(ItemState, u32)> {
        let mut out: Vec<(ItemState, u32)> = Vec::new();
        match &self.state(state).drops {
            Some(drops) => {
                let got = drops.iter().filter(|drop| drop.comes_with(self, held));
                for drop in got.map(|drop| &drop.output) {
                    let count = amount(drop);
                    if count == 0 {
                        continue;
                    }
                    match out.iter_mut().find(|(item, _)| *item == drop.item) {
                        Some((_, n)) => *n += count,
                        None => out.push((drop.item, count)),
                    }
                }
            }
            None => {
                if let Some(item) = crate::game_mode::item_for_block(self, state) {
                    out.push((item, 1));
                }
            }
        }
        out
    }

    /// The tool that breaking `state` takes to give the block itself, if
    /// `held` isn't one: leaves that only an axe keeps. `None` if it gives
    /// itself anyway, or never does.
    pub fn kept_with(&self, state: BlockState, held: Option<ItemState>) -> Option<&BlockTool> {
        // Most blocks go no further than this: the rest isn't quick.
        let drops = self.state(state).drops.as_ref()?;
        drops.iter().find(|drop| drop.tool.is_some())?;
        let own = crate::game_mode::item_for_block(self, state)?;
        let own = drops.iter().filter(|drop| drop.output.item == own);
        if own.clone().any(|drop| drop.comes_with(self, held)) {
            return None;
        }
        // Of several, one of the kind that's in hand but isn't good enough.
        let tool = held.and_then(|item| self.tool(item));
        let in_hand = |needs: &&BlockTool| tool.is_some_and(|tool| tool.is(&needs.kind));
        let mut needs = own.filter_map(|drop| drop.tool.as_ref());
        needs.clone().find(in_hand).or_else(|| needs.next())
    }
}

#[cfg(test)]
mod tests;
