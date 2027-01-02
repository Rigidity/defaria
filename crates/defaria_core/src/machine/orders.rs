//! What a player has told a machine to do with items ([`Orders`]): what a
//! machine whose recipes are chosen makes, and which kinds of item tubes
//! bring storage, and how many of each. Set on the machine's screen, kept
//! in its block entity, and gone by wherever items go in: by hand
//! ([`exchange`](super::exchange)), through tubes, and as recipes start.

use std::collections::BTreeMap;

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use super::SlotGroup;
use crate::{
    block_entity::{BlockEntityPart, Taking, Value},
    content::{BlockState, Content, ItemState, Machine, Recipe, RecipeInput},
    inventory::ItemStack,
    machine::MAX_KINDS,
};

/// The most recipes one order names. (Storage is kept to as many kinds as
/// it may hold, [`MAX_KINDS`].)
pub const MAX_NAMED: usize = 256;

/// What a player has told a machine to do with items. Only machines that
/// can be told anything have one: see [`Orders::new`].
#[derive(Component, Reflect, Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
#[reflect(Component)]
pub struct Orders {
    /// The ids of the recipes it makes, if its recipes are chosen
    /// (`MachineRecipes::choose`): all of them ways to make one item. None
    /// until it's told.
    pub make: Vec<String>,
    /// What tubes bring its slot groups that are `storage`, by their
    /// names. Those it has nothing for take anything.
    pub keep: BTreeMap<String, Keep>,
}

/// What tubes bring a slot group that's storage. What a player puts in by
/// hand is up to them.
#[derive(Reflect, Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct Keep {
    /// Only these kinds of item, sorted. `None` for any.
    pub only: Option<Vec<ItemState>>,
    /// No more than this many of each kind.
    pub most: Option<u32>,
    /// The names of other kinds it's kept to, which no mod has now: kept
    /// for when it's back.
    pub missing: Vec<String>,
}

/// A change a player asks for to a machine's [`Orders`].
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum Order {
    /// Make these recipes ([`Orders::make`]).
    Make(Vec<String>),
    /// Bring this slot group only the kinds in it now, or any again.
    Only { group: usize, kinds_in_it: bool },
    /// Bring this slot group no more than this many of each kind.
    Most { group: usize, most: Option<u32> },
}

impl Keep {
    /// Whether it says anything.
    fn is_any(&self) -> bool {
        *self == Self::default()
    }
}

