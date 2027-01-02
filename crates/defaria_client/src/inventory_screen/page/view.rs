//! What an item's page says ([`PageView`]), which is only data: each kind
//! of page works one out (`carrying`, `making`, `catalog`, `lookup`), and
//! `draw` draws it. What a click on a part of it does is an [`Act`] on that
//! part, made with the view, so it does just what the page said.

use std::collections::{BTreeMap, BTreeSet};

use bevy::prelude::*;

use super::Tab;
use crate::{
    inventory_screen::{
        attributes::Numbers,
        list::{ListEntry, ListSource, Owner},
    },
    ui::{ItemSlot, UiTheme, format::format_weight},
};
use defaria_core::{
    content::{Content, ItemState},
    inventory::{Inventory, ItemStack},
    net::ClientMessage,
    tool_parts::PartsChange,
};

/// What a click on part of the page does.
#[derive(Component, Debug, Clone, PartialEq)]
#[require(bevy::ui_widgets::Button)]
pub enum Act {
    /// Goes back to the page before, or the list.
    Back,
    Tab(Tab),
    /// Opens the page of something in a recipe.
    See(ItemState),
    /// Opens the page that makes something, by this hand recipe.
    SeeMaking(String),
    /// Shows every recipe of this file, or just one again.
    Whole(String),
    /// Goes to another variant of what's to be made, or another way to make
    /// it, by its recipe.
    Recipe(String),
    /// Goes to another variant of what's picked in the catalog.
    Catalog(ItemState),
    /// Leaves an ingredient alone, or uses it after all.
    Keep(ItemState),
    /// This many more to make, or fewer.
    Amount(i32),
    /// Just this many.
    AmountTo(u32),
    /// Asks the server to make it, which takes a request for each way it's
    /// made by.
    Make(Vec<ClientMessage>),
    /// Shows what a change to a tool's parts would do, or stops.
    Preview(PartsChange),
    /// Makes it.
    Change(PartsChange),
    /// Puts it on.
    Wear(ItemStack),
    /// Throws this many into the world.
    Drop(ItemStack),
    /// Takes this many from the catalog.
    Take(ItemStack),
}

/// How words are to be taken, which is their colour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Plain,
    Dim,
    Good,
    Partly,
    Bad,
}

impl Tone {
    pub fn color(self, theme: &UiTheme) -> Color {
        match self {
            Self::Plain => theme.text,
            Self::Dim => theme.text_dim,
            Self::Good => theme.enough,
            Self::Partly => theme.made_first,
            Self::Bad => theme.missing,
        }
    }
}

/// All a page says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageView {
    /// The tabs there are, by what each says, and which is open.
    pub tabs: Vec<(Tab, String)>,
    pub tab: Tab,
    /// What it's of.
    pub slot: ItemSlot,
    /// Which copy it's of, if it's of one carried: the buttons are of that
    /// one, and not of another just like it.
    pub copy: Option<u64>,
    /// In the catalog, the entry its slot is, to be taken and dragged.
    pub entry: Option<ListEntry>,
    pub name: String,
    pub line: String,
    pub about: Option<String>,
    pub choices: Vec<ChoiceRow>,
    pub numbers: Option<Numbers>,
    /// What's packed in it: a line on all of it, and then one on each.
    pub inside: Vec<String>,
    pub sections: Vec<Section>,
    /// The sections go side by side, not one under another.
    pub beside: bool,
    /// What's made on the way and used up again, under them.
    pub made_first: Vec<String>,
    pub recipes: Vec<RecipeView>,
    pub foot: Foot,
}

/// One thing that varies, and what it can be.
#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceRow {
    pub label: String,
    pub choices: Vec<Choice>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub act: Act,
    pub name: String,
    /// What it leads to.
    pub icon: Option<ItemState>,
    pub selected: bool,
    /// Whether it can be made now: it's faded otherwise.
    pub able: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Section {
    pub title: String,
    /// Beside the title, of which of its slots is picked.
    pub says: String,
    pub rows: Vec<Row>,
    /// Things to choose from, in a row.
    pub slots: Vec<SlotView>,
}

/// One of a [`Section`]'s slots, that can be clicked if it does something.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SlotView {
    pub slot: ItemSlot,
    pub act: Option<Act>,
    /// After it.
    pub says: String,
}

/// A line of a [`Section`], that can be clicked if it does something.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    pub icon: Option<ItemState>,
    /// How many, before its name.
    pub count: Option<String>,
    pub name: String,
    pub dim: bool,
    pub note: String,
    pub tone: Tone,
    pub act: Option<Act>,
    pub tooltip: Option<String>,
}

