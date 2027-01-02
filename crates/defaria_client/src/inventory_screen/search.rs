//! Searching items: what's typed in a screen's search box ([`SearchBox`]),
//! parsed into an [`ItemQuery`], and whether an item matches it. Typing in
//! a search box sets the filter ([`ListFilter`]) of every item list in the
//! same [`SearchArea`] (each half of a menu's frame is one), or on the same
//! screen outside any, so any screen with lists can have one.
//!
//! A query is words separated by spaces, and an item matches when every
//! word does:
//!
//! - A plain word matches items whose name contains it: `iron` finds Iron
//!   Pickaxe and Iron Ore.
//! - `category:<name>` matches items in a category whose name or id starts
//!   with it: `category:tool`.
//! - `material:<name>` matches items made of a material (any of their
//!   material properties) whose name or id starts with it, or that has a
//!   tag starting with it: `material:oak`, `material:metal`.
//!
//! Case doesn't matter. A word with some other `key:` is taken as plain
//! text, colon and all.

use bevy::{prelude::*, ui_widgets::ValueChange};

use super::list::ListFilter;
use crate::ui::UiScreen;
use defaria_core::{
    content::{Content, ItemState, NONE},
    inventory::ItemStack,
};

pub struct SearchPlugin;

impl Plugin for SearchPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<SearchBox>()
            .register_type::<SearchArea>()
            .add_observer(search_lists);
    }
}

/// A screen's search box.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct SearchBox;

/// Part of a screen whose search box searches only the lists in it.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct SearchArea;

/// Typing in a search box narrows the lists in its area to what matches.
fn search_lists(
    change: On<ValueChange<String>>,
    boxes: Query<(), With<SearchBox>>,
    areas: Query<(), Or<(With<SearchArea>, With<UiScreen>)>>,
    parents: Query<&ChildOf>,
    mut lists: Query<(Entity, &mut ListFilter)>,
) {
    if !boxes.contains(change.source) {
        return;
    }
    let Some(area) = parents
        .iter_ancestors(change.source)
        .find(|&entity| areas.contains(entity))
    else {
        return;
    };
    let query = ItemQuery::parse(&change.value);
    for (list, mut filter) in &mut lists {
        if parents.iter_ancestors(list).any(|entity| entity == area) {
            filter.set_if_neq(ListFilter(query.clone()));
        }
    }
}

/// A parsed search: every part has to match.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemQuery {
    /// Words the name must contain, lowercase.
    pub words: Vec<String>,
    /// Starts of category names or ids, lowercase.
    pub categories: Vec<String>,
    /// Starts of material names, ids or tags, lowercase.
    pub materials: Vec<String>,
}

impl ItemQuery {
    pub fn parse(text: &str) -> Self {
        let mut query = Self::default();
        for word in text.split_whitespace() {
            let word = word.to_lowercase();
            match word.split_once(':') {
                Some(("category", value)) if !value.is_empty() => {
                    query.categories.push(value.to_owned());
                }
                Some(("material", value)) if !value.is_empty() => {
                    query.materials.push(value.to_owned());
                }
                _ => query.words.push(word),
            }
        }
        query
    }

    /// Whether it matches everything: nothing typed.
    pub fn is_empty(&self) -> bool {
        self.words.is_empty() && self.categories.is_empty() && self.materials.is_empty()
    }

    /// Whether `stack` matches: one no mod defines, by the name it was
    /// saved under or as `missing`.
    pub fn matches_stack(&self, content: &Content, stack: &ItemStack) -> bool {
        let Some(name) = &stack.data.missing else {
            return self.matches(content, stack.item);
        };
        self.matches_plain_name(&format!("missing item {name}"))
    }

    /// A name without any item category or material properties.
    pub(crate) fn matches_plain_name(&self, name: &str) -> bool {
        self.categories.is_empty() && self.materials.is_empty() && self.matches_name(name)
    }

    /// A repair is labeled “Repairs” followed by the item name. Only
    /// the remaining words and filters need to match the item itself.
    pub(crate) fn for_repairs(&self) -> Self {
        let mut query = self.clone();
        query.words.retain(|word| !"repairs".contains(word));
        query
    }

    /// The crafting grid groups item states, so allow searching for the
    /// values listed beside the name as well as those in the name itself.
    pub(crate) fn matches_recipe(&self, content: &Content, item: ItemState) -> bool {
        if self.words.is_empty() {
            return self.matches_filters(content, item);
        }
        let Some(mut name) = content.item_full_name(item) else {
            return false;
        };
        // The name omits absent materials, which the picker calls None.
        if let Some(info) = content.item_state(item)
            && info.values.iter().any(|(_, value)| value == NONE)
        {
            name.push(' ');
            name.push_str(NONE);
        }
        self.matches_name(&name) && self.matches_filters(content, item)
    }

    pub fn matches(&self, content: &Content, item: ItemState) -> bool {
        content
            .item_name(item)
            .is_some_and(|name| self.matches_name(name))
            && self.matches_filters(content, item)
    }

