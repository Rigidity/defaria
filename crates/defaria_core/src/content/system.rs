//! Star systems as content: `systems/<name>.json5`, a star and which
//! planets go round it (see "Star systems" in `docs/modding.md`). The
//! client draws the one the player's in as a chart.

use bevy::prelude::*;

use super::{Content, bake::hex_color, qualify, schema::SystemDef};

/// The most orbits a system may have.
pub const MAX_ORBITS: usize = 12;

/// A star system, baked.
#[derive(Debug, Clone, PartialEq)]
pub struct StarSystem {
    pub id: String,
    /// The star's color.
    pub star: Color,
    /// The nearest the star first, 1 to [`MAX_ORBITS`].
    pub orbits: Vec<Orbit>,
}

/// An orbit round a system's star.
#[derive(Debug, Clone, PartialEq)]
pub struct Orbit {
    /// The planet on it, by id (in [`Content::planets`]); none if no mod
    /// has it yet.
    pub planet: Option<String>,
    /// How far round it's drawn, 0 to 1 clockwise from the right.
    pub at: f32,
    /// How big it's drawn, 1 as most are.
    pub size: f32,
}

impl Content {
    /// The star system the world's planet is in: the first with an orbit
    /// for it.
    pub fn star_system(&self) -> Option<&StarSystem> {
        let planet = &self.planet()?.id;
        (self.systems.iter()).find(|system| {
            (system.orbits.iter()).any(|orbit| orbit.planet.as_ref() == Some(planet))
        })
    }
}

/// Bakes a system from mod `namespace`, once every planet's loaded.
pub fn bake_system(
    id: &str,
    def: &SystemDef,
    namespace: &str,
    content: &Content,
) -> Result<StarSystem, String> {
    if !(1..=MAX_ORBITS).contains(&def.orbits.len()) {
        return Err(format!(
            "`orbits` has {}: a system has 1 to {MAX_ORBITS}",
            def.orbits.len()
        ));
    }
    let mut orbits: Vec<Orbit> = Vec::with_capacity(def.orbits.len());
    for (i, orbit) in def.orbits.iter().enumerate() {
        let wrong = |error: String| format!("`orbits` {}: {error}", i + 1);
        let planet = orbit
            .planet
            .as_ref()
            .map(|planet| qualify(planet, namespace))
            .transpose()
            .map_err(|error| wrong(format!("`planet`: {error}")))?;
        if let Some(planet) = &planet {
            if !content.planets.iter().any(|known| &known.id == planet) {
                return Err(wrong(format!("`planet`: no planet `{planet}`")));
            }
            if orbits
                .iter()
                .any(|other| other.planet.as_ref() == Some(planet))
            {
                return Err(wrong(format!("`planet`: `{planet}` has an orbit already")));
            }
        }
        if !(0.0..=1.0).contains(&orbit.at) {
            return Err(wrong(format!("`at` of {}: it's 0 to 1", orbit.at)));
        }
        if !(0.5..=2.0).contains(&orbit.size) {
            return Err(wrong(format!("`size` of {}: it's 0.5 to 2", orbit.size)));
        }
        orbits.push(Orbit {
            planet,
            at: orbit.at as f32,
            size: orbit.size as f32,
        });
    }
    Ok(StarSystem {
        id: id.into(),
        star: hex_color("star", &def.star)?,
        orbits,
    })
}

#[cfg(test)]
mod tests {
    use crate::{
        content::{Content, fixture},
        testing::test_mods,
    };

    /// The system's the one with the world's planet, whichever that is; a
    /// planet no system has is in none.
    #[test]
    fn a_world_is_in_the_system_with_its_planet() {
        let mut content = fixture().clone();
        let system = content.star_system().unwrap();
        assert_eq!(system.id, "fixture:system");
        let planets: Vec<_> = (system.orbits.iter())
            .map(|orbit| orbit.planet.as_deref())
            .collect();
        assert_eq!(
            planets,
            [None, Some("fixture:home"), Some("fixture:masses"), None]
        );
        content.set_planet("fixture:masses").unwrap();
        assert_eq!(content.star_system().unwrap().id, "fixture:system");
        content.set_planet("fixture:pools").unwrap();
        assert_eq!(content.star_system(), None);
    }

    #[test]
    fn mistakes_are_reported() {
        let too_many = format!(
            r##"{{ star: "#ffffff", orbits: [{}] }}"##,
            "{ at: 0 },".repeat(super::MAX_ORBITS + 1)
        );
        for (text, error) in [
            (r##"{ star: "#ffffff", orbits: [] }"##, "`orbits` has 0"),
            (too_many.as_str(), "`orbits` has 13"),
            (r##"{ star: "white", orbits: [{ at: 0 }] }"##, "`star`"),
            (
                r##"{ star: "#ffffff", orbits: [{ at: 0 }, { planet: "nope", at: 0 }] }"##,
                "`orbits` 2: `planet`: no planet `test:nope`",
            ),
            (
                r##"{ star: "#ffffff", orbits: [{ planet: "fixture:home", at: 0 }, { planet: "fixture:home", at: 0.5 }] }"##,
                "has an orbit already",
            ),
            (
                r##"{ star: "#ffffff", orbits: [{ at: 1.5 }] }"##,
                "`at` of 1.5",
            ),
            (
                r##"{ star: "#ffffff", orbits: [{ at: 0, size: 3 }] }"##,
                "`size` of 3",
            ),
        ] {
            let content = Content::from_mods(test_mods(&[("systems/other.json5", text)]));
            assert!(
                (content.errors.iter()).any(|found| found.contains(error)),
                "{text}: {:?}",
                content.errors
            );
            assert_eq!(content.systems.len(), 1, "{text}");
        }
    }
}
