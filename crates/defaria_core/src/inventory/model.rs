//! What an inventory holds: how many of each item, limited only by their
//! total weight.
//!
//! An [`Inventory`] is a component, so anything can have one: the player
//! today, and later chests and machines (on an entity for the block),
//! mobs and other players. Everything here is plain data and functions of
//! it, so the rules are the same wherever an inventory is and can be
//! tested without a game.
//!
//! - It holds [`ItemStack`]s, each some number of one item with the same
//!   [`ItemData`]: equal stacks merge, so there's one entry per kind of
//!   item, whatever the number. Nothing limits a count but weight.
//! - A fluid container (a bucket) keeps the fluid it holds in its data,
//!   so filled ones count together only with ones holding the same fluid
//!   and amount, and the fluid adds to its weight.
//! - A `unique` item (see `docs/modding.md`) is the exception: every copy
//!   is its own entry, with a count of one, as it carries data of its
//!   own (wear, say), and has a number ([`ItemData::copy`]) that says which
//!   it is: what the hotbar, a script and a client asking for one hold to.
//! - So is an item with a block's contents in it ([`ItemData::packed`]): a
//!   crate that was broken with things in it. Nothing that uses up items by
//!   their kind (a recipe, a script) takes one ([`Inventory::remove`]).
//! - With a [`Inventory::max_weight`], nothing goes in that would take the
//!   total over it.
//! - Entries are kept in the order they arrived. How they're shown (sorted,
//!   grouped, filtered) is up to the screen.

use bevy::prelude::*;

use super::packed::{Packed, fluid_weight};
use crate::{
    content::{Content, ItemState},
    fluid::FluidAmount,
};

/// What sets one copy of an item apart from another of the same state:
/// the fluid a container holds (see `fluid_container`), how worn a tool
/// is (see `durability`), a unique item's own table, which scripts
/// read and write (`item.data`), what the block it places held when it was
/// taken up, and what an item no mod defines was.
/// Stacks only merge when their data is equal (their [`ItemData::copy`] aside).
#[derive(Reflect, Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ItemData {
    /// What a fluid container holds; `None` empty (never an amount of 0).
    pub fluid: Option<FluidAmount>,
    /// How much of its durability a tool has spent, in thousandths of a
    /// use (see `durability`): 0 for a new one.
    pub wear: u32,
    /// A unique item's table, or `None` while it's still what its item
    /// starts with (`Item::data`, which [`ItemData::table`] reads).
    #[serde(with = "crate::net::flat_table")]
    pub table: Option<std::collections::BTreeMap<String, crate::block_entity::Value>>,
    /// What the block it places held when it was broken, which it holds
    /// again once it's placed: never on more than one of a stack.
    #[serde(with = "super::packed::on_the_wire")]
    pub packed: Option<std::sync::Arc<Packed>>,
    /// The name it was saved under, for an item no loaded mod defines
    /// ([`ItemState::MISSING`]): the rest is then as it was saved, to go
    /// back to the item once a mod defines it again.
    pub missing: Option<String>,
    /// Which copy of a unique item it is (or of one with something
    /// [`packed`](ItemData::packed)), given as it first goes in an
    /// inventory ([`Inventory::add`]): what a hotbar slot, a script's
    /// handle and a client asking for it name it by, however the inventory
    /// changes around it. Clients are told it. Never saved, and not part of
    /// what it's equal to.
    pub copy: Option<u64>,
}

impl PartialEq for ItemData {
    fn eq(&self, other: &Self) -> bool {
        self.fluid == other.fluid
            && self.wear == other.wear
            && self.table == other.table
            && self.packed == other.packed
            && self.missing == other.missing
    }
}

impl Eq for ItemData {}

