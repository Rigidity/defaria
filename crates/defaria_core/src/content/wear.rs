//! What players can wear, as content: an item's `wear` (see "Things to
//! wear" in `docs/modding.md`), for the slots of a player's `wears`
//! (`players/`). What someone has on, and changing it, is
//! [`crate::worn`].

use super::{
    Content, ItemState, PlayerRules, WearSlot,
    bake::{check_amount, check_light},
    schema::WearDef,
    title_case,
};

/// What wearing an item does.
#[derive(Debug, Clone, PartialEq)]
pub struct Wear {
    /// Enables flight in survival while worn.
    pub flight: bool,
    /// Fraction of direct contact damage prevented, from 0 to 1. Strongest wins.
    pub contact_protection: f32,
    /// Fraction of atmospheric breath loss prevented, from 0 to 1. Strongest wins.
    pub breath_protection: f32,
    /// The slots it goes in, any one of them.
    pub slots: Vec<String>,
    /// How much more its wearer carries.
    pub max_weight: f32,
    /// The light it gives off, worn: red, green and blue, 0 to 15 each.
    pub light: [u8; 3],
    pub extended_light: bool,
}

impl WearSlot {
    /// What players are shown of it, `slot` being what it's called.
    pub fn display_name(&self, slot: &str) -> String {
        self.name.clone().unwrap_or_else(|| title_case(slot))
    }
}

impl Content {
    /// What wearing `item` does, if it's worn.
    pub fn wear(&self, item: ItemState) -> Option<&Wear> {
        self.item_of(item)?.wear.as_ref()
    }

    /// What wearing `item` does, in words, and where it goes, if the player
    /// the planet plays by can: `Worn (Backpack): carry 150 more`.
    pub fn wear_text(&self, item: ItemState) -> Option<String> {
        let kind = self.item_of(item)?;
        let wear = kind.wear.as_ref()?;
        let slots: Vec<String> = (self.wear_slots().into_iter())
            .filter(|(slot, _)| kind.goes_in(slot))
            .map(|(slot, def)| def.display_name(slot))
            .collect();
        if slots.is_empty() {
            return None;
        }
        let mut does = Vec::new();
        if wear.flight {
            does.push("allows flight".to_owned());
        }
        if wear.max_weight > 0.0 {
            does.push(format!("carry {} more", wear.max_weight));
        }
        if wear.light != [0; 3] {
            does.push("lights your way".to_owned());
        }
        let colon = if does.is_empty() { "" } else { ": " };
        let (slots, does) = (slots.join(" or "), does.join(", "));
        Some(format!("Worn ({slots}){colon}{does}"))
    }

    /// The slots of the player the planet plays by, in the order they're
    /// shown, by what they're called.
    pub fn wear_slots(&self) -> Vec<(&str, &WearSlot)> {
        let slots = self.player_rules().wears.iter();
        let mut slots: Vec<_> = slots.map(|(slot, def)| (slot.as_str(), def)).collect();
        // (Stable, so those with the same keep the order of their names.)
        slots.sort_by_key(|(_, def)| def.order);
        slots
    }

    /// Whether some item is worn in `slot`.
    pub fn is_worn_in(&self, slot: &str) -> bool {
        self.items.iter().any(|item| item.goes_in(slot))
    }
}

impl super::Item {
    /// Whether it's worn in `slot`.
    pub fn goes_in(&self, slot: &str) -> bool {
        (self.wear.as_ref()).is_some_and(|wear| wear.slots.iter().any(|name| name == slot))
    }
}

