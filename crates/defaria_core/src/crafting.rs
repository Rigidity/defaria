//! Crafting by hand: the player makes [`HAND`] recipes from what they
//! carry, from the inventory screen. There's no grid: a recipe takes its
//! ingredients from anywhere in the inventory.
//!
//! What's missing that another hand recipe is for is made first, as in
//! Factorio: asking for a pickaxe with only logs in hand makes the sticks
//! from the logs, then the pickaxe. [`plan`] works that out, from a
//! snapshot of the inventory, into [`CraftStep`]s: one per recipe made,
//! in order, each saying what it takes from the player, what it takes
//! from what earlier steps made, and what it gives. Everything a plan
//! takes from the player is taken when it's queued, so it can't run short
//! later, and given back if it's cancelled.
//!
//! The queue itself, and running it a network tick at a time, are the
//! server's (`defaria_server::crafting`); the client plans too, to show
//! what can be made, and is sent a [`CraftView`] of the queue.

use std::collections::BTreeMap;

use bevy::prelude::*;

use crate::{
    content::{Content, HAND, ItemState, Recipe, RecipeInput},
    inventory::{Inventory, ItemStack, model::ItemData},
    recipe_knowledge::Known,
};

/// How deep intermediate crafts go: a recipe whose ingredients' ingredients'
/// ... are this many recipes away isn't made.
pub const MAX_DEPTH: usize = 12;

/// How many recipes one plan may try, made or not, so a plan for a lot of
/// something, or content with many ways to make a thing, can't take long.
pub const PLAN_BUDGET: u32 = 20_000;

/// The most of a recipe one request asks for.
pub const MAX_REQUEST: u32 = 1_000;

/// Some of each of these item states.
pub type Items = Vec<(ItemState, u32)>;

/// One recipe made, as part of a plan: what it takes from the player and
/// from what earlier steps of its job made, and what it gives.
#[derive(Reflect, Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CraftStep {
    /// The recipe's id.
    pub recipe: String,
    /// Which of its job's top recipes it's for, from 0: cancelling one
    /// drops the steps of the last.
    pub unit: u32,
    /// Whether it's the recipe asked for, whose items go to the player;
    /// an intermediate step's go to its job, for the steps after it.
    pub last: bool,
    /// Network ticks it takes.
    pub ticks: u32,
    /// Taken from the player when the job was queued.
    pub from_player: Items,
    /// Taken from what earlier steps of the job made, as it finishes.
    pub from_job: Items,
    /// What it gives, as it finishes: what its recipe surely gives, or,
    /// planned on the server, what it gives this time (outputs by chance
    /// rolled when it's queued).
    pub outputs: Items,
    /// What it takes but doesn't use up (inputs with `keep`): given back
    /// to its job as it finishes, for the steps after it, and to the
    /// player once the job's done.
    pub kept: Items,
}

/// What a plan makes: the steps, in order, and how many of the recipe
/// asked for they make.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub steps: Vec<CraftStep>,
    /// How many times the recipe asked for is made.
    pub units: u32,
}

impl Plan {
    /// Everything it takes from the player, together.
    pub fn taken(&self) -> Items {
        let mut taken = BTreeMap::new();
        for step in &self.steps {
            for &(item, count) in &step.from_player {
                *taken.entry(item).or_insert(0) += count;
            }
        }
        taken.into_iter().collect()
    }

    /// Whether it makes anything along the way, besides the recipe asked
    /// for.
    pub fn has_intermediates(&self) -> bool {
        self.steps.iter().any(|step| !step.last)
    }
}

/// The items an inventory holds that recipes can take: those with no data
/// of their own (an empty bucket, not a full one), by state.
pub fn craftable_items(inventory: &Inventory) -> BTreeMap<ItemState, u32> {
    let mut items = BTreeMap::new();
    for stack in inventory.entries() {
        if stack.data == ItemData::default() {
            let count = items.entry(stack.item).or_insert(0u32);
            *count = count.saturating_add(stack.count);
        }
    }
    items
}

