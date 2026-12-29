//! What a block held, taken up with it: a crate's items, a furnace's fuel
//! and half-done smelt, a tank's fluid, whatever the parts of its block
//! entity keep ([`BlockEntityPart::taking`]).
//!
//! A block that's broken into its own item with something in its block
//! entity gives an item with that [`Packed`] in it
//! ([`ItemData::packed`]), and placing the item puts it back. The item is
//! an entry of its own wherever it is, numbered like a unique item's
//! copies ([`ItemData::copy`]), since what it holds is its own.
//!
//! - It weighs what's in it as well as itself, all the way down.
//! - A container (an item whose block has slots) is a level: a crate in a
//!   crate is two. How deep they go is each machine's `nesting`, at most
//!   [`MAX_NESTING`], which a slot group checks of all that's put in it
//!   ([`SlotGroup::slot_size`]).
//! - Only the server has the contents themselves. Clients are sent
//!   [`About`]: the weight, the levels and what's inside, added up.
//!
//! What's kept is a block entity's saved form ([`BlockEntityData`]), named
//! by the block it was, so something else that can be taken up with what
//! it carries can keep its own beside it.
//!
//! [`BlockEntityPart::taking`]: crate::block_entity::BlockEntityPart::taking
//! [`ItemData::packed`]: super::model::ItemData::packed
//! [`ItemData::copy`]: super::model::ItemData::copy
//! [`SlotGroup::slot_size`]: crate::machine::SlotGroup::slot_size

use std::collections::BTreeMap;

use bevy::prelude::*;

use super::ItemStack;
use crate::{
    block_entity::{BlockEntityData, BlockEntityPart, DATA_KEY, SavedPart, Taking, Value},
    content::{BlockState, Content, FULL_FLUID, ItemState},
    machine::{Burning, EnergyBuffer, Slots, Tanks, sides::Sides},
    recipe::RecipeProgress,
};

/// The most levels of containers there can be, one in another: what a
/// saved chunk has room for (`MAX_SAVED_DEPTH`), and a machine's `nesting`
/// unless it says less.
pub const MAX_NESTING: u32 = 3;

/// What a block held when it was taken up. Two are the same if they hold
/// the same; a client's have no contents, and go by what it's told of them.
#[derive(Reflect, Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Packed {
    /// Its block entity, as it's saved. Only on the server.
    #[serde(skip)]
    pub contents: BlockEntityData,
    pub about: About,
}

impl Eq for Packed {}

/// What's known of what an item holds without opening it.
#[derive(Reflect, Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct About {
    /// What all of it weighs.
    pub weight: f32,
    /// How many levels of containers are inside: 1 for a crate with only
    /// an empty crate in it.
    pub levels: u32,
    /// Every kind of item inside, and inside what's inside, with how many
    /// in all, the most first.
    pub items: Vec<Inside>,
    /// Every fluid inside, by its block's id, in thousandths of a block:
    /// in its tanks and in containers of it.
    pub fluids: Vec<(String, u64)>,
    /// The energy stored in it, in joules.
    pub energy: u64,
    /// It, or something inside it, is partway through a recipe, whose
    /// ingredients it has taken: they're in no slot, so nothing else here
    /// has them.
    pub working: bool,
    /// Its sides were set with a wrench. It goes along with it, but isn't
    /// something it holds.
    pub sides: bool,
    /// It has something that nothing else here says: data its script keeps,
    /// or a fire that's lit.
    pub own: bool,
    /// It, or something inside it, is of a block no loaded mod defines, so
    /// there may be more in it than this says.
    pub unknown: bool,
}

/// Some number of one kind of item inside another.
#[derive(Reflect, Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Inside {
    pub item: ItemState,
    /// The name it's kept under, for an item no loaded mod defines.
    pub missing: Option<String>,
    pub count: u64,
}

impl About {
    /// Nothing but its sides, as set with a wrench.
    pub fn is_only_sides(&self) -> bool {
        self.sides && !self.working && !self.own && self.is_bare()
    }

    /// No items, fluid or charge, nor anything that may be some. It may
    /// still be `working`, or have `sides` or something of its `own`.
    pub fn is_bare(&self) -> bool {
        self.items.is_empty() && self.fluids.is_empty() && self.energy == 0 && !self.unknown
    }

    /// How many items are inside, of every kind.
    pub fn count(&self) -> u64 {
        self.items.iter().map(|inside| inside.count).sum()
    }

