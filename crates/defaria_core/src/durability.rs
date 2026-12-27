//! Tools wearing out, and being repaired.
//!
//! - A tool with a `durability` (its `tool.durability`, worked out from
//!   its materials' `tool_durability`; see [`ToolStats::durability`]) has
//!   that much use in it before it breaks. What it has spent is its
//!   [`ItemData::wear`], so each copy (tools are unique) wears on its own.
//! - Every hit that damages a block needing a tool, in survival, wears the
//!   copy in hand ([`Hotbar::held`]) by the tool's
//!   `wear` (`defaria_server::durability`). A hit that does no damage costs
//!   nothing, and neither does a block that breaks by hand.
//! - One worn through is broken ([`is_broken`]): it stays, and is no better
//!   than a bare hand ([`mining::wielded`]) until it's repaired. That it's
//!   broken is only that its wear is at its most, so it's saved, sent and
//!   moved like any wear.
//! - A recipe with `repair` (by hand) takes back wear from the most worn
//!   copy it names: a share of its durability ([`repair`]).
//!
//! Wear and durability are counted in thousandths of a use
//! ([`WEAR_PER_USE`]), as a tool's `wear` may be a fraction of one.
//!
//! [`ToolStats::durability`]: crate::content::ToolStats::durability
//! [`ItemData::wear`]: crate::inventory::ItemData::wear
//! [`Hotbar::held`]: crate::hotbar::Hotbar::held
//! [`mining::wielded`]: crate::mining::wielded

use crate::{
    content::{Content, ItemState},
    inventory::{Inventory, ItemStack},
};

/// How much wear one use of a tool's durability is.
pub const WEAR_PER_USE: u32 = 1000;

/// `uses` of a tool's durability as wear.
pub fn wear_units(uses: f32) -> u32 {
    (f64::from(uses) * f64::from(WEAR_PER_USE)).round() as u32
}

/// How much of a tool is left, of how much it had new, as wear (see
/// [`WEAR_PER_USE`]).
#[derive(bevy::prelude::Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Durability {
    pub left: u32,
    pub most: u32,
}

impl Durability {
    /// From 0 (broken) to 1 (new).
    pub fn fraction(self) -> f32 {
        self.left as f32 / self.most.max(1) as f32
    }

    /// The whole uses left, and how many it had new, to show: a last
    /// part of one counts.
    pub fn uses(self) -> (u32, u32) {
        (
            self.left.div_ceil(WEAR_PER_USE),
            self.most.div_ceil(WEAR_PER_USE),
        )
    }

    /// Whether it has been used at all.
    pub fn is_worn(self) -> bool {
        self.left < self.most
    }

    /// Whether there's no use left in it.
    pub fn is_broken(self) -> bool {
        self.left == 0
    }
}

/// How much wear `item` takes before it breaks, if it wears.
pub fn most(content: &Content, item: ItemState) -> Option<u32> {
    content.tool(item)?.durability
}

/// How much of `stack` is left, if it's a tool that wears.
pub fn durability(content: &Content, stack: &ItemStack) -> Option<Durability> {
    let most = most(content, stack.item)?;
    Some(Durability {
        left: most.saturating_sub(stack.data.wear),
        most,
    })
}

/// Whether `stack` is a tool that's worn through: it does nothing until it's
/// repaired.
pub fn is_broken(content: &Content, stack: &ItemStack) -> bool {
    durability(content, stack).is_some_and(Durability::is_broken)
}

/// A saved `wear` of `item`, as it's read back: no more than its durability
/// now (content may have changed it), at which it's broken, or none if it
/// doesn't wear any more.
pub fn loaded_wear(content: &Content, item: ItemState, wear: u32) -> u32 {
    most(content, item).map_or(0, |most| wear.min(most))
}

/// What wearing a tool did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wore {
    /// It's worn, and still works.
    Worn,
    /// It reached its durability with this, and is [broken](is_broken).
    Broke,
}

