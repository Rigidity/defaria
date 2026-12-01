//! An [`ItemStack`] as a block entity part keeps it (a plain [`Value`]):
//! what machines' slots and gravestones save their items as.
//!
//! A stack is `{ item, count }`, the item by its saved name
//! (`Content::saved_item_name`), with `fluid` and `amount` for a fluid
//! container holding some, and `data` for a unique item whose data a
//! script changed.

use std::collections::BTreeMap;

use bevy::prelude::*;

use crate::{
    block_entity::Value,
    content::Content,
    fluid_container::saved_data,
    inventory::{
        ItemStack,
        model::{ItemData, is_unique},
    },
};

/// `stack`'s saved form, or `None` if its item has no saved name.
pub fn save_stack(content: &Content, stack: &ItemStack) -> Option<Value> {
    let name = content.saved_item_name(stack.item)?;
    let mut table = BTreeMap::new();
    table.insert("item".to_string(), Value::Text(name));
    table.insert("count".to_string(), Value::Int(stack.count as i64));
    if let Some(held) = &stack.data.fluid {
        table.insert("fluid".to_string(), Value::Text(held.fluid.clone()));
        table.insert("amount".to_string(), Value::Int(held.amount as i64));
    }
    if let Some(data) = &stack.data.table {
        table.insert("data".to_string(), Value::Table(data.clone()));
    }
    Some(Value::Table(table))
}

/// Reads back what [`save_stack`] saved: `None` if it isn't a saved
/// stack's form, `Some(None)` for an empty one (`{}`, or a count of 0) or
/// one whose item isn't there any more (`what` says where it was, in the
/// log). A container's fluid that doesn't fit any more is lost, saying
/// so.
pub fn load_stack(content: &Content, value: &Value, what: &str) -> Option<Option<ItemStack>> {
    let saved = value.as_table()?;
    let Some(Value::Text(item)) = saved.get("item") else {
        return Some(None);
    };
    let count = u32::try_from(saved.get("count")?.as_int()?).ok()?;
    let Some(state) = content.saved_item(item) else {
        warn!("{what} held `{item}`, which isn't there any more");
        return Some(None);
    };
    let mut data = match saved.get("fluid") {
        None => ItemData::default(),
        Some(Value::Text(fluid)) => {
            let amount = u64::try_from(saved.get("amount")?.as_int()?).ok()?;
            saved_data(content, state, fluid, amount).unwrap_or_else(|error| {
                warn!("{what} held `{item}` with fluid, but {error}; it's lost");
                ItemData::default()
            })
        }
        Some(_) => return None,
    };
    if let Some(Value::Table(table)) = saved.get("data")
        && is_unique(content, state)
    {
        data.table = Some(table.clone());
    }
    Some((count > 0).then_some(ItemStack {
        item: state,
        data,
        count,
    }))
}
