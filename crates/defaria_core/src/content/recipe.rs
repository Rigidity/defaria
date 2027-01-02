//! Recipes as content: `recipes/<name>.json5`, what a recipe takes and
//! makes: items, fluids and energy (see "Recipes" in `docs/modding.md`).
//! Its tags say who makes it: machines whose `recipes` name one of them,
//! and the player, by hand, for one tagged [`HAND`] (see `crafting`).
//!
//! A recipe with `materials` is a template: it's baked once for each
//! combination of its materials, with `{name}` in its inputs and outputs
//! filled with the material's id. A combination that names something that
//! isn't there (an ingot of coal) is skipped, so one file smelts every
//! `#ore` that has an ingot into it. Each baked recipe is a [`Recipe`] in
//! [`Content::recipes`], its item inputs already resolved to the item
//! states they take.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    BlockState, Content, FULL_FLUID, ItemState, Machine, MachineRecipes, Solver, StateName,
    check_namespace,
    drops::{ItemOutput, StateMiss, chance, count_range, item_state},
    matcher, qualify,
    schema::{
        BlockShapeDef, Condition, CountDef, MatchFields, MatcherDef, NotCondition, OneOrMany,
        RecipeDef, RecipeInputDef, RecipeOutputDef, RecipeRepairDef, ShapeRecipeDef,
    },
};
use crate::{inventory::model::is_unique, machine::SLOT_SIZE, network::TICKS_PER_SECOND};

mod shaped;

pub(super) use shaped::bake_shaped;

/// A recipe, baked: for a templated one, one combination of its materials.
#[derive(Debug, Clone, PartialEq)]
pub struct Recipe {
    /// Minimum heat in a fuel burner, ignored in other machines.
    pub min_heat: u32,
    /// Its file's id, and for a templated one its materials:
    /// `defaria:smelt_ore[ore=defaria:brindle]`. One a shape makes has the id
    /// of the block it gives, and one a file's `shapes` makes its shape's
    /// after the file's (`defaria:dye_wool(defaria:slab)[..]`). What a
    /// machine's progress is saved under.
    pub id: String,
    /// The id of the file it's from, which items teach it by: the start of
    /// its own.
    pub file: String,
    /// Who makes it: machines whose `recipes` name one of these, and the
    /// player for [`HAND`].
    pub tags: Vec<String>,
    pub inputs: Vec<RecipeInput>,
    pub outputs: Vec<RecipeOutput>,
    /// The worn tool a `hand` recipe mends, if it's a repair.
    pub repair: Option<Repair>,
    /// Only learned by analysing an item that teaches it, or from a script
    /// (`recipe_knowledge`), never from its ingredients.
    pub hidden: bool,
    /// How long it takes, in network ticks (at least 1).
    pub ticks: u32,
}

/// What a repair recipe mends: the most worn copy of any of `items` the
/// player carries, given back `share` of its durability (see
/// `durability::repair`). A part that wears (`item_parts`) comes with every
/// tool that has it.
#[derive(Debug, Clone, PartialEq)]
pub struct Repair {
    pub items: Vec<ItemState>,
    pub share: f32,
}

/// The recipe tag the player makes recipes by hand with, from the
/// inventory screen. Hand recipes take and give only items.
pub const HAND: &str = "hand";

/// What a recipe takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecipeInput {
    /// `count` of any of these item states, together; with `keep`, needed
    /// but not used up.
    Item {
        items: Vec<ItemState>,
        count: u32,
        keep: bool,
    },
    /// `amount` of a fluid, in [`FULL_FLUID`] units, by its block's id.
    Fluid { fluid: String, amount: u64 },
    /// Joules from the machine's buffer, over the recipe's time.
    Energy(u64),
}

/// What a recipe gives.
#[derive(Debug, Clone, PartialEq)]
pub enum RecipeOutput {
    /// Some of an item, maybe by chance or a count picked from a range.
    Item(ItemOutput),
    /// In [`FULL_FLUID`] units.
    Fluid { fluid: String, amount: u64 },
    /// Joules into the machine's buffer, over the recipe's time.
    Energy(u64),
}

impl RecipeInput {
    /// Whether an item input takes `item`.
    pub fn takes(&self, item: ItemState) -> bool {
        match self {
            RecipeInput::Item { items, .. } => items.binary_search(&item).is_ok(),
            RecipeInput::Fluid { .. } | RecipeInput::Energy(_) => false,
        }
    }
}

impl Recipe {
    /// The energy it uses, over its time: its energy inputs together.
    pub fn uses(&self) -> u64 {
        self.inputs
            .iter()
            .map(|input| match input {
                RecipeInput::Energy(energy) => *energy,
                RecipeInput::Item { .. } | RecipeInput::Fluid { .. } => 0,
            })
            .sum()
    }

    /// Its id without its materials: for a templated recipe, the id all its
    /// combinations share (`defaria:smelt_ore`). Those a file's `shapes`
    /// make have one of their own for each shape.
    pub fn template(&self) -> &str {
        self.id.split_once('[').map_or(&self.id, |(file, _)| file)
    }

    /// Whether `id` names it: its own, its [`Self::template`]'s or its
    /// file's.
    pub fn is_named(&self, id: &str) -> bool {
        [self.id.as_str(), self.template(), &self.file].contains(&id)
    }

    /// The item it's a way to make: the first it gives. Lists of recipes
    /// show those of one item together, as ways to make it. None for one
    /// that gives no item, or mends one.
    pub fn makes(&self) -> Option<ItemState> {
        let first = self.item_outputs().next()?;
        self.repair.is_none().then_some(first.item)
    }

    /// Whether they're two ways to make one item ([`Self::makes`]).
    pub fn makes_same(&self, other: &Recipe) -> bool {
        self.makes().is_some_and(|item| other.makes() == Some(item))
    }

