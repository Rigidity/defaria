//! The recipes something is part of, on its page's tabs: every one that
//! makes it, every one it goes into, and if it's a machine, every one that
//! makes in it. In survival those are the ones the player knows, as in the
//! recipe book; in creative, all of them.
//!
//! A recipe file's recipes differ only in their materials, so one of them
//! stands for the rest until the player asks for them all. That's one they
//! carry everything for, if there is one.

use std::collections::BTreeSet;

use bevy::prelude::*;

use super::{
    list::entry_slot,
    making::needs,
    page::{
        Tab,
        view::{Act, Cell, OWN, RecipeView},
    },
};
use crate::{
    machine_screen::machine_name,
    recipe_book::{Part, Way, by_file, ways},
    ui::{ItemSlot, fluid_color},
};
use defaria_core::{
    content::{Content, HAND, ItemState, Recipe, RecipeInput},
    crafting::craftable_items,
    inventory::{Inventory, ItemStack},
    recipe_knowledge::Known,
};

/// One file's recipes that have to do with an item.
type File<'a> = Vec<&'a Recipe>;

/// Every known recipe that has to do with `item`, by file, in the order
/// they're loaded in.
#[derive(Debug, Clone)]
pub struct Lookup<'a> {
    item: ItemState,
    made: Vec<File<'a>>,
    used: Vec<File<'a>>,
    runs: Vec<File<'a>>,
}

/// Whether `recipe` takes `item`, used up or not.
fn takes(recipe: &Recipe, item: ItemState) -> bool {
    (recipe.inputs.iter())
        .any(|input| matches!(input, RecipeInput::Item { items, .. } if items.contains(&item)))
}

/// Whether `recipe` makes `item`, or mends it.
fn makes(recipe: &Recipe, item: ItemState) -> bool {
    recipe.item_outputs().any(|output| output.item == item)
        || (recipe.repair.iter()).any(|repair| repair.items.contains(&item))
}

/// A hand recipe the player knows that makes just `item`.
pub fn made_by_hand<'a>(content: &'a Content, known: Known, item: ItemState) -> Option<&'a Recipe> {
    (content.hand_recipes()).find(|recipe| recipe.makes() == Some(item) && known.allows(&recipe.id))
}

impl<'a> Lookup<'a> {
    pub fn of(content: &'a Content, known: Known, item: ItemState) -> Self {
        let block = content.item_state(item).and_then(|info| info.block);
        let machine = block.and_then(|block| content.machine(block));
        let runs = |recipe: &Recipe| {
            machine.is_some_and(|machine| {
                let spec = machine.recipes.as_ref();
                spec.is_some_and(|spec| spec.tags.iter().any(|tag| recipe.tags.contains(tag)))
                    && content.can_run(machine, recipe)
            })
        };
        let files = |does: &dyn Fn(&Recipe) -> bool| {
            by_file((content.recipes.iter()).filter(|r| does(r) && known.allows(&r.id)))
        };
        Self {
            item,
            made: files(&|recipe| makes(recipe, item)),
            used: files(&|recipe| takes(recipe, item)),
            runs: files(&runs),
        }
    }

    fn files(&self, tab: Tab) -> &[File<'a>] {
        match tab {
            Tab::About => &[],
            Tab::Made => &self.made,
            Tab::Used => &self.used,
            Tab::Runs => &self.runs,
        }
    }

    /// The ways to make `recipe` that `tab` shows: on a machine's own, only
    /// how it does.
    fn ways(&self, content: &Content, tab: Tab, recipe: &Recipe) -> Vec<Way> {
        let mut ways = ways(content, recipe);
        let block = (content.item_state(self.item)).and_then(|info| info.block);
        if let Some(block) = block.filter(|_| tab == Tab::Runs) {
            let own = machine_name(content, block);
            ways.retain(|way| way.machines.contains(&own));
        }
        ways
    }

