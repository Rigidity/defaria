//! What a new player starts with, as content: `kits/<name>.json5` (see
//! "Kits" in `docs/modding.md`). `inventory::player` gives it.

use super::{Content, ItemState, qualify, schema::KitDef, terrain::property_values};
use crate::hotbar::HOTBAR_SLOTS;

/// What a new player starts with, baked.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Kit {
    /// The hotbar's items, slot 1 first, and how many of each.
    pub hotbar: Vec<(ItemState, u32)>,
}

/// Bakes a kit from mod `namespace`.
pub fn bake_kit(def: &KitDef, namespace: &str, content: &Content) -> Result<Kit, String> {
    if def.hotbar.len() > HOTBAR_SLOTS {
        return Err(format!(
            "`hotbar` has {} items; it has room for {HOTBAR_SLOTS}",
            def.hotbar.len()
        ));
    }
    let hotbar = def
        .hotbar
        .iter()
        .enumerate()
        .map(|(slot, entry)| {
            let at = |error: String| format!("`hotbar` slot {}: {error}", slot + 1);
            let id = qualify(&entry.item, namespace).map_err(at)?;
            let item = content
                .item(&id)
                .ok_or_else(|| at(format!("no item `{id}`")))?;
            let pairs = property_values(&item.properties, &entry.properties, namespace)
                .map_err(|error| at(format!("item `{id}` {error}")))?;
            let pairs: Vec<(&str, &str)> = pairs
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            if entry.count == 0 {
                return Err(at("a `count` of 0".into()));
            }
            Ok((
                item.state(&pairs).expect("every value checked"),
                entry.count,
            ))
        })
        .collect::<Result<_, String>>()?;
    Ok(Kit { hotbar })
}

#[cfg(test)]
mod tests {
    use crate::{content::fixture, testing::test_mods};

    use super::*;

    fn kit(text: &str) -> Content {
        Content::from_mods(test_mods(&[("kits/mine.json5", text)]))
    }

    /// A kit loaded later replaces the earlier one; `count` is 1 unless
    /// given.
    #[test]
    fn the_last_kit_loaded_is_the_one() {
        let content =
            kit(r#"{ hotbar: [{ item: "fixture:lamp" }, { item: "fixture:glass", count: 5 }] }"#);
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        let lamp = content.default_item("fixture:lamp").unwrap();
        let glass = content.default_item("fixture:glass").unwrap();
        assert_eq!(content.kit.unwrap().hotbar, [(lamp, 1), (glass, 5)]);
        assert_eq!(fixture().kit.as_ref().unwrap().hotbar.len(), 9);
    }

    #[test]
    fn a_bad_kit_fails_and_leaves_the_last_one() {
        let ten = vec![r#"{ item: "fixture:lamp" }"#; 10].join(", ");
        for (text, error) in [
            (
                format!("{{ hotbar: [{ten}] }}"),
                "`hotbar` has 10 items; it has room for 9",
            ),
            (
                r#"{ hotbar: [{ item: "nothing" }] }"#.into(),
                "`hotbar` slot 1: no item `test:nothing`",
            ),
            (
                r#"{ hotbar: [{ item: "fixture:lamp", count: 0 }] }"#.into(),
                "`hotbar` slot 1: a `count` of 0",
            ),
            (
                r#"{ hotbar: [{ item: "fixture:soil", properties: { soil: "mud" } }] }"#.into(),
                "`hotbar` slot 1: item `fixture:soil` has no `soil` of `test:mud`",
            ),
        ] {
            let content = kit(&text);
            assert!(
                content.errors.iter().any(|e| e.ends_with(error)),
                "{text}: {:#?}",
                content.errors
            );
            assert_eq!(content.kit, fixture().kit);
        }
    }
}