/// The next [`ItemData::copy`].
static NEXT_COPY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl ItemData {
    /// What an item no loaded mod defines is shown as: the name it was
    /// saved under, and the fluid it held.
    pub fn missing_name(&self) -> Option<String> {
        let name = self.missing.as_ref()?;
        Some(match &self.fluid {
            Some(held) => format!("{name} of {}", held.fluid),
            None => name.clone(),
        })
    }

    /// Data holding `amount` of `fluid`, or nothing for none.
    pub fn holding(fluid: &str, amount: u64) -> Self {
        Self {
            fluid: (amount > 0).then(|| FluidAmount {
                fluid: fluid.to_owned(),
                amount,
            }),
            ..default()
        }
    }

    /// Sets a unique `item`'s table: none of its own if it's what its item
    /// starts with, so a copy only has one when it differs.
    pub fn set_table(
        &mut self,
        content: &Content,
        item: ItemState,
        table: std::collections::BTreeMap<String, crate::block_entity::Value>,
    ) {
        let own = content
            .item_of(item)
            .is_none_or(|def| def.data != table)
            .then_some(table);
        if self.table != own {
            self.table = own;
        }
    }

    /// Whether setting `table` (as [`ItemData::set_table`] would) changes
    /// anything.
    pub fn table_differs(
        &self,
        content: &Content,
        item: ItemState,
        table: &std::collections::BTreeMap<String, crate::block_entity::Value>,
    ) -> bool {
        self.table(content, item) != Some(table)
    }

    /// A unique `item`'s table: its own, or what its item starts with.
    pub fn table<'a>(
        &'a self,
        content: &'a Content,
        item: ItemState,
    ) -> Option<&'a std::collections::BTreeMap<String, crate::block_entity::Value>> {
        self.table
            .as_ref()
            .or_else(|| content.item_of(item).map(|item| &item.data))
    }

    /// What this data adds to one item's weight: its fluid,
    /// at the fluid's block's weight per full block, and all that's packed
    /// in it. A missing item weighs nothing, whatever it holds.
    pub fn weight(&self, content: &Content) -> f32 {
        if self.missing.is_some() {
            return 0.0;
        }
        let fluid = (self.fluid.as_ref())
            .map_or(0.0, |held| fluid_weight(content, &held.fluid, held.amount));
        fluid + (self.packed.as_ref()).map_or(0.0, |packed| packed.about.weight)
    }
}

/// Some number of one item state, all with the same data.
#[derive(Reflect, Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ItemStack {
    pub item: ItemState,
    pub data: ItemData,
    /// At least 1 in an inventory.
    pub count: u32,
}

impl ItemStack {
    pub fn new(item: ItemState, count: u32) -> Self {
        Self {
            item,
            data: ItemData::default(),
            count,
        }
    }

    /// One of `item`.
    pub fn one(item: ItemState) -> Self {
        Self::new(item, 1)
    }

    /// What one of it weighs, with what it holds.
    pub fn weight_each(&self, content: &Content) -> f32 {
        item_weight(content, self.item) + self.data.weight(content)
    }

    /// What this many of it weigh.
    pub fn weight(&self, content: &Content) -> f32 {
        self.weight_each(content) * self.count as f32
    }

    /// Whether it's an entry of its own wherever it is, one to a slot: a
    /// unique item's, or one with something packed in it.
    pub fn is_alone(&self, content: &Content) -> bool {
        self.is_loaded() || is_unique(content, self.item)
    }

    /// Whether `other` is the same kind: they count together, unless each
    /// [is alone](ItemStack::is_alone).
    pub fn same_kind(&self, other: &ItemStack) -> bool {
        self.item == other.item && self.data == other.data
    }

    /// Whether this is what `wanted` names: that very copy if it has a
    /// number ([`ItemData::copy`]), whatever's become of it since, or else
    /// one of the same kind.
    pub fn is(&self, wanted: &ItemStack) -> bool {
        match wanted.data.copy {
            Some(copy) => self.data.copy == Some(copy),
            None => self.same_kind(wanted),
        }
    }

    /// Whether it has something packed in it (`inventory::packed`), so it's
    /// never used up, spent or made into something else.
    pub fn is_loaded(&self) -> bool {
        self.data.packed.is_some()
    }

    /// Whether it's as its item is made: not worn, filled, charged or with
    /// anything packed in it. Recipes, by hand or in a machine, take only
    /// those, since what they make would have none of it.
    pub fn is_plain(&self) -> bool {
        self.data == ItemData::default()
    }

    /// Whether it's what a client, which isn't told what's packed in items
    /// but only what that's about, has as `seen`.
    pub fn looks_like(&self, seen: &ItemStack) -> bool {
        let ItemData {
            fluid,
            wear,
            table,
            packed,
            missing,
            copy: _,
        } = &self.data;
        let other = &seen.data;
        self.item == seen.item
            && (fluid, wear, table, missing)
                == (&other.fluid, &other.wear, &other.table, &other.missing)
            && packed.as_ref().map(|packed| &packed.about)
                == other.packed.as_ref().map(|packed| &packed.about)
    }

    /// Whether the two are equal and the same copy: what shows one, or
    /// tells a client of it, goes by.
    pub fn identical(&self, other: &ItemStack) -> bool {
        self == other && self.data.copy == other.data.copy
    }
}