    /// Whether it has `tag`.
    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }

    /// Whether a machine running `tags` runs it.
    pub fn runs_on(&self, tags: &[String]) -> bool {
        self.tags.iter().any(|tag| tags.contains(tag))
    }

    /// Its item outputs, in order.
    pub fn item_outputs(&self) -> impl Iterator<Item = &ItemOutput> + '_ {
        self.outputs.iter().filter_map(|output| match output {
            RecipeOutput::Item(output) => Some(output),
            _ => None,
        })
    }

    /// What it surely gives of each output, in order: its outputs that
    /// always come, at their least (see [`ItemOutput::sure`]).
    pub fn sure_outputs(&self) -> impl Iterator<Item = (ItemState, u32)> + '_ {
        self.item_outputs()
            .filter(|output| output.sure() > 0)
            .map(|output| (output.item, output.sure()))
    }

    /// Its item outputs this time: each rolled from `rng` (a SplitMix64
    /// state), those that come, each item once.
    pub fn roll_outputs(&self, rng: &mut u64) -> Vec<(ItemState, u32)> {
        let mut out: Vec<(ItemState, u32)> = Vec::new();
        for output in self.item_outputs() {
            let count = output.roll(rng);
            if count == 0 {
                continue;
            }
            match out.iter_mut().find(|(item, _)| *item == output.item) {
                Some((_, there)) => *there += count,
                None => out.push((output.item, count)),
            }
        }
        out
    }

    /// The energy it makes, over its time.
    pub fn generates(&self) -> u64 {
        self.outputs
            .iter()
            .map(|output| match output {
                RecipeOutput::Energy(energy) => *energy,
                _ => 0,
            })
            .sum()
    }
}

/// The part of `total` due on tick `tick` of `ticks`: the ticks add up to
/// exactly `total`.
pub fn share(total: u64, tick: u32, ticks: u32) -> u64 {
    let (total, tick, ticks) = (total as u128, tick as u128, ticks.max(1) as u128);
    (total * (tick + 1) / ticks - total * tick / ticks) as u64
}

impl Content {
    /// Can this machine run the recipe in principle, irrespective of
    /// what it currently holds? Used to list compatible machines.
    pub fn can_run(&self, machine: &Machine, recipe: &Recipe) -> bool {
        machine.recipes.as_ref().is_some_and(|spec| {
            recipe.runs_on(&spec.tags) && cannot_run(self, recipe, machine, spec).is_none()
        })
    }

    /// The recipe saved as `id` (see [`Recipe::id`]).
    pub fn recipe(&self, id: &str) -> Option<&Recipe> {
        self.recipe_index.get(id).map(|&i| &self.recipes[i])
    }

    /// Every recipe with one of `tags`, in load order (each mod's by id):
    /// the order a machine tries them in.
    pub fn recipes_of<'a>(&'a self, tags: &[String]) -> impl Iterator<Item = &'a Recipe> + use<'a> {
        // One tag, the usual case, is its list; several are merged from
        // theirs, each already in load order, so it never scans every
        // recipe.
        let list = |tag: &String| self.recipe_tags.get(tag).map_or(&[][..], Vec::as_slice);
        let (one, merged) = match tags {
            [tag] => (Some(list(tag)), None),
            _ => {
                let mut merged: Vec<usize> = tags.iter().flat_map(list).copied().collect();
                merged.sort_unstable();
                merged.dedup();
                (None, Some(merged))
            }
        };
        let one = one.into_iter().flatten().copied();
        one.chain(merged.into_iter().flatten())
            .map(|i| &self.recipes[i])
    }

    /// Every recipe the player makes by hand ([`HAND`]), in load order.
    pub fn hand_recipes(&self) -> impl Iterator<Item = &Recipe> + '_ {
        self.recipe_tags
            .get(HAND)
            .into_iter()
            .flatten()
            .map(|&i| &self.recipes[i])
    }

    /// How many seconds `item` burns for in a machine whose `burns` names
    /// `stat`, if it does: that stat of it (or its block), when it's more
    /// than 0.
    pub fn burn_seconds(&self, stat: &str, item: ItemState) -> Option<f32> {
        let seconds = self.item_state(item)?.stat(stat)?;
        (seconds.is_finite() && seconds > 0.0).then_some(seconds)
    }

    /// Whether some recipe with one of `tags` takes `item`.
    pub fn recipes_take(&self, tags: &[String], item: ItemState) -> bool {
        tags.iter().any(|tag| {
            self.recipe_items
                .get(tag)
                .is_some_and(|items| items.binary_search(&item).is_ok())
        })
    }

    /// Whether slot group `group` of `machine` takes `item`: a recipe
    /// machine's input groups take only what one of its type's recipes
    /// takes, so nothing goes in that would sit there for good, and the
    /// group a machine burns fuel from only fuel; every other group takes
    /// anything.
    pub fn slot_group_takes(&self, machine: &Machine, group: usize, item: ItemState) -> bool {
        if machine.charges == Some(group) {
            return self
                .item_state(item)
                .is_some_and(|state| state.stat(crate::portable::CAPACITY).is_some());
        }
        if let Some(burns) = machine.burns.as_ref().filter(|burns| burns.slots == group) {
            return self.burn_seconds(&burns.stat, item).is_some();
        }
        match &machine.recipes {
            Some(spec) if spec.input_slots.contains(&group) => self.recipes_take(&spec.tags, item),
            _ => true,
        }
    }

    /// Adds recipes, after every item has loaded.
    pub(super) fn add_recipes(&mut self, recipes: Vec<Recipe>) {
        for recipe in recipes {
            let index = self.recipes.len();
            for tag in &recipe.tags {
                let taken = self.recipe_items.entry(tag.clone()).or_default();
                for input in &recipe.inputs {
                    if let RecipeInput::Item { items, .. } = input {
                        taken.extend(items);
                    }
                }
                self.recipe_tags.entry(tag.clone()).or_default().push(index);
            }
            self.recipe_index.insert(recipe.id.clone(), index);
            self.recipes.push(recipe);
        }
        for items in self.recipe_items.values_mut() {
            items.sort();
            items.dedup();
        }
    }
}

