//! The hotbar: [`HOTBAR_SLOTS`] quick picks, one of them active (drawn
//! along the bottom of the screen and picked with the keys by
//! `hotbar_ui`). Right click places the active slot's block
//! (see `block_edit`).
//!
//! A slot doesn't hold items: it names a kind of item, and shows how many
//! of it the player's [`Inventory`] has. One of a unique item (a tool)
//! names which copy too, so two pickaxes alike can have a slot each; when
//! that copy goes, the slot takes up another of its kind that no other
//! slot names ([`Hotbar::follow`]). So does a slot with one of an item that
//! has something packed in it (a crate with things in, `inventory::packed`),
//! but a slot that names only the kind never holds one: placing or using up
//! plain ones never goes on to it. Running out leaves the slot as it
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
    game_mode::GameMode,
    inventory::{Inventory, ItemStack, model::Held},
};

pub const HOTBAR_SLOTS: usize = 9;

/// The light the item in a player's hand gives off: its own `light`, or
/// that of the block it places, while they have one to use ([`held`]:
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
    item_source(content, hotbar, active, inventory, mode)
        .unwrap_or_default()
        .0
}

pub(crate) fn item_source(
    content: &Content,
    hotbar: &Hotbar,
    active: ActiveSlot,
    inventory: Option<&Inventory>,
    mode: GameMode,
) -> Option<([u8; 3], bool)> {
    let item = content.item_of(held_item(hotbar, active, inventory, mode)?)?;
    if let Some(rgb) = item.light {
        return Some((rgb, item.extended_light));
    }
    let state = content.state(hotbar.block(active, content)?);
    Some((state.light, state.extended_light))
}

/// The item in a player's hand: the active slot's, while they have one of
/// it ([`Hotbar::held`]), or in creative always.
pub fn held_item(
    hotbar: &Hotbar,
    active: ActiveSlot,
    inventory: Option<&Inventory>,
    mode: GameMode,
) -> Option<ItemState> {
    held(hotbar, active, inventory, mode).map(|held| held.item)
}

/// [`held_item`], and which copy of a unique item it is.
pub fn held(
    hotbar: &Hotbar,
    active: ActiveSlot,
    inventory: Option<&Inventory>,
    mode: GameMode,
) -> Option<Held> {
    let has = inventory.and_then(|inventory| hotbar.held(active, inventory));
    has.map(Held::from).or_else(|| {
        let item = hotbar.item(active).filter(|_| mode.is_creative())?;
        Some(Held { item, copy: None })
    })
}

/// Whether the selected item is a wrench the player can use.
pub fn holds_wrench(
    content: &Content,
    hotbar: &Hotbar,
    active: ActiveSlot,
    inventory: &Inventory,
    mode: GameMode,
) -> bool {
    held_item(hotbar, active, Some(inventory), mode)
        .and_then(|item| content.item_of(item))
        .is_some_and(|item| item.action == Some(crate::content::ItemAction::Wrench))
}

pub struct HotbarPlugin;

impl Plugin for HotbarPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Hotbar>().register_type::<ActiveSlot>();
    }
}

/// The kind of item in each hotbar slot, slot 1 first, and for a unique
/// item which copy of it ([`ItemData::copy`]).
///
/// [`ItemData::copy`]: crate::inventory::ItemData::copy
#[derive(
    Component, Reflect, Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize,
)]
#[reflect(Component)]
pub struct Hotbar(
    pub [Option<ItemState>; HOTBAR_SLOTS],
    [Option<u64>; HOTBAR_SLOTS],
);

impl Hotbar {
    /// The item the active slot names.
    pub fn item(&self, active: ActiveSlot) -> Option<ItemState> {
        self.0.get(active.0).copied().flatten()
    }

    /// The block the active slot's item places, if it places one.
    pub fn block(&self, active: ActiveSlot, content: &Content) -> Option<BlockState> {
        content.item_state(self.item(active)?)?.block
    }

    /// The copy `slot` names, if it names one.
    pub fn copy(&self, slot: usize) -> Option<u64> {
        self.0.get(slot).copied().flatten()?;
        self.1[slot]
    }