/// What's in a hand: a kind of item, and which copy of a unique one
/// ([`ItemData::copy`]).
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Held {
    pub item: ItemState,
    /// `None` for an item that isn't unique, or in creative one the player
    /// has none of.
    pub copy: Option<u64>,
}

impl From<&ItemStack> for Held {
    fn from(stack: &ItemStack) -> Self {
        Self {
            item: stack.item,
            copy: stack.data.copy,
        }
    }
}

/// What one `item` weighs.
pub fn item_weight(content: &Content, item: ItemState) -> f32 {
    content.item_state(item).map_or(0.0, |info| info.weight)
}

/// Whether every copy of `item` is its own entry.
pub fn is_unique(content: &Content, item: ItemState) -> bool {
    content.item_of(item).is_some_and(|item| item.unique)
}

/// Items and how many of each, optionally capped by weight.
#[derive(
    Component, Reflect, Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize,
)]
#[reflect(Component)]
pub struct Inventory {
    entries: Vec<ItemStack>,
    /// The most its items may weigh together. `None` for no
    /// limit.
    pub max_weight: Option<f32>,
}

impl Inventory {
    /// An empty inventory with no weight limit.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_max_weight(mut self, max_weight: f32) -> Self {
        self.max_weight = Some(max_weight);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Every entry, in the order they arrived.
    pub fn entries(&self) -> &[ItemStack] {
        &self.entries
    }

    /// What everything in it weighs.
    pub fn weight(&self, content: &Content) -> f32 {
        self.entries.iter().map(|stack| stack.weight(content)).sum()
    }

    /// How many of `item` it has, in all its entries (of any data).
    pub fn count(&self, item: ItemState) -> u32 {
        self.entries
            .iter()
            .filter(|stack| stack.item == item)
            .fold(0, |sum: u32, stack| sum.saturating_add(stack.count))
    }

    /// Whether it has the very same entries as `other`, in order, copies'
    /// numbers included, and the same limit.
    pub fn identical(&self, other: &Inventory) -> bool {
        self.max_weight == other.max_weight
            && self.entries.len() == other.entries.len()
            && (self.entries.iter().zip(&other.entries)).all(|(a, b)| a.identical(b))
    }

    /// How many of what `kind` names it has ([`ItemStack::is`]).
    pub fn count_kind(&self, kind: &ItemStack) -> u32 {
        self.entries
            .iter()
            .filter(|stack| stack.is(kind))
            .fold(0, |sum: u32, stack| sum.saturating_add(stack.count))
    }

    /// How many it has of what `seen` names that are still as `seen` was,
    /// by all a client's told of them ([`ItemStack::looks_like`]): for one
    /// that names a copy, none if that's changed since.
    pub fn count_unchanged(&self, seen: &ItemStack) -> u32 {
        (self.entries.iter())
            .filter(|stack| stack.is(seen) && stack.looks_like(seen))
            .fold(0, |sum: u32, stack| sum.saturating_add(stack.count))
    }

    /// How much more weight its weight limit lets in, with a little
    /// slack so float error doesn't refuse something that fits exactly:
    /// a millionth of the limit, which summing weights like 0.2 and 0.05
    /// up to it can be off by, and far less than anything weighs.
    /// `None` without a limit.
    pub fn spare_weight(&self, content: &Content) -> Option<f32> {
        Some(Self::spare_of(self.max_weight?, self.weight(content)))
    }

    /// How much weight to free for a delivery, or `None` if it fits.
    /// Refunds can put the player over the limit. In that case freeing
    /// just the delivery's weight wouldn't be enough.
    pub fn weight_to_free(&self, content: &Content, delivery: f32) -> Option<f32> {
        let max = self.max_weight?;
        let carried = self.weight(content);
        let spare = Self::spare_of(max, carried);
        (delivery > spare).then_some(delivery - spare + (carried - max).max(0.0))
    }

    /// How much more goes in what holds `weight` of `max`, with a little
    /// over for rounding.
    pub(crate) fn spare_of(max: f32, weight: f32) -> f32 {
        (max - weight).max(0.0) + max.max(1.0) * 1e-6
    }

    /// How many more of `kind`'s item with its data its weight limit lets
    /// in: unlimited (`u32::MAX`) without a limit or for weightless items.
    pub fn room_for(&self, content: &Content, kind: &ItemStack) -> u32 {
        Self::room_in(self.spare_weight(content), kind.weight_each(content))
    }