/// Recipe setups that can never run, once every block and recipe has
/// loaded: errors for a recipe machine none of whose tags' recipes it can
/// run (or whose tags have none), warnings for one that can run only some
/// of them (another machine with the tag may run the rest) and for a
/// recipe no machine runs and the player can't make by hand. Each names
/// the block and the recipes.
pub(super) fn check_recipe_machines(content: &Content) -> (Vec<String>, Vec<String>) {
    let (mut errors, mut warnings) = (Vec::new(), Vec::new());
    let mut run: BTreeSet<&str> = BTreeSet::from([HAND]);
    for block in &content.blocks {
        let mut problems = BTreeSet::new();
        let mut runs_one = false;
        let mut mixed_heat = false;
        let mut tags = None;
        // One whose recipes are chosen offers only those it can run.
        let mut chooses = false;
        for offset in 0..block.state_count {
            let state = BlockState(block.first_state + offset);
            let Some(machine) = content.machine(state) else {
                continue;
            };
            let Some(spec) = &machine.recipes else {
                continue;
            };
            // A heat level describes all the energy in the burner.
            // Untagged power cannot be mixed into a graded fire.
            if machine
                .burns
                .as_ref()
                .is_some_and(|b| b.heat_stat.is_some())
                && (machine
                    .energy
                    .is_some_and(|e| e.max_in > 0 || e.generate > 0 || e.max_generate > 0)
                    || content
                        .recipes_of(&spec.tags)
                        .any(|recipe| recipe.generates() > 0))
            {
                mixed_heat = true;
            }
            tags = Some(spec.tags.as_slice());
            chooses |= spec.choose;
            for recipe in content.recipes_of(&spec.tags) {
                match cannot_run(content, recipe, machine, spec) {
                    Some(why) => {
                        problems.insert(format!("`{}` {why}", recipe.id));
                    }
                    None => runs_one = true,
                }
            }
        }
        let Some(tags) = tags else {
            continue;
        };
        if mixed_heat {
            errors.push(format!(
                "block `{}` uses `heat_stat`, so only fuel can supply its energy",
                block.id
            ));
        }
        run.extend(tags.iter().map(String::as_str));
        let kind = tags
            .iter()
            .map(|tag| format!("`{tag}`"))
            .collect::<Vec<_>>()
            .join(" or ");
        let problems: Vec<String> = problems.into_iter().collect();
        if content.recipes_of(tags).next().is_none() {
            errors.push(format!(
                "block `{}` runs {kind} recipes, and there are none",
                block.id
            ));
        } else if !runs_one {
            errors.push(format!(
                "block `{}` can't run any of its {kind} recipes: {}",
                block.id,
                problems.join("; ")
            ));
        } else if !problems.is_empty() && !chooses {
            warnings.push(format!(
                "block `{}` can't run some of its {kind} recipes: {}",
                block.id,
                problems.join("; ")
            ));
        }
    }
    let unmade: BTreeSet<String> = content
        .recipes
        .iter()
        .filter(|recipe| !recipe.tags.iter().any(|tag| run.contains(tag.as_str())))
        .map(|recipe| recipe.tags.join("`, `"))
        .collect();
    for tags in unmade {
        warnings.push(format!(
            "no machine runs recipes tagged `{tags}`, and they aren't `{HAND}` recipes"
        ));
    }
    // A hidden recipe no item teaches is likely a mistake, though a script
    // may teach it.
    let taught: BTreeSet<&str> = (content.items.iter())
        .flat_map(|item| item.teaches.iter().map(String::as_str))
        .collect();
    let mut untaught: Vec<&str> = (content.recipes.iter())
        .filter(|recipe| recipe.hidden && !taught.contains(recipe.id.as_str()))
        .map(|recipe| recipe.template())
        .collect();
    untaught.dedup();
    for file in untaught {
        warnings.push(format!(
            "recipe `{file}` is hidden, but no item `teaches` it, so only a script can teach it"
        ));
    }
    (errors, warnings)
}

/// Why `machine` can never run `recipe`, if it can't.
fn cannot_run(
    content: &Content,
    recipe: &Recipe,
    machine: &Machine,
    spec: &MachineRecipes,
) -> Option<String> {
    // How much of `fluid` the tanks `tanks` hold together, and how many
    // slots the groups `groups` have.
    let room = |tanks: &[usize], fluid: &str| -> u64 {
        tanks
            .iter()
            .map(|&tank| &machine.tanks[tank])
            .filter(|tank| tank.accepts.is_empty() || tank.accepts.iter().any(|f| f == fluid))
            .map(|tank| tank.capacity)
            .sum()
    };
    let slots =
        |groups: &[usize]| -> u32 { groups.iter().map(|&group| machine.slots[group].count).sum() };
    let unique = |item: ItemState| content.item_of(item).is_some_and(|item| item.unique);
    let blocks = |amount: u64| amount as f64 / FULL_FLUID as f64;
    if recipe.repair.is_some() {
        return Some("mends a tool, which only a player does".into());
    }
    for input in &recipe.inputs {
        match input {
            RecipeInput::Item { .. } if spec.input_slots.is_empty() => {
                return Some("takes items, and the machine has no input slot group".into());
            }
            RecipeInput::Fluid { fluid, .. }
                if !spec.input_tanks.iter().any(|&tank| {
                    let accepts = &machine.tanks[tank].accepts;
                    accepts.is_empty() || accepts.contains(fluid)
                }) =>
            {
                return Some(format!(
                    "takes `{fluid}`, and no input tank of the machine holds it"
                ));
            }
            _ => {}
        }
    }
    for input in &recipe.inputs {
        match input {
            // Unique items take a slot each.
            RecipeInput::Item { items, count, .. }
                if items.iter().all(|&item| unique(item)) && *count > slots(&spec.input_slots) =>
            {
                return Some(format!(
                    "takes {count} unique items, more than the machine's input slots ({})",
                    slots(&spec.input_slots)
                ));
            }
            RecipeInput::Fluid { fluid, amount } if *amount > room(&spec.input_tanks, fluid) => {
                return Some(format!(
                    "takes {} blocks of `{fluid}`, more than the machine's input tanks hold ({})",
                    blocks(*amount),
                    blocks(room(&spec.input_tanks, fluid))
                ));
            }
            _ => {}
        }
    }
    for output in &recipe.outputs {
        match output {
            RecipeOutput::Item { .. } if spec.output_slots.is_empty() => {
                return Some("gives items, and the machine has no output slot group".into());
            }
            RecipeOutput::Fluid { fluid, .. }
                if !spec.output_tanks.iter().any(|&tank| {
                    let accepts = &machine.tanks[tank].accepts;
                    accepts.is_empty() || accepts.contains(fluid)
                }) =>
            {
                return Some(format!(
                    "gives `{fluid}`, and no output tank of the machine holds it"
                ));
            }
            _ => {}
        }
    }
    for output in &recipe.outputs {
        match output {
            RecipeOutput::Item(output)
                if unique(output.item) && output.max > slots(&spec.output_slots) =>
            {
                return Some(format!(
                    "gives {} unique items, more than the machine's output slots ({})",
                    output.max,
                    slots(&spec.output_slots)
                ));
            }
            RecipeOutput::Fluid { fluid, amount } if *amount > room(&spec.output_tanks, fluid) => {
                return Some(format!(
                    "gives {} blocks of `{fluid}`, more than the machine's output tanks hold ({})",
                    blocks(*amount),
                    blocks(room(&spec.output_tanks, fluid))
                ));
            }
            _ => {}
        }
    }
    if let Some(why) = too_many_kinds(content, recipe, machine, spec) {
        return Some(why);
    }
    if recipe.min_heat > 0
        && let Some(burns) = &machine.burns
        && !(0..content.item_states.len()).any(|i| {
            let item = ItemState(i as u32);
            burns.heat(content, item) >= recipe.min_heat
                && content.burn_seconds(&burns.stat, item).is_some()
        })
    {
        return Some(format!(
            "needs heat {}, but no fuel is hot enough",
            recipe.min_heat
        ));
    }
    // Energy it uses has to get into its buffer: through a port that
    // takes it from a network, or made by the machine itself (burning
    // fuel, say).
    if spec.uses(recipe) > 0
        && let Some(energy) = machine.energy
    {
        let fed = energy.max_in > 0
            && machine.ports.iter().any(|port| {
                port.role.takes() && content.networks[port.network].solver == Solver::Energy
            });
        if !fed && energy.generate == 0 && energy.max_generate == 0 && machine.burns.is_none() {
            return Some(
                "uses energy, and nothing can fill the machine's buffer (no port taking it \
                 with a `max_in`, no `generate` or `max_generate`, and no `burns`)"
                    .into(),
            );
        }
    }
    let capacity = machine.energy.map(|energy| energy.capacity);
    for (energy, what) in [(spec.uses(recipe), "uses"), (recipe.generates(), "makes")] {
        let per_tick = energy.div_ceil(spec.ticks(recipe).into());
        match capacity {
            _ if energy == 0 => {}
            None => {
                return Some(format!(
                    "{what} energy, and the machine has no energy buffer"
                ));
            }
            Some(capacity) if per_tick > capacity => {
                return Some(format!(
                    "{what} {per_tick} J a tick, more than the machine's buffer holds ({capacity} J)"
                ));
            }
            _ => {}
        }
    }
    None
}