    fn add_item(&mut self, item: ItemState, missing: Option<&str>, count: u64) {
        let there = (self.items.iter_mut())
            .find(|inside| inside.item == item && inside.missing.as_deref() == missing);
        match there {
            Some(inside) => inside.count += count,
            None => self.items.push(Inside {
                item,
                missing: missing.map(str::to_owned),
                count,
            }),
        }
    }

    fn add_fluid(&mut self, fluid: &str, amount: u64) {
        match self.fluids.iter_mut().find(|(id, _)| id == fluid) {
            Some((_, there)) => *there += amount,
            None => self.fluids.push((fluid.to_owned(), amount)),
        }
    }

    /// Adds `stack`, with what each of it holds.
    fn add_stack(&mut self, content: &Content, stack: &ItemStack) {
        let count = u64::from(stack.count);
        self.weight += stack.weight(content);
        self.levels = self.levels.max(levels(content, stack));
        self.add_item(stack.item, stack.data.missing.as_deref(), count);
        if let Some(held) = &stack.data.fluid {
            self.add_fluid(&held.fluid, held.amount * count);
        }
        if let Some(packed) = &stack.data.packed {
            for inside in &packed.about.items {
                self.add_item(inside.item, inside.missing.as_deref(), inside.count * count);
            }
            for (fluid, amount) in &packed.about.fluids {
                self.add_fluid(fluid, amount * count);
            }
            self.energy += packed.about.energy * count;
            self.working |= packed.about.working;
            self.unknown |= packed.about.unknown;
        }
    }
}

/// How many levels of containers `stack` is: none unless its block has
/// slots, or else one and those of what's in it.
pub fn levels(content: &Content, stack: &ItemStack) -> u32 {
    let inside = (stack.data.packed.as_ref()).map_or(0, |packed| packed.about.levels);
    let block = (content.item_state(stack.item)).and_then(|item| item.block);
    let holds = block
        .and_then(|state| content.machine(state))
        .is_some_and(|machine| !machine.slots.is_empty());
    inside + u32::from(holds)
}

impl Packed {
    /// What a block of `state` held, from its block entity's `parts` as
    /// they're saved: those that differ from a new one's.
    pub fn new(content: &Content, state: BlockState, parts: BTreeMap<String, SavedPart>) -> Self {
        let contents = BlockEntityData {
            kind: content.block_of(state).id.clone(),
            parts,
        };
        let about = about(content, state, &contents);
        Self { contents, about }
    }

    /// Its saved form: `{ block, parts }`, each part a `{ version, value }`
    /// by its key.
    pub fn save(&self) -> Value {
        let parts = (self.contents.parts.iter())
            .map(|(key, part)| {
                let part = BTreeMap::from([
                    ("version".to_owned(), Value::Int(part.version.into())),
                    ("value".to_owned(), part.value.clone()),
                ]);
                (key.clone(), Value::Table(part))
            })
            .collect();
        Value::Table(BTreeMap::from([
            ("block".to_owned(), Value::Text(self.contents.kind.clone())),
            ("parts".to_owned(), Value::Table(parts)),
        ]))
    }

    /// Reads back what [`Packed::save`] saved, in an `item`; with
    /// [`ItemState::MISSING`], or one that places another block now, it's
    /// kept without knowing what it is. `None` if it isn't such a form.
    pub fn load(content: &Content, item: ItemState, saved: &Value) -> Option<Self> {
        let saved = saved.as_table()?;
        let Some(Value::Text(kind)) = saved.get("block") else {
            return None;
        };
        let mut parts = BTreeMap::new();
        for (key, part) in saved.get("parts")?.as_table()? {
            let part = part.as_table()?;
            let version = u32::try_from(part.get("version")?.as_int()?).ok()?;
            let value = part.get("value")?.clone();
            parts.insert(key.clone(), SavedPart { version, value });
        }
        let contents = BlockEntityData {
            kind: kind.clone(),
            parts,
        };
        let state = (content.item_state(item))
            .and_then(|item| item.block)
            .filter(|&state| content.block_of(state).id == contents.kind);
        let about = match state {
            Some(state) => about(content, state, &contents),
            None => About {
                unknown: true,
                ..About::default()
            },
        };
        Some(Self { contents, about })
    }
}