/// Plans making `recipe` up to `times` times from `have`, making what's
/// missing with other hand recipes: as many times as `have` allows, which
/// may be none (a plan of no units). `recipe` must be a [`HAND`] recipe.
pub fn plan(
    content: &Content,
    have: &BTreeMap<ItemState, u32>,
    recipe: &Recipe,
    times: u32,
) -> Plan {
    plan_with(content, have, recipe, times, Known::All, None)
}

/// [`plan`], with only the recipes `known` allows, the one asked for and
/// those making its ingredients (see `recipe_knowledge`).
pub fn plan_known(
    content: &Content,
    have: &BTreeMap<ItemState, u32>,
    recipe: &Recipe,
    times: u32,
    known: Known,
) -> Plan {
    plan_with(content, have, recipe, times, known, None)
}

/// [`plan`], with each step's outputs by chance rolled from `rng` (a
/// SplitMix64 state): the plan the server queues. A plan never counts on
/// what only comes by chance to make the next step's ingredients.
pub fn plan_rolled(
    content: &Content,
    have: &BTreeMap<ItemState, u32>,
    recipe: &Recipe,
    times: u32,
    known: Known,
    rng: &mut u64,
) -> Plan {
    plan_with(content, have, recipe, times, known, Some(rng))
}

fn plan_with(
    content: &Content,
    have: &BTreeMap<ItemState, u32>,
    recipe: &Recipe,
    times: u32,
    known: Known,
    rng: Option<&mut u64>,
) -> Plan {
    let mut planner = Planner {
        content,
        known,
        have: have.clone(),
        made: BTreeMap::new(),
        steps: Vec::new(),
        making: Vec::new(),
        budget: PLAN_BUDGET,
        unit: 0,
        rng,
    };
    let mut units = 0;
    if recipe.has_tag(HAND) {
        for unit in 0..times.min(MAX_REQUEST) {
            planner.unit = unit;
            let saved = planner.save();
            if !planner.craft(recipe, true) {
                planner.restore(saved);
                break;
            }
            units += 1;
        }
    }
    Plan {
        steps: planner.steps,
        units,
    }
}

/// How the player stands with a hand recipe, for the crafting list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Craftable {
    /// From what they carry, as it is.
    Now,
    /// After making some of its ingredients first.
    WithIntermediates,
    /// Not from what they carry.
    No,
}

/// Whether `recipe` can be made once from `have`, and how.
pub fn craftable(content: &Content, have: &BTreeMap<ItemState, u32>, recipe: &Recipe) -> Craftable {
    craftable_known(content, have, recipe, Known::All)
}

/// [`craftable`], with only the recipes `known` allows.
pub fn craftable_known(
    content: &Content,
    have: &BTreeMap<ItemState, u32>,
    recipe: &Recipe,
    known: Known,
) -> Craftable {
    let plan = plan_known(content, have, recipe, 1, known);
    match (plan.units, plan.has_intermediates()) {
        (0, _) => Craftable::No,
        (_, true) => Craftable::WithIntermediates,
        (_, false) => Craftable::Now,
    }
}

/// How many times `recipe` can be made for what it mends, if it's a
/// repair: once for each worn copy `inventory` holds of the tools it
/// mends. Unlimited for any other recipe.
pub fn repairs_left(content: &Content, inventory: &Inventory, recipe: &Recipe) -> u32 {
    match &recipe.repair {
        Some(repair) => crate::durability::repairable(content, inventory, &repair.items),
        None => u32::MAX,
    }
}

/// What a recipe is shown and queued as: its first item output, or for a
/// repair the tool it mends (the most worn copy in `inventory`, or with none
/// worn any there, or the first it could mend).
pub fn shown_item(content: &Content, inventory: &Inventory, recipe: &Recipe) -> Option<ItemState> {
    if let Some(output) = recipe.item_outputs().next() {
        return Some(output.item);
    }
    let repair = recipe.repair.as_ref()?;
    let worn = most_worn(content, inventory, recipe).map(|stack| stack.item);
    worn.or_else(|| {
        let mut carried = inventory.entries().iter().map(|stack| stack.item);
        carried.find(|item| repair.items.contains(item))
    })
    .or_else(|| repair.items.first().copied())
}

