//! Hazards as content: what a block or fluid does to a survival player in
//! it or touching it (a block's `contact`: lava burns), and how a
//! planet's `atmosphere` changes their stats by where they are. The
//! server applies them (`defaria_server::hazard`); see "Hazards" in
//! `docs/modding.md`.

use super::{
    Content, qualify,
    schema::{AtmosphereDef, AtmosphereWhenDef, ContactDef},
};
use crate::{light::MAX_LIGHT, stats::HEALTH};

/// What a block or fluid does each second to a survival player in it or
/// touching it, baked.
#[derive(Debug, Clone, PartialEq)]
pub struct Contact {
    /// Stat held at zero on contact.
    pub empties: Option<String>,
    /// Health it takes each second.
    pub damage: f32,
    /// What everyone is told if it kills the player: `{player}` is their
    /// name.
    pub death: String,
    /// How much each stat changes each second, by its id.
    pub stats: Vec<(String, f32)>,
}

/// One of a planet's `atmosphere`, baked: a stat that changes while a
/// survival player is where [`Atmosphere::when`] says.
#[derive(Debug, Clone, PartialEq)]
pub struct Atmosphere {
    /// The stat's id.
    pub stat: String,
    /// How much it changes each second.
    pub rate: f32,
    pub when: AtmosphereWhen,
}

/// Where and when an [`Atmosphere`] effect holds.
pub type AtmosphereWhen = AtmosphereWhenDef;

/// What's around a player, for a `when` to go by.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Surroundings {
    /// The height of their feet.
    pub feet: f64,
    /// The sky light where their eyes are: `None` if that isn't loaded,
    /// which no `sky_light` range takes.
    pub sky_light: Option<u8>,
    /// The time of day, 0 to 1.
    pub time: f64,
    /// How hard it's raining, 0 to 1.
    pub rain: f32,
    /// Whether their eyes are in a fluid.
    pub submerged: bool,
}

impl AtmosphereWhen {
    /// Whether it holds for a player with this around them.
    pub fn holds(&self, around: &Surroundings) -> bool {
        let &Surroundings {
            feet,
            sky_light,
            time,
            rain,
            submerged,
        } = around;
        self.above.is_none_or(|above| feet >= above)
            && self.below.is_none_or(|below| feet < below)
            && self.sky_light.is_none_or(|[min, max]| {
                sky_light.is_some_and(|level| (min..=max).contains(&level))
            })
            && self.time.is_none_or(|[from, to]| {
                if from <= to {
                    (from..to).contains(&time)
                } else {
                    time >= from || time < to
                }
            })
            && self
                .rain
                .is_none_or(|[min, max]| (min..=max).contains(&rain))
            && self.submerged.is_none_or(|wanted| wanted == submerged)
    }
}

/// A stat a hazard names, as an id: one of `content`'s stats, not health.
fn stat_id(stat: &str, namespace: &str, content: &Content) -> Result<String, String> {
    if stat == HEALTH {
        return Err("health isn't a stat to change here".into());
    }
    let id = qualify(stat, namespace)?;
    if content.stat(&id).is_none() {
        return Err(format!("no stat `{id}`"));
    }
    Ok(id)
}

/// A finite number, or the error naming `field`.
fn number(field: &str, value: f32) -> Result<f32, String> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(format!("`{field}` must be a number, not {value}"))
    }
}

/// Bakes a block's `contact`, from mod `namespace`; the stats must be
/// loaded.
pub fn bake_contact(
    def: &ContactDef,
    namespace: &str,
    content: &Content,
) -> Result<Contact, String> {
    let damage = number("contact.damage", def.damage)?;
    if damage < 0.0 {
        return Err(format!("`contact.damage` must be 0 or more, not {damage}"));
    }
    let stats = (def.stats.iter())
        .map(|(stat, &rate)| {
            let id = stat_id(stat, namespace, content)
                .map_err(|error| format!("`contact.stats.{stat}`: {error}"))?;
            Ok((id, number(&format!("contact.stats.{stat}"), rate)?))
        })
        .collect::<Result<_, String>>()?;
    Ok(Contact {
        empties: def
            .empties
            .as_deref()
            .map(|id| stat_id(id, namespace, content))
            .transpose()?,
        damage,
        death: def.death.clone().unwrap_or_else(|| "{player} died".into()),
        stats,
    })
}

/// Checks a `when` (an atmosphere's, a music track's or an ambience's) at
/// `field`: its sky light a range of levels, its times of day, its rain a
/// range of how hard, its heights numbers.
pub fn check_when(field: &str, when: &AtmosphereWhen) -> Result<(), String> {
    if let Some([min, max]) = when.sky_light
        && (min > max || max > MAX_LIGHT)
    {
        return Err(format!(
            "`{field}.sky_light` must be from 0 to {MAX_LIGHT}, the first no more than the second, not [{min}, {max}]"
        ));
    }
    if let Some(time) = when.time
        && time.iter().any(|t| !(0.0..=1.0).contains(t))
    {
        return Err(format!(
            "`{field}.time` must be times of day from 0 to 1, not {time:?}"
        ));
    }
    if let Some([min, max]) = when.rain
        && !(0.0 <= min && min <= max && max <= 1.0)
    {
        return Err(format!(
            "`{field}.rain` must be from 0 to 1, the first no more than the second, not [{min}, {max}]"
        ));
    }
    if [when.above, when.below]
        .iter()
        .flatten()
        .any(|y| !y.is_finite())
    {
        return Err(format!("`{field}`'s heights must be numbers"));
    }
    Ok(())
}