    fn matches_name(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        self.words.iter().all(|word| name.contains(word.as_str()))
    }

    fn matches_filters(&self, content: &Content, item: ItemState) -> bool {
        let Some(info) = content.item_state(item) else {
            return false;
        };
        let category = content.item_category(item);
        let in_category = |wanted: &String| {
            category.is_some_and(|category| {
                category.name.to_lowercase().starts_with(wanted.as_str())
                    || local_name(&category.id).starts_with(wanted.as_str())
            })
        };
        if !self.categories.iter().all(in_category) {
            return false;
        }
        let made_of = |wanted: &String| {
            info.values.iter().any(|(_, value)| {
                content.materials.get(value).is_some_and(|material| {
                    material.name.to_lowercase().starts_with(wanted.as_str())
                        || local_name(&material.id).starts_with(wanted.as_str())
                        || material
                            .tags
                            .iter()
                            .any(|tag| tag.starts_with(wanted.as_str()))
                })
            })
        };
        self.materials.iter().all(made_of)
    }
}

/// An id's part after its mod: `defaria:sailwood` is `sailwood`.
fn local_name(id: &str) -> String {
    id.split_once(':')
        .map_or(id, |(_, name)| name)
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::fixture;

    #[test]
    fn queries_split_into_words_and_filters() {
        assert_eq!(
            ItemQuery::parse("  Iron category:Tools  pick material:oak x:y category: "),
            ItemQuery {
                words: vec![
                    "iron".into(),
                    "pick".into(),
                    "x:y".into(),
                    "category:".into()
                ],
                categories: vec!["tools".into()],
                materials: vec!["oak".into()],
            }
        );
        assert!(ItemQuery::parse("   ").is_empty());
    }

    fn names(query: &str) -> Vec<String> {
        let content = fixture();
        let query = ItemQuery::parse(query);
        (0..content.item_states.len() as u32)
            .map(ItemState)
            .filter(|&item| query.matches(content, item))
            .map(|item| content.item_name(item).unwrap().to_owned())
            .collect()
    }

    #[test]
    fn crafting_can_find_the_absent_material_choice() {
        let content = fixture();
        let stone = content.item("fixture:stone").unwrap();
        let plain = stone.state(&[]).unwrap();
        let ore = stone.state(&[("ore", "fixture:iron")]).unwrap();
        let query = ItemQuery::parse("none stone");
        assert!(query.matches_recipe(content, plain));
        assert!(!query.matches_recipe(content, ore));
        assert!(!query.matches(content, plain));
    }

    #[test]
    fn words_match_names() {
        let found = names("lamp");
        assert!(!found.is_empty());
        assert!(
            found
                .iter()
                .all(|name| name.to_lowercase().contains("lamp"))
        );
        assert!(names("STONE slab").contains(&"Stone Slab".to_owned()));
        assert!(names("no such thing").is_empty());
        // Nothing typed: everything.
        assert_eq!(names("").len(), fixture().item_states.len());
    }

    /// Items no mod defines are listed while nothing's searched for, and
    /// found by the name they were saved under.
    #[test]
    fn missing_items_match_by_their_saved_name() {
        let content = fixture();
        let mut stack = ItemStack::one(ItemState::MISSING);
        stack.data.missing = Some("gone:Drill[head=gone:tin]".into());
        let matches = |query| ItemQuery::parse(query).matches_stack(content, &stack);
        for query in ["", "drill", "missing tin"] {
            assert!(matches(query), "{query}");
        }
        for query in ["stone", "category:tools", "material:tin"] {
            assert!(!matches(query), "{query}");
        }
    }

    #[test]
    fn filters_match_categories_and_materials() {
        let content = fixture();
        let tools = names("category:tool");
        assert!(tools.iter().any(|name| name.ends_with("Pickaxe")));
        let in_tools = |name: &String| {
            let item = (0..content.item_states.len() as u32)
                .map(ItemState)
                .find(|&item| content.item_name(item) == Some(name))
                .unwrap();
            content.item_category(item).unwrap().name == "Tools"
        };
        assert!(tools.iter().all(in_tools));
        // Birch is a material of logs and planks, and tool handles.
        let birch = names("material:birch");
        assert!(birch.contains(&"Birch Log".to_owned()), "{birch:?}");
        // Stone itself isn't birch, though a stone pickaxe on a birch
        // handle is.
        assert!(!birch.contains(&"Stone".to_owned()), "{birch:?}");
        assert!(birch.contains(&"Stone Pickaxe".to_owned()), "{birch:?}");
        // Both filters, and a word.
        let birch_tools = names("category:tools material:birch axe");
        assert!(!birch_tools.is_empty());
        // "axe" is in Pickaxe too.
        assert!(
            birch_tools
                .iter()
                .all(|name| name.to_lowercase().contains("axe"))
        );
        assert!(names("category:nope").is_empty());
    }
}