/// Why a recipe's inputs, or its outputs, can't all be in the machine at
/// once, if they can't: each slot holds one kind of item (a slot's worth,
/// or one unique item) and each tank one fluid.
fn too_many_kinds(
    content: &Content,
    recipe: &Recipe,
    machine: &Machine,
    spec: &MachineRecipes,
) -> Option<String> {
    let fits = |items: &[ItemState], size: u32| {
        items
            .iter()
            .map(|&item| {
                crate::machine::SlotGroup::capacity(
                    content,
                    &crate::inventory::ItemStack::one(item),
                    size,
                )
            })
            .max()
            .unwrap_or(1)
    };
    // Try the lightest alternative in each group, using larger slots
    // first. Stop as soon as this kind has enough room.
    let slots_for = |groups: &[usize], mut count: u32, items: &[ItemState]| {
        let mut sizes: Vec<_> = groups.iter().map(|&group| &machine.slots[group]).collect();
        sizes.sort_unstable_by_key(|group| std::cmp::Reverse(group.size));
        let mut needed = 0;
        for group in sizes {
            let capacity = fits(items, group.size);
            let used = group.count.min(count.div_ceil(capacity));
            count = count.saturating_sub(used * capacity);
            needed += used;
            if count == 0 {
                return needed;
            }
        }
        needed + 1
    };
    let slots =
        |groups: &[usize]| -> u32 { groups.iter().map(|&group| machine.slots[group].count).sum() };
    // Tanks among `tanks` that take one of `fluids`.
    let tanks = |tanks: &[usize], fluids: &BTreeSet<&str>| {
        tanks
            .iter()
            .map(|&tank| &machine.tanks[tank])
            .filter(|tank| {
                tank.accepts.is_empty() || tank.accepts.iter().any(|f| fluids.contains(f.as_str()))
            })
            .count()
    };

    // Item inputs that can't share a slot (none of their items in common)
    // need slots of their own.
    let mut counts: BTreeMap<&[ItemState], u32> = BTreeMap::new();
    for input in &recipe.inputs {
        if let RecipeInput::Item { items, count, .. } = input {
            *counts.entry(items).or_default() += count;
        }
    }
    let items: Vec<_> = counts.into_iter().collect();
    // Combine matchers that could share a stack. A separate kind
    // (for example, glass alongside two kinds of stone) always needs
    // its own slots, even when other inputs overlap.
    let mut remaining = items.clone();
    let mut apart = true;
    let mut needed = 0;
    while let Some((first, count)) = remaining.pop() {
        let mut group = vec![(first, count)];
        let mut i = 0;
        while i < group.len() {
            let (set, _) = group[i];
            remaining.retain(|&(other, count)| {
                let overlaps = set.iter().any(|item| other.binary_search(item).is_ok());
                if overlaps {
                    group.push((other, count));
                }
                !overlaps
            });
            i += 1;
        }
        if group.len() == 1 {
            needed += slots_for(&spec.input_slots, count, first);
            continue;
        }
        apart = false;
        // Even if every input could use the lightest alternative,
        // the whole group must fit, as must each individual input.
        let total = group.iter().map(|(_, count)| count).sum();
        let alternatives: Vec<_> = group
            .iter()
            .flat_map(|(set, _)| set.iter().copied())
            .collect();
        let mut minimum = slots_for(&spec.input_slots, total, &alternatives);
        for &(set, count) in &group {
            minimum = minimum.max(slots_for(&spec.input_slots, count, set));
        }
        // One stack requires a single item matching every input.
        if minimum == 1
            && !first.iter().any(|item| {
                group.iter().all(|(set, _)| set.binary_search(item).is_ok())
                    && slots_for(&spec.input_slots, total, std::slice::from_ref(item)) == 1
            })
        {
            minimum = 2;
        }
        needed += minimum;
    }
    if needed > slots(&spec.input_slots) {
        return Some(format!(
            "takes items needing {needed} slots, more than the machine's input slots ({})",
            slots(&spec.input_slots)
        ));
    }
    // Distinct inputs can't all claim the largest slot. For each
    // cutoff, even giving every kind all smaller slots to itself must
    // leave no more demand for large slots than actually exist.
    if apart && items.len() > 1 && spec.input_slots.len() > 1 {
        for &index in &spec.input_slots {
            let size = machine.slots[index].size;
            let larger: Vec<_> = spec
                .input_slots
                .iter()
                .copied()
                .filter(|&i| machine.slots[i].size > size)
                .collect();
            if larger.is_empty() {
                continue;
            }
            let need: u32 = items
                .iter()
                .map(|(items, count)| {
                    let room: u32 = spec
                        .input_slots
                        .iter()
                        .map(|&i| &machine.slots[i])
                        .filter(|g| g.size <= size)
                        .map(|g| g.count * fits(items, g.size))
                        .sum();
                    slots_for(&larger, count.saturating_sub(room), items)
                })
                .sum();
            if need > slots(&larger) {
                return Some("takes more items than fit in the machine's large input slots".into());
            }
        }
    }
    let mut outputs: BTreeMap<ItemState, u32> = BTreeMap::new();
    for output in &recipe.outputs {
        if let RecipeOutput::Item(output) = output {
            *outputs.entry(output.item).or_default() += output.max;
        }
    }
    if !outputs.is_empty() {
        let needed: u32 = outputs
            .iter()
            .map(|(&item, &count)| slots_for(&spec.output_slots, count, &[item]))
            .sum();
        if needed > slots(&spec.output_slots) {
            return Some(format!(
                "gives items needing {needed} slots, more than the machine's output slots ({})",
                slots(&spec.output_slots)
            ));
        }
    }

    if outputs.len() > 1 && spec.output_slots.len() > 1 {
        // Follow the same allocation order as a finishing recipe.
        let mut empty = crate::machine::Slots::of(&machine.slots);
        for output in recipe.item_outputs() {
            let stack = crate::inventory::ItemStack::new(output.item, output.max);
            if empty
                .insert_into(content, &spec.output_slots, stack)
                .is_some()
            {
                return Some("gives more items than fit in the machine's output slots".into());
            }
        }
    }

    for (fluids, side, groups) in [
        (
            recipe
                .inputs
                .iter()
                .filter_map(|input| match input {
                    RecipeInput::Fluid { fluid, .. } => Some(fluid.as_str()),
                    RecipeInput::Item { .. } | RecipeInput::Energy(_) => None,
                })
                .collect::<BTreeSet<&str>>(),
            "takes",
            &spec.input_tanks,
        ),
        (
            recipe
                .outputs
                .iter()
                .filter_map(|output| match output {
                    RecipeOutput::Fluid { fluid, .. } => Some(fluid.as_str()),
                    _ => None,
                })
                .collect(),
            "gives",
            &spec.output_tanks,
        ),
    ] {
        let room = tanks(groups, &fluids);
        if fluids.len() > 1 && fluids.len() > room {
            let which = if side == "takes" { "input" } else { "output" };
            return Some(format!(
                "{side} {} fluids, more than the machine's {which} tanks that hold them ({room})",
                fluids.len()
            ));
        }
    }
    None
}