/// Wears the tool `copy` by `amount`, breaking it at its durability, past
/// which it wears no more. `None` if it doesn't wear, it's broken already
/// or it's gone.
pub fn wear(content: &Content, inventory: &mut Inventory, copy: u64, amount: u32) -> Option<Wore> {
    let stack = inventory.copy(copy)?;
    let most = most(content, stack.item)?;
    let worn = stack.data.wear.saturating_add(amount).min(most);
    if stack.data.wear >= most {
        return None;
    }
    inventory.copy_mut(copy)?.data.wear = worn;
    Some(if worn < most { Wore::Worn } else { Wore::Broke })
}

/// The most worn copy in `inventory` of any of `items`, among those that
/// wear: the first such, of equals. What a repair of them mends.
pub fn most_worn<'a>(
    content: &Content,
    inventory: &'a Inventory,
    items: &[ItemState],
) -> Option<&'a ItemStack> {
    inventory
        .entries()
        .iter()
        .filter(|stack| items.contains(&stack.item) && stack.data.wear > 0)
        .filter(|stack| most(content, stack.item).is_some())
        .fold(None, |best: Option<&ItemStack>, stack| match best {
            Some(best) if best.data.wear >= stack.data.wear => Some(best),
            _ => Some(stack),
        })
}

/// How many worn copies of any of `items` `inventory` holds: how many
/// times a repair of them could be made.
pub fn repairable(content: &Content, inventory: &Inventory, items: &[ItemState]) -> u32 {
    inventory
        .entries()
        .iter()
        .filter(|stack| items.contains(&stack.item) && stack.data.wear > 0)
        .filter(|stack| most(content, stack.item).is_some())
        .count() as u32
}