/// Bakes a planet's `atmosphere`, from mod `namespace`; the stats must
/// be loaded.
pub fn bake_atmosphere(
    defs: &[AtmosphereDef],
    namespace: &str,
    content: &Content,
) -> Result<Vec<Atmosphere>, String> {
    (defs.iter().enumerate())
        .map(|(i, def)| {
            let field = format!("atmosphere[{i}]");
            let stat = stat_id(&def.stat, namespace, content)
                .map_err(|error| format!("`{field}.stat`: {error}"))?;
            let rate = number(&format!("{field}.rate"), def.rate)?;
            let when = def.when;
            check_when(&format!("{field}.when"), &when)?;
            Ok(Atmosphere { stat, rate, when })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::test_content;

    #[test]
    fn a_contact_names_stats_and_says_how_it_kills() {
        let content = test_content(&[]);
        let def: ContactDef = json5::from_str(r#"{ damage: 4, stats: { hunger: -1 } }"#).unwrap();
        let contact = bake_contact(&def, "fixture", &content).unwrap();
        assert_eq!(contact.damage, 4.0);
        assert_eq!(contact.death, "{player} died");
        assert_eq!(contact.stats, vec![("fixture:hunger".to_string(), -1.0)]);
        for bad in [
            r#"{ empties: "health" }"#,
            r#"{ empties: "missing" }"#,
            r#"{ damage: -1 }"#,
            r#"{ stats: { thirst: -1 } }"#,
            r#"{ stats: { health: -1 } }"#,
        ] {
            let def: ContactDef = json5::from_str(bad).unwrap();
            assert!(bake_contact(&def, "fixture", &content).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_atmosphere_holds_where_and_when_it_says() {
        let content = test_content(&[]);
        let defs: Vec<AtmosphereDef> = json5::from_str(
            r#"[
                { stat: "hunger", rate: -1, when: { below: 0, sky_light: [0, 3] } },
                { stat: "hunger", rate: 2, when: { time: [0.75, 0.25], above: 100 } },
            ]"#,
        )
        .unwrap();
        let [deep, night] = &bake_atmosphere(&defs, "fixture", &content).unwrap()[..] else {
            panic!()
        };
        assert_eq!(deep.stat, "fixture:hunger");
        let holds = |effect: &Atmosphere, feet, sky_light, time| {
            effect.when.holds(&Surroundings {
                feet,
                sky_light,
                time,
                ..Default::default()
            })
        };
        assert!(holds(deep, -5.0, Some(2), 0.5));
        assert!(!holds(deep, 0.0, Some(2), 0.5), "not below");
        assert!(!holds(deep, -5.0, Some(4), 0.5), "too much sky");
        assert!(!holds(deep, -5.0, None, 0.5), "unloaded");
        // The night runs through midnight.
        assert!(holds(night, 100.0, None, 0.9));
        assert!(holds(night, 100.0, None, 0.1));
        assert!(!holds(night, 100.0, None, 0.5));
        assert!(!holds(night, 99.0, None, 0.9));
        assert!(AtmosphereWhen::default().holds(&Surroundings::default()));
        for bad in [
            r#"[{ stat: "health", rate: -1 }]"#,
            r#"[{ stat: "hunger", rate: -1, when: { sky_light: [3, 16] } }]"#,
            r#"[{ stat: "hunger", rate: -1, when: { time: [0, 2] } }]"#,
            r#"[{ stat: "hunger", rate: -1, when: { rain: [0, 2] } }]"#,
            r#"[{ stat: "hunger", rate: -1, when: { rain: [0.5, 0.1] } }]"#,
        ] {
            let defs: Vec<AtmosphereDef> = json5::from_str(bad).unwrap();
            assert!(
                bake_atmosphere(&defs, "fixture", &content).is_err(),
                "{bad}"
            );
        }
    }

    /// By how hard it rains, both ends included, and by whether the eyes
    /// are in a fluid.
    #[test]
    fn a_when_goes_by_rain_and_being_under() {
        let when = |text| json5::from_str::<AtmosphereWhen>(text).unwrap();
        let at = |rain, submerged| Surroundings {
            rain,
            submerged,
            ..Default::default()
        };
        let (dry, wet) = (when("{ rain: [0, 0] }"), when("{ rain: [0.5, 1] }"));
        assert!(dry.holds(&at(0.0, true)) && !dry.holds(&at(0.01, true)));
        assert!(!wet.holds(&at(0.49, false)));
        assert!(wet.holds(&at(0.5, false)) && wet.holds(&at(1.0, false)));
        let (under, out) = (when("{ submerged: true }"), when("{ submerged: false }"));
        assert!(under.holds(&at(0.0, true)) && !under.holds(&at(0.0, false)));
        assert!(out.holds(&at(0.0, false)) && !out.holds(&at(0.0, true)));
    }
}