impl Orders {
    /// The recipes it makes, of those there are and `machine` runs.
    pub fn recipes<'a>(
        &'a self,
        content: &'a Content,
        machine: &'a Machine,
    ) -> impl Iterator<Item = &'a Recipe> + 'a {
        (self.make.iter())
            .filter_map(|id| content.recipe(id))
            .filter(|recipe| content.can_run(machine, recipe))
    }

    /// What tubes bring slot group `group` of `machine`, if it's told.
    pub fn kept(&self, machine: &Machine, group: usize) -> Option<&Keep> {
        self.keep.get(&machine.slots.get(group)?.name)
    }

    /// What the recipe it makes still needs of items, for `machine`, which
    /// holds `slots`: of several ways to make it, the one it has most for.
    /// Each an item that would do and how many more.
    pub fn lacks(
        &self,
        content: &Content,
        machine: &Machine,
        slots: &super::Slots,
    ) -> Vec<(ItemState, u32)> {
        let inputs = machine.recipes.iter().flat_map(|spec| &spec.input_slots);
        let groups = inputs.filter_map(|&group| slots.0.get(group));
        let held: Vec<&ItemStack> = groups
            .flat_map(|group| group.slots.iter().flatten())
            .collect();
        let lacks = |recipe: &Recipe| -> Vec<(ItemState, u32)> {
            (recipe.inputs.iter())
                .filter_map(|input| {
                    let RecipeInput::Item { items, count, .. } = input else {
                        return None;
                    };
                    let has = (held.iter())
                        .filter(|stack| items.contains(&stack.item))
                        .fold(0u32, |sum, stack| sum.saturating_add(stack.count));
                    let more = count.saturating_sub(has);
                    (more > 0).then_some((*items.first()?, more))
                })
                .collect()
        };
        (self.recipes(content, machine))
            .map(lacks)
            .min_by_key(Vec::len)
            .unwrap_or_default()
    }

    /// Takes `order`, for `machine`, which holds `slots`. Returns whether
    /// it's one the machine can be given: another changes nothing.
    pub fn take(
        &mut self,
        order: &Order,
        content: &Content,
        machine: &Machine,
        slots: Option<&super::Slots>,
    ) -> bool {
        let group = |index: usize| {
            (machine.slots.get(index))
                .filter(|spec| spec.storage)
                .map(|spec| spec.name.clone())
        };
        match order {
            Order::Make(make) => {
                let chooses = machine.recipes.as_ref().is_some_and(|spec| spec.choose);
                if !chooses || make.len() > MAX_NAMED {
                    return false;
                }
                // Each there is, once, and all of them ways to make the
                // same.
                let first = make.first().and_then(|id| content.recipe(id));
                let fits = |(i, id): (usize, &String)| {
                    (first.zip(content.recipe(id))).is_some_and(|(first, recipe)| {
                        content.can_run(machine, recipe)
                            && (i == 0 || first.makes_same(recipe))
                            && !make[..i].contains(id)
                    })
                };
                if !make.iter().enumerate().all(fits) {
                    return false;
                }
                self.make.clone_from(make);
            }
            Order::Only {
                group: index,
                kinds_in_it,
            } => {
                let Some(name) = group(*index) else {
                    return false;
                };
                let only = kinds_in_it.then(|| {
                    let there = slots.and_then(|slots| slots.0.get(*index));
                    let stacks = (there.into_iter()).flat_map(|group| group.slots.iter().flatten());
                    let mut kinds: Vec<ItemState> = stacks
                        .map(|stack| stack.item)
                        .filter(|&item| item != ItemState::MISSING)
                        .collect();
                    kinds.sort();
                    kinds.dedup();
                    kinds.truncate(MAX_KINDS);
                    kinds
                });
                // Kept to nothing, it would take nothing at all.
                if only.as_ref().is_some_and(Vec::is_empty) {
                    return false;
                }
                let keep = self.keep.entry(name).or_default();
                keep.only = only;
                keep.missing.clear();
            }
            Order::Most { group: index, most } => {
                let Some(name) = group(*index) else {
                    return false;
                };
                self.keep.entry(name).or_default().most = most.filter(|&most| most > 0);
            }
        }
        self.keep.retain(|_, keep| !keep.is_any());
        true
    }
}

/// Whether slot group `group` of `machine` is where recipes the player
/// chooses take their items from.
fn chosen_input(machine: &Machine, group: usize) -> bool {
    (machine.recipes.as_ref()).is_some_and(|spec| spec.choose && spec.input_slots.contains(&group))
}

impl Content {
    /// Whether slot group `group` of `machine`, told `orders`, takes
    /// `item` at all ([`Content::slot_group_takes`]): one whose recipes
    /// are chosen takes only what they need. (Without `orders`, whatever any
    /// of its recipes takes: for a script, which moves what it likes.)
    pub fn group_takes(
        &self,
        machine: &Machine,
        group: usize,
        item: ItemState,
        orders: Option<&Orders>,
    ) -> bool {
        if !self.slot_group_takes(machine, group, item) {
            return false;
        }
        if !chosen_input(machine, group) {
            return true;
        }
        orders.is_none_or(|orders| {
            (orders.recipes(self, machine))
                .any(|recipe| recipe.inputs.iter().any(|input| input.takes(item)))
        })
    }