    /// How many weighing `each` go in `spare`, an inventory's
    /// [`Inventory::spare_weight`]: [`Inventory::room_for`] for many kinds
    /// at once, without weighing the inventory again for each.
    pub fn room_in(spare: Option<f32>, each: f32) -> u32 {
        match spare {
            Some(spare) if each > 0.0 => (spare / each).floor().min(u32::MAX as f32) as u32,
            _ => u32::MAX,
        }
    }

    /// Puts as much of `stack` in as the weight limit allows, counted with
    /// what's there of the same kind (or, for a unique item, an entry per
    /// copy). Returns what didn't fit, if anything.
    pub fn add(&mut self, content: &Content, mut stack: ItemStack) -> Option<ItemStack> {
        let unique = stack.is_alone(content);
        let allowed = self.accepted_count(content, &stack, unique);
        let refused = stack.count - allowed;
        if allowed > 0 {
            if unique {
                for _ in 0..allowed {
                    let mut one = ItemStack {
                        count: 1,
                        ..stack.clone()
                    };
                    // Each copy its own, the first keeping one it had.
                    if one.data.copy.is_none() || self.copy(one.data.copy.unwrap()).is_some() {
                        one.data.copy =
                            Some(NEXT_COPY.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
                    }
                    self.entries.push(one);
                }
            } else if let Some(existing) = self
                .entries
                .iter_mut()
                .find(|there| there.same_kind(&stack))
            {
                existing.count += allowed;
            } else {
                let mut new = ItemStack {
                    count: allowed,
                    ..stack.clone()
                };
                new.data.copy = None;
                self.entries.push(new);
            }
        }
        stack.count = refused;
        (refused > 0).then_some(stack)
    }

    /// The unique copy [`ItemData::copy`] names, if it's still here.
    pub fn copy(&self, copy: u64) -> Option<&ItemStack> {
        self.entries
            .iter()
            .find(|stack| stack.data.copy == Some(copy))
    }

    /// The unique copy [`ItemData::copy`] names, to change in place
    /// (where it is, and which copy it is, stay as they are). Only for
    /// what doesn't change its weight, such as a tool's wear.
    pub fn copy_mut(&mut self, copy: u64) -> Option<&mut ItemStack> {
        self.entries
            .iter_mut()
            .find(|stack| stack.data.copy == Some(copy))
    }

    /// Whether the copy [`ItemData::copy`] names has something packed in it.
    pub fn is_loaded(&self, copy: u64) -> bool {
        self.copy(copy).is_some_and(ItemStack::is_loaded)
    }

    /// Takes the unique copy [`ItemData::copy`] names out. Returns whether
    /// it was here.
    pub fn remove_copy(&mut self, copy: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|stack| stack.data.copy != Some(copy));
        self.entries.len() != before
    }

    /// The latest entry of `item`: which a hotbar slot naming only the
    /// kind means (see [`Hotbar::held`](crate::hotbar::Hotbar::held)).
    pub fn latest(&self, item: ItemState) -> Option<&ItemStack> {
        self.entries.iter().rev().find(|stack| stack.item == item)
    }

    /// Sets the table of unique copy `copy` (its data's; see
    /// [`ItemData::table`]): none of its own if it's what its item starts
    /// with. Returns whether the copy is still here.
    pub fn set_table(
        &mut self,
        content: &Content,
        copy: u64,
        table: std::collections::BTreeMap<String, crate::block_entity::Value>,
    ) -> bool {
        let Some(stack) = (self.entries.iter_mut()).find(|stack| stack.data.copy == Some(copy))
        else {
            return false;
        };
        stack.data.set_table(content, stack.item, table);
        true
    }

    /// Whether all of `stack` would fit.
    pub fn fits(&self, content: &Content, stack: &ItemStack) -> bool {
        self.accepted_count(content, stack, stack.is_alone(content)) == stack.count
    }

    fn accepted_count(&self, content: &Content, stack: &ItemStack, unique: bool) -> u32 {
        let mut allowed = stack.count.min(self.room_for(content, stack));
        // A count can't go past what a u32 holds; the rest doesn't fit.
        if !unique && let Some(existing) = self.entries.iter().find(|there| there.same_kind(stack))
        {
            allowed = allowed.min(u32::MAX - existing.count);
        }
        allowed
    }