/// Why a combination of a recipe's materials didn't bake.
enum Miss {
    /// It names something that isn't there for these materials (an ingot
    /// of coal): skipped, unless every combination is.
    Skip(String),
    /// A mistake whatever the materials.
    Fail(String),
}

impl From<String> for Miss {
    fn from(error: String) -> Self {
        Miss::Fail(error)
    }
}

/// Bakes recipe file `id` (in mod `namespace`): one recipe, or one for each
/// combination of its materials that works.
pub(super) fn bake_recipe(
    id: &str,
    namespace: &str,
    def: &RecipeDef,
    content: &Content,
) -> Result<Vec<Recipe>, String> {
    check_tags_and_time(&def.tags, def.time)?;
    if def.inputs.is_empty() {
        return Err("a recipe needs at least one input".into());
    }
    let mut names = Vec::new();
    for (name, materials) in &def.materials {
        check_namespace(name).map_err(|error| format!("recipe material name {error}"))?;
        names.push((
            name.clone(),
            materials_of(name, materials, namespace, content)?,
        ));
    }

    let mut recipes = Vec::new();
    let mut skipped = None;
    let combinations = names.iter().map(|(_, m)| m.len()).product::<usize>();
    for n in 0..combinations {
        let mut rest = n;
        let mut values = Vec::new();
        for (name, materials) in names.iter().rev() {
            values.push((name.clone(), materials[rest % materials.len()].clone()));
            rest /= materials.len();
        }
        values.reverse();
        match bake_one(id, namespace, def, &values, content) {
            Ok(recipe) => recipes.push(recipe),
            Err(Miss::Skip(why)) if !names.is_empty() => {
                skipped.get_or_insert(why);
            }
            Err(Miss::Skip(why) | Miss::Fail(why)) => return Err(why),
        }
    }
    if recipes.is_empty() {
        return Err(format!(
            "no combination of its materials makes a recipe: {}",
            skipped.unwrap_or_default()
        ));
    }
    Ok(recipes)
}

/// Checks a recipe's `tags` and `time`, whether a file's or a shape's.
fn check_tags_and_time(tags: &OneOrMany, time: f32) -> Result<(), String> {
    if tags.values().is_empty() {
        return Err("a recipe needs at least one tag".into());
    }
    for tag in tags.values() {
        check_namespace(tag).map_err(|error| format!("recipe tag {error}"))?;
    }
    if !(time.is_finite() && time > 0.0) {
        return Err(format!("`time` is {time}; it must be over 0 seconds"));
    }
    Ok(())
}

/// Checks a shape's `recipe`, whatever blocks it's for.
pub(super) fn check_shape_recipe(def: &ShapeRecipeDef) -> Result<(), String> {
    check_tags_and_time(&def.tags, def.time)?;
    for (name, count) in [("takes", def.takes), ("makes", def.makes)] {
        let count = count.unwrap_or(1);
        if count == 0 || count > SLOT_SIZE {
            return Err(format!("`{name}` is {count}; give 1 to {SLOT_SIZE}"));
        }
    }
    Ok(())
}