    /// Whether tubes may bring slot group `group` of `machine`, told
    /// `orders`, any of `item`: what it takes, and, of storage, what the
    /// player has it keep.
    pub fn brings(
        &self,
        machine: &Machine,
        group: usize,
        item: ItemState,
        orders: Option<&Orders>,
    ) -> bool {
        let keep = orders.and_then(|orders| orders.kept(machine, group));
        self.group_takes(machine, group, item, orders)
            && (keep.and_then(|keep| keep.only.as_ref()))
                .is_none_or(|only| only.binary_search(&item).is_ok())
    }

    /// How many more of `stack`'s kind tubes may bring slot group `group`
    /// of `machine`, told `orders`, which holds `there` (with what's on
    /// its way): `None` for as many as fit.
    ///
    /// Storage gets up to the `most` of each kind it's told. A machine
    /// that makes a chosen recipe gets `recipes.ahead` times what it
    /// takes of each item, and none in the last empty slots while another
    /// of its items has none there yet, so they all find room.
    pub fn brings_up_to(
        &self,
        machine: &Machine,
        group: usize,
        stack: &ItemStack,
        orders: Option<&Orders>,
        there: &SlotGroup,
    ) -> Option<u32> {
        let orders = orders?;
        let held = |takes: &dyn Fn(ItemState) -> bool| -> u32 {
            (there.slots.iter().flatten())
                .filter(|held| takes(held.item))
                .fold(0u32, |sum, held| sum.saturating_add(held.count))
        };
        if let Some(most) = orders.kept(machine, group).and_then(|keep| keep.most) {
            return Some(most.saturating_sub(held(&|item| item == stack.item)));
        }
        let chosen = (machine.recipes.as_ref()).filter(|_| chosen_input(machine, group))?;
        // Of several ways to make it, and of a recipe's several inputs it
        // would do for, the one that lets in the most.
        let inputs = (orders.recipes(self, machine))
            .flat_map(|recipe| (0..recipe.inputs.len()).map(move |input| (recipe, input)))
            .filter(|(recipe, input)| recipe.inputs[*input].takes(stack.item));
        let more = inputs.filter_map(|(recipe, input)| {
            let RecipeInput::Item { count, keep, .. } = &recipe.inputs[input] else {
                return None;
            };
            let ahead = if *keep { 1 } else { chosen.ahead };
            let wanted = count
                .saturating_mul(ahead)
                .saturating_sub(held(&|item| recipe.inputs[input].takes(item)));
            let missing = (recipe.inputs.iter().enumerate())
                .filter(|&(i, other)| {
                    i != input
                        && matches!(other, RecipeInput::Item { .. })
                        && held(&|item| other.takes(item)) == 0
                })
                .count();
            let empty = there.slots.iter().filter(|slot| slot.is_none()).count();
            if empty > missing {
                return Some(wanted);
            }
            // Only onto what's there.
            let size = there.slot_size(self, stack);
            let beside = (there.slots.iter().flatten())
                .filter(|held| held.same_kind(stack))
                .fold(0u32, |sum, held| {
                    sum.saturating_add(size.saturating_sub(held.count))
                });
            Some(wanted.min(beside))
        });
        Some(more.max().unwrap_or(0))
    }
}

impl BlockEntityPart for Orders {
    const KEY: &'static str = "orders";

    fn new(state: BlockState, content: &Content) -> Option<Self> {
        let machine = content.machine(state)?;
        let told = machine.recipes.as_ref().is_some_and(|spec| spec.choose)
            || machine.slots.iter().any(|group| group.storage);
        told.then(Self::default)
    }

    /// `{ make: [recipe ids], keep: { <group>: { only: [items], most } } }`,
    /// each left out where nothing's said, the groups by name and the items
    /// by the names they're saved under.
    fn save(&self, content: &Content) -> Value {
        let texts = |texts: Vec<String>| Value::List(texts.into_iter().map(Value::Text).collect());
        let mut table = BTreeMap::new();
        if !self.make.is_empty() {
            table.insert("make".to_string(), texts(self.make.clone()));
        }
        let mut groups = BTreeMap::new();
        for (name, keep) in &self.keep {
            let mut fields = BTreeMap::new();
            if let Some(only) = &keep.only {
                let names = (only.iter())
                    .filter_map(|&item| content.saved_item_name(item))
                    .chain(keep.missing.iter().cloned());
                fields.insert("only".to_string(), texts(names.collect()));
            }
            if let Some(most) = keep.most {
                fields.insert("most".to_string(), Value::Int(most.into()));
            }
            groups.insert(name.clone(), Value::Table(fields));
        }
        if !groups.is_empty() {
            table.insert("keep".to_string(), Value::Table(groups));
        }
        Value::Table(table)
    }

