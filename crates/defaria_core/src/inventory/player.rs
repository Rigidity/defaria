//! What a new player has: the content's kit (`kits/` in a mod), carrying
//! at most [`PLAYER_MAX_WEIGHT`] (in survival; see `game_mode`). Giving
//! players theirs, and saving them in the world's `players/<id>.json5`,
//! is the server's (`defaria_server::inventory::player`).

use super::{Inventory, ItemStack};
use crate::{content::Content, hotbar::Hotbar};

/// The most a player carries, on the game's weight scale (a block of
/// stone weighs 2, a tool 1 or 2): about 250 stone, or a few kinds of
/// block and the tools to work them. A hard limit: what doesn't fit is
/// refused. Gear or bags will raise it. See "Weight" in
/// `docs/modding.md` and `docs/decisions.md`.
pub const PLAYER_MAX_WEIGHT: f32 = 500.0;

/// What a new player starts with: the content's kit, its items in the
/// hotbar from slot 1, and that many of each. Nothing without one.
pub fn new_player(content: &Content) -> (Inventory, Hotbar) {
    // The weight limit comes with the game mode (`game_mode`).
    let mut inventory = Inventory::new();
    let mut hotbar = Hotbar::default();
    let kit = content.kit().map(|kit| kit.hotbar.as_slice());
    for (slot, &(item, count)) in kit.unwrap_or_default().iter().enumerate() {
        hotbar.0[slot] = Some(item);
        inventory.add(content, ItemStack::new(item, count));
    }
    (inventory, hotbar)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{content::fixture, hotbar::HOTBAR_SLOTS};

    #[test]
    fn a_new_player_starts_with_the_kit() {
        let content = fixture();
        let (inventory, hotbar) = new_player(content);
        let ids: Vec<&str> = hotbar
            .0
            .iter()
            .map(|item| {
                let item = item.unwrap();
                assert_eq!(inventory.count(item), crate::testing::KIT_COUNT);
                content.item_of(item).unwrap().id.as_str()
            })
            .collect();
        assert_eq!(
            ids,
            [
                "fixture:stone",
                "fixture:soil",
                "fixture:soil",
                "fixture:soil",
                "fixture:slab(fixture:stone)",
                "fixture:log",
                "fixture:planks",
                "fixture:lamp",
                "fixture:red_lamp",
            ]
        );
        // Slot 2 is plain dirt.
        assert_eq!(hotbar.0[1], Some(crate::content::dirt_item()));
        assert_eq!(inventory.entries().len(), HOTBAR_SLOTS);
    }

    /// Without a kit, a new player has nothing.
    #[test]
    fn without_a_kit_a_new_player_has_nothing() {
        let (inventory, hotbar) = new_player(&Content::from_mods(Vec::new()));
        assert!(inventory.is_empty());
        assert_eq!(hotbar, Hotbar::default());
    }
}