/// What's in `contents`, a block of `state`'s.
fn about(content: &Content, state: BlockState, contents: &BlockEntityData) -> About {
    fn part<P: BlockEntityPart>(
        content: &Content,
        state: BlockState,
        contents: &BlockEntityData,
    ) -> Option<P> {
        let saved = contents.parts.get(P::KEY)?;
        P::load(&saved.value, saved.version, state, content)
    }
    let mut about = About::default();
    if let Some(Slots(groups)) = part(content, state, contents) {
        for stack in groups.iter().flat_map(|group| group.slots.iter().flatten()) {
            about.add_stack(content, stack);
        }
    }
    if let Some(Tanks(tanks)) = part(content, state, contents) {
        for tank in &tanks {
            if let Some(fluid) = &tank.fluid {
                about.add_fluid(fluid, tank.amount);
                about.weight += fluid_weight(content, fluid, tank.amount);
            }
        }
    }
    if let Some(energy) = part::<EnergyBuffer>(content, state, contents) {
        about.energy += energy.stored;
    }
    if let Some(progress) = part::<RecipeProgress>(content, state, contents) {
        about.working = progress.recipe.is_some();
        about.unknown |= progress.missing.is_some();
    }
    let sides = part::<Sides>(content, state, contents);
    about.sides = sides.is_some_and(|sides| sides != Sides::default());
    let fire = part::<Burning>(content, state, contents);
    about.own = contents.parts.contains_key(DATA_KEY)
        || fire.is_some_and(|fire| fire.taking() == Taking::Taken);
    about.items.sort_by_key(|inside| {
        let order = (inside.item, inside.missing.clone());
        (std::cmp::Reverse(inside.count), order)
    });
    about.fluids.sort();
    about
}

/// What `amount` of `fluid` weighs, in thousandths of a block.
pub fn fluid_weight(content: &Content, fluid: &str, amount: u64) -> f32 {
    content.fluid_weight(fluid) * amount as f32 / FULL_FLUID as f32
}

/// [`ItemData::packed`](super::model::ItemData::packed) in a message: what
/// it's about, without the contents.
pub(super) mod on_the_wire {
    use std::sync::Arc;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::Packed;

    pub fn serialize<S: Serializer>(
        packed: &Option<Arc<Packed>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        packed.as_deref().serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Arc<Packed>>, D::Error> {
        Ok(Option::<Packed>::deserialize(deserializer)?.map(Arc::new))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{content::fixture, inventory::Inventory};

    fn item(id: &str) -> ItemState {
        fixture().default_item(id).unwrap()
    }

    /// A crate with `stacks` in it, as taken up.
    fn crate_of(stacks: &[ItemStack]) -> ItemStack {
        crate::testing::crate_of(fixture(), stacks)
    }

    /// What's in a crate in a crate is weighed, counted and named all the
    /// way down, fluid too, and comes back from its saved form the same.
    #[test]
    fn whats_inside_is_known_all_the_way_down() {
        let content = fixture();
        let stone = ItemStack::new(item("fixture:stone"), 10);
        let mut water = ItemStack::one(item("fixture:bucket"));
        water.data = crate::inventory::model::ItemData::holding("fixture:water", 500);
        let inner = crate_of(&[stone.clone(), water.clone()]);
        let outer = crate_of(&[inner.clone(), ItemStack::new(stone.item, 5)]);
        let about = &outer.data.packed.as_ref().unwrap().about;
        let count = |item| {
            let inside = about.items.iter().find(|inside| inside.item == item);
            inside.map_or(0, |inside| inside.count)
        };
        assert_eq!(count(stone.item), 15);
        assert_eq!((count(inner.item), count(water.item)), (1, 1));
        assert_eq!(about.fluids, [("fixture:water".to_owned(), 500)]);
        let empty = ItemStack::one(inner.item).weight(content);
        let expected = 2.0 * empty + 1.5 * stone.weight(content) + water.weight(content);
        assert!((outer.weight(content) - expected).abs() < 1e-3);
        assert_eq!((levels(content, &inner), levels(content, &outer)), (1, 2));

        let packed = outer.data.packed.as_ref().unwrap();
        let back = Packed::load(content, outer.item, &packed.save()).unwrap();
        assert_eq!(&back, &**packed);
    }

    /// Containers go three deep and no deeper, however the fourth is put
    /// in, and an empty one is a level like any other.
    #[test]
    fn containers_nest_three_deep() {
        let content = fixture();
        let state = content.default_state("fixture:crate").unwrap();
        let empty = ItemStack::one(item("fixture:crate"));
        let two = crate_of(std::slice::from_ref(&empty));
        let three = crate_of(std::slice::from_ref(&two));
        assert_eq!(levels(content, &three), 3);
        let mut slots = Slots::new(state, content).unwrap();
        assert_eq!(slots.0[0].room_for(content, &three), 0);
        assert_eq!(slots.0[0].insert(content, three.clone()), Some(three));
        assert_eq!(slots.0[0].insert(content, two), None);
        // Something that isn't a container goes in with any.
        let stone = ItemStack::one(item("fixture:stone"));
        assert_eq!(levels(content, &stone), 0);
        assert_eq!(slots.0[0].insert(content, stone), None);
    }

    /// A machine's `nesting` takes fewer levels than there can be, itself
    /// counted; what isn't a container goes in whatever it says.
    #[test]
    fn a_machine_says_how_deep_what_it_holds_goes() {
        let block = |nesting: u32| {
            format!(
                r#"{{ model: "fixture:cube", textures: {{ all: "fixture:crate_side" }},
                     machine: {{ slots: {{ items: 3 }}, nesting: {nesting} }} }}"#
            )
        };
        let content = crate::testing::test_content(&[
            ("blocks/one.json5", &block(1)),
            ("blocks/two.json5", &block(2)),
        ]);
        let of = |stacks: &[ItemStack]| crate::testing::crate_of(&content, stacks);
        let stone = ItemStack::one(content.default_item("fixture:stone").unwrap());
        let empty = ItemStack::one(content.default_item("fixture:crate").unwrap());
        let full = of(std::slice::from_ref(&stone));
        let two = of(std::slice::from_ref(&empty));
        for (id, takes) in [
            ("test:one", [true, false, false, false]),
            ("test:two", [true, true, true, false]),
        ] {
            let state = content.default_state(id).unwrap();
            let slots = Slots::new(state, &content).unwrap();
            let room = [&stone, &empty, &full, &two].map(|s| slots.0[0].room_for(&content, s) > 0);
            assert_eq!(room, takes, "{id}");
        }
    }