    fn load(value: &Value, version: u32, state: BlockState, content: &Content) -> Option<Self> {
        if version != Self::VERSION {
            return None;
        }
        let mut orders = Self::new(state, content)?;
        let machine = content.machine(state)?;
        let texts = |value: &Value, most: usize| -> Vec<String> {
            let Value::List(list) = value else {
                return Vec::new();
            };
            (list.iter().take(most))
                .filter_map(|value| match value {
                    Value::Text(text) => Some(text.clone()),
                    _ => None,
                })
                .collect()
        };
        let table = value.as_table()?;
        if let Some(make) = table.get("make") {
            // Those no mod has are kept: it may be back.
            orders.make = texts(make, MAX_NAMED);
        }
        let Some(keeps) = table.get("keep").and_then(Value::as_table) else {
            return Some(orders);
        };
        for spec in machine.slots.iter().filter(|spec| spec.storage) {
            let Some(fields) = (keeps.get(&spec.name)).and_then(Value::as_table) else {
                continue;
            };
            let mut missing = Vec::new();
            let only = fields.get("only").map(|only| {
                let mut kinds = Vec::new();
                for name in texts(only, MAX_KINDS) {
                    match content.saved_item(&name) {
                        Some(item) => kinds.push(item),
                        None => missing.push(name),
                    }
                }
                kinds.sort();
                kinds.dedup();
                kinds
            });
            let most = (fields.get("most"))
                .and_then(Value::as_int)
                .and_then(|most| u32::try_from(most).ok());
            let keep = Keep {
                only,
                most,
                missing,
            };
            if !keep.is_any() {
                orders.keep.insert(spec.name.clone(), keep);
            }
        }
        Some(orders)
    }

    /// Told again in a moment, so an empty crate stacks whatever it kept.
    fn taking(&self) -> Taking {
        Taking::Along
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        content::{block, fixture},
        machine::Slots,
    };

    fn item(id: &str) -> ItemState {
        fixture().default_item(id).unwrap()
    }

    fn machine(id: &str) -> (&'static Machine, Slots) {
        let machine = fixture().machine(block(id)).unwrap();
        (machine, Slots::new(block(id), fixture()).unwrap())
    }

    /// The id of the recipe that makes `of`.
    fn recipe(of: ItemState) -> String {
        let makes = |recipe: &&Recipe| {
            recipe.tags.iter().any(|tag| tag == "hand")
                && recipe.outputs.iter().any(|output| match output {
                    crate::content::RecipeOutput::Item(output) => output.item == of,
                    _ => false,
                })
        };
        fixture().recipes.iter().find(makes).unwrap().id.clone()
    }

