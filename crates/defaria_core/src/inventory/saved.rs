//! An [`ItemStack`] as a block entity part keeps it (a plain [`Value`]):
//! what machines' slots and gravestones save their items as.
//!
//! A stack is `{ item, count }`, the item by its saved name
//! (`Content::saved_item_name`), with `fluid` and `amount` for a fluid
//! container holding some, `data` for a unique item whose data a script
//! changed, `wear` for a worn tool, and `packed` for one with what its
//! block held in it ([`Packed::save`]).
//!
//! An item no loaded mod defines isn't lost: it's read as
//! [`ItemState::MISSING`], with everything saved of it in its data, saved
//! again as it was, and itself once a mod defines it again ([`restore`],
//! which players' files are read with too).

use std::collections::BTreeMap;

use bevy::prelude::*;

use crate::{
    block_entity::Value,
    content::{Content, ItemState},
    fluid::FluidAmount,
    fluid_container::saved_data,
    inventory::{
        ItemStack,
        model::{ItemData, is_unique},
        packed::Packed,
    },
};

/// The item saved as `name`, and its data, with what was saved of each:
/// the fluid it held, its table, its wear and what's packed in it. One no loaded mod defines
/// (or whose material or fluid none does) is [`ItemState::MISSING`], with
/// all of it kept. `what` says where it was, in the log.
pub fn restore(
    content: &Content,
    name: &str,
    fluid: Option<FluidAmount>,
    table: Option<BTreeMap<String, Value>>,
    wear: u32,
    packed: Option<&Value>,
    what: &str,
) -> (ItemState, ItemData) {
    // A container's fluid is part of what it is.
    let gone_fluid = (fluid.as_ref())
        .map(|held| held.fluid.as_str())
        .filter(|fluid| content.default_state(fluid).is_none());
    let known = content.saved_item(name).ok_or(name);
    let item = match (known, gone_fluid) {
        (Ok(item), None) => Ok(item),
        (Ok(_), Some(gone)) | (Err(gone), _) => Err(gone),
    };
    let item = item.inspect_err(|gone| {
        warn!(
            "{what} has `{name}`, but no mod that loaded defines `{gone}`; it's kept until one does"
        );
    });
    let packed = |item| {
        let packed = Packed::load(content, item, packed?);
        if packed.is_none() {
            warn!("{what} has `{name}` with something in it that can't be read; it's lost");
        }
        packed.map(std::sync::Arc::new)
    };
    let Ok(item) = item else {
        let data = ItemData {
            fluid,
            wear,
            table,
            packed: packed(ItemState::MISSING),
            missing: Some(name.to_owned()),
            copy: None,
        };
        return (ItemState::MISSING, data);
    };
    let mut data = fluid.map_or_else(ItemData::default, |held| {
        saved_data(content, item, &held.fluid, held.amount).unwrap_or_else(|error| {
            warn!("{what} has `{name}` with fluid, but {error}; it's lost");
            ItemData::default()
        })
    });
    if is_unique(content, item) {
        data.table = table;
    }
    data.wear = crate::durability::loaded_wear(content, item, wear);
    data.packed = packed(item);
    (item, data)
}

/// The name `stack`'s item is saved under: the one it had, if no loaded mod
/// defines it. `None` for a state that doesn't exist.
pub fn saved_name(content: &Content, stack: &ItemStack) -> Option<String> {
    (stack.data.missing.clone()).or_else(|| content.saved_item_name(stack.item))
}

/// `stack`'s saved form, or `None` if its item has no saved name.
pub fn save_stack(content: &Content, stack: &ItemStack) -> Option<Value> {
    let name = saved_name(content, stack)?;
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
    if stack.data.wear > 0 {
        table.insert("wear".to_string(), Value::Int(stack.data.wear.into()));
    }
    if let Some(packed) = &stack.data.packed {
        table.insert("packed".to_string(), packed.save());
    }
    Some(Value::Table(table))
}

