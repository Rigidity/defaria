//! Which recipes a player knows: those they can make the ingredients of.
//!
//! - A player's [`RecipeKnowledge`] is what they've carried (every item
//!   state that's been in their inventory, by saved name) and the recipes
//!   they've learned otherwise (by analysing an item, or from a script).
//!   It's saved with them and only grows.
//! - A recipe is known ([`known_recipes`]) once each of its item inputs is
//!   something they've carried, or that a recipe they know makes (unless
//!   it's `hidden`, which is only learned otherwise): worked
//!   out to a fixpoint, so carrying stone opens the stone pickaxe once
//!   sticks are known to be makeable from logs carried before. Fluid and
//!   energy inputs don't count against it.
//! - The server works it out as their inventory changes and sends their
//!   client the ids ([`KnownRecipes`]); hand crafting offers and plans only
//!   known recipes. Creative knows everything.

use std::collections::BTreeSet;

use bevy::prelude::*;

use crate::{
    content::{Content, ItemState, RecipeInput},
    inventory::Inventory,
};

/// What a player has carried and learned, which decides the recipes they
/// know. Saved in their file.
#[derive(Component, Reflect, Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[reflect(Component)]
#[serde(deny_unknown_fields)]
pub struct RecipeKnowledge {
    /// Every item they've carried, by saved name
    /// (`Content::saved_item_name`).
    #[serde(default)]
    pub carried: BTreeSet<String>,
    /// Recipes they've learned other than by their ingredients, by id.
    #[serde(default)]
    pub learned: BTreeSet<String>,
    /// The states of [`RecipeKnowledge::carried`], for checking an
    /// inventory against quickly; rebuilt from the names.
    #[serde(skip)]
    #[reflect(ignore)]
    seen: BTreeSet<ItemState>,
}

/// Equal by what's saved, not the states it's worked out.
impl PartialEq for RecipeKnowledge {
    fn eq(&self, other: &Self) -> bool {
        self.carried == other.carried && self.learned == other.learned
    }
}

impl Eq for RecipeKnowledge {}

impl RecipeKnowledge {
    pub fn is_empty(&self) -> bool {
        self.carried.is_empty() && self.learned.is_empty()
    }

    /// Notes what `inventory` holds as carried. Returns whether anything
    /// was new.
    pub fn carry(&mut self, content: &Content, inventory: &Inventory) -> bool {
        if self.seen.is_empty() && !self.carried.is_empty() {
            self.seen = self.states(content);
        }
        let mut new = false;
        for stack in inventory.entries() {
            if self.seen.insert(stack.item)
                && let Some(name) = content.saved_item_name(stack.item)
            {
                new |= self.carried.insert(name);
            }
        }
        new
    }

    /// The item states of what they've carried, in `content`: those
    /// named exactly, not an item whose value is gone falling back to its
    /// default state (that one counts again once its value is back).
    fn states(&self, content: &Content) -> BTreeSet<ItemState> {
        (self.carried.iter())
            .filter_map(|name| {
                let state = content.saved_item(name)?;
                (content.saved_item_name(state).as_deref() == Some(name.as_str())).then_some(state)
            })
            .collect()
    }

    /// The recipes this knowledge knows.
    pub fn known(&self, content: &Content) -> BTreeSet<String> {
        known_recipes(content, &self.states(content), &self.learned)
    }
}

/// The recipes known by a player who has carried `carried` and learned
/// `learned`: those learned, and every recipe whose item inputs are each
/// carried or made by a recipe known, to a fixpoint.
pub fn known_recipes(
    content: &Content,
    carried: &BTreeSet<ItemState>,
    learned: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut have = carried.clone();
    let mut known: BTreeSet<String> = BTreeSet::new();
    for recipe in &content.recipes {
        if learned.contains(&recipe.id) {
            known.insert(recipe.id.clone());
            have.extend(recipe.item_outputs().map(|output| output.item));
        }
    }
    loop {
        let mut grew = false;
        for recipe in &content.recipes {
            // A hidden recipe only by learning it.
            if recipe.hidden || known.contains(&recipe.id) {
                continue;
            }
            let makeable = recipe.inputs.iter().all(|input| match input {
                RecipeInput::Item { items, .. } => items.iter().any(|item| have.contains(item)),
                RecipeInput::Fluid { .. } | RecipeInput::Energy(_) => true,
            });
            if makeable {
                known.insert(recipe.id.clone());
                have.extend(recipe.item_outputs().map(|output| output.item));
                grew = true;
            }
        }
        if !grew {
            return known;
        }
    }
}