    #[test]
    fn a_machine_takes_only_the_orders_it_can_follow() {
        let content = fixture();
        let (assembler, slots) = machine("assembler");
        let mut orders = Orders::new(block("assembler"), content).unwrap();
        let sticks = recipe(item("fixture:stick"));
        let same = |recipe: &Recipe| content.recipe(&sticks).unwrap().makes_same(recipe);
        let other = (content.recipes.iter())
            .find(|recipe| content.can_run(assembler, recipe) && !same(recipe))
            .unwrap();
        let smelted = (content.recipes.iter())
            .find(|recipe| !content.can_run(assembler, recipe))
            .unwrap();
        // One that mends a tool makes nothing.
        let mends = (content.recipes.iter())
            .find(|recipe| recipe.repair.is_some())
            .unwrap();
        let mut take = |order, machine, slots: &Slots| {
            orders
                .take(&order, content, machine, Some(slots))
                .then(|| orders.clone())
        };
        for make in [
            vec!["fixture:none".to_owned()],
            vec![sticks.clone(); MAX_NAMED + 1],
            vec![sticks.clone(); 2],
            vec![sticks.clone(), other.id.clone()],
            vec![smelted.id.clone()],
            vec![mends.id.clone()],
        ] {
            assert_eq!(take(Order::Make(make), assembler, &slots), None);
        }
        let told = take(Order::Make(vec![sticks.clone()]), assembler, &slots).unwrap();
        assert_eq!(told.make, std::slice::from_ref(&sticks));
        // It has no storage, and storage makes nothing.
        let most = Order::Most {
            group: 0,
            most: Some(5),
        };
        assert_eq!(take(most.clone(), assembler, &slots), None);
        let (store, mut slots) = machine("store");
        assert_eq!(take(Order::Make(vec![sticks]), store, &slots), None);
        assert_eq!(
            take(
                Order::Most {
                    group: 9,
                    most: None
                },
                store,
                &slots
            ),
            None
        );
        assert!(take(most, store, &slots).is_some());
        // Kept to what's in it: not to nothing.
        let only = Order::Only {
            group: 0,
            kinds_in_it: true,
        };
        assert_eq!(take(only.clone(), store, &slots), None);
        slots.0[0].slots[0] = Some(ItemStack::one(ItemState::MISSING));
        assert_eq!(take(only.clone(), store, &slots), None, "a gone mod's");
        slots.0[0].slots[3] = Some(ItemStack::new(item("fixture:stone"), 2));
        let told = take(only, store, &slots).unwrap();
        assert_eq!(told.keep["items"].only, Some(vec![item("fixture:stone")]));
        // Any again, still no more than so many of each.
        let any = Order::Only {
            group: 0,
            kinds_in_it: false,
        };
        let told = take(any, store, &slots).unwrap();
        assert_eq!(
            (&told.keep["items"].only, told.keep["items"].most),
            (&None, Some(5))
        );
    }

    /// What a player's told it is there again after a save.
    #[test]
    fn orders_are_saved() {
        let content = fixture();
        let (state, stone) = (block("store"), item("fixture:stone"));
        let mut orders = Orders::new(state, content).unwrap();
        let keep = Keep {
            only: Some(vec![stone]),
            most: Some(50),
            // One whose mod isn't here is kept for when it is.
            missing: vec!["gone:gem".into()],
        };
        orders.keep.insert("items".into(), keep);
        let saved = orders.save(content);
        assert_eq!(
            Orders::load(&saved, Orders::VERSION, state, content),
            Some(orders)
        );
        let keep = saved.as_table().unwrap()["keep"].as_table().unwrap();
        assert!(keep.contains_key("items"), "by its group's name: {keep:?}");
        let state = block("assembler");
        let mut orders = Orders::new(state, content).unwrap();
        orders.make = vec!["fixture:sticks".into()];
        let saved = orders.save(content);
        assert_eq!(
            Orders::load(&saved, Orders::VERSION, state, content),
            Some(orders)
        );
        assert_eq!(Orders::new(block("stone"), content), None);
        assert_eq!(
            Orders::new(block("electric_furnace"), content),
            None,
            "it's told nothing"
        );
    }

