//! Moving items between two places: two inventories, or an inventory and
//! the creative catalog, which gives out and takes in any number of
//! anything. Plain functions, so the rules are tested without a screen.

use super::{Inventory, ItemStack};
use crate::content::Content;

/// One side of a move: an inventory, or the catalog (`None`).
pub type Side<'a> = Option<&'a mut Inventory>;

/// Moves up to `count` of `kind`'s item with its data (the copies like the
/// one clicked, not any of the item) from `from` to `to`: no more than
/// `from` has, nor than `to`'s weight limit lets in.
/// Returns how many moved.
pub fn transfer(content: &Content, from: Side, to: Side, kind: &ItemStack, count: u32) -> u32 {
    let available = from.as_ref().map_or(u32::MAX, |from| from.count_kind(kind));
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
