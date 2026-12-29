//! Does what players ask of the parts of their tools
//! ([`ClientMessage::ChangeParts`]), on what they carry now, whatever their
//! client thought they did: all of a change or nothing (see
//! `defaria_core::tool_parts`).

use bevy::prelude::*;

use crate::{
    inventory::PreviouslyCarried,
    server::{Connection, ReceiveSystems},
    stats::Dead,
};
use defaria_core::{
    content::Content,
    inventory::Inventory,
    net::ClientMessage,
    tool_heat::ToolHeats,
    tool_parts::{self, PartsChange},
};

pub struct ToolPartsPlugin;

impl Plugin for ToolPartsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PreUpdate, change_parts.after(ReceiveSystems));
    }
}

fn change_parts(
    content: Res<Content>,
    mut players: Query<
        (
            &Connection,
            &mut Inventory,
            Option<&ToolHeats>,
            Option<&mut PreviouslyCarried>,
        ),
        Without<Dead>,
    >,
) {
    for (connection, mut inventory, heats, mut carried) in &mut players {
        for message in connection.inbox() {
            let ClientMessage::ChangeParts(change) = message else {
                continue;
            };
            // Refused, it's as if they hadn't asked: their client, told of
            // what they carry, shows why it can't be done.
            if let Ok(after) = tool_parts::change(&content, &inventory, heats, change) {
                *inventory = after;
                // What came off takes no hotbar slot, nor does a tool that
                // was off the bar; one put together does.
                let swapped = match change {
                    PartsChange::Swap { tool, .. } => Some(*tool),
                    _ => None,
                };
                for stack in inventory.entries() {
                    let part = content.part_of(stack.item).next().is_some();
                    let same = swapped.is_some() && stack.data.copy == swapped;
                    if let Some(carried) = carried.as_mut().filter(|_| part || same) {
                        carried.had(stack.item);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