    /// Tubes bring a machine what it's told to make needs and no more than
    /// a few crafts' worth, and storage what it keeps.
    #[test]
    fn tubes_bring_what_was_asked_for() {
        const AHEAD: u32 = 8;
        let content = fixture();
        let (assembler, mut slots) = machine("assembler");
        let (planks, stone) = (item("fixture:planks"), item("fixture:stone"));
        let mut orders = Orders::default();
        let brings = |orders: &Orders, item| content.brings(assembler, 0, item, Some(orders));
        assert!(!brings(&orders, planks), "it's making nothing");
        let stick = content.item("fixture:stick").unwrap();
        let wood = stick.state(&[("wood", "fixture:oak")]).unwrap();
        orders.make = vec![recipe(wood)];
        let oak = (content.item("fixture:planks").unwrap()).state(&[("wood", "fixture:oak")]);
        let oak = oak.unwrap();
        assert!(brings(&orders, oak) && !brings(&orders, stone));
        // Two planks each.
        let stack = ItemStack::one(oak);
        let more =
            |slots: &Slots| content.brings_up_to(assembler, 0, &stack, Some(&orders), &slots.0[0]);
        assert_eq!(more(&slots), Some(2 * AHEAD));
        assert_eq!(orders.lacks(content, assembler, &slots), [(oak, 2)]);
        slots.0[0].slots[0] = Some(ItemStack::new(oak, 2 * AHEAD - 3));
        assert_eq!(more(&slots), Some(3));
        assert!(orders.lacks(content, assembler, &slots).is_empty());

        let (store, mut slots) = machine("store");
        let mut orders = Orders::default();
        assert!(content.brings(store, 0, stone, Some(&orders)));
        orders.keep.insert(
            "items".into(),
            Keep {
                only: Some(vec![stone]),
                most: Some(10),
                ..default()
            },
        );
        assert!(content.brings(store, 0, stone, Some(&orders)));
        assert!(!content.brings(store, 0, planks, Some(&orders)));
        slots.0[0].slots[0] = Some(ItemStack::new(stone, 8));
        let stack = ItemStack::one(stone);
        let more = content.brings_up_to(store, 0, &stack, Some(&orders), &slots.0[0]);
        assert_eq!(more, Some(2));
    }

    /// Storage is kept to every kind in it, however many it holds, and is
    /// still once it's saved and loaded.
    #[test]
    fn storage_is_kept_to_all_it_holds() {
        let content = fixture();
        let (store, mut slots) = machine("store");
        let kinds: Vec<ItemState> = (0..content.item_states.len() as u32)
            .map(ItemState)
            .filter(|&item| {
                let name = content.saved_item_name(item);
                name.is_some_and(|name| content.saved_item(&name) == Some(item))
            })
            .take(300)
            .collect();
        assert_eq!(kinds.len(), 300);
        slots.0[0].slots = (kinds.iter())
            .map(|&item| Some(ItemStack::one(item)))
            .collect();
        let mut orders = Orders::default();
        let only = Order::Only {
            group: 0,
            kinds_in_it: true,
        };
        assert!(orders.take(&only, content, store, Some(&slots)));
        assert_eq!(orders.keep["items"].only.as_ref(), Some(&kinds));
        let saved = orders.save(content);
        let back = Orders::load(&saved, Orders::VERSION, block("store"), content);
        assert_eq!(back, Some(orders));
    }