/// The recipes that cut block `block` into the block `shaped` that `shape`
/// makes of it, as its `recipe`, `def`, says: one for each state of its
/// item, from the block in the same materials, whatever its properties the
/// shape leaves out. None if either has no item.
///
/// What recipe files replace is left out, so this is after the files'
/// recipes are added: one that also surely makes the item from the block takes
/// the place of this one for the tags it has. A hidden one doesn't, as
/// it's an extra way to make something.
pub(super) fn bake_shape_recipes(
    def: &ShapeRecipeDef,
    shape: &BlockShapeDef,
    block: &str,
    shaped: &str,
    content: &Content,
) -> Result<Vec<Recipe>, String> {
    let (Some(from), Some(item)) = (content.item(block), content.item(shaped)) else {
        return Ok(Vec::new());
    };
    let is_block = |item: &ItemState| {
        (from.first_state..from.first_state + from.state_count).contains(&item.0)
    };
    // The recipe a file would have for each, both ids given their mods.
    let recipe = |tags: Vec<String>, values: &[(String, String)]| RecipeDef {
        tags: OneOrMany::Many(tags),
        materials: BTreeMap::new(),
        inputs: vec![RecipeInputDef {
            keep: None,
            item: Some(MatcherDef::Id(block.to_owned())),
            // The block's own properties. The shape may have one with the
            // name of one it leaves out of the block's, which isn't it.
            when: (values.iter())
                .filter(|(name, _)| !shape.properties.contains_key(name))
                .filter(|(name, _)| from.properties.iter().any(|p| p.name == *name))
                .map(|(name, value)| {
                    let is = Condition::Is(OneOrMany::One(value.clone()));
                    (name.clone(), is)
                })
                .collect(),
            materials: None,
            count: def.takes,
            fluid: None,
            amount: None,
            energy: None,
        }],
        outputs: vec![RecipeOutputDef {
            item: Some(shaped.to_owned()),
            properties: values.iter().cloned().collect(),
            count: def.makes.map(CountDef::Fixed),
            chance: None,
            fluid: None,
            amount: None,
            energy: None,
        }],
        repair: None,
        shapes: false,
        hidden: false,
        time: def.time,
        min_heat: 0,
    };
    let namespace = shaped.split(':').next().unwrap_or_default();
    let mut recipes = Vec::new();
    for state in item.first_state..item.first_state + item.state_count {
        let state = ItemState(state);
        let cuts = |recipe: &Recipe| {
            !recipe.hidden
                && (recipe.sure_outputs()).any(|(item, _)| item == state)
                && recipe.inputs.iter().any(|input| {
                    matches!(input, RecipeInput::Item { items, .. } if items.iter().any(is_block))
                })
        };
        let mut tags = def.tags.values().to_vec();
        tags.retain(|tag| !content.recipes_of(std::slice::from_ref(tag)).any(cuts));
        let Some(info) = content.item_state(state).filter(|_| !tags.is_empty()) else {
            continue;
        };
        let id = StateName::new(shaped, info.values.iter().cloned()).to_string();
        recipes.extend(bake_recipe(
            &id,
            namespace,
            &recipe(tags, &info.values),
            content,
        )?);
    }
    Ok(recipes)
}

/// The materials a recipe's material name stands for, each once.
fn materials_of(
    name: &str,
    materials: &OneOrMany,
    namespace: &str,
    content: &Content,
) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for entry in materials.values() {
        let found: Vec<String> = if let Some(tag) = entry.strip_prefix('#') {
            content
                .materials
                .values()
                .filter(|material| material.has_tag(tag))
                .map(|material| material.id.clone())
                .collect()
        } else {
            let id = qualify(entry, namespace)?;
            if !content.materials.contains_key(&id) {
                return Err(format!(
                    "material `{name}` names `{id}`, which isn't a material"
                ));
            }
            vec![id]
        };
        for id in found {
            if !out.contains(&id) {
                out.push(id);
            }
        }
    }
    if out.is_empty() {
        return Err(format!("material `{name}` names no materials"));
    }
    Ok(out)
}

/// Fills `{name}` in `text` with the material's id. Whether anything was
/// filled is returned too: what a templated value names may be missing for
/// some materials.
fn fill(text: &str, values: &[(String, String)]) -> Result<(String, bool), String> {
    let mut out = String::new();
    let mut rest = text;
    let mut filled = false;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let end = rest[start..]
            .find('}')
            .ok_or_else(|| format!("`{text}` has a `{{` with no `}}`"))?;
        let name = &rest[start + 1..start + end];
        let value = values.iter().find(|(n, _)| n == name).ok_or_else(|| {
            format!("`{text}` uses `{{{name}}}`, which isn't one of the recipe's `materials`")
        })?;
        out.push_str(&value.1);
        filled = true;
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    Ok((out, filled))
}

fn bake_one(
    file_id: &str,
    namespace: &str,
    def: &RecipeDef,
    values: &[(String, String)],
    content: &Content,
) -> Result<Recipe, Miss> {
    let id = StateName::new(file_id, values.iter().cloned()).to_string();
    let mut inputs = Vec::new();
    for (i, input) in def.inputs.iter().enumerate() {
        let input =
            bake_input(input, namespace, values, content).map_err(|miss| at("input", i, miss))?;
        inputs.push(input);
    }
    let mut outputs = Vec::new();
    for (i, output) in def.outputs.iter().enumerate() {
        let output = bake_output(output, namespace, values, content)
            .map_err(|miss| at("output", i, miss))?;
        outputs.push(output);
    }
    let repair = def
        .repair
        .as_ref()
        .map(|repair| bake_repair(repair, namespace, values, content))
        .transpose()
        .map_err(|miss| at("repair", 0, miss))?;
    let ticks = (def.time * TICKS_PER_SECOND as f32).round().max(1.0) as u32;
    let mut tags: Vec<String> = Vec::new();
    for tag in def.tags.values() {
        if !tags.contains(tag) {
            tags.push(tag.clone());
        }
    }
    let recipe = Recipe {
        id,
        // A shape's are baked one by one, with their materials in the id.
        file: file_id.split('[').next().unwrap_or(file_id).to_owned(),
        tags,
        inputs,
        outputs,
        repair,
        hidden: def.hidden,
        min_heat: def.min_heat,
        ticks,
    };
    if recipe.min_heat > 0 && (recipe.uses() == 0 || recipe.has_tag(HAND)) {
        return Err(Miss::Fail(
            "min_heat needs a machine recipe with an energy input".into(),
        ));
    }
    if recipe.repair.is_some() && recipe.tags != [HAND] {
        return Err(Miss::Fail(format!(
            "only the player repairs, by hand: tag it `{HAND}`, and only that"
        )));
    }
    if recipe.has_tag(HAND) {
        check_hand(&recipe).map_err(Miss::Fail)?;
    }
    // One a file writes out may do that, as a new one in the editor does
    // until it's filled in.
    if !values.is_empty()
        && recipe.repair.is_none()
        && only_gives_back(&recipe.inputs, &recipe.outputs, content)
    {
        return Err(Miss::Skip("it only gives back what it takes".into()));
    }
    Ok(recipe)
}

