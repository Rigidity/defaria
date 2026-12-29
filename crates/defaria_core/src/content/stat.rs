//! Survival stats as content: `stats/<name>.json5` (see "Stats" in
//! `docs/modding.md`). Every player has each beside health
//! (`crate::stats::Stats`); the server changes them
//! (`defaria_server::stats`) and the HUD shows a bar of each.

use bevy::color::Color;

pub use super::schema::{ActivityDef as Activity, HealsDef as Heals};
use super::{
    Content, ItemState,
    bake::hex_color,
    qualify,
    schema::{AtLimitDef, FoodDef, StatDef, StatWarnsDef},
};
use crate::stats::HEALTH;

/// A stat players have, baked.
#[derive(Debug, Clone, PartialEq)]
pub struct StatKind {
    pub walk_when_warned: Option<f32>,
    pub reset_on_travel: bool,
    pub breath: bool,
    pub hide_when_full: bool,
    /// `<mod>:<name>`: what players' [`Stats`](crate::stats::Stats) and
    /// saves know it by.
    pub id: String,
    pub name: String,
    pub max: f32,
    /// What a new or respawned player starts with.
    pub start: f32,
    /// Its bar's colour.
    pub color: Color,
    /// Where its bar goes on the HUD, after health.
    pub order: i32,
    /// How much it changes each second on its own, in survival.
    pub rate: f32,
    /// How much more it changes for what the player does.
    pub activity: Activity,
    /// What happens while it's at none.
    pub at_none: Option<AtLimit>,
    /// What happens while it's at its most.
    pub at_most: Option<AtLimit>,
    /// Health comes back only while it's above `above`, using `cost` of
    /// it for each health.
    pub heals: Option<Heals>,
    /// When its bar warns the player.
    pub warns: Option<StatWarns>,
}

/// When a stat's bar warns the player, and how.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StatWarns {
    pub below: Option<f32>,
    pub above: Option<f32>,
    /// What its bar pulses, and the screen flashes as it starts to.
    pub flash: Option<Color>,
}

impl StatWarns {
    /// Whether it warns at `value`.
    pub fn at(&self, value: f32) -> bool {
        self.below.is_some_and(|below| value < below)
            || self.above.is_some_and(|above| value > above)
    }
}

/// Bakes the `warns` of a stat, whose most is `max`, in the field `field`.
pub fn bake_warns(field: &str, def: &StatWarnsDef, max: f32) -> Result<StatWarns, String> {
    if def.below.is_none() && def.above.is_none() {
        return Err(format!("`{field}` needs a `below` or an `above`"));
    }
    if let Some(below) = def.below
        && !(below > 0.0 && below <= max)
    {
        return Err(format!(
            "`{field}.below` must be more than 0, to `max`, not {below}"
        ));
    }
    if let Some(above) = def.above
        && !(0.0..max).contains(&above)
    {
        return Err(format!(
            "`{field}.above` must be from 0 to below `max`, not {above}"
        ));
    }
    let flash = (def.flash.as_ref())
        .map(|flash| hex_color(&format!("{field}.flash"), flash))
        .transpose()?;
    Ok(StatWarns {
        below: def.below,
        above: def.above,
        flash,
    })
}

/// What a stat at none, or at its most, does to the player.
#[derive(Debug, Clone, PartialEq)]
pub struct AtLimit {
    /// Health it takes each second.
    pub damage: f32,
    /// What everyone is told if it kills the player: `{player}` is their
    /// name (`DamageCause::death_message` on the server).
    pub death: String,
}

/// What eating an item does, baked.
#[derive(Debug, Clone, PartialEq)]
pub struct Food {
    /// How much each stat comes back, by its id ([`HEALTH`] or a mod's).
    pub feeds: Vec<(String, f32)>,
    /// Seconds it takes to eat.
    pub time: f32,
    /// What eating one leaves the player with.
    pub leaves: Option<ItemState>,
}

/// Bakes an item's `food`, from mod `namespace`; its stats must be
/// loaded. What it leaves waits for every item to be.
pub fn bake_food(def: &FoodDef, namespace: &str, content: &Content) -> Result<Food, String> {
    if !(def.time.is_finite() && def.time >= 0.0) {
        return Err(format!("`food.time` must be 0 or more, not {}", def.time));
    }
    let feeds: Vec<(String, f32)> = (def.feeds.iter())
        .map(|(stat, &amount)| {
            let id = if stat == HEALTH {
                HEALTH.to_string()
            } else {
                let id =
                    qualify(stat, namespace).map_err(|error| format!("`food.feeds`: {error}"))?;
                if content.stat(&id).is_none() {
                    return Err(format!("`food.feeds`: no stat `{id}`"));
                }
                id
            };
            if !(amount.is_finite() && amount != 0.0) {
                return Err(format!(
                    "`food.feeds.{stat}` must be a number but 0, not {amount}"
                ));
            }
            // What hurts goes through damage (a stat's `at_none` or
            // `at_most`).
            if id == HEALTH && amount < 0.0 {
                return Err(format!(
                    "`food.feeds.health` can't take health, as {amount} would"
                ));
            }
            Ok((id, amount))
        })
        .collect::<Result<_, String>>()?;
    // It must feed something, or it could never be eaten.
    if !feeds.iter().any(|(_, amount)| *amount > 0.0) {
        return Err("`food.feeds` feeds nothing".into());
    }
    Ok(Food {
        feeds,
        time: def.time,
        leaves: None,
    })
}