    /// The tabs there's something in, by name, with how many ways each shows
    /// at first: the first is what's `making` it, or what it's like.
    pub fn tabs(&self, content: &Content, making: bool) -> Vec<(Tab, String)> {
        let first = if making { "Make" } else { "About" };
        let rest = [
            (Tab::Made, "Made by"),
            (Tab::Used, "Used in"),
            (Tab::Runs, "Makes"),
        ];
        let rest = (rest.into_iter())
            .map(|(tab, name)| {
                let files = self.files(tab).iter();
                let ways = files.map(|file| self.ways(content, tab, file[0]).len());
                (tab, name, ways.sum::<usize>())
            })
            .filter(|(.., count)| *count > 0)
            .map(|(tab, name, count)| (tab, format!("{name} {count}")));
        std::iter::once((Tab::About, first.to_owned()))
            .chain(rest)
            .collect()
    }

    /// The recipes in `tab`, those of the files in `whole` all shown. One
    /// made by hand has a way to its page, but not in `creative`, where
    /// nothing is.
    pub fn views(
        &self,
        content: &Content,
        inventory: &Inventory,
        tab: Tab,
        whole: &BTreeSet<String>,
        creative: bool,
    ) -> Vec<RecipeView> {
        let have = craftable_items(inventory);
        let mut views = Vec::new();
        for file in self.files(tab) {
            let all = whole.contains(file[0].template());
            let ready = |recipe: &&&Recipe| {
                (needs(content, &have, recipe).iter()).all(|needed| needed.enough())
            };
            let shown: Vec<&Recipe> = match all {
                true => file.clone(),
                false => vec![file.iter().find(ready).copied().unwrap_or(file[0])],
            };
            let first = views.len();
            for recipe in shown {
                let ways = self.ways(content, tab, recipe).into_iter();
                views.extend(ways.map(|way| self.view(content, inventory, recipe, way, creative)));
            }
            if file.len() > 1
                && views.len() > first
                && let Some(last) = views.last_mut()
            {
                let text = match all {
                    true => "Show just one".to_owned(),
                    false => format!("{} more like it", file.len() - 1),
                };
                last.more = Some((text, Act::Whole(file[0].template().to_owned())));
            }
        }
        views
    }

    fn view(
        &self,
        content: &Content,
        inventory: &Inventory,
        recipe: &Recipe,
        way: Way,
        creative: bool,
    ) -> RecipeView {
        let cells = |parts: &[Part]| {
            (parts.iter())
                .map(|part| self.cell(content, inventory, part))
                .collect()
        };
        let by_hand = way.machines.is_empty();
        debug_assert!(!by_hand || recipe.has_tag(HAND));
        RecipeView {
            who: way.who(),
            takes: cells(&way.takes),
            gives: cells(&way.gives),
            time: way.time,
            make: (by_hand && !creative).then(|| {
                let does = match recipe.repair {
                    Some(_) => "Repair",
                    None => "Make",
                };
                (does.to_owned(), Act::SeeMaking(recipe.id.clone()))
            }),
            more: None,
        }
    }