/// The copy a repair recipe would mend now: the most worn in `inventory`
/// of the tools it mends (`durability::most_worn`). `None` for another
/// recipe, or with none worn.
pub fn most_worn<'a>(
    content: &Content,
    inventory: &'a Inventory,
    recipe: &Recipe,
) -> Option<&'a ItemStack> {
    crate::durability::most_worn(content, inventory, &recipe.repair.as_ref()?.items)
}

/// How many of a recipe's input `input` `have` holds: of any of the item
/// states it takes.
pub fn held(have: &BTreeMap<ItemState, u32>, input: &RecipeInput) -> u32 {
    match input {
        RecipeInput::Item { items, .. } => items
            .iter()
            .map(|item| have.get(item).copied().unwrap_or(0))
            .fold(0, u32::saturating_add),
        _ => 0,
    }
}

/// What to call a recipe input taking any of `items`: the item's name for
/// one, or what their names share for several ("Planks", for planks of
/// any wood).
pub fn input_name(content: &Content, items: &[ItemState]) -> String {
    let names: Vec<&str> = items
        .iter()
        .filter_map(|&item| content.item_name(item))
        .collect();
    let Some(first) = names.first() else {
        return String::new();
    };
    if names.iter().all(|name| name == first) {
        return (*first).to_owned();
    }
    let words: Vec<Vec<&str>> = names.iter().map(|n| n.split(' ').collect()).collect();
    let shortest = words.iter().map(Vec::len).min().unwrap_or(0);
    let w = &words[0];
    let front = (0..shortest)
        .take_while(|&i| words.iter().all(|other| other[i] == w[i]))
        .count();
    let back = (0..shortest - front)
        .take_while(|&i| {
            words
                .iter()
                .all(|other| other[other.len() - 1 - i] == w[w.len() - 1 - i])
        })
        .count();
    let shared: Vec<&str> = w[..front]
        .iter()
        .chain(&w[w.len() - back..])
        .copied()
        .collect();
    if shared.is_empty() {
        format!("{first} or similar")
    } else {
        format!("any {}", shared.join(" "))
    }
}

/// Works a plan out, a recipe at a time.
struct Planner<'a> {
    content: &'a Content,
    /// The recipes it may make.
    known: Known<'a>,
    /// What the player has that hasn't been planned for yet.
    have: BTreeMap<ItemState, u32>,
    /// What earlier steps made that hasn't been planned for yet.
    made: BTreeMap<ItemState, u32>,
    steps: Vec<CraftStep>,
    /// The recipes being made, outermost first: one isn't made again to
    /// make its own ingredients.
    making: Vec<&'a str>,
    budget: u32,
    unit: u32,
    /// Rolls outputs by chance, on the server.
    rng: Option<&'a mut u64>,
}

/// A planner's state, to go back to when a way of making something fails.
struct Saved {
    have: BTreeMap<ItemState, u32>,
    made: BTreeMap<ItemState, u32>,
    steps: usize,
}

impl<'a> Planner<'a> {
    fn save(&self) -> Saved {
        Saved {
            have: self.have.clone(),
            made: self.made.clone(),
            steps: self.steps.len(),
        }
    }

    fn restore(&mut self, saved: Saved) {
        self.have = saved.have;
        self.made = saved.made;
        self.steps.truncate(saved.steps);
    }

    /// Plans making `recipe` once, its missing ingredients first. False if
    /// it can't be (and the planner is then partly changed: restore it).
    fn craft(&mut self, recipe: &'a Recipe, last: bool) -> bool {
        if self.budget == 0
            || !self.known.allows(&recipe.id)
            || self.making.len() >= MAX_DEPTH
            || self.making.contains(&recipe.id.as_str())
        {
            return false;
        }
        self.budget -= 1;
        self.making.push(&recipe.id);
        let done = self.take_inputs(recipe, last);
        self.making.pop();
        done
    }

