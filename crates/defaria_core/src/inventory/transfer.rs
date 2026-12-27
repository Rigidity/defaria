//! Moving items between two places: two inventories, or an inventory and
//! the creative catalog, which gives out a stack at a time and takes in any
//! number of anything. Plain functions, so the rules are tested without a screen.

use super::{Inventory, ItemStack, model::is_unique};
use crate::content::{Content, ItemState};

/// One side of a move: an inventory, or the catalog (`None`).
pub type Side<'a> = Option<&'a mut Inventory>;

/// The most the catalog gives at once of an item that stacks.
pub const CATALOG_BATCH: u32 = 100;

/// The most of `item` the catalog gives at once: one of a unique item, each
/// of which is an entry of its own, as a slot holds one.
pub fn catalog_stack(content: &Content, item: ItemState) -> u32 {
    if is_unique(content, item) {
        1
    } else {
        CATALOG_BATCH
    }
}

/// Moves up to `count` of what `kind` names ([`ItemStack::is`]: the copies
/// like the one clicked, not any of the item) from `from` to `to`: no more than
/// `from` has (or the catalog gives at once, [`catalog_stack`]), nor than
/// `to`'s weight limit lets in. The catalog, where what goes in is gone,
/// takes nothing with something packed in it: that's trashed, having been
/// asked about.
/// Returns how many moved.
pub fn transfer(content: &Content, from: Side, to: Side, kind: &ItemStack, count: u32) -> u32 {
    // What's there, not what whoever asks says it is; the catalog's are new.
    let (kind, available) = match &from {
        None => (ItemStack::one(kind.item), catalog_stack(content, kind.item)),
        Some(from) => match from.entries().iter().find(|stack| stack.is(kind)) {
            Some(there) => (there.clone(), from.count_kind(there)),
            None => return 0,
        },
    };
    if to.is_none() && kind.data.packed.is_some() {
        return 0;
    }
    let kind = &kind;
    let room = to
        .as_ref()
        .map_or(u32::MAX, |to| to.room_for(content, kind));
    let mut moved = count.min(available).min(room);
    if moved == 0 {
        return 0;
    }
    // In first, and out of `from` only what went in: `add` can still
    // refuse some (a count at its largest).
    if let Some(to) = to {
        let stack = ItemStack {
            count: moved,
            ..kind.clone()
        };
        moved -= to.add(content, stack).map_or(0, |left| left.count);
    }
    if let Some(from) = from {
        from.remove_kind(kind, moved);
    }
    moved
}

/// How many a move of a `count`-strong entry takes for "half": rounded up,
/// so one of one still moves.
pub fn half(count: u32) -> u32 {
    count.div_ceil(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{content::fixture, inventory::model::item_weight};

    fn stone() -> ItemStack {
        ItemStack::one(fixture().default_item("fixture:stone").unwrap())
    }

    #[test]
    fn moving_between_inventories() {
        let content = fixture();
        let mut a = Inventory::new();
        let mut b = Inventory::new();
        a.add(
            content,
            ItemStack {
                count: 10,
                ..stone()
            },
        );
        assert_eq!(
            transfer(content, Some(&mut a), Some(&mut b), &stone(), 4),
            4
        );
        assert_eq!((a.count(stone().item), b.count(stone().item)), (6, 4));
        // No more than there is.
        assert_eq!(
            transfer(content, Some(&mut a), Some(&mut b), &stone(), 99),
            6
        );
        assert!(a.is_empty());
        assert_eq!(
            transfer(content, Some(&mut a), Some(&mut b), &stone(), 1),
            0
        );
    }

    #[test]
    fn the_catalog_gives_and_takes_anything() {
        let content = fixture();
        let mut a = Inventory::new();
        assert_eq!(transfer(content, None, Some(&mut a), &stone(), 100), 100);
        assert_eq!(transfer(content, Some(&mut a), None, &stone(), 30), 30);
        assert_eq!(a.count(stone().item), 70);
    }

    /// However many are asked for: a stack, which for a unique item is one.
    /// A crate with things in it would take them with it, unasked.
    #[test]
    fn the_catalog_takes_nothing_with_something_in_it() {
        let content = fixture();
        let mut inventory = Inventory::new();
        let mut loaded = stone();
        loaded.data.packed = Some(std::sync::Arc::default());
        inventory.add(content, loaded);
        let loaded = inventory.entries()[0].clone();
        assert_eq!(transfer(content, Some(&mut inventory), None, &loaded, 1), 0);
        assert_eq!(inventory.entries(), [loaded]);
    }

    #[test]
    fn the_catalog_gives_a_stack_at_a_time() {
        let content = fixture();
        let mut a = Inventory::new();
        let all = transfer(content, None, Some(&mut a), &stone(), u32::MAX);
        assert_eq!(all, CATALOG_BATCH);
        let wrench = ItemStack::one(content.default_item("fixture:wrench").unwrap());
        assert!(is_unique(content, wrench.item));
        let one = transfer(content, None, Some(&mut a), &wrench, u32::MAX);
        assert_eq!((one, a.count(wrench.item)), (1, 1));
        // Another click is another.
        transfer(content, None, Some(&mut a), &wrench, 1);
        assert_eq!(a.count(wrench.item), 2);
        // Several go back at once.
        a.add(content, ItemStack::new(stone().item, 400));
        assert_eq!(transfer(content, Some(&mut a), None, &stone(), 500), 500);
    }

    #[test]
    fn the_weight_limit_holds() {
        let content = fixture();
        let each = item_weight(content, stone().item);
        let mut a = Inventory::new().with_max_weight(each * 5.0);
        assert_eq!(transfer(content, None, Some(&mut a), &stone(), 100), 5);
        let mut b = Inventory::new();
        b.add(
            content,
            ItemStack {
                count: 9,
                ..stone()
            },
        );
        assert_eq!(
            transfer(content, Some(&mut b), Some(&mut a), &stone(), 9),
            0
        );
        assert_eq!(b.count(stone().item), 9);
    }

    /// What the destination can't count any higher stays where it was.
    #[test]
    fn nothing_is_lost_at_the_largest_count() {
        let content = fixture();
        let mut a = Inventory::new();
        let mut b = Inventory::new();
        a.add(
            content,
            ItemStack {
                count: u32::MAX - 5,
                ..stone()
            },
        );
        b.add(
            content,
            ItemStack {
                count: 10,
                ..stone()
            },
        );
        assert_eq!(
            transfer(content, Some(&mut b), Some(&mut a), &stone(), 10),
            5
        );
        assert_eq!(a.count(stone().item), u32::MAX);
        assert_eq!(b.count(stone().item), 5);
    }

    #[test]
    fn half_rounds_up() {
        assert_eq!([half(1), half(2), half(7)], [1, 1, 4]);
    }
}