/// Reads back what [`save_stack`] saved ([`restore`]): `None` if it isn't a
/// saved stack's form, `Some(None)` for an empty one (`{}`, or a count of
/// 0). `what` says where it was, in the log.
pub fn load_stack(content: &Content, value: &Value, what: &str) -> Option<Option<ItemStack>> {
    let saved = value.as_table()?;
    let Some(Value::Text(name)) = saved.get("item") else {
        return Some(None);
    };
    let count = u32::try_from(saved.get("count")?.as_int()?).ok()?;
    let fluid = match saved.get("fluid") {
        None => None,
        Some(Value::Text(fluid)) => Some(FluidAmount {
            fluid: fluid.clone(),
            amount: u64::try_from(saved.get("amount")?.as_int()?).ok()?,
        }),
        Some(_) => return None,
    };
    let table = saved.get("data").and_then(Value::as_table).cloned();
    let wear = match saved.get("wear") {
        None => 0,
        Some(wear) => u32::try_from(wear.as_int()?).ok()?,
    };
    if count == 0 {
        return Some(None);
    }
    let (item, data) = restore(content, name, fluid, table, wear, saved.get("packed"), what);
    // What's in one is in no other.
    let count = if data.packed.is_some() { 1 } else { count };
    Some(Some(ItemStack { item, data, count }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::fixture;

    /// A worn tool keeps its wear through its saved form, up to all of it: a
    /// broken one is still broken.
    #[test]
    fn wear_round_trips() {
        let content = fixture();
        let pickaxe = content.default_item("fixture:pickaxe").unwrap();
        let most = crate::durability::most(content, pickaxe).unwrap();
        let mut stack = ItemStack::one(pickaxe);
        stack.data.wear = 17;
        let saved = save_stack(content, &stack).unwrap();
        assert_eq!(
            load_stack(content, &saved, "here"),
            Some(Some(stack.clone()))
        );
        for wear in [most, most + 5] {
            stack.data.wear = wear;
            let saved = save_stack(content, &stack).unwrap();
            let back = load_stack(content, &saved, "here").unwrap().unwrap();
            assert_eq!(back.data.wear, most);
            assert!(crate::durability::is_broken(content, &back));
        }
        // New: no `wear` at all.
        let saved = save_stack(content, &ItemStack::one(pickaxe)).unwrap();
        assert!(!saved.as_table().unwrap().contains_key("wear"));
    }

    /// Items whose mod is gone keep what they were, how many and their
    /// data, through any number of loads and saves, and are themselves
    /// again once the mod is back.
    #[test]
    fn items_no_mod_defines_are_kept_until_one_does() {
        let with = crate::testing::test_content(&[
            (
                "items/plain.json5",
                r#"{ name: "Plain", texture: "fixture:moss", weight: 1 }"#,
            ),
            (
                "items/unique.json5",
                r#"{ name: "Unique", texture: "fixture:moss", weight: 1, unique: true,
                    data: { songs: 0 } }"#,
            ),
        ]);
        let without = fixture();
        let table = BTreeMap::from([("songs".to_string(), Value::Int(3))]);
        let plain = ItemStack::new(with.default_item("test:plain").unwrap(), 40);
        let mut unique = ItemStack::one(with.default_item("test:unique").unwrap());
        unique.data.table = Some(table);
        for stack in [plain, unique] {
            let saved = save_stack(&with, &stack).unwrap();
            let kept = load_stack(without, &saved, "here").unwrap().unwrap();
            assert_eq!((kept.item, kept.count), (ItemState::MISSING, stack.count));
            assert_eq!(save_stack(without, &kept).unwrap(), saved);
            assert_eq!(load_stack(&with, &saved, "here"), Some(Some(stack)));
        }
    }

    /// An item of a material that's gone, a worn tool and a container of a
    /// fluid that's gone are kept as they were too, not turned into the
    /// default or emptied.
    #[test]
    fn items_of_what_is_gone_are_kept() {
        let content = fixture();
        let stack = |fields: &[(&str, Value)]| {
            Value::Table(
                (fields.iter())
                    .map(|(name, value)| (name.to_string(), value.clone()))
                    .collect(),
            )
        };
        let text = |text: &str| Value::Text(text.into());
        for saved in [
            stack(&[
                ("item", text("fixture:log[wood=gone:wood]")),
                ("count", Value::Int(3)),
            ]),
            stack(&[
                ("item", text("gone:drill")),
                ("count", Value::Int(1)),
                ("wear", Value::Int(1_234)),
            ]),
            stack(&[
                ("item", text("fixture:bucket")),
                ("count", Value::Int(1)),
                ("fluid", text("gone:slime")),
                ("amount", Value::Int(500)),
            ]),
        ] {
            let kept = load_stack(content, &saved, "here").unwrap().unwrap();
            assert_eq!(kept.item, ItemState::MISSING, "{saved:?}");
            assert_eq!(save_stack(content, &kept).unwrap(), saved);
            let name = kept.data.missing_name().unwrap();
            assert!(name.contains("gone:"), "says what's missing: {name}");
        }
        // A plain value that changed is only the default.
        let changed = stack(&[
            ("item", text("fixture:lamp[size=huge]")),
            ("count", Value::Int(1)),
        ]);
        let lamp = load_stack(content, &changed, "here").unwrap().unwrap();
        assert_eq!(
            lamp,
            ItemStack::one(content.default_item("fixture:lamp").unwrap())
        );
    }

    /// Missing items count together only with what they were, and weigh
    /// nothing.
    #[test]
    fn missing_items_merge_only_with_their_own_kind() {
        let content = fixture();
        let missing = |name: &str, count| {
            let (item, data) = restore(content, name, None, None, 0, None, "here");
            ItemStack { item, data, count }
        };
        let mut inventory = crate::inventory::Inventory::new().with_max_weight(1.0);
        for (name, count) in [("gone:a", 2), ("gone:b", 5), ("gone:a", 3)] {
            assert_eq!(inventory.add(content, missing(name, count)), None);
        }
        let counts: Vec<u32> = inventory
            .entries()
            .iter()
            .map(|entry| entry.count)
            .collect();
        assert_eq!(counts, [5, 5]);
        // Nor does the fluid in one weigh anything.
        let water = FluidAmount {
            fluid: "fixture:water".into(),
            amount: 1000,
        };
        let (item, data) = restore(content, "gone:flask", Some(water), None, 0, None, "here");
        inventory.add(
            content,
            ItemStack {
                item,
                data,
                count: 1,
            },
        );
        assert_eq!(inventory.weight(content), 0.0);
    }
}