/// Takes `share` of its durability (at least a little) off the wear of the
/// most worn copy of any of `items`, in place. Returns the copy's item, or
/// `None` if none is worn.
pub fn repair(
    content: &Content,
    inventory: &mut Inventory,
    items: &[ItemState],
    share: f32,
) -> Option<ItemState> {
    let worn = most_worn(content, inventory, items)?;
    let (item, copy) = (worn.item, worn.data.copy?);
    let most = most(content, item)?;
    let back = ((most as f32 * share).round() as u32).max(1);
    let stack = inventory.copy_mut(copy)?;
    stack.data.wear = stack.data.wear.saturating_sub(back);
    Some(item)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::fixture;

    fn pickaxe(head: &str) -> ItemState {
        let item = fixture().item("fixture:pickaxe").unwrap();
        item.state(&[("head", &format!("fixture:{head}"))]).unwrap()
    }

    fn worn(item: ItemState, wear: u32) -> ItemStack {
        let mut stack = ItemStack::one(item);
        stack.data.wear = wear;
        stack
    }

    /// Durability comes from the head's material, and only tools that
    /// name one wear.
    #[test]
    fn durability_is_the_heads() {
        let content = fixture();
        let iron = most(content, pickaxe("iron")).unwrap();
        let stone = most(content, pickaxe("stone")).unwrap();
        assert!(iron > stone, "iron {iron}, stone {stone}");
        let stick = content.default_item("fixture:stick").unwrap();
        assert_eq!(most(content, stick), None);
    }

    /// Each use wears the copy in hand, the latest; at its durability it
    /// breaks, and stays, wearing no more, and the others are left alone.
    #[test]
    fn the_tool_in_hand_wears_and_breaks() {
        let content = fixture();
        let item = pickaxe("stone");
        let most = most(content, item).unwrap();
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::one(item));
        inventory.add(content, ItemStack::one(item));
        let copy = inventory.latest(item).unwrap().data.copy.unwrap();
        for used in 1..most {
            assert_eq!(wear(content, &mut inventory, copy, 1), Some(Wore::Worn));
            assert_eq!(inventory.latest(item).unwrap().data.wear, used);
        }
        // The first copy is new.
        assert_eq!(inventory.entries()[0].data.wear, 0);
        let left = durability(content, inventory.latest(item).unwrap()).unwrap();
        assert_eq!((left.left, left.most), (1, most));
        assert_eq!(wear(content, &mut inventory, copy, 1), Some(Wore::Broke));
        assert_eq!(wear(content, &mut inventory, copy, 1), None, "broken");
        assert_eq!(inventory.count(item), 2);
        let broken = inventory.latest(item).unwrap();
        assert_eq!((broken.data.wear, broken.data.copy), (most, Some(copy)));
        assert!(is_broken(content, broken));
        assert!(!is_broken(content, &inventory.entries()[0]));
        // Mended, it's a tool again, with no more in it than was put back.
        repair(content, &mut inventory, &[item], 0.25).unwrap();
        let mended = inventory.latest(item).unwrap();
        assert!(!is_broken(content, mended));
        assert_eq!(mended.data.wear, most - most / 4);
        // Something that doesn't wear isn't touched.
        let stone = content.default_item("fixture:stone").unwrap();
        let saw = content.default_item("fixture:wrench").unwrap();
        inventory.add(content, ItemStack::new(stone, 3));
        inventory.add(content, ItemStack::one(saw));
        if let Some(copy) = inventory.latest(saw).unwrap().data.copy {
            assert_eq!(wear(content, &mut inventory, copy, 1), None);
        }
        assert_eq!(inventory.count(stone), 3);
    }

    /// Repair takes its share off the most worn copy, never below new, and
    /// needs a worn one.
    #[test]
    fn repair_mends_the_most_worn() {
        let content = fixture();
        let item = pickaxe("stone");
        let most = most(content, item).unwrap();
        let mut inventory = Inventory::new();
        assert_eq!(repair(content, &mut inventory, &[item], 0.5), None);
        inventory.add(content, ItemStack::one(item));
        assert_eq!(repairable(content, &inventory, &[item]), 0);
        inventory.add(content, worn(item, most - 2));
        inventory.add(content, worn(item, 3));
        assert_eq!(repairable(content, &inventory, &[item]), 2);
        assert_eq!(repair(content, &mut inventory, &[item], 0.5), Some(item));
        let wears: Vec<u32> = inventory.entries().iter().map(|s| s.data.wear).collect();
        let half = (most as f32 * 0.5).round() as u32;
        assert!(wears.contains(&(most - 2 - half)), "{wears:?}");
        assert!(wears.contains(&3) && wears.contains(&0), "{wears:?}");
        // Twice more: the 3 goes to 0, not below.
        repair(content, &mut inventory, &[item], 0.5);
        repair(content, &mut inventory, &[item], 0.5);
        assert_eq!(repairable(content, &inventory, &[item]), 0);
        // Of two as worn, the first.
        let birch = fixture()
            .item("fixture:pickaxe")
            .unwrap()
            .state(&[("head", "fixture:stone"), ("handle", "fixture:birch")])
            .unwrap();
        let mut tied = Inventory::new();
        tied.add(content, worn(birch, 9));
        tied.add(content, worn(item, 9));
        assert_eq!(
            most_worn(content, &tied, &[item, birch]).unwrap().item,
            birch
        );
        assert_eq!(repair(content, &mut tied, &[item, birch], 1.0), Some(birch));
        // Other items aren't touched.
        let iron = pickaxe("iron");
        inventory.add(content, worn(iron, 5));
        assert_eq!(repair(content, &mut inventory, &[item], 1.0), None);
        assert_eq!(repairable(content, &inventory, &[iron]), 1);
    }

    /// Only a unique tool can wear: copies of anything else count
    /// together.
    #[test]
    fn durability_is_for_unique_tools() {
        let tool = |unique: bool| {
            format!(
                r#"{{ name: "T", texture: "fixture:moss", unique: {unique},
                     tool: {{ kind: "pickaxe", damage: 2, durability: 10 }} }}"#
            )
        };
        let load = |text: String| {
            crate::content::Content::from_mods(crate::testing::test_mods(&[(
                "items/t.json5",
                &text,
            )]))
        };
        let errors = load(tool(false)).errors.join("\n");
        assert!(
            errors.contains("`tool.durability` is for unique items"),
            "{errors}"
        );
        // And its heat's numbers are checked.
        let hot = tool(true).replace(
            "durability: 10",
            "durability: 10, heat: { heating: 1, cooling: 1, speed: 0.5, vent: 1 }",
        );
        let errors = load(hot).errors.join("\n");
        assert!(errors.contains("`tool.heat.speed` of 0.5"), "{errors}");
        let content = load(tool(true));
        assert!(content.errors.is_empty(), "{:?}", content.errors);
        assert_eq!(
            most(&content, content.default_item("test:t").unwrap()),
            Some(10 * WEAR_PER_USE)
        );
    }
}
