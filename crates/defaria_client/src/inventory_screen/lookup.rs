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
    recipe_book::{Part, Way, by_file, way_in, ways},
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
        let runs =
            |recipe: &Recipe| machine.is_some_and(|machine| content.can_run(machine, recipe));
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
        if tab != Tab::Runs {
            return ways(content, recipe);
        }
        let block = (content.item_state(self.item)).and_then(|info| info.block);
        (block.into_iter())
            .filter_map(|block| way_in(content, recipe, block))
            .collect()
    }

    /// The tabs there's something in, by name, with how many ways there are:
    /// the first is what's `making` it, or what it's like.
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
                let ways = files.map(|file| file.len() * self.ways(content, tab, file[0]).len());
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
        let stack = ItemStack {
            count: part.count.unwrap_or(1),
            ..ItemStack::one(shown)
        };
        let several = (part.items.len() > 1).then(|| part.text.clone());
        let slot = ItemSlot {
            note: several,
            ..entry_slot(content, OWN, &stack)
        };
        Cell {
            slot: Some((slot, Act::See(shown))),
            swatch: None,
            text: part.note.clone(),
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
        let oak = item("fixture:stick", &[("wood", "fixture:oak")]);
        inventory.add(content, ItemStack::new(oak, 2));
        let pickaxes = |inventory: &Inventory, whole: &[&str]| -> Vec<RecipeView> {
            let whole = whole.iter().map(|&file| file.to_owned()).collect();
            let views = lookup.views(content, inventory, Tab::Used, &whole, false);
            // Each is made by hand, and the same in an assembler.
            (views.into_iter().filter(|view| view.who == "Assembler"))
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
        assert!(takes(&one[0], oak), "{one:#?}");
        // One stick of birch isn't enough, though it's first.
        assert!((file[0].inputs.iter()).any(
            |input| matches!(input, RecipeInput::Item { items, .. } if items.contains(&birch))
        ));
        inventory.add(content, ItemStack::new(birch, 1));
        let one = pickaxes(&inventory, &[]);
        assert!(takes(&one[0], oak), "{one:#?}");
        let (text, act) = one[0].more.clone().unwrap();
        assert_eq!(text, format!("{} more like it", file.len() - 1));
        assert_eq!(act, Act::Whole("fixture:rock_pickaxe".to_owned()));
        assert_eq!(
            pickaxes(&inventory, &["fixture:rock_pickaxe"]).len(),
            file.len()
        );
    }

    /// What a slot of a recipe shows.
    fn shown(cells: &[Cell]) -> Vec<Option<ItemState>> {
        let slots = cells.iter().map(|cell| cell.slot.as_ref());
        slots
            .map(|slot| slot.and_then(|(slot, _)| slot.item))
            .collect()
    }

    /// A machine's tab has what it can make, as it makes it: not what only
    /// another of its tag has the room for, nor how another does it.
    #[test]
    fn a_machine_shows_only_what_it_makes() {
        let machine = |name: &str, inputs: u32, speed: f32| {
            format!(
                r#"{{ name: "{name}", model: "fixture:cube", textures: {{ all: "fixture:lamp" }}, hardness: 1, weight: 1, category: "fixture:machines",
                     machine: {{ slots: {{ input: {inputs}, output: 1 }},
                                recipes: {{ tags: "baking", speed: {speed} }} }} }}"#
            )
        };
        let recipe = |takes: &str| {
            format!(
                r#"{{ tags: "baking", inputs: [{takes}], outputs: [{{ item: "fixture:glass" }}], time: 4 }}"#
            )
        };
        let stone = r#"{ item: "fixture:stone" }"#;
        let content = defaria_core::testing::test_content(&[
            ("blocks/kiln.json5", &machine("Kiln", 1, 1.0)),
            ("blocks/oven.json5", &machine("Oven", 2, 2.0)),
            ("recipes/bake.json5", &recipe(stone)),
            (
                "recipes/mix.json5",
                &recipe(&format!(r#"{stone}, {{ item: "fixture:lamp" }}"#)),
            ),
        ]);
        let makes = |id: &str| -> Vec<(String, usize)> {
            let lookup = Lookup::of(&content, Known::All, content.default_item(id).unwrap());
            let none = (Inventory::new(), BTreeSet::new());
            let views = lookup.views(&content, &none.0, Tab::Runs, &none.1, false);
            (views.into_iter())
                .map(|view| (view.who, view.takes.len()))
                .collect()
        };
        let (kiln, oven) = ("Kiln".to_owned(), "Oven".to_owned());
        assert_eq!(makes("test:kiln"), [(kiln, 1)]);
        assert_eq!(makes("test:oven"), [(oven.clone(), 1), (oven, 2)]);

        // A tab says how many there are to see in it: each recipe of a file,
        // by each machine that makes it.
        let mut most = 0;
        for id in ["fixture:glass", "fixture:stone", "test:oven"] {
            let lookup = Lookup::of(&content, Known::All, content.default_item(id).unwrap());
            for (tab, name) in lookup.tabs(&content, false).into_iter().skip(1) {
                let files = lookup.files(tab);
                let whole = (files.iter())
                    .map(|file| file[0].template().to_owned())
                    .collect();
                let views = lookup.views(&content, &Inventory::new(), tab, &whole, false);
                assert!(name.ends_with(&format!(" {}", views.len())), "{name}");
                let recipes = files.iter().map(Vec::len).sum::<usize>();
                assert!(files.len() <= recipes && recipes <= views.len());
                most =
                    most.max((recipes - files.len()).min(1) + 2 * (views.len() - recipes).min(1));
            }
        }
        assert_eq!(
            most, 3,
            "a tab with both several alike and several machines"
        );
    }

    /// A machine named after what it's made of makes the same in every one.
    #[test]
    fn every_variant_of_a_machine_says_what_it_makes() {
        let content = defaria_core::testing::test_content(&[
            (
                "blocks/kiln.json5",
                r##"{ name: "{metal} Kiln", properties: { metal: { materials: "#metal" } },
                     model: "fixture:cube", textures: { all: "fixture:lamp" }, hardness: 1, weight: 1,
                     category: "fixture:machines",
                     machine: { slots: { input: 1, output: 1 }, recipes: "baking" } }"##,
            ),
            (
                "recipes/bake.json5",
                r#"{ tags: "baking", inputs: [{ item: "fixture:stone" }],
                     outputs: [{ item: "fixture:glass" }], time: 4 }"#,
            ),
        ]);
        let kilns = content.item("test:kiln").unwrap();
        assert!(kilns.state_count > 1);
        for state in kilns.first_state..kilns.first_state + kilns.state_count {
            let kiln = ItemState(state);
            let lookup = Lookup::of(&content, Known::All, kiln);
            let tabs = lookup.tabs(&content, false);
            assert!(
                tabs.contains(&(Tab::Runs, "Makes 1".to_owned())),
                "{tabs:?}"
            );
            let (none, whole) = (Inventory::new(), BTreeSet::new());
            let views = lookup.views(&content, &none, Tab::Runs, &whole, true);
            assert_eq!(views[0].who, content.item_name(kiln).unwrap());
        }
    }

    /// Where several things would do, a slot shows what the page is of, or
    /// else what the player carries. What's made by hand leads to where it's
    /// made, but not in creative, which has no such page.
    #[test]
    fn a_recipe_shows_what_the_player_has_to_do_with() {
        let content = defaria_core::testing::test_content(&[(
            "recipes/press.json5",
            r#"{ tags: "hand", inputs: [{ item: "fixture:planks" }],
                 outputs: [{ item: "fixture:bucket" }], time: 1 }"#,
        )]);
        let planks = |wood| {
            let kind = content.item("fixture:planks").unwrap();
            kind.state(&[("wood", wood)]).unwrap()
        };
        let bucket = content.default_item("fixture:bucket").unwrap();
        let press = |item, tab, inventory: &Inventory, creative| {
            let lookup = Lookup::of(&content, Known::All, item);
            let views = lookup.views(&content, inventory, tab, &BTreeSet::new(), creative);
            let mut views = views.into_iter();
            (views.find(|view| shown(&view.gives) == [Some(bucket)] && view.takes.len() == 1))
                .unwrap()
        };
        let mut inventory = Inventory::new();
        let takes = |view: RecipeView| shown(&view.takes);
        let first = takes(press(bucket, Tab::Made, &inventory, false));
        let woods = ["fixture:oak", "fixture:birch", "fixture:spruce"].map(planks);
        let others: Vec<ItemState> = (woods.into_iter())
            .filter(|&wood| first != [Some(wood)])
            .collect();
        let (carried, asked) = (others[0], others[1]);
        inventory.add(&content, ItemStack::new(carried, 1));
        let made = press(bucket, Tab::Made, &inventory, false);
        let make = ("Make".to_owned(), Act::SeeMaking("test:press".to_owned()));
        assert_eq!(made.make, Some(make));
        assert_eq!(takes(made), [Some(carried)]);
        // And says what else would do.
        let used = press(asked, Tab::Used, &inventory, true);
        let (slot, _) = used.takes[0].slot.as_ref().unwrap();
        assert_eq!(slot.note.as_deref(), Some("1 any Planks"));
        assert_eq!(used.make, None);
        assert_eq!(takes(used), [Some(asked)]);
    }
}