/// Whether all a recipe gives is items it takes at least as many of, so
/// making it changes nothing: white wool dyed white. A unique item is never
/// one it takes: a new copy isn't worn, and holds nothing.
fn only_gives_back(inputs: &[RecipeInput], outputs: &[RecipeOutput], content: &Content) -> bool {
    let taken = |item: ItemState| -> u32 {
        let of_it = |input: &RecipeInput| match input {
            RecipeInput::Item {
                items,
                count,
                keep: false,
            } if *items == [item] => *count,
            _ => 0,
        };
        inputs.iter().map(of_it).sum()
    };
    let given = |item: ItemState| -> u32 {
        let of_it = |output: &RecipeOutput| match output {
            RecipeOutput::Item(output) if output.item == item => output.max,
            _ => 0,
        };
        outputs.iter().map(of_it).sum()
    };
    let given_back = |output: &RecipeOutput| {
        matches!(output, RecipeOutput::Item(ItemOutput { item, .. })
            if !is_unique(content, *item) && given(*item) <= taken(*item))
    };
    !outputs.is_empty() && outputs.iter().all(given_back)
}

/// What a recipe's `repair` mends: the tools its matcher matches, each of
/// which must wear.
fn bake_repair(
    def: &RecipeRepairDef,
    namespace: &str,
    values: &[(String, String)],
    content: &Content,
) -> Result<Repair, Miss> {
    let share = def.share.unwrap_or(1.0);
    if !(share.is_finite() && share > 0.0 && share <= 1.0) {
        return Err(Miss::Fail(format!(
            "`share` is {share}; it must be over 0 and at most 1"
        )));
    }
    let mut items = matched_states(
        &def.item,
        &def.when,
        def.materials.as_ref(),
        namespace,
        values,
        content,
    )?;
    if let Some(&item) = items.iter().find(|&&item| !content.item_wears(item)) {
        return Err(Miss::Fail(format!(
            "it repairs `{}`, which doesn't wear (no `tool.durability`, nor is it a tool's \
             part that does)",
            content.item_name(item).unwrap_or_default()
        )));
    }
    // A part is mended on the tools it's fitted to as well.
    for part in items.clone() {
        for tool in content.worn_by(part) {
            if !items.contains(&tool) {
                items.push(tool);
            }
        }
    }
    Ok(Repair { items, share })
}

/// Why the player can't make `recipe` by hand, if they can't: hand recipes
/// take and give only items, and give at least one.
fn check_hand(recipe: &Recipe) -> Result<(), String> {
    let items_only = recipe
        .inputs
        .iter()
        .all(|input| matches!(input, RecipeInput::Item { .. }))
        && recipe
            .outputs
            .iter()
            .all(|output| matches!(output, RecipeOutput::Item { .. }));
    if !items_only {
        return Err(format!(
            "a `{HAND}` recipe takes and gives only items, not fluids or energy"
        ));
    }
    if recipe.item_outputs().next().is_none() && recipe.repair.is_none() {
        return Err(format!(
            "a `{HAND}` recipe gives at least one item, or repairs something"
        ));
    }
    if recipe.repair.is_some()
        && recipe
            .inputs
            .iter()
            .any(|input| matches!(input, RecipeInput::Item { keep: true, .. }))
    {
        return Err("a repair takes its tool as `repair`, not as a kept input".into());
    }
    Ok(())
}

fn at(what: &str, i: usize, miss: Miss) -> Miss {
    let say = |why: String| format!("{what} {}: {why}", i + 1);
    match miss {
        Miss::Skip(why) => Miss::Skip(say(why)),
        Miss::Fail(why) => Miss::Fail(say(why)),
    }
}

/// How many of an item, 1 to a slot's worth.
fn count(count: Option<u32>) -> Result<u32, Miss> {
    let count = count.unwrap_or(1);
    if count == 0 || count > SLOT_SIZE {
        return Err(Miss::Fail(format!(
            "`count` is {count}; give 1 to {SLOT_SIZE}"
        )));
    }
    Ok(count)
}

/// A fluid's id and amount, in [`FULL_FLUID`] units.
fn fluid(
    fluid: &str,
    amount: Option<f32>,
    namespace: &str,
    values: &[(String, String)],
    content: &Content,
) -> Result<(String, u64), Miss> {
    let (fluid, filled) = fill(fluid, values)?;
    let id = qualify(&fluid, namespace)?;
    let is_fluid = content
        .block(&id)
        .is_some_and(|block| content.state(block.default_state()).is_fluid());
    if !is_fluid {
        let why = format!("`{id}` isn't a fluid");
        return Err(if filled {
            Miss::Skip(why)
        } else {
            Miss::Fail(why)
        });
    }
    let amount = amount.ok_or_else(|| Miss::Fail("a fluid needs an `amount`".into()))?;
    let units = (amount * FULL_FLUID as f32).round();
    if !(amount.is_finite() && units >= 1.0) {
        return Err(Miss::Fail(format!(
            "`amount` is {amount}; it must be at least a thousandth of a block"
        )));
    }
    Ok((id, units as u64))
}

fn bake_input(
    def: &RecipeInputDef,
    namespace: &str,
    values: &[(String, String)],
    content: &Content,
) -> Result<RecipeInput, Miss> {
    match (&def.item, &def.fluid, def.energy) {
        (Some(_), None, None) => {
            if def.amount.is_some() {
                return Err(Miss::Fail("an item has a `count`, not an `amount`".into()));
            }
            let (items, count) = (
                item_states(def, namespace, values, content)?,
                count(def.count)?,
            );
            Ok(RecipeInput::Item {
                items,
                count,
                keep: def.keep.unwrap_or(false),
            })
        }
        (None, Some(name), None) => {
            if def.count.is_some()
                || !def.when.is_empty()
                || def.materials.is_some()
                || def.keep.is_some()
            {
                return Err(Miss::Fail(
                    "a fluid has an `amount`, not a `count`, `when`, `materials` or `keep`".into(),
                ));
            }
            let (fluid, amount) = fluid(name, def.amount, namespace, values, content)?;
            Ok(RecipeInput::Fluid { fluid, amount })
        }
        (None, None, Some(energy)) => {
            if def.count.is_some()
                || def.amount.is_some()
                || !def.when.is_empty()
                || def.materials.is_some()
                || def.keep.is_some()
            {
                return Err(Miss::Fail(
                    "`energy` is a number of joules on its own".into(),
                ));
            }
            if energy == 0 {
                return Err(Miss::Fail(
                    "`energy` is 0; use some, or leave it out".into(),
                ));
            }
            Ok(RecipeInput::Energy(energy))
        }
        _ => Err(Miss::Fail(
            "an input is an `item`, a `fluid` or `energy`".into(),
        )),
    }
}