/// One way to make a recipe, in a tab.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecipeView {
    /// Who makes it: "By hand", or the machines' names.
    pub who: String,
    pub time: String,
    pub takes: Vec<Cell>,
    pub gives: Vec<Cell>,
    /// What its button says, and the page it opens to do it there, if it's
    /// done by hand.
    pub make: Option<(String, Act)>,
    /// How many more there are like it, and what shows them.
    pub more: Option<(String, Act)>,
}

/// Something a recipe takes or gives.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cell {
    /// An item, which a click opens the page of.
    pub slot: Option<(ItemSlot, Act)>,
    /// A fluid's colour.
    pub swatch: Option<Color>,
    /// What an icon and a whole number can't say.
    pub text: String,
}

/// What can be done with it, at the bottom of the page.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Foot {
    #[default]
    Nothing,
    Make {
        /// What the button says, such as "Make 4": how many it gives.
        label: String,
        /// How many times it's made.
        amount: u32,
        /// The most there can be, now.
        most: u32,
        /// How many **All** is, which for what doesn't stack is fewer.
        all: u32,
        /// `None` while it can't be made.
        make: Option<Act>,
        /// Why it can't, or how long it takes.
        says: String,
    },
    Carried {
        /// For what's worn, the button that puts it on.
        wear: Option<Wear>,
        /// All there are.
        stack: ItemStack,
        /// Takes it apart.
        apart: Option<Act>,
        /// Why its parts can't be changed.
        says: Option<String>,
    },
    /// For a change to a tool's parts that's only looked at: what its
    /// button says and does, and what else comes of it.
    Fit {
        label: String,
        act: Act,
        says: String,
    },
    /// From the catalog, each of these many.
    Take(Vec<ItemStack>),
}

/// Something that can be put on.
#[derive(Debug, Clone, PartialEq)]
pub struct Wear {
    /// What it does while it's worn, or why it can't be put on now.
    pub says: String,
    pub able: bool,
}

/// How many the player has of something, and what one weighs.
pub fn has_line(inventory: &Inventory, item: ItemState, weight: f32) -> String {
    let (count, weight) = (inventory.count(item), format_weight(weight));
    format!("You have {count}, one weighs {weight}")
}

/// A variant of an item that there's a way to get to.
pub struct Variant<'a> {
    pub act: Act,
    pub item: ItemState,
    /// The values of the item's properties, in their order.
    pub values: &'a [(String, String)],
    pub able: bool,
}

/// What varies among `variants` of the item whose state `of` is, each with
/// the values that lead to one of them, from the one `of` is.
///
/// A value leads to the variant with it that's most like `of`. Where they
/// don't make a full grid, what's kept is the earlier properties' values, so
/// all can be got to by choosing from the top down; then one that's `able`.
pub fn choice_rows(content: &Content, of: ItemState, variants: &[Variant]) -> Vec<ChoiceRow> {
    let Some(current) = content.item_state(of) else {
        return Vec::new();
    };
    let item = &content.items[current.item];
    let mut rows = Vec::new();
    for (i, property) in item.properties.iter().enumerate() {
        let mut choices = Vec::new();
        for value in &property.values {
            let target = (variants.iter())
                .filter(|variant| variant.values[i].1 == *value)
                .min_by_key(|variant| {
                    let same = variant.values.iter().zip(&current.values);
                    let prefix = same.clone().take_while(|(a, b)| a == b).count();
                    let changes = same.filter(|(a, b)| a != b).count();
                    (std::cmp::Reverse(prefix), changes, !variant.able)
                });
            let Some(target) = target else {
                continue;
            };
            choices.push(Choice {
                act: target.act.clone(),
                name: (property.display_value(value, content)).unwrap_or_else(|| "None".to_owned()),
                icon: Some(target.item),
                selected: current.values[i].1 == *value,
                able: target.able,
            });
        }
        if choices.len() > 1 {
            rows.push(ChoiceRow {
                label: property.display_name(),
                choices,
            });
        }
    }
    rows
}

/// The player's own list, whose entries a carried page's slot is like.
pub const OWN: ListSource = ListSource::Inventory(Owner::LocalPlayer);

/// What's remembered of a kind of item, by its first state.
pub type ByKind<T> = BTreeMap<u32, T>;

/// Ingredients to leave alone.
pub type Kept = BTreeSet<ItemState>;