    /// What the active slot is of `inventory`'s: the copy it names, or, if
    /// it names none or that's gone, the latest of its kind that no other
    /// slot names and that has nothing packed in it. The same on the client
    /// as on the server.
    pub fn held<'a>(&self, active: ActiveSlot, inventory: &'a Inventory) -> Option<&'a ItemStack> {
        let item = self.item(active)?;
        let named = self.1[active.0].and_then(|copy| inventory.copy(copy));
        named.or_else(|| {
            let others = || (0..HOTBAR_SLOTS).filter(|&slot| slot != active.0);
            (inventory.entries().iter().rev()).find(|stack| {
                let copy = stack.data.copy;
                stack.item == item
                    && !stack.is_loaded()
                    && (copy.is_none() || others().all(|slot| self.copy(slot) != copy))
            })
        })
    }

    /// Keeps the slots in step with what's in `inventory`: one that names a
    /// copy follows it as it changes, and one whose copy is gone, or that
    /// names only a kind of unique item, takes up the one it holds
    /// ([`Hotbar::held`]).
    pub fn follow(&mut self, inventory: &Inventory) {
        for slot in 0..HOTBAR_SLOTS {
            let Some(item) = self.0[slot] else {
                self.1[slot] = None;
                continue;
            };
            let held = self.held(ActiveSlot(slot), inventory);
            self.0[slot] = Some(held.map_or(item, |stack| stack.item));
            self.1[slot] = held.and_then(|stack| stack.data.copy);
        }
    }

    /// What `slot` names, and how [`Hotbar::edited`] tells slots apart.
    fn names(&self, slot: usize) -> (Option<ItemState>, Option<u64>) {
        (self.0[slot], self.copy(slot))
    }

    /// The edit that makes `slot` what it is here from what it was in
    /// `before`, if it's changed.
    pub fn edit_from(&self, before: &Hotbar, slot: usize) -> Option<SlotEdit> {
        let (item, copy) = self.names(slot);
        (before.names(slot) != (item, copy)).then_some(SlotEdit {
            saw: before.0[slot],
            item,
            copy,
        })
    }

    /// Apply a client's edits to the server's bar. A move or swap
    /// touches only its endpoints, even if a kit named a kind twice.
    /// A new binding also takes the item out of any slot the server
    /// filled with it while the edit was on its way. A kind the server
    /// put in an edited slot meanwhile, which the client didn't know it was
    /// replacing, stays if the edit left the slot empty, or goes to the
    /// first free one if there is one.
    pub fn edited(&self, slots: &[Option<SlotEdit>; HOTBAR_SLOTS]) -> Self {
        let mut bar = self.clone();
        for (index, edit) in slots.iter().enumerate() {
            let Some(SlotEdit { item, copy, .. }) = *edit else {
                continue;
            };
            let moved = (slots.iter().enumerate())
                .any(|(old, edit)| self.names(old) == (item, copy) && edit.is_some());
            if moved {
                bar.0[index] = item;
                bar.1[index] = copy;
            } else {
                bar.put(index, item, copy);
            }
        }
        for (index, edit) in slots.iter().enumerate() {
            let (there, copy) = self.names(index);
            let unseen = there.is_some() && edit.is_some_and(|edit| edit.saw != there);
            if !unseen || (0..HOTBAR_SLOTS).any(|slot| bar.names(slot) == (there, copy)) {
                continue;
            }
            let free = match bar.0[index] {
                None => Some(index),
                Some(_) => bar.0.iter().position(Option::is_none),
            };
            if let Some(free) = free {
                bar.0[free] = there;
                bar.1[free] = copy;
            }
        }
        bar
    }

    /// How many of `inventory`'s `slot` stands for: none if it would have
    /// nothing in hand ([`Hotbar::held`]), the one it names if that has
    /// something packed in it, or else all of its kind that don't.
    pub fn count(&self, slot: usize, inventory: &Inventory) -> u32 {
        match self.held(ActiveSlot(slot), inventory) {
            Some(stack) if stack.is_loaded() => stack.count,
            Some(stack) => inventory.spare(stack.item),
            None => 0,
        }
    }

    /// Puts a kind of item in `slot`, taking it out of any other slot it
    /// was in, so each kind is in one slot at most, besides copies of it
    /// slots name. An item no mod defines can't go in one: a slot couldn't
    /// say which it is.
    pub fn assign(&mut self, slot: usize, item: Option<ItemState>) {
        self.put(slot, item, None);
    }

    /// Puts what `stack` is in `slot`: that copy of a unique item, or of one
    /// with something packed in it, out of any other slot naming it, or else
    /// the kind ([`Hotbar::assign`]).
    pub fn bind(&mut self, slot: usize, stack: &ItemStack) {
        self.put(slot, Some(stack.item), stack.data.copy);
    }

    fn put(&mut self, slot: usize, item: Option<ItemState>, copy: Option<u64>) {
        if item == Some(ItemState::MISSING) {
            return;
        }
        for other in 0..HOTBAR_SLOTS {
            if item.is_some() && self.names(other) == (item, copy) {
                self.0[other] = None;
                self.1[other] = None;
            }
        }
        if slot < HOTBAR_SLOTS {
            self.0[slot] = item;
            self.1[slot] = copy;
        }
    }

    pub fn swap(&mut self, a: usize, b: usize) {
        self.0.swap(a, b);
        self.1.swap(a, b);
    }
}