    /// A recipe of two things gets both, leaving the last slot for the one
    /// that isn't there yet, and one thing it keeps of what it keeps.
    #[test]
    fn a_recipe_of_several_things_finds_room_for_each() {
        let content = crate::testing::test_content(&[
            (
                "blocks/bench.json5",
                r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
                     machine: { slots: { input: 2, output: 1 },
                                recipes: { tags: "bench", choose: true, ahead: 4 } } }"#,
            ),
            (
                "recipes/thing.json5",
                r#"{ tags: ["bench"], time: 1, outputs: [{ item: "fixture:glass" }],
                     inputs: [{ item: "fixture:log", count: 30 },
                              { item: "fixture:stone", keep: true }] }"#,
            ),
        ]);
        assert!(content.errors.is_empty(), "{:?}", content.errors);
        let state = content.default_state("test:bench").unwrap();
        let machine = content.machine(state).unwrap();
        let mut slots = Slots::new(state, &content).unwrap();
        let orders = Orders {
            make: vec!["test:thing".into()],
            ..default()
        };
        let [log, stone] =
            ["fixture:log", "fixture:stone"].map(|id| content.default_item(id).unwrap());
        let more = |slots: &Slots, item| {
            let stack = ItemStack::one(item);
            content.brings_up_to(machine, 0, &stack, Some(&orders), &slots.0[0])
        };
        assert_eq!(
            (more(&slots, log), more(&slots, stone)),
            (Some(120), Some(1))
        );
        let size = slots.0[0].slot_size(&content, &ItemStack::one(log));
        assert!(size < 120, "one slot doesn't hold them all");
        slots.0[0].slots[0] = Some(ItemStack::new(log, size - 5));
        assert_eq!(more(&slots, log), Some(5), "only onto those there");
        assert_eq!(more(&slots, stone), Some(1));
        slots.0[0].slots[1] = Some(ItemStack::one(stone));
        assert_eq!(more(&slots, stone), Some(0), "it keeps the one");
    }

    /// Of several ways to make something, it lacks what the one that's
    /// missing the least does.
    #[test]
    fn it_lacks_what_the_nearest_way_needs() {
        let content = crate::testing::test_content(&[
            (
                "blocks/bench.json5",
                r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
                     machine: { slots: { input: 4, output: 1 },
                                recipes: { tags: "bench", choose: true } } }"#,
            ),
            (
                "recipes/long.json5",
                r#"{ tags: ["bench"], time: 1, outputs: [{ item: "fixture:glass" }],
                     inputs: [{ item: "fixture:log" }, { item: "fixture:stone" }] }"#,
            ),
            (
                "recipes/short.json5",
                r#"{ tags: ["bench"], time: 1, outputs: [{ item: "fixture:glass" }],
                     inputs: [{ item: "fixture:stick", count: 3 }] }"#,
            ),
        ]);
        let state = content.default_state("test:bench").unwrap();
        let machine = content.machine(state).unwrap();
        let mut slots = Slots::new(state, &content).unwrap();
        let orders = Orders {
            make: vec!["test:long".into(), "test:short".into()],
            ..default()
        };
        let [log, stone, stick] = ["fixture:log", "fixture:stone", "fixture:stick"]
            .map(|id| content.default_item(id).unwrap());
        assert_eq!(orders.lacks(&content, machine, &slots), [(stick, 3)]);
        for (slot, item) in [log, stone].into_iter().enumerate() {
            slots.0[0].slots[slot] = Some(ItemStack::one(item));
        }
        assert_eq!(orders.lacks(&content, machine, &slots), []);
    }

    /// An item that two of a recipe's inputs take is brought for the one
    /// that only takes it, though the other has all it wants.
    #[test]
    fn inputs_that_overlap_each_get_theirs() {
        let content = crate::testing::test_content(&[
            (
                "blocks/bench.json5",
                r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
                     machine: { slots: { input: 4, output: 1 },
                                recipes: { tags: "bench", choose: true, ahead: 4 } } }"#,
            ),
            (
                "recipes/thing.json5",
                r#"{ tags: ["bench"], time: 1, outputs: [{ item: "fixture:glass" }],
                     inputs: [{ item: "fixture:planks", count: 2 },
                              { item: "fixture:planks", when: { wood: "fixture:oak" } }] }"#,
            ),
        ]);
        let state = content.default_state("test:bench").unwrap();
        let machine = content.machine(state).unwrap();
        let mut slots = Slots::new(state, &content).unwrap();
        let orders = Orders {
            make: vec!["test:thing".into()],
            ..default()
        };
        let planks = content.item("fixture:planks").unwrap();
        let [oak, birch] =
            ["fixture:oak", "fixture:birch"].map(|wood| planks.state(&[("wood", wood)]).unwrap());
        slots.0[0].slots[0] = Some(ItemStack::new(birch, 8));
        let more = |item| {
            let stack = ItemStack::one(item);
            content.brings_up_to(machine, 0, &stack, Some(&orders), &slots.0[0])
        };
        assert_eq!((more(birch), more(oak)), (Some(0), Some(4)));
    }
}