    /// How many of `item` can be used up: all it has ([`Inventory::count`])
    /// but those with something packed in them, which would be lost.
    pub fn spare(&self, item: ItemState) -> u32 {
        (self.entries.iter())
            .filter(|stack| stack.item == item && !stack.is_loaded())
            .fold(0, |sum: u32, stack| sum.saturating_add(stack.count))
    }

    /// Takes `count` of `item` out (of any data, the latest entries first),
    /// or nothing at all if it doesn't have that many to spare
    /// ([`Inventory::spare`]). Returns whether it did.
    pub fn remove(&mut self, item: ItemState, count: u32) -> bool {
        if self.spare(item) < count {
            return false;
        }
        let mut left = count;
        for stack in self.entries.iter_mut().rev() {
            if left == 0 {
                break;
            }
            if stack.item == item && !stack.is_loaded() {
                let taken = stack.count.min(left);
                stack.count -= taken;
                left -= taken;
            }
        }
        self.entries.retain(|stack| stack.count > 0);
        true
    }

    /// Changes the data of one copy like `kind` to `data` (what a fluid
    /// container holds, say), whatever that does to the weight: the caller
    /// keeps within the limit (see [`Inventory::spare_weight`]). Refusing
    /// would lose the copy. Returns whether it had one to change.
    pub fn replace_data(&mut self, content: &Content, kind: &ItemStack, data: ItemData) -> bool {
        if !self.remove_kind(kind, 1) {
            return false;
        }
        let limit = self.max_weight.take();
        let changed = ItemStack {
            item: kind.item,
            data,
            count: 1,
        };
        let refused = self.add(content, changed);
        self.max_weight = limit;
        debug_assert!(refused.is_none(), "with no limit, one always fits");
        true
    }

    /// Uses up one of `held`'s item: that copy, or without one the latest
    /// there is, but not one with something packed in it. Returns whether
    /// it did.
    pub fn remove_held(&mut self, held: Held) -> bool {
        match held.copy {
            Some(copy) if self.is_loaded(copy) => false,
            Some(copy) => self.remove_copy(copy),
            None => self.remove(held.item, 1),
        }
    }

    /// Takes up to `count` of what `wanted` names out ([`ItemStack::is`]),
    /// as it is here rather than as whoever wants it says.
    pub fn take(&mut self, wanted: &ItemStack, count: u32) -> Option<ItemStack> {
        let there = self.entries.iter().find(|stack| stack.is(wanted))?.clone();
        let count = count.min(self.count_kind(&there));
        (count > 0 && self.remove_kind(&there, count)).then_some(ItemStack { count, ..there })
    }

    /// Takes `count` of what `kind` names out ([`ItemStack::is`]), the
    /// latest entries first, or nothing at all if it doesn't have that
    /// many. Returns whether it did.
    pub fn remove_kind(&mut self, kind: &ItemStack, count: u32) -> bool {
        if self.count_kind(kind) < count {
            return false;
        }
        let mut left = count;
        for stack in self.entries.iter_mut().rev() {
            if left == 0 {
                break;
            }
            if stack.is(kind) {
                let taken = stack.count.min(left);
                stack.count -= taken;
                left -= taken;
            }
        }
        self.entries.retain(|stack| stack.count > 0);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::fixture;

    fn item(id: &str) -> ItemState {
        fixture().default_item(id).unwrap()
    }

    #[test]
    fn counts_of_one_kind_share_an_entry_without_limit() {
        let content = fixture();
        let (stone, dirt) = (item("fixture:stone"), crate::content::dirt_item());
        let mut inventory = Inventory::new();
        assert_eq!(inventory.add(content, ItemStack::new(stone, 10)), None);
        assert_eq!(inventory.add(content, ItemStack::new(dirt, 3)), None);
        assert_eq!(inventory.add(content, ItemStack::new(stone, 100_000)), None);
        assert_eq!(inventory.entries().len(), 2);
        assert_eq!(inventory.count(stone), 100_010);
        assert_eq!(inventory.entries()[1], ItemStack::new(dirt, 3));
    }

    #[test]
    fn unique_items_are_an_entry_each() {
        let content = fixture();
        let pickaxe = item("fixture:pickaxe");
        assert!(is_unique(content, pickaxe));
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(pickaxe, 3));
        assert_eq!(inventory.entries().len(), 3);
        assert!(inventory.entries().iter().all(|stack| stack.count == 1));
        assert_eq!(inventory.count(pickaxe), 3);
        assert!(inventory.remove(pickaxe, 2));
        assert_eq!(inventory.entries().len(), 1);
    }