/// The item states an item input takes: those its `item`, `when` and
/// `materials` match, as a matcher's object form, with the recipe's
/// materials filled in. A matcher that matches nothing once a material
/// is filled in skips the combination.
fn item_states(
    def: &RecipeInputDef,
    namespace: &str,
    values: &[(String, String)],
    content: &Content,
) -> Result<Vec<ItemState>, Miss> {
    let Some(item) = &def.item else {
        return Err(Miss::Fail("an item input needs an `item`".into()));
    };
    matched_states(
        item,
        &def.when,
        def.materials.as_ref(),
        namespace,
        values,
        content,
    )
}

/// The item states a matcher's object form `{ item, when, materials }`
/// matches, with the recipe's materials filled in. A matcher that matches
/// nothing once a material is filled in skips the combination.
fn matched_states(
    item: &MatcherDef,
    when: &BTreeMap<String, Condition>,
    materials: Option<&OneOrMany>,
    namespace: &str,
    values: &[(String, String)],
    content: &Content,
) -> Result<Vec<ItemState>, Miss> {
    let matcher = if when.is_empty() && materials.is_none() {
        item.clone()
    } else {
        MatcherDef::Fields(MatchFields {
            of: Some(Box::new(item.clone())),
            item: true,
            when: when.clone(),
            materials: materials.cloned(),
        })
    };
    let (matcher, filled) = fill_matcher(&matcher, values)?;
    matcher::item_states(&matcher, namespace, content).map_err(|why| {
        if filled {
            Miss::Skip(why)
        } else {
            Miss::Fail(why)
        }
    })
}

/// Fills `{name}` in each of `texts`, and says whether any was filled.
fn fill_all(texts: &[String], values: &[(String, String)]) -> Result<(Vec<String>, bool), String> {
    let mut any = false;
    let out = texts
        .iter()
        .map(|text| {
            let (text, filled) = fill(text, values)?;
            any |= filled;
            Ok(text)
        })
        .collect::<Result<_, String>>()?;
    Ok((out, any))
}

/// A `when` with the recipe's materials filled in.
fn fill_when(
    when: &BTreeMap<String, Condition>,
    values: &[(String, String)],
) -> Result<(BTreeMap<String, Condition>, bool), String> {
    let mut any = false;
    let mut out = BTreeMap::new();
    for (name, condition) in when {
        let condition = match condition {
            Condition::Is(patterns) => {
                let (patterns, filled) = fill_all(patterns.values(), values)?;
                any |= filled;
                Condition::Is(OneOrMany::Many(patterns))
            }
            Condition::Not(not) => {
                let (patterns, filled) = fill_all(not.not.values(), values)?;
                any |= filled;
                Condition::Not(NotCondition {
                    not: OneOrMany::Many(patterns),
                })
            }
        };
        out.insert(name.clone(), condition);
    }
    Ok((out, any))
}

/// A matcher with the recipe's materials filled in.
fn fill_matcher(
    def: &MatcherDef,
    values: &[(String, String)],
) -> Result<(MatcherDef, bool), String> {
    Ok(match def {
        MatcherDef::Id(id) => {
            let (id, filled) = fill(id, values)?;
            (MatcherDef::Id(id), filled)
        }
        MatcherDef::Any(list) => {
            let mut any = false;
            let mut out = Vec::new();
            for def in list {
                let (def, filled) = fill_matcher(def, values)?;
                any |= filled;
                out.push(def);
            }
            (MatcherDef::Any(out), any)
        }
        MatcherDef::Not(def) => {
            let (def, filled) = fill_matcher(def, values)?;
            (MatcherDef::Not(Box::new(def)), filled)
        }
        MatcherDef::Fields(fields) => {
            let (of, mut any) = match &fields.of {
                Some(of) => {
                    let (of, filled) = fill_matcher(of, values)?;
                    (Some(Box::new(of)), filled)
                }
                None => (None, false),
            };
            let (when, filled) = fill_when(&fields.when, values)?;
            any |= filled;
            let materials = match &fields.materials {
                Some(materials) => {
                    let (out, filled) = fill_all(materials.values(), values)?;
                    any |= filled;
                    Some(OneOrMany::Many(out))
                }
                None => None,
            };
            (
                MatcherDef::Fields(MatchFields {
                    of,
                    item: fields.item,
                    when,
                    materials,
                }),
                any,
            )
        }
    })
}

fn bake_output(
    def: &RecipeOutputDef,
    namespace: &str,
    values: &[(String, String)],
    content: &Content,
) -> Result<RecipeOutput, Miss> {
    match (&def.item, &def.fluid, def.energy) {
        (Some(item), None, None) => {
            if def.amount.is_some() {
                return Err(Miss::Fail("an item has a `count`, not an `amount`".into()));
            }
            let (item, _) = fill(item, values)?;
            let id = qualify(&item, namespace)?;
            let item = content
                .item(&id)
                .ok_or_else(|| Miss::Fail(format!("no item `{id}`")))?;
            let mut pairs = Vec::new();
            let mut filled = false;
            for (name, value) in &def.properties {
                let (value, filled_this) = fill(value, values)?;
                filled |= filled_this;
                pairs.push((name.as_str(), value));
            }
            // A material filled in that the item doesn't come in skips the
            // combination.
            let state = item_state(item, &pairs, namespace).map_err(|miss| match miss {
                StateMiss::Value(why) if filled => Miss::Skip(why),
                miss => Miss::Fail(miss.why()),
            })?;
            let (min, max) = count_range(def.count).map_err(Miss::Fail)?;
            Ok(RecipeOutput::Item(ItemOutput {
                item: state,
                min,
                max,
                chance: chance(def.chance).map_err(Miss::Fail)?,
            }))
        }
        (None, Some(name), None) => {
            if def.count.is_some() || !def.properties.is_empty() || def.chance.is_some() {
                return Err(Miss::Fail(
                    "a fluid has an `amount`, not a `count`, `properties` or `chance`".into(),
                ));
            }
            let (fluid, amount) = fluid(name, def.amount, namespace, values, content)?;
            Ok(RecipeOutput::Fluid { fluid, amount })
        }
        (None, None, Some(energy)) => {
            if def.count.is_some() || def.amount.is_some() || !def.properties.is_empty() {
                return Err(Miss::Fail(
                    "`energy` is a number of joules on its own".into(),
                ));
            }
            if energy == 0 {
                return Err(Miss::Fail(
                    "`energy` is 0; make some, or leave it out".into(),
                ));
            }
            Ok(RecipeOutput::Energy(energy))
        }
        _ => Err(Miss::Fail(
            "an output is an `item`, a `fluid` or `energy`".into(),
        )),
    }
}

#[cfg(test)]
mod tests;