/// Gives item `id` its `wear`, once players are in.
pub(super) fn bake_wear(id: &str, def: &WearDef, content: &mut Content) -> Result<(), String> {
    let Some(&index) = content.item_index.get(id) else {
        // It didn't load, which has been said.
        return Ok(());
    };
    if def.slots.is_empty() {
        return Err("`wear.slots` is empty: name where it goes".into());
    }
    let has = |player: &PlayerRules, slot: &str| player.wears.contains_key(slot);
    if let Some(slot) =
        (def.slots.iter()).find(|slot| !content.players.values().any(|player| has(player, slot)))
    {
        return Err(format!(
            "`wear.slots`: no player `wears` anything on `{slot}`"
        ));
    }
    check_amount("wear.adds.max_weight", def.adds.max_weight)?;
    for (key, value) in [
        ("contact_protection", def.adds.contact_protection),
        ("breath_protection", def.adds.breath_protection),
    ] {
        if !(0.0..=1.0).contains(&value) {
            return Err(format!("`wear.adds.{key}` must be between 0 and 1"));
        }
    }
    let light = check_light(def.light.unwrap_or_default())?;
    let item = &content.items[index];
    // A block can have things packed in it, which would weigh nothing, worn.
    if content.item_states[item.first_state as usize]
        .block
        .is_some()
    {
        return Err("`wear` isn't for an item that places a block".into());
    }
    if item.fluid_capacity.is_some() {
        return Err("`wear` isn't for a `fluid_container`".into());
    }
    content.items[index].wear = Some(Wear {
        slots: def.slots.clone(),
        flight: def.adds.flight,
        contact_protection: def.adds.contact_protection,
        breath_protection: def.adds.breath_protection,
        max_weight: def.adds.max_weight,
        light,
        extended_light: def.extended_light.unwrap_or_default(),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::{
        content::{Content, fixture},
        testing::test_mods,
    };

    /// The fixture's gear goes where it says, and says what it does; a
    /// player's slots are in their order, by which something goes in the
    /// first two.
    #[test]
    fn gear_says_where_its_worn_and_what_it_does() {
        let content = fixture();
        let slots = content.wear_slots();
        let shown: Vec<_> = (slots.iter())
            .map(|(slot, def)| (def.display_name(slot), content.is_worn_in(slot)))
            .collect();
        let named = |name: &str, used| (name.to_owned(), used);
        assert_eq!(
            shown,
            [
                named("Head", true),
                named("Back", true),
                named("Belt loop", false)
            ]
        );
        let text = |id: &str| content.wear_text(content.default_item(id).unwrap());
        for (id, says) in [
            ("fixture:pack", Some("Worn (Back): carry 100 more")),
            ("fixture:lamp_cap", Some("Worn (Head): lights your way")),
            (
                "fixture:satchel",
                Some("Worn (Back): carry 40 more, lights your way"),
            ),
            ("fixture:stone", None),
        ] {
            assert_eq!(text(id).as_deref(), says, "{id}");
        }
        let wear = |id: &str| content.wear(content.default_item(id).unwrap());
        let pack = wear("fixture:pack").unwrap();
        assert_eq!(
            (&pack.slots[..], pack.max_weight),
            (&["back".to_owned()][..], 100.0)
        );
        assert_eq!(pack.light, [0; 3]);
        assert_eq!(wear("fixture:lamp_cap").unwrap().light, [4, 9, 6]);
        assert!(wear("fixture:stone").is_none());
    }

    #[test]
    fn mistakes_in_gear_are_reported() {
        for (item, error) in [
            (r#"wear: { slots: [] }"#, "`wear.slots` is empty"),
            (
                r#"wear: { slots: ["tail"] }"#,
                "no player `wears` anything on `tail`",
            ),
            (
                r#"wear: { slots: ["back"], adds: { max_weight: -1 } }"#,
                "`wear.adds.max_weight`",
            ),
            (r#"wear: { slots: ["back"], light: [16, 0, 0] }"#, "16"),
            (
                r#"wear: { slots: ["back"] }, block: "fixture:stone""#,
                "places a block",
            ),
            (
                r#"wear: { slots: ["back"] }, fluid_container: { capacity: 1 }"#,
                "`fluid_container`",
            ),
        ] {
            let file = format!(r#"{{ texture: "fixture:glass", {item} }}"#);
            let content = Content::from_mods(test_mods(&[("items/thing.json5", &file)]));
            assert!(
                content.errors.iter().any(|e| e.contains(error)),
                "{item}: {:#?}",
                content.errors
            );
        }
        let patch = r#"{ wears: { "A b": {} } }"#;
        let mods = test_mods(&[("patches/fixture/players/human.json5", patch)]);
        let errors = Content::from_mods(mods).errors;
        assert!(
            errors.iter().any(|e| e.contains("`wears.A b`")),
            "{errors:#?}"
        );
    }

    /// Two mods can each give a player a slot, and their items go in it.
    #[test]
    fn a_mod_adds_a_slot_to_those_there() {
        let content = Content::from_mods(test_mods(&[
            (
                "patches/fixture/players/human.json5",
                r#"{ wears: { feet: { order: 9 } } }"#,
            ),
            (
                "items/boots.json5",
                r#"{ texture: "fixture:glass", wear: { slots: ["feet"] } }"#,
            ),
        ]));
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        let slots = content.wear_slots();
        let slots: Vec<_> = slots.iter().map(|(slot, _)| *slot).collect();
        assert_eq!(slots, ["head", "back", "belt", "feet"]);
        let boots = content.default_item("test:boots").unwrap();
        assert_eq!(content.wear_text(boots).as_deref(), Some("Worn (Feet)"));
    }
}