/// Bakes a stat's `at_none` or `at_most`, whichever `field` is.
fn bake_at_limit(field: &str, def: &AtLimitDef) -> Result<AtLimit, String> {
    if !(def.damage.is_finite() && def.damage >= 0.0) {
        return Err(format!(
            "`{field}.damage` must be 0 or more, not {}",
            def.damage
        ));
    }
    Ok(AtLimit {
        damage: def.damage,
        death: def.death.clone(),
    })
}

/// Bakes stat `id`.
pub fn bake_stat(id: &str, def: &StatDef) -> Result<StatKind, String> {
    if !(def.max.is_finite() && def.max > 0.0) {
        return Err(format!("`max` must be more than 0, not {}", def.max));
    }
    let start = def.start.unwrap_or(def.max);
    if !(0.0..=def.max).contains(&start) {
        return Err(format!("`start` must be from 0 to `max`, not {start}"));
    }
    // Starting at none or at its most, it could hurt from the first.
    if def.at_none.is_some() && start <= 0.0 {
        return Err("`at_none` needs a `start` above 0".into());
    }
    if def.at_most.is_some() && start >= def.max {
        return Err(
            "`at_most` needs a `start` below `max`, where a stat starts without one".into(),
        );
    }
    if !def.rate.is_finite() {
        return Err(format!("`rate` must be a number, not {}", def.rate));
    }
    let activity = def.activity;
    for (name, value) in [
        ("sprinting", activity.sprinting),
        ("jumping", activity.jumping),
        ("mining", activity.mining),
    ] {
        if !value.is_finite() {
            return Err(format!("`activity.{name}` must be a number, not {value}"));
        }
    }
    if let Some(heals) = def.heals {
        if !(heals.above.is_finite() && (0.0..def.max).contains(&heals.above)) {
            return Err(format!(
                "`heals.above` must be from 0 to below `max`, not {}",
                heals.above
            ));
        }
        if !(heals.cost.is_finite() && heals.cost >= 0.0) {
            return Err(format!(
                "`heals.cost` must be 0 or more, not {}",
                heals.cost
            ));
        }
    }
    let color = hex_color("color", &def.color)?;
    let at_limit = |field: &str, def: &Option<AtLimitDef>| {
        (def.as_ref())
            .map(|def| bake_at_limit(field, def))
            .transpose()
    };
    let at_none = at_limit("at_none", &def.at_none)?;
    let at_most = at_limit("at_most", &def.at_most)?;
    let warns = (def.warns.as_ref())
        .map(|warns| bake_warns("warns", warns, def.max))
        .transpose()?;
    if let Some(speed) = def.walk_when_warned {
        if !(speed > 0. && speed <= 1.) {
            return Err("`walk_when_warned` must be above 0 through 1".into());
        }
        if warns.is_none() {
            return Err("`walk_when_warned` needs `warns`".into());
        }
    }
    Ok(StatKind {
        walk_when_warned: def.walk_when_warned,
        reset_on_travel: def.reset_on_travel,
        breath: def.breath,
        hide_when_full: def.hide_when_full,
        id: id.into(),
        name: def.name.clone(),
        max: def.max,
        start,
        color,
        order: def.order,
        rate: def.rate,
        activity,
        at_none,
        at_most,
        heals: def.heals,
        warns,
    })
}

#[cfg(test)]
mod tests {
    use crate::{content::Content, testing::test_mods};

    use super::*;

    fn content(files: &[(&str, &str)]) -> Content {
        Content::from_mods(test_mods(files))
    }

