//! Something from the creative catalog, on the inventory screen's page:
//! every variant it comes in, what it's like, and buttons to take some. Its
//! slot there is an entry of the catalog, to be dragged onto the hotbar or
//! clicked as one in the list is.
//!
//! The catalog has one tile for each item, which shows the variant last
//! picked of it ([`CatalogPicks`]).

use bevy::prelude::*;

use super::{
    attributes::numbers,
    gesture::CATALOG_HALF,
    list::{ListEntry, ListSource, entry_slot},
    page::view::{Act, ByKind, Foot, PageView, Variant, choice_rows, has_line},
};
use defaria_core::{
    content::{Content, ItemState},
    inventory::{Inventory, ItemStack, transfer::catalog_stack},
};

/// The variant last picked of each item in the catalog.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct CatalogPicks(ByKind<ItemState>);

impl CatalogPicks {
    pub fn pick(&mut self, content: &Content, item: ItemState) {
        if let Some(kind) = content.item_of(item) {
            self.0.insert(kind.first_state, item);
        }
    }

    /// The variant to show for an item: the last one picked, if it's among
    /// `states`, or else the first of them.
    pub fn shown(&self, content: &Content, states: &[ItemStack]) -> Option<ItemStack> {
        let first = states.first()?;
        let last = (content.item_of(first.item)).and_then(|kind| self.0.get(&kind.first_state));
        let last = last.and_then(|last| states.iter().find(|stack| stack.item == *last));
        Some(last.unwrap_or(first).clone())
    }
}

/// What an entry's tooltip says takes some without opening its page.
pub fn clicks(content: &Content, stack: &ItemStack) -> String {
    let all = catalog_stack(content, stack.item);
    match all.min(CATALOG_HALF) {
        few if few == all => format!("Drag or right click: take {few}"),
        few => format!("Drag: take 1, right click: {few}, Shift: {all}"),
    }
}

/// The page of an item from the catalog.
pub fn catalog_page(content: &Content, inventory: &Inventory, item: ItemState) -> Option<PageView> {
    let info = content.item_state(item)?;
    let kind = content.item_of(item)?;
    let variants: Vec<Variant> = (kind.first_state..kind.first_state + kind.state_count)
        .filter_map(|state| {
            let state = ItemState(state);
            Some(Variant {
                act: Act::Catalog(state),
                item: state,
                values: &content.item_state(state)?.values,
                able: true,
            })
        })
        .collect();
    let stack = ItemStack::one(item);
    let mut takes = vec![1, CATALOG_HALF, catalog_stack(content, item)];
    takes.retain(|&count| count <= catalog_stack(content, item));
    takes.dedup();
    Some(PageView {
        slot: entry_slot(content, ListSource::Catalog, &stack),
        entry: Some(ListEntry {
            source: ListSource::Catalog,
            stack: stack.clone(),
        }),
        name: content.item_full_name(item).unwrap_or_default(),
        line: has_line(inventory, item, info.weight),
        about: content.item_about(item),
        choices: choice_rows(content, item, &variants),
        numbers: numbers(content, inventory, &stack),
        foot: Foot::Take(
            (takes.into_iter())
                .map(|count| ItemStack {
                    count,
                    ..stack.clone()
                })
                .collect(),
        ),
        ..default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::fixture;

    /// What doesn't stack comes one at a time, and is said to.
    #[test]
    fn as_many_can_be_taken_as_come_at_once() {
        let content = fixture();
        let takes = |id: &str| {
            let stack = ItemStack::one(content.default_item(id).unwrap());
            let page = catalog_page(content, &Inventory::new(), stack.item).unwrap();
            let Foot::Take(stacks) = page.foot else {
                panic!("{:?}", page.foot);
            };
            let counts: Vec<u32> = stacks.iter().map(|stack| stack.count).collect();
            (counts, clicks(content, &stack))
        };
        let all = catalog_stack(content, content.default_item("fixture:glass").unwrap());
        let some = format!("Drag: take 1, right click: {CATALOG_HALF}, Shift: {all}");
        assert_eq!(takes("fixture:glass"), (vec![1, CATALOG_HALF, all], some));
        let one = "Drag or right click: take 1".to_owned();
        assert_eq!(takes("fixture:pickaxe"), (vec![1], one));
    }
}
