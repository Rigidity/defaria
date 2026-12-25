//! The hotbar: [`HOTBAR_SLOTS`] quick picks, one of them active (drawn
//! along the bottom of the screen and picked with the keys by
//! `hotbar_ui`). Right click places the active slot's block
//! (see `block_edit`).
//!
//! A slot doesn't hold items: it names a kind of item, and shows how many
//! of it the player's [`Inventory`] has. Running out leaves the slot as it
//! was, at 0 and dimmed (in survival), ready for when more turn up.
//! In survival, collecting a kind the player had none of fills the first
//! empty slot if the hotbar doesn't already name it. Clearing a slot
//! while still carrying that kind keeps it off the bar.
//!
//! - The number keys 1–9 pick the active slot, in game or in a screen
//!   (unless a text field has the keyboard).
//! - The mouse wheel steps through the slots while playing: away from you
//!   is the slot to the left, toward you the one to the right, wrapping.
//! - Switching slots shows the item's name above the hotbar for a moment.
//! - With a screen open, clicking a slot makes it active and right clicking
//!   clears it. Items are dragged onto slots from the inventory screen, and
//!   slots dragged onto each other (see `inventory::gesture`).
//!
//! The slots ([`Hotbar`]) and [`ActiveSlot`] are components of the player
//! (the entity with [`LocalPlayer`]), so every player or mob has its own;
//! the hotbar shows the local player's.

use bevy::prelude::*;

use crate::{
    content::{BlockState, Content, ItemState},
    game_mode::{GameMode, has_one},
    inventory::Inventory,
};

pub const HOTBAR_SLOTS: usize = 9;

/// The light the item in a player's hand gives off: its own `light`, or
/// that of the block it places, while they have one to use ([`has_one`]:
/// always in creative); none for an item with neither. The same
/// on the client, for its own player's hand, and the server, for what
/// the other players see (`replication::HandLight`).
pub fn item_light(
    content: &Content,
    hotbar: &Hotbar,
    active: ActiveSlot,
    inventory: Option<&Inventory>,
    mode: GameMode,
) -> [u8; 3] {
    let Some(item) = held_item(hotbar, active, inventory, mode) else {
        return [0; 3];
    };
    let own = content.item_of(item).and_then(|item| item.light);
    own.or_else(|| Some(content.state(hotbar.block(active, content)?).light))
        .unwrap_or_default()
}

/// The item in a player's hand: the active slot's, while they have one of
/// it ([`has_one`]: always in creative).
pub fn held_item(
    hotbar: &Hotbar,
    active: ActiveSlot,
    inventory: Option<&Inventory>,
    mode: GameMode,
) -> Option<ItemState> {
    hotbar
        .item(active)
        .filter(|&item| has_one(mode, inventory, item))
}

pub struct HotbarPlugin;

impl Plugin for HotbarPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Hotbar>().register_type::<ActiveSlot>();
    }
}

/// The kind of item in each hotbar slot, slot 1 first.
#[derive(
    Component, Reflect, Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize,
)]
#[reflect(Component)]
pub struct Hotbar(pub [Option<ItemState>; HOTBAR_SLOTS]);

impl Hotbar {
    /// The item the active slot names.
    pub fn item(&self, active: ActiveSlot) -> Option<ItemState> {
        self.0.get(active.0).copied().flatten()
    }

    /// The block the active slot's item places, if it places one.
    pub fn block(&self, active: ActiveSlot, content: &Content) -> Option<BlockState> {
        content.item_state(self.item(active)?)?.block
    }

    /// Apply a client's edits to the server's bar. A move or swap
    /// touches only its endpoints, even if a kit named a kind twice.
    /// A new binding also takes the item out of any slot the server
    /// filled with it while the edit was on its way.
    pub fn edited(&self, slots: &[Option<Option<ItemState>>; HOTBAR_SLOTS]) -> Self {
        let mut bar = self.clone();
        for (index, edit) in slots.iter().enumerate() {
            let Some(item) = *edit else { continue };
            let moved = self
                .0
                .iter()
                .zip(slots)
                .any(|(&old, edit)| old == item && edit.is_some());
            if moved {
                bar.0[index] = item;
            } else {
                bar.assign(index, item);
            }
        }
        bar
    }

