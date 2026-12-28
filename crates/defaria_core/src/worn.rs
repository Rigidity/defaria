//! What a player wears: one item in each slot of the planet's player's
//! `wears`, that an item's `wear` says it goes in (`content::Wear`). The
//! engine knows neither the slots nor the items.
//!
//! - It's out of the player's inventory: it weighs nothing against what
//!   they can carry, no recipe uses it up, and no hotbar slot has it. It
//!   does weigh on a ship.
//! - It changes the rules they play by, in one place ([`max_weight`]), and
//!   gives off light with what's in their hand ([`light`]).
//! - Nothing falls out when something's taken off: what they couldn't carry
//!   everything without stays on ([`Refused::TooHeavy`]). If they carry too
//!   much some other way, they keep it all, and take no more in until they
//!   don't.
//!
//! [`change`] works a change out on copies of both: all of it, or none. The
//! client uses it to show what can be done, and asks for it
//! ([`ClientMessage::Wear`]); the server does it (`defaria_server::worn`).
//!
//! [`ClientMessage::Wear`]: crate::net::ClientMessage::Wear

use std::collections::BTreeMap;

use bevy::prelude::*;

use crate::{
    content::{Content, ItemState},
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar, item_light},
    inventory::{Inventory, ItemStack},
    net::Bind,
};

/// What a player wears, by the slot it's in: one of each. One whose item no
/// loaded mod defines stays where it was, and does nothing.
#[derive(
    Component, Reflect, Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize,
)]
#[reflect(Component)]
pub struct Worn(pub BTreeMap<String, ItemStack>);

/// A change to what a player wears.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum WearChange {
    /// Put on one of these they carry ([`ItemStack::is`]), in `slot`, or
    /// without one the first it goes in that's free, or else the first.
    /// What was there goes back with what they carry.
    PutOn {
        stack: ItemStack,
        slot: Option<String>,
    },
    /// Take off what's in this slot, and bind a hotbar slot to it.
    TakeOff { slot: String, bind: Option<Bind> },
}

/// Why a [`WearChange`] can't be made.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Refused {
    /// It isn't there (any more).
    Gone,
    /// It isn't worn there.
    DoesntFit,
    /// They'd carry `by` too much without `without`, or with `on` in its
    /// place.
    TooHeavy {
        by: f32,
        without: ItemState,
        on: Option<ItemState>,
    },
}

impl Refused {
    /// What a tooltip says of it, if there's something to say.
    pub fn text(&self, content: &Content) -> Option<String> {
        let (weight, what) = self.too_heavy(content)?;
        Some(format!("Put down {weight} weight to {what}"))
    }

    /// What a player who tried is told: the notice's heading and title.
    pub fn notice(&self, content: &Content) -> Option<(String, String)> {
        let (weight, what) = self.too_heavy(content)?;
        let heading = format!("To {what}");
        Some((heading, format!("Put down {weight} weight")))
    }

    /// How much is to be put down, and to do what.
    fn too_heavy(&self, content: &Content) -> Option<(f32, String)> {
        let &Self::TooHeavy { by, without, on } = self else {
            return None;
        };
        let name = |item| content.item_name(item).unwrap_or("this");
        let without = name(without);
        let what = match on.map(name) {
            Some(on) => format!("swap the {without} for the {on}"),
            None => format!("take off the {without}"),
        };
        // Rounded up, so putting down that much is enough.
        Some(((by * 10.0).ceil() / 10.0, what))
    }
}

impl Worn {
    /// What everything worn weighs.
    pub fn weight(&self, content: &Content) -> f32 {
        self.0.values().map(|stack| stack.weight(content)).sum()
    }

    /// Whether it's the very same as `other`, copies' numbers included.
    pub fn identical(&self, other: &Worn) -> bool {
        self.0.len() == other.0.len()
            && (self.0.iter().zip(&other.0)).all(|(a, b)| a.0 == b.0 && a.1.identical(b.1))
    }

    /// Takes off what doesn't belong where it is, by the player the planet
    /// plays by: a slot they haven't, or an item that isn't worn there. One
    /// no loaded mod defines stays, if its slot does.
    pub fn take_misplaced(&mut self, content: &Content) -> Vec<ItemStack> {
        (self.0)
            .extract_if(.., |slot, stack| !belongs(content, slot, stack))
            .map(|(_, stack)| stack)
            .collect()
    }
}