    /// A copy is found and taken by its number, wherever it is among
    /// others just like it and however it's changed since; one that's gone
    /// is never another. A kind without a number is any of them.
    #[test]
    fn a_copy_is_found_by_its_number() {
        let content = fixture();
        let pickaxe = item("fixture:pickaxe");
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(pickaxe, 3));
        let numbers: Vec<_> = (inventory.entries().iter())
            .map(|stack| stack.data.copy.unwrap())
            .collect();
        let seen = inventory.entries()[0].clone();
        inventory.copy_mut(numbers[0]).unwrap().data.wear = 7;
        assert_eq!(inventory.count_kind(&seen), 1);
        let taken = inventory.take(&seen, 5).unwrap();
        assert_eq!((taken.count, taken.data.wear), (1, 7), "as it is now");
        assert_eq!(inventory.take(&seen, 1), None);
        assert_eq!(inventory.count(pickaxe), 2);
        assert!(!inventory.remove_held(Held::from(&seen)));
        let middle = Held {
            item: pickaxe,
            copy: Some(numbers[1]),
        };
        assert!(inventory.remove_held(middle));
        assert_eq!(inventory.entries()[0].data.copy, Some(numbers[2]));
        assert!(inventory.take(&ItemStack::one(pickaxe), 1).is_some());
        assert!(inventory.is_empty());
    }

    /// Light things with weights a float can't hold exactly (0.2, 0.05)
    /// fill a limit to the last one, one at a time.
    #[test]
    fn light_things_fill_the_limit_exactly() {
        let content = fixture();
        for (id, fits) in [("fixture:leaves", 2500), ("fixture:tuft", 10_000)] {
            let light = item(id);
            let each = item_weight(content, light);
            let mut inventory = Inventory::new().with_max_weight(500.0);
            let mut added = 0;
            while inventory.add(content, ItemStack::one(light)).is_none() {
                added += 1;
                assert!(added <= fits, "{id}: more than fit");
            }
            assert_eq!(added, fits, "{id} weighs {each}");
        }
    }

    #[test]
    fn nothing_goes_over_the_weight_limit() {
        let content = fixture();
        let stone = item("fixture:stone");
        let each = item_weight(content, stone);
        assert!(each > 0.0);
        let mut inventory = Inventory::new().with_max_weight(each * 5.0);
        // Five fit exactly; the other three come back.
        assert_eq!(
            inventory.add(content, ItemStack::new(stone, 8)),
            Some(ItemStack::new(stone, 3))
        );
        assert_eq!(inventory.count(stone), 5);
        assert!((inventory.weight(content) - each * 5.0).abs() < 1e-3);
        assert_eq!(inventory.room_for(content, &ItemStack::one(stone)), 0);
        assert!(!inventory.fits(content, &ItemStack::one(stone)));
        // Taking some out makes room again.
        assert!(inventory.remove(stone, 2));
        assert_eq!(inventory.room_for(content, &ItemStack::one(stone)), 2);
    }

    #[test]
    fn removing_needs_enough() {
        let content = fixture();
        let stone = item("fixture:stone");
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(stone, 5));
        assert!(!inventory.remove(stone, 8));
        assert_eq!(inventory.count(stone), 5);
        assert!(inventory.remove(stone, 5));
        assert!(inventory.is_empty());
    }

    #[test]
    fn removing_a_kind() {
        let content = fixture();
        let stone = item("fixture:stone");
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(stone, 3));
        let kind = ItemStack::one(stone);
        assert_eq!(inventory.count_kind(&kind), 3);
        assert!(!inventory.remove_kind(&kind, 4));
        assert!(inventory.remove_kind(&kind, 2));
        assert_eq!(inventory.count_kind(&kind), 1);
        assert!(inventory.remove_kind(&kind, 1));
        assert!(inventory.is_empty());
    }

    /// A count stops at what a u32 holds rather than overflowing.
    #[test]
    fn counts_stop_at_the_largest_number() {
        let content = fixture();
        let stone = item("fixture:stone");
        let mut inventory = Inventory::new();
        assert_eq!(
            inventory.add(content, ItemStack::new(stone, u32::MAX - 5)),
            None
        );
        assert!(inventory.fits(content, &ItemStack::new(stone, 5)));
        assert!(!inventory.fits(content, &ItemStack::new(stone, 6)));
        assert_eq!(
            inventory.add(content, ItemStack::new(stone, 10)),
            Some(ItemStack::new(stone, 5))
        );
        assert_eq!(inventory.count(stone), u32::MAX);
    }
}