    /// Puts `item` in `slot`, taking it out of any other slot it was in,
    /// so each kind is in one slot at most. An item no mod defines can't go
    /// in one: a slot couldn't say which it is.
    pub fn assign(&mut self, slot: usize, item: Option<ItemState>) {
        if item == Some(ItemState::MISSING) {
            return;
        }
        if let Some(item) = item {
            for other in &mut self.0 {
                if *other == Some(item) {
                    *other = None;
                }
            }
        }
        if let Some(there) = self.0.get_mut(slot) {
            *there = item;
        }
    }
}

/// The hotbar slot in hand, from 0: whose item right click uses.
#[derive(
    Component,
    Reflect,
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
)]
#[reflect(Component)]
pub struct ActiveSlot(pub usize);

/// The slot `steps` along from `slot`, wrapping around the ends.
pub fn step_slot(slot: usize, steps: i32) -> usize {
    (slot as i32 + steps).rem_euclid(HOTBAR_SLOTS as i32) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swapping_slots_keeps_another_kit_slot_of_the_same_kind() {
        let mut bar = Hotbar::default();
        let stone = Some(ItemState(1));
        let grass = Some(ItemState(2));
        bar.0[..3].copy_from_slice(&[stone, stone, grass]);
        let mut edits = [None; HOTBAR_SLOTS];
        edits[0] = Some(grass);
        edits[2] = Some(stone);
        assert_eq!(bar.edited(&edits).0[..3], [grass, stone, stone]);
    }

    #[test]
    fn binding_an_item_the_server_just_added_leaves_it_only_where_chosen() {
        let mut bar = Hotbar::default();
        let item = Some(ItemState(1));
        bar.0[0] = item;
        let mut edits = [None; HOTBAR_SLOTS];
        edits[2] = Some(item);
        assert_eq!(bar.edited(&edits).0[..3], [None, None, item]);
    }

    #[test]
    fn a_missing_item_isnt_bound() {
        let mut bar = Hotbar::default();
        bar.assign(1, Some(ItemState(4)));
        for slot in [0, 1] {
            bar.assign(slot, Some(ItemState::MISSING));
        }
        assert_eq!(bar.0[..2], [None, Some(ItemState(4))]);
    }

    /// An item in hand gives off its own light, or else its block's: a
    /// lantern that places nothing, a lamp that says it's dimmer in hand
    /// than placed, and one that says nothing.
    #[test]
    fn an_item_gives_off_its_own_light_or_its_blocks() {
        let content = crate::testing::test_content(&[
            ("items/lantern.json5", "{ light: [9, 8, 7] }"),
            (
                "blocks/glow.json5",
                r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" }, light: [15, 0, 0] }"#,
            ),
            (
                "blocks/bright.json5",
                r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" }, light: [15, 0, 0] }"#,
            ),
            ("items/bright.json5", "{ light: [3, 0, 0] }"),
        ]);
        let light = |item: &str, mode| {
            let mut bar = Hotbar::default();
            bar.0[0] = Some(content.default_item(item).unwrap());
            item_light(&content, &bar, ActiveSlot(0), None, mode)
        };
        let creative = GameMode::Creative;
        assert_eq!(light("test:lantern", creative), [9, 8, 7]);
        assert_eq!(light("test:glow", creative), [15, 0, 0]);
        assert_eq!(light("test:bright", creative), [3, 0, 0]);
        assert_eq!(light("fixture:stone", creative), [0; 3]);
        assert_eq!(light("test:lantern", GameMode::Survival), [0; 3], "none");

        let content = crate::content::Content::from_mods(crate::testing::test_mods(&[(
            "items/sun.json5",
            "{ light: [16, 0, 0] }",
        )]));
        let error = "light level 16 is too bright; the most is 15";
        assert!(content.errors.iter().any(|e| e.ends_with(error)));
    }
}