    /// Two crates never count together, even just alike, each with a number
    /// of its own; empty ones do.
    #[test]
    fn loaded_items_are_entries_of_their_own() {
        let content = fixture();
        let loaded = crate_of(&[ItemStack::one(item("fixture:stone"))]);
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(loaded.item, 2));
        inventory.add(content, loaded.clone());
        inventory.add(content, loaded.clone());
        inventory.add(content, ItemStack::new(loaded.item, 3));
        let counts: Vec<_> = (inventory.entries().iter())
            .map(|stack| (stack.count, stack.data.copy.is_some()))
            .collect();
        assert_eq!(counts, [(5, false), (1, true), (1, true)]);
        let [_, a, b] = inventory.entries() else {
            unreachable!()
        };
        assert_ne!(a.data.copy, b.data.copy);
        // Taking some of the kind leaves them alone, however many are asked
        // for.
        assert!(!inventory.remove(loaded.item, 6));
        assert!(inventory.remove(loaded.item, 5));
        assert_eq!(inventory.entries().len(), 2);
    }

    /// A client is told what's inside but not the contents themselves, and
    /// what it asks for with that isn't mistaken for anything.
    #[test]
    fn clients_get_only_what_its_about() {
        let content = fixture();
        let loaded = crate_of(&[ItemStack::one(item("fixture:stone"))]);
        let mut inventory = Inventory::new();
        inventory.add(content, loaded);
        let there = &inventory.entries()[0];
        let seen: ItemStack = crate::net::decode(&crate::net::encode(there)).unwrap();
        let packed = seen.data.packed.as_ref().unwrap();
        assert!(packed.contents.parts.is_empty());
        assert_eq!(packed.about, there.data.packed.as_ref().unwrap().about);
        assert!(there.is(&seen), "by its number");
        let mut unnumbered = seen.clone();
        unnumbered.data.copy = None;
        assert!(!there.is(&unnumbered));
        let taken = inventory.take(&seen, 1).unwrap();
        assert!(!taken.data.packed.unwrap().contents.parts.is_empty());
    }

    /// Kept while its mod is gone, and by an item that places something
    /// else now.
    #[test]
    fn contents_outlast_their_mod() {
        let content = fixture();
        let loaded = crate_of(&[ItemStack::one(item("fixture:stone"))]);
        let saved = loaded.data.packed.as_ref().unwrap().save();
        for other in [ItemState::MISSING, item("fixture:stone")] {
            let kept = Packed::load(content, other, &saved).unwrap();
            assert!(kept.about.unknown && !kept.about.is_bare());
            assert_eq!(kept.save(), saved);
            // What it's in says so too.
            let mut inside = ItemStack::one(other);
            if other == ItemState::MISSING {
                inside.data.missing = Some("gone:crate".into());
            }
            inside.data.packed = Some(kept.into());
            let outer = crate_of(&[inside]);
            assert!(outer.data.packed.unwrap().about.unknown);
        }
        assert_eq!(Packed::load(content, loaded.item, &Value::Int(3)), None);
    }
}