    /// Something a recipe takes or gives. Of several things that would do,
    /// it shows the one the page is of, or else one the player carries.
    fn cell(&self, content: &Content, inventory: &Inventory, part: &Part) -> Cell {
        let Some(&first) = part.items.first() else {
            let fluid = part.fluid.as_ref();
            return Cell {
                slot: None,
                swatch: fluid.map(|id| fluid_color(content, content.default_state(id))),
                text: part.text.clone(),
            };
        };
        let shown = match part.items.contains(&self.item) {
            true => self.item,
            false => (part.items.iter().copied())
                .find(|&item| inventory.count(item) > 0)
                .unwrap_or(first),
        };
        // Whole numbers go on the slot, as they do everywhere.
        let count = part.number.parse().ok();
        let stack = ItemStack {
            count: count.unwrap_or(1),
            ..ItemStack::one(shown)
        };
        let several = (part.items.len() > 1).then(|| format!("Any of: {}", part.text));
        let slot = ItemSlot {
            note: several,
            ..entry_slot(content, OWN, &stack)
        };
        Cell {
            slot: Some((slot, Act::See(shown))),
            swatch: None,
            text: match count {
                Some(_) => String::new(),
                None => part.number.clone(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::fixture;

    fn item(id: &str, values: &[(&str, &str)]) -> ItemState {
        fixture().item(id).unwrap().state(values).unwrap()
    }

    /// The ids of the recipes that make, take and are made in something.
    fn found(known: Known, item: ItemState) -> [Vec<String>; 3] {
        let lookup = Lookup::of(fixture(), known, item);
        [Tab::Made, Tab::Used, Tab::Runs].map(|tab| {
            let files = lookup.files(tab).iter();
            files.map(|file| file[0].template().to_owned()).collect()
        })
    }

    /// Something's recipes are all there, whoever makes them: those that
    /// make it or mend it, those it goes into, and a machine's own.
    #[test]
    fn everything_something_is_part_of_is_found() {
        let content = fixture();
        let oak = [("wood", "fixture:oak")];
        let oak_handle = ("handle", "fixture:oak");
        let [made, used, runs] = found(Known::All, item("fixture:planks", &oak));
        assert_eq!(made, ["fixture:planks", "fixture:split_planks"]);
        for by in ["fixture:sticks", "fixture:burn_planks"] {
            assert!(used.iter().any(|file| file == by), "{used:?}");
        }
        assert!(runs.is_empty());
        let glass = content.default_item("fixture:glass").unwrap();
        assert_eq!(found(Known::All, glass)[0], ["fixture:smelt_sand"]);
        let pickaxe = item("fixture:pickaxe", &[("head", "fixture:stone"), oak_handle]);
        let made = &found(Known::All, pickaxe)[0];
        assert!(
            made.iter().any(|file| file == "fixture:repair_pickaxe"),
            "{made:?}"
        );
        let forge = content.default_item("fixture:forge").unwrap();
        let runs = &found(Known::All, forge)[2];
        assert!(
            runs.iter().any(|file| file == "fixture:smelt_sand"),
            "{runs:?}"
        );
        // Only those the player knows.
        let none = Default::default();
        assert!(found(Known::Only(&none), glass).concat().is_empty());
    }

    /// One of a file's recipes stands for the rest, one they carry
    /// everything for if there is one, until they ask for them all.
    #[test]
    fn one_recipe_stands_for_those_like_it() {
        let content = fixture();
        let stone = content.default_item("fixture:stone").unwrap();
        let birch = item("fixture:stick", &[("wood", "fixture:birch")]);
        let lookup = Lookup::of(content, Known::All, stone);
        let file = (lookup.files(Tab::Used).iter())
            .find(|file| file[0].template() == "fixture:rock_pickaxe")
            .unwrap();
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(stone, 3));
        inventory.add(content, ItemStack::new(birch, 2));
        let pickaxes = |inventory: &Inventory, whole: &[&str]| -> Vec<RecipeView> {
            let whole = whole.iter().map(|&file| file.to_owned()).collect();
            let views = lookup.views(content, inventory, Tab::Used, &whole, false);
            (views.into_iter())
                .filter(|view| {
                    let makes = |id: &str| {
                        content
                            .default_item(id)
                            .map(|i| content.item_state(i).unwrap().item)
                    };
                    view.gives.iter().any(|cell| {
                        let slot = cell.slot.as_ref().and_then(|(slot, _)| slot.item);
                        slot.map(|item| content.item_state(item).unwrap().item)
                            == makes("fixture:pickaxe")
                    }) && view.takes.len() > 1
                })
                .collect()
        };
        let one = pickaxes(&inventory, &[]);
        assert_eq!(one.len(), 1);
        let takes = |view: &RecipeView, item| {
            (view.takes.iter()).any(|cell| {
                cell.slot
                    .as_ref()
                    .is_some_and(|(slot, _)| slot.item == Some(item))
            })
        };
        assert!(takes(&one[0], birch), "{one:#?}");
        // One stick of oak isn't enough, though it's first.
        let oak = item("fixture:stick", &[("wood", "fixture:oak")]);
        inventory.add(content, ItemStack::new(oak, 1));
        let one = pickaxes(&inventory, &[]);
        assert!(takes(&one[0], birch), "{one:#?}");
        let (text, act) = one[0].more.clone().unwrap();
        assert_eq!(text, format!("{} more like it", file.len() - 1));
        assert_eq!(act, Act::Whole("fixture:rock_pickaxe".to_owned()));
        assert_eq!(
            pickaxes(&inventory, &["fixture:rock_pickaxe"]).len(),
            file.len()
        );
    }
}