/// The recipes a player knows, as the server works them out, on the
/// server's player. Its client is sent the ids
/// (`ServerMessage::KnownRecipes`) and keeps them in its `KnownByServer`.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq, Eq)]
#[reflect(Component)]
pub struct KnownRecipes(pub BTreeSet<String>);

/// Which recipes crafting may use: all (creative, or a test), or only
/// those known.
#[derive(Debug, Clone, Copy)]
pub enum Known<'a> {
    All,
    Only(&'a BTreeSet<String>),
}

impl Known<'_> {
    pub fn allows(&self, recipe: &str) -> bool {
        match self {
            Known::All => true,
            Known::Only(known) => known.contains(recipe),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{content::fixture, inventory::ItemStack};

    fn item(id: &str, values: &[(&str, &str)]) -> ItemState {
        fixture().item(id).unwrap().state(values).unwrap()
    }

    const OAK_STICKS: &str = "fixture:sticks[wood=fixture:oak]";
    const PICKAXE: &str = "fixture:rock_pickaxe[rock=fixture:stone,wood=fixture:oak]";

    /// Logs open sticks; stone then opens the pickaxe, whose sticks are
    /// makeable though none was carried.
    #[test]
    fn recipes_open_as_their_ingredients_can_be_made() {
        let content = fixture();
        let log = item("fixture:log", &[("wood", "fixture:oak")]);
        let stone = content.default_item("fixture:stone").unwrap();
        let none = known_recipes(content, &BTreeSet::new(), &BTreeSet::new());
        assert!(!none.contains(OAK_STICKS));
        assert!(!none.contains(PICKAXE));
        let logs = known_recipes(content, &[log].into(), &BTreeSet::new());
        assert!(logs.contains(OAK_STICKS));
        assert!(!logs.contains(PICKAXE));
        let both = known_recipes(content, &[log, stone].into(), &BTreeSet::new());
        assert!(both.contains(PICKAXE), "{both:?}");
        // Learned outright, with nothing carried.
        let learned = known_recipes(content, &BTreeSet::new(), &[PICKAXE.to_owned()].into());
        assert!(learned.contains(PICKAXE));
    }

    /// A hidden recipe isn't known from its ingredients, only learned.
    #[test]
    fn hidden_recipes_are_only_learned() {
        let content = fixture();
        let log = item("fixture:log", &[("wood", "fixture:oak")]);
        let split = "fixture:split_planks[wood=fixture:oak]";
        let carried = known_recipes(content, &[log].into(), &BTreeSet::new());
        assert!(carried.contains("fixture:planks[wood=fixture:oak]"));
        assert!(!carried.contains(split));
        let learned = known_recipes(content, &[log].into(), &[split.to_owned()].into());
        assert!(learned.contains(split));
    }

    /// Carrying notes each new item once, by name, and the knowledge
    /// comes back from its saved form.
    #[test]
    fn carrying_is_noted_and_saved() {
        let content = fixture();
        let log = item("fixture:log", &[("wood", "fixture:oak")]);
        let mut knowledge = RecipeKnowledge::default();
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(log, 3));
        assert!(knowledge.carry(content, &inventory));
        assert!(!knowledge.carry(content, &inventory), "nothing new");
        assert_eq!(knowledge.carried.len(), 1);
        assert!(knowledge.known(content).contains(OAK_STICKS));
        // Losing the logs doesn't forget them.
        inventory.remove(log, 3);
        assert!(!knowledge.carry(content, &inventory));
        assert!(knowledge.known(content).contains(OAK_STICKS));
        let saved = json5::to_string(&knowledge).unwrap();
        let mut back: RecipeKnowledge = json5::from_str(&saved).unwrap();
        assert_eq!(back, knowledge);
        inventory.add(content, ItemStack::new(log, 1));
        assert!(!back.carry(content, &inventory), "already carried");
        // A log of a wood no mod has stands for nothing, not the default.
        let mut gone = RecipeKnowledge::default();
        gone.carried
            .insert("fixture:log[wood=fixture:nowhere]".to_owned());
        assert!(!gone.known(content).contains(OAK_STICKS));
        assert!(gone.carry(content, &inventory), "a real oak log is new");
    }
}
