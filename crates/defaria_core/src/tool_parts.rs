//! Changing the parts of the tools a player carries (which are made of what
//! is `content::item_parts`): fitting another part for one a tool has,
//! taking a tool apart, and putting one together from loose parts.
//!
//! - It's free, takes no time, and is done anywhere, on what's in the
//!   player's inventory.
//! - A tool that wears out does by one of its parts, and its wear is that
//!   part's: it goes with the part, onto a tool and off it, so a broken head
//!   is as broken wherever it's put, and as easily mended. One that doesn't,
//!   such as a wrench, has parts all the same.
//! - A tool stays the same copy whatever's fitted to it, so its hotbar slot
//!   keeps to it.
//! - One that's hot, or venting, can't be changed until it's cold
//!   (`tool_heat`), or a new body would be a way round overheating.
//! - Nothing is made or lost, or weighs any different, so a change always
//!   fits: what comes off is as heavy as what the tool loses.
//!
//! [`change`] works a change out on a copy of the inventory: all of it, or
//! none. The client uses it to show what can be done, and asks for it
//! ([`ClientMessage::ChangeParts`]); the server does it
//! (`defaria_server::tool_parts`).
//!
//! [`ClientMessage::ChangeParts`]: crate::net::ClientMessage::ChangeParts

use crate::{
    content::{Content, ItemState},
    inventory::{Inventory, ItemStack, model::ItemData},
    tool_heat::ToolHeats,
};

/// A change to the parts of a tool. Tools are named by
/// [`ItemData::copy`], and loose parts as anything carried is
/// ([`ItemStack::is`]). One with another copy is another change, however
/// alike the two are.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum PartsChange {
    /// Fit `with` to `tool` as `part` of its parts (an index into
    /// `Content::parts`), and take off the one it has.
    Swap {
        tool: u64,
        part: usize,
        with: ItemStack,
    },
    /// Take `tool` apart, into every part.
    TakeApart { tool: u64 },
    /// Put a tool together, one of `item`'s kind, from these loose parts, in
    /// the order of its own.
    Assemble {
        item: ItemState,
        parts: Vec<ItemStack>,
    },
}

impl PartialEq for PartsChange {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Swap { tool, part, with },
                Self::Swap {
                    tool: on,
                    part: at,
                    with: other,
                },
            ) => (tool, part) == (on, at) && with.identical(other),
            (Self::TakeApart { tool }, Self::TakeApart { tool: other }) => tool == other,
            (
                Self::Assemble { item, parts },
                Self::Assemble {
                    item: kind,
                    parts: others,
                },
            ) => {
                item == kind
                    && parts.len() == others.len()
                    && (parts.iter().zip(others)).all(|(part, other)| part.identical(other))
            }
            (Self::Swap { .. } | Self::TakeApart { .. } | Self::Assemble { .. }, _) => false,
        }
    }
}

/// Why a [`PartsChange`] can't be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The tool or a part isn't there (any more).
    Gone,
    /// The part isn't one that goes there.
    DoesntFit,
    /// The tool has just that part already.
    Same,
    /// The tool is hot, or venting.
    Hot,
    /// The tool, or a part to go on one, has something of its own besides
    /// its wear (a script's data), which would have nowhere to go.
    HasData,
}

/// `inventory` after `change`, or why it can't be made.
pub fn change(
    content: &Content,
    inventory: &Inventory,
    heats: Option<&ToolHeats>,
    change: &PartsChange,
) -> Result<Inventory, Refused> {
    // Not held to the weight limit: a player over it can still swap.
    let mut after = inventory.clone();
    after.max_weight = None;
    match change {
        PartsChange::Swap { tool, part, with } => {
            swap(content, &mut after, heats, *tool, *part, with)?;
        }
        PartsChange::TakeApart { tool } => take_apart(content, &mut after, heats, *tool)?,
        PartsChange::Assemble { item, parts } => assemble(content, &mut after, *item, parts)?,
    }
    after.max_weight = inventory.max_weight;
    Ok(after)
}

/// The tool `copy` names, if it's one with parts, and cold.
fn tool(
    content: &Content,
    inventory: &Inventory,
    heats: Option<&ToolHeats>,
    copy: u64,
) -> Result<ItemStack, Refused> {
    let stack = inventory.copy(copy).ok_or(Refused::Gone)?;
    if content.parts(stack.item).is_empty() {
        return Err(Refused::DoesntFit);
    }
    if heats.is_some_and(|heats| !heats.of(stack.item).is_cold()) {
        return Err(Refused::Hot);
    }
    Ok(stack.clone())
}