    /// Stats load with their defaults, sorted by `order` and then in load
    /// order.
    #[test]
    fn stats_load_in_order() {
        let content = content(&[
            (
                "stats/thirst.json5",
                r##"{ name: "Thirst", max: 50, color: "#2040ff", order: 2, rate: -0.5,
                      activity: { sprinting: -1, jumping: 0.5 },
                      heals: { above: 20, cost: 2 },
                      at_none: { damage: 2, death: "{player} dried up" } }"##,
            ),
            (
                "stats/warmth.json5",
                r##"{ name: "Warmth", max: 10, start: 4, color: "#ff8000",
                      at_most: { damage: 3 } }"##,
            ),
        ]);
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        let ids: Vec<&str> = content.stats.iter().map(|stat| stat.id.as_str()).collect();
        let fixture: Vec<&str> = (crate::content::fixture().stats.iter())
            .map(|stat| stat.id.as_str())
            .collect();
        // The fixture's are order 1.
        assert_eq!(
            ids,
            ["test:warmth"]
                .into_iter()
                .chain(fixture)
                .chain(["test:thirst"])
                .collect::<Vec<_>>()
        );
        let thirst = content.stat("test:thirst").unwrap();
        assert_eq!((thirst.max, thirst.rate, thirst.order), (50.0, -0.5, 2));
        assert_eq!(
            thirst.activity,
            Activity {
                sprinting: -1.0,
                jumping: 0.5,
                mining: 0.0
            }
        );
        let at_none = thirst.at_none.as_ref().unwrap();
        assert_eq!(at_none.damage, 2.0);
        assert_eq!(at_none.death, "{player} dried up");
        assert_eq!((thirst.start, &thirst.at_most), (50.0, &None));
        let warmth = content.stat("test:warmth").unwrap();
        assert_eq!(warmth.start, 4.0);
        let at_most = warmth.at_most.as_ref().unwrap();
        assert_eq!(at_most.damage, 3.0);
        assert_eq!(at_most.death, "{player} died", "the default");
        assert_eq!(
            (warmth.rate, warmth.order, &warmth.at_none),
            (0.0, 0, &None)
        );
        assert_eq!(warmth.activity, Activity::default());
        assert_eq!(warmth.heals, None);
        assert_eq!(
            thirst.heals,
            Some(Heals {
                above: 20.0,
                cost: 2.0
            })
        );
        assert_eq!(warmth.color, hex_color("color", "#ff8000").unwrap());
    }

    /// What a food leaves is an item, of any file, in its default state.
    #[test]
    fn food_leaves_an_item() {
        let feeds = r#"feeds: { health: 5 }"#;
        let soup = format!("{{ food: {{ {feeds}, leaves: \"zz_bowl\" }} }}");
        let content = content(&[("items/soup.json5", &soup), ("items/zz_bowl.json5", "{}")]);
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        let leaves = |id: &str| content.item(id).unwrap().food.as_ref().unwrap().leaves;
        assert_eq!(leaves("test:soup"), content.default_item("test:zz_bowl"));
        assert_eq!(leaves("fixture:ration"), None);
        assert_eq!(
            leaves("fixture:skewer"),
            content.default_item("fixture:stick")
        );

        let content = self::content(&[("items/soup.json5", &soup)]);
        assert!(
            (content.errors.iter())
                .any(|e| e.ends_with("items/soup.json5: `food.leaves`: no item `test:zz_bowl`")),
            "{:#?}",
            content.errors
        );
    }

    /// Food feeds stats by reference: this mod's, another's, or health.
    #[test]
    fn food_names_the_stats_it_feeds() {
        let pie = content(&[(
            "items/pie.json5",
            r#"{ food: { feeds: { "fixture:hunger": 20, health: 5 } } }"#,
        )]);
        assert!(pie.errors.is_empty(), "{:#?}", pie.errors);
        let food = pie.item("test:pie").unwrap().food.clone().unwrap();
        assert_eq!(food.time, 1.5, "the default");
        assert_eq!(
            food.feeds,
            [
                ("fixture:hunger".to_string(), 20.0),
                (HEALTH.to_string(), 5.0)
            ]
        );
        let ration = crate::content::fixture().item("fixture:ration").unwrap();
        assert!(ration.food.is_some());
        assert!(
            crate::content::fixture()
                .item("fixture:stick")
                .unwrap()
                .food
                .is_none()
        );

        for (text, error) in [
            (
                r#"{ food: { feeds: { hunger: 1 } } }"#,
                "`food.feeds`: no stat `test:hunger`",
            ),
            (r#"{ food: { feeds: {} } }"#, "`food.feeds` feeds nothing"),
            (
                r#"{ food: { feeds: { "fixture:hunger": -5 } } }"#,
                "`food.feeds` feeds nothing",
            ),
            (
                r#"{ food: { feeds: { "fixture:hunger": 5, health: -1 } } }"#,
                "`food.feeds.health` can't take health, as -1 would",
            ),
            (
                r#"{ food: { feeds: { health: 0 } } }"#,
                "`food.feeds.health` must be a number but 0, not 0",
            ),
            (
                r#"{ food: { feeds: { health: 1 }, time: -1 } }"#,
                "`food.time` must be 0 or more, not -1",
            ),
        ] {
            let content = content(&[("items/pie.json5", text)]);
            assert!(
                content.errors.iter().any(|e| e.ends_with(error)),
                "{text}: {:#?}",
                content.errors
            );
            assert!(content.item("test:pie").is_none());
        }
    }

    /// A stat warns under one amount, over another, or either, and not at
    /// all unless it says.
    #[test]
    fn a_stat_warns_past_what_it_says() {
        let warns = |warns: &str| {
            let text = format!(r##"{{ name: "X", max: 10, color: "#000000"{warns} }}"##);
            let content = content(&[("stats/x.json5", &text)]);
            assert!(content.errors.is_empty(), "{:#?}", content.errors);
            let warns = content.stat("test:x").unwrap().warns;
            warns.map(|warns| [0.0, 2.0, 5.0, 8.0, 10.0].map(|value| warns.at(value)))
        };
        assert_eq!(warns(""), None);
        assert_eq!(
            warns(", warns: { below: 2 }"),
            Some([true, false, false, false, false])
        );
        assert_eq!(
            warns(", warns: { above: 8 }"),
            Some([false, false, false, false, true])
        );
        assert_eq!(
            warns(", warns: { below: 3, above: 5 }"),
            Some([true, true, false, true, true])
        );
    }

    #[test]
    fn a_bad_stat_is_reported_and_left_out() {
        for (text, error) in [
            (
                r##"{ name:"X", max:10, color:"#000000", walk_when_warned:0 }"##,
                "`walk_when_warned` must be above 0 through 1",
            ),
            (
                r##"{ name:"X", max:10, color:"#000000", walk_when_warned:0.9 }"##,
                "`walk_when_warned` needs `warns`",
            ),
            (
                r##"{ name: "X", max: 0, color: "#000000" }"##,
                "`max` must be more than 0, not 0",
            ),
            (
                r##"{ name: "X", max: 1, color: "red" }"##,
                "`color`: `red` isn't a hex color",
            ),
            (
                r##"{ name: "X", max: 10, color: "#000000", heals: { above: 10, cost: 1 } }"##,
                "`heals.above` must be from 0 to below `max`, not 10",
            ),
            (
                r##"{ name: "X", max: 10, color: "#000000", heals: { above: 1, cost: -1 } }"##,
                "`heals.cost` must be 0 or more, not -1",
            ),
            (
                r##"{ name: "X", max: 1, color: "#000000", at_none: { damage: -1 } }"##,
                "`at_none.damage` must be 0 or more, not -1",
            ),
            (
                r##"{ name: "X", max: 1, start: 0, color: "#000000", at_most: { damage: -1 } }"##,
                "`at_most.damage` must be 0 or more, not -1",
            ),
            (
                r##"{ name: "X", max: 1, color: "#000000", at_most: { damage: 1 } }"##,
                "`at_most` needs a `start` below `max`, where a stat starts without one",
            ),
            (
                r##"{ name: "X", max: 1, start: 1, color: "#000000", at_most: { damage: 1 } }"##,
                "`at_most` needs a `start` below `max`, where a stat starts without one",
            ),
            (
                r##"{ name: "X", max: 1, start: 0, color: "#000000", at_none: { damage: 1 } }"##,
                "`at_none` needs a `start` above 0",
            ),
            (
                r##"{ name: "X", max: 10, start: 11, color: "#000000" }"##,
                "`start` must be from 0 to `max`, not 11",
            ),
            (
                r##"{ name: "X", max: 10, start: -1, color: "#000000" }"##,
                "`start` must be from 0 to `max`, not -1",
            ),
            (
                r##"{ name: "X", max: 10, color: "#000000", warns: { flash: "#ffffff" } }"##,
                "`warns` needs a `below` or an `above`",
            ),
            (
                r##"{ name: "X", max: 10, color: "#000000", warns: { below: 11 } }"##,
                "`warns.below` must be more than 0, to `max`, not 11",
            ),
            (
                r##"{ name: "X", max: 10, color: "#000000", warns: { above: 10 } }"##,
                "`warns.above` must be from 0 to below `max`, not 10",
            ),
            (
                r##"{ name: "X", max: 10, color: "#000000", warns: { below: 1, flash: "red" } }"##,
                "`warns.flash`: `red` isn't a hex color",
            ),
        ] {
            let content = content(&[("stats/x.json5", text)]);
            assert!(
                content.errors.iter().any(|e| e.ends_with(error)),
                "{text}: {:#?}",
                content.errors
            );
            assert!(content.stat("test:x").is_none());
        }
    }
}