/// Whether the player the planet plays by has a `slot` to wear things in.
fn has_slot(content: &Content, slot: &str) -> bool {
    content.player_rules().wears.contains_key(slot)
}

/// Whether that player can wear `item` in `slot`.
fn goes_in(content: &Content, item: ItemState, slot: &str) -> bool {
    has_slot(content, slot) && (content.item_of(item)).is_some_and(|item| item.goes_in(slot))
}

/// Whether `stack` may stay in `slot`, having been put there before: it
/// goes in it, or no loaded mod defines it, so one may again.
pub fn belongs(content: &Content, slot: &str, stack: &ItemStack) -> bool {
    goes_in(content, stack.item, slot)
        || stack.item == ItemState::MISSING && has_slot(content, slot)
}

/// The most a survival player wearing `worn` carries.
pub fn max_weight(content: &Content, worn: &Worn) -> f32 {
    let more = (worn.0.values()).filter_map(|stack| Some(content.wear(stack.item)?.max_weight));
    content.player_rules().max_weight + more.sum::<f32>()
}

/// The light a player gives off: the brightest of each colour, of what's in
/// their hand ([`item_light`]) and what they wear. The same on their client
/// and the server, for what other players see.
pub fn light(
    content: &Content,
    hotbar: &Hotbar,
    active: ActiveSlot,
    inventory: Option<&Inventory>,
    mode: GameMode,
    worn: Option<&Worn>,
) -> [u8; 3] {
    let mut light = item_light(content, hotbar, active, inventory, mode);
    let stacks = worn.iter().flat_map(|worn| worn.0.values());
    for wear in stacks.filter_map(|stack| content.wear(stack.item)) {
        for (level, more) in light.iter_mut().zip(wear.light) {
            *level = (*level).max(more);
        }
    }
    light
}

/// The slot `item` would be put in, over `worn`: the first it goes in
/// that's free, or else the first. `None` for what isn't worn.
pub fn slot_for<'a>(content: &'a Content, worn: &Worn, item: ItemState) -> Option<&'a str> {
    let slots = || {
        (content.wear_slots().into_iter())
            .map(|(slot, _)| slot)
            .filter(|slot| goes_in(content, item, slot))
    };
    (slots().find(|slot| !worn.0.contains_key(*slot))).or_else(|| slots().next())
}

/// `inventory` and `worn` after `change`, or why it can't be made. An
/// inventory with a limit has the new one.
pub fn change(
    content: &Content,
    inventory: &Inventory,
    worn: &Worn,
    change: &WearChange,
) -> Result<(Inventory, Worn), Refused> {
    let (mut carried, mut on) = (inventory.clone(), worn.clone());
    // Judged by how it ends up, whichever way round it's done.
    carried.max_weight = None;
    let off = match change {
        WearChange::TakeOff { slot, .. } => on.0.remove(slot).ok_or(Refused::Gone)?.into(),
        WearChange::PutOn { stack, slot } => {
            let there = carried.take(stack, 1).ok_or(Refused::Gone)?;
            let slot = match slot {
                Some(slot) => Some(slot.as_str()),
                None => slot_for(content, worn, there.item),
            };
            let slot = (slot.filter(|slot| goes_in(content, there.item, slot)))
                .ok_or(Refused::DoesntFit)?;
            on.0.insert(slot.to_owned(), there)
        }
    };
    let without = off.as_ref().map(|off| off.item);
    if let Some(off) = off {
        carried.add(content, off);
    }
    if inventory.max_weight.is_some() {
        let over = |inventory: &Inventory, worn: &Worn| {
            let max = max_weight(content, worn);
            // As much slack as anything that goes in has.
            inventory.weight(content) - max - max.max(1.0) * 1e-6
        };
        let by = over(&carried, &on);
        // Someone over it already can still make it no worse.
        if let Some(without) = without
            && by > 0.0
            && by > over(inventory, worn)
        {
            let on = match change {
                WearChange::PutOn { stack, .. } => Some(stack.item),
                WearChange::TakeOff { .. } => None,
            };
            return Err(Refused::TooHeavy { by, without, on });
        }
        carried.max_weight = Some(max_weight(content, &on));
    }
    Ok((carried, on))
}

#[cfg(test)]
mod tests;