/// Only wear and stored energy may travel with a removed part.
fn only_worn(content: &Content, stack: &ItemStack) -> bool {
    let data = &stack.data;
    let worn = ItemData {
        wear: data.wear,
        table: data
            .table
            .as_ref()
            .filter(|_| crate::portable::Cell::read(content, stack).is_some())
            .filter(|t| t.len() == 1 && t.contains_key(crate::portable::CHARGE))
            .cloned(),
        ..ItemData::default()
    };
    *data == worn
}

fn swap(
    content: &Content,
    inventory: &mut Inventory,
    heats: Option<&ToolHeats>,
    copy: u64,
    part: usize,
    with: &ItemStack,
) -> Result<(), Refused> {
    let before = tool(content, inventory, heats, copy)?;
    let entry = (inventory.entries().iter()).find(|stack| stack.is(with));
    let entry = entry.ok_or(Refused::Gone)?;
    let item = (content.with_part(before.item, part, entry.item)).ok_or(Refused::DoesntFit)?;
    if !only_worn(content, entry) {
        return Err(Refused::HasData);
    }
    let off = part_on(content, &before, part).ok_or(Refused::DoesntFit)?;
    let wears = content.parts(before.item)[part].wears;
    if item == before.item && (!wears || entry.data == before.data) {
        return Err(Refused::Same);
    }
    let on = inventory.take(with, 1).ok_or(Refused::Gone)?;
    let after = inventory.copy_mut(copy).ok_or(Refused::Gone)?;
    after.item = item;
    if wears {
        if crate::portable::Cell::read(content, &before).is_some() {
            if !only_worn(content, &before) {
                return Err(Refused::HasData);
            }
            after.data.table = on.data.table;
        }
        after.data.wear = on.data.wear;
    }
    inventory.add(content, off);
    Ok(())
}

/// Part `index` of `tool`, as it is off it: as worn, and with its charge, if
/// those are that part's.
pub fn part_on(content: &Content, tool: &ItemStack, index: usize) -> Option<ItemStack> {
    let mut part = ItemStack::one(content.part(tool.item, index)?);
    if content.parts(tool.item)[index].wears {
        part.data.wear = tool.data.wear;
        // Anything else the tool has is its own.
        if crate::portable::Cell::read(content, tool).is_some() {
            part.data.table = tool.data.table.clone();
        }
    }
    Some(part)
}

fn take_apart(
    content: &Content,
    inventory: &mut Inventory,
    heats: Option<&ToolHeats>,
    copy: u64,
) -> Result<(), Refused> {
    let tool = tool(content, inventory, heats, copy)?;
    if !only_worn(content, &tool) {
        return Err(Refused::HasData);
    }
    let mut off = Vec::new();
    for index in 0..content.parts(tool.item).len() {
        off.push(part_on(content, &tool, index).ok_or(Refused::DoesntFit)?);
    }
    inventory.remove_copy(copy);
    for stack in off {
        inventory.add(content, stack);
    }
    Ok(())
}

fn assemble(
    content: &Content,
    inventory: &mut Inventory,
    item: ItemState,
    parts: &[ItemStack],
) -> Result<(), Refused> {
    // Checked before any is taken: more than a tool has can't fit.
    let count = content.parts(item).len();
    if count == 0 || parts.len() != count {
        return Err(Refused::DoesntFit);
    }
    let mut on = Vec::with_capacity(count);
    for part in parts {
        on.push(inventory.take(part, 1).ok_or(Refused::Gone)?);
    }
    let items: Vec<ItemState> = on.iter().map(|part| part.item).collect();
    let mut tool = ItemStack::one(content.assembled(item, &items).ok_or(Refused::DoesntFit)?);
    if !on.iter().all(|part| only_worn(content, part)) {
        return Err(Refused::HasData);
    }
    if let Some(wearing) = content.wearing_part(tool.item) {
        tool.data.table = on[wearing].data.table.take();
        tool.data.wear = on[wearing].data.wear;
    }
    inventory.add(content, tool);
    Ok(())
}

#[cfg(test)]
mod tests;