/// A change a client made to a hotbar slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SlotEdit {
    /// What the client had there before: the server may have put
    /// something else there since ([`Hotbar::edited`]).
    pub saw: Option<ItemState>,
    /// What it put there, or `None` to clear it.
    pub item: Option<ItemState>,
    /// Which copy, of a unique item.
    pub copy: Option<u64>,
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

    fn edit(saw: Option<ItemState>, item: Option<ItemState>) -> Option<SlotEdit> {
        Some(SlotEdit {
            saw,
            item,
            copy: None,
        })
    }

    #[test]
    fn swapping_slots_keeps_another_kit_slot_of_the_same_kind() {
        let mut bar = Hotbar::default();
        let stone = Some(ItemState(1));
        let grass = Some(ItemState(2));
        bar.0[..3].copy_from_slice(&[stone, stone, grass]);
        let mut edits = [None; HOTBAR_SLOTS];
        edits[0] = edit(stone, grass);
        edits[2] = edit(grass, stone);
        assert_eq!(bar.edited(&edits).0[..3], [grass, stone, stone]);
    }

    #[test]
    fn binding_an_item_the_server_just_added_leaves_it_only_where_chosen() {
        let mut bar = Hotbar::default();
        let item = Some(ItemState(1));
        bar.0[0] = item;
        let mut edits = [None; HOTBAR_SLOTS];
        edits[2] = edit(None, item);
        assert_eq!(bar.edited(&edits).0[..3], [None, None, item]);
    }

    /// The server filled slot 2 with an axe while the client's edit was on
    /// its way.
    #[test]
    fn an_edit_moves_only_a_kind_the_client_didnt_see() {
        let [stone, grass, axe] = [1, 2, 3].map(|item| Some(ItemState(item)));
        let mut bar = Hotbar([stone; HOTBAR_SLOTS], default());
        bar.0[..5].copy_from_slice(&[stone, axe, None, None, stone]);
        let edited = |edits: &[(usize, Option<SlotEdit>)]| {
            let mut slots = [None; HOTBAR_SLOTS];
            for &(index, edit) in edits {
                slots[index] = edit;
            }
            bar.edited(&slots).0[..5].to_vec()
        };
        // Put something there: the axe goes to the first free slot.
        assert_eq!(
            edited(&[(1, edit(None, grass))]),
            [stone, grass, axe, None, stone]
        );
        // The client saw the axe, so it's replaced.
        assert_eq!(
            edited(&[(1, edit(axe, grass))]),
            [stone, grass, None, None, stone]
        );
        // The client cleared what it saw there: the axe isn't that.
        assert_eq!(
            edited(&[(1, edit(grass, None))]),
            [stone, axe, None, None, stone]
        );
        assert_eq!(
            edited(&[(1, edit(axe, None))]),
            [stone, None, None, None, stone]
        );
        // Moved there from slot 1, which is then the first free.
        assert_eq!(
            edited(&[(0, edit(stone, None)), (1, edit(None, stone))]),
            [axe, stone, None, None, stone]
        );
        // The client put the axe somewhere itself.
        assert_eq!(
            edited(&[(1, edit(None, grass)), (3, edit(None, axe))]),
            [stone, grass, None, axe, stone]
        );
        // Nowhere free: the player's own edit wins.
        bar.0[2..4].copy_from_slice(&[grass, grass]);
        let mut slots = [None; HOTBAR_SLOTS];
        slots[1] = edit(None, Some(ItemState(4)));
        assert!(!bar.edited(&slots).0.contains(&axe));
    }

    /// Two pickaxes alike each have a slot, which holds that one however
    /// they're picked up, moved or changed. When one goes, its slot takes
    /// up a spare no other slot names, or shows there's none.
    #[test]
    fn slots_hold_the_copy_they_name() {
        let content = crate::content::fixture();
        let item = content.item("fixture:pickaxe").unwrap();
        let of = |head: &str| {
            let head = format!("fixture:{head}");
            item.state(&[("head", &head)]).unwrap()
        };
        let (iron, stone) = (of("iron"), of("stone"));
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(iron, 3));
        let [a, b, c] = [0, 1, 2].map(|i| inventory.entries()[i].clone());
        let copy = |bar: &Hotbar, inventory: &Inventory, slot| {
            let held = bar.held(ActiveSlot(slot), inventory);
            held.map(|stack| stack.data.copy.unwrap())
        };
        let mut bar = Hotbar::default();
        bar.bind(0, &a);
        bar.bind(1, &b);
        assert_eq!(copy(&bar, &inventory, 0), a.data.copy);
        assert_eq!(copy(&bar, &inventory, 1), b.data.copy);
        // Naming the kind alone holds the latest there is that's spare.
        bar.0[2] = Some(iron);
        assert_eq!(copy(&bar, &inventory, 2), c.data.copy);
        bar.follow(&inventory);
        assert_eq!(bar.copy(2), c.data.copy);

        // Moved by a client's edits, each goes with its copy.
        let mut moved = bar.clone();
        moved.swap(0, 1);
        let edits = std::array::from_fn(|slot| moved.edit_from(&bar, slot));
        assert_eq!(bar.edited(&edits), moved);
        bar = moved;

        // Changed into another state, it's followed.
        let changed = inventory.copy_mut(a.data.copy.unwrap()).unwrap();
        changed.item = stone;
        bar.follow(&inventory);
        assert_eq!(bar.0[..3], [iron, stone, iron].map(Some));

        // The first slot's goes: the only other iron one is the third's.
        assert!(inventory.remove_copy(b.data.copy.unwrap()));
        assert_eq!(copy(&bar, &inventory, 0), None);
        bar.follow(&inventory);
        assert_eq!((bar.0[0], bar.copy(0)), (Some(iron), None));
        assert_eq!(bar.count(0, &inventory), 0, "the third's isn't its own");
        bar.assign(2, None);
        assert_eq!(copy(&bar, &inventory, 0), c.data.copy);
        let survival =
            |slot| held_item(&bar, ActiveSlot(slot), Some(&inventory), GameMode::Survival);
        assert_eq!((survival(0), survival(2)), (Some(iron), None));
    }

    /// A slot of plain crates never goes on to one with things in it, which
    /// has a slot of its own if it's bound to one, counted apart.
    #[test]
    fn plain_and_loaded_ones_have_slots_of_their_own() {
        let content = crate::content::fixture();
        let crates = content.default_item("fixture:crate").unwrap();
        let mut loaded = ItemStack::one(crates);
        loaded.data.packed = Some(std::sync::Arc::default());
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(crates, 2));
        inventory.add(content, loaded);
        let loaded = inventory.entries()[1].clone();
        let mut bar = Hotbar::default();
        bar.0[0] = Some(crates);
        bar.bind(1, &loaded);
        bar.follow(&inventory);
        let held = |bar: &Hotbar, inventory: &Inventory, slot| {
            let held = bar.held(ActiveSlot(slot), inventory);
            held.map(|stack| (stack.count, stack.is_loaded()))
        };
        assert_eq!(held(&bar, &inventory, 0), Some((2, false)));
        assert_eq!(held(&bar, &inventory, 1), Some((1, true)));
        assert_eq!((bar.count(0, &inventory), bar.count(1, &inventory)), (2, 1));

        // The plain ones run out: the slot waits for more.
        assert!(inventory.remove(crates, 2));
        bar.follow(&inventory);
        assert_eq!(held(&bar, &inventory, 0), None);
        assert_eq!(bar.count(0, &inventory), 0);
        assert_eq!(held(&bar, &inventory, 1), Some((1, true)));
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