    fn take_inputs(&mut self, recipe: &'a Recipe, last: bool) -> bool {
        let mut from_player = Vec::new();
        let mut from_job = Vec::new();
        let mut kept = Vec::new();
        // Inputs it uses up first, making what's missing, then those it
        // keeps: a step making an ingredient that keeps the same tool
        // gives it back to the job before this one looks for it.
        let (keeps, uses): (Vec<&RecipeInput>, Vec<&RecipeInput>) = recipe
            .inputs
            .iter()
            .partition(|input| matches!(input, RecipeInput::Item { keep: true, .. }));
        for input in uses.into_iter().chain(keeps) {
            let RecipeInput::Item { items, count, keep } = input else {
                return false;
            };
            let there = held(&self.made, input).saturating_add(held(&self.have, input));
            if there < *count && !self.make(items, count - there) {
                return false;
            }
            let mut need = *count;
            for (from, into) in [
                (&mut self.made, &mut from_job),
                (&mut self.have, &mut from_player),
            ] {
                for &item in items {
                    let Some(held) = from.get_mut(&item) else {
                        continue;
                    };
                    let taken = (*held).min(need);
                    if taken == 0 {
                        continue;
                    }
                    *held -= taken;
                    need -= taken;
                    add(into, item, taken);
                    if *keep {
                        add(&mut kept, item, taken);
                    }
                }
                from.retain(|_, count| *count > 0);
            }
            if need > 0 {
                return false;
            }
        }
        let sure: Items = recipe.sure_outputs().collect();
        if !last {
            for &(item, count) in &sure {
                *self.made.entry(item).or_insert(0) += count;
            }
        }
        // What it keeps is the job's again once it's done.
        for &(item, count) in &kept {
            *self.made.entry(item).or_insert(0) += count;
        }
        let outputs = match self.rng.as_deref_mut() {
            Some(rng) => recipe.roll_outputs(rng),
            None => sure,
        };
        self.steps.push(CraftStep {
            recipe: recipe.id.clone(),
            unit: self.unit,
            last,
            ticks: recipe.ticks,
            from_player,
            from_job,
            outputs,
            kept,
        });
        true
    }

    /// Plans making at least `short` of any of `items`, with the first hand
    /// recipe for one of them ([`Recipe::makes`]) that can. What a recipe
    /// only gives beside what it's for isn't a reason to make it: wanting
    /// rock never cracks the ore out of a vein's.
    fn make(&mut self, items: &[ItemState], short: u32) -> bool {
        let content = self.content;
        let wanted = |item: &ItemState| items.binary_search(item).is_ok();
        for recipe in content.hand_recipes() {
            if !recipe.makes().as_ref().is_some_and(wanted) {
                continue;
            }
            let per: u32 = recipe
                .sure_outputs()
                .filter(|(item, _)| wanted(item))
                .map(|(_, count)| count)
                .sum();
            if per == 0 {
                continue;
            }
            let saved = self.save();
            if (0..short.div_ceil(per)).all(|_| self.craft(recipe, false)) {
                return true;
            }
            self.restore(saved);
        }
        false
    }
}

/// Adds `count` of `item` to `items`.
pub fn add(items: &mut Items, item: ItemState, count: u32) {
    match items.iter_mut().find(|(there, _)| *there == item) {
        Some((_, there)) => *there += count,
        None => items.push((item, count)),
    }
}

/// A job in the player's crafting queue, as their client shows it.
#[derive(Reflect, Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CraftView {
    /// The job's number, to cancel it by.
    pub id: u32,
    /// What it makes: the recipe asked for's first item, and how many of
    /// it are still to come.
    pub item: ItemState,
    pub count: u32,
    /// What the step being made now makes (the item, or an ingredient on
    /// the way to it), and how far along it is, in network ticks.
    pub making: ItemState,
    pub ticks: u32,
    pub total: u32,
    /// Network ticks the whole job has left.
    pub ticks_left: u32,
    /// Whether the step is done but what it makes doesn't fit in the
    /// inventory, so it waits.
    pub blocked: bool,
    /// Whether it's a repair (a recipe with `repair`), which makes nothing
    /// new: `item` is what it mends.
    pub repair: bool,
}

#[cfg(test)]
mod tests;
