//! A planet's sky and its days, baked (`sky` in `planets/`, see "Days and
//! the sky" in `docs/modding.md`): how long a day is, when a new world's
//! first starts, and the sky's colors through it. The world's time is
//! `day::WorldTime`, which the server keeps; the client draws the sky
//! from it with [`Sky::at`].

use bevy::prelude::*;

use super::schema::{MoonDef, SkyDef, SkyPlanetDef, StarsDef};
use crate::network::TICKS_PER_SECOND;

/// The longest a day may be, in seconds: about four months.
pub const MAX_DAY: f64 = 10_000_000.0;

/// The sky's luminance (linear) at and below which the stars show
/// fully: a night sky's.
pub const STARS_FULL: f32 = 0.01;
/// The sky's luminance at and above which no stars show: about a
/// sunset's deep blue, well short of the day's.
pub const STARS_GONE: f32 = 0.06;

/// The most moons a sky may have.
pub const MAX_MOONS: usize = 16;

/// The most other planets a sky may show.
pub const MAX_SKY_PLANETS: usize = 16;

/// The most stars a sky may have.
pub const MAX_STARS: u32 = 10_000;

/// A planet's sky, baked.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sky {
    /// Ticks ([`TICKS_PER_SECOND`] a second) from one midnight to the
    /// next; none if the time of day never changes.
    pub day: Option<u64>,
    /// The time of day a new world starts at, 0 to 1 (0 midnight, 0.5
    /// noon), and the one it stays at with no `day`.
    pub start: f64,
    /// The sky at times through the day, in order of time, at least one.
    pub colors: Vec<SkyColors>,
    /// What's drawn in it: the star, moons and stars.
    pub bodies: SkyBodies,
}

/// The star, moons and stars in a planet's sky.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SkyBodies {
    pub star: Option<SkyBody>,
    pub moons: Vec<Moon>,
    pub stars: Option<Stars>,
    /// How far south (+Z) of overhead their paths pass at their highest,
    /// in radians.
    pub tilt: f32,
    /// The world's other planets, as seen from this one.
    pub planets: Vec<SkyPlanet>,
}

/// Another planet in the sky: a disc going round as a moon does.
#[derive(Debug, Clone, PartialEq)]
pub struct SkyPlanet {
    /// Which planet, by id (in [`Content::planets`](super::Content)).
    pub planet: String,
    /// Its disc and its way round the sky.
    pub orbit: Moon,
    /// Whether the star lights it, so it shows a phase.
    pub lit: bool,
}

/// A disc in the sky.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyBody {
    pub color: Color,
    /// How wide it looks, in radians across.
    pub size: f32,
}

/// A moon: a disc going round the sky once every `period` days.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moon {
    pub body: SkyBody,
    /// Days a trip round the sky takes.
    pub period: f64,
    /// Where it is at the world's time 0, as a time of day.
    pub phase: f64,
}

/// The stars at night.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stars {
    pub count: u32,
    pub color: Color,
    /// How wide the biggest look, in radians across.
    pub size: f32,
}

/// The sky's colors at a time of day.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyColors {
    /// 0 to 1, as for [`Sky::start`].
    pub time: f64,
    /// The sky's color, and the fog's.
    pub color: Color,
    /// Sky light's color at full strength.
    pub light: Color,
}

impl Sky {
    /// The time of day (0 to 1) `ticks` of the world's time are: how far
    /// they are into their day.
    pub fn time_of_day(&self, ticks: f64) -> f64 {
        match self.day {
            Some(day) => (ticks.max(0.0) % day as f64) / day as f64,
            None => self.start,
        }
    }

    /// Which day `ticks` of the world's time are in, counted from 1.
    pub fn day_number(&self, ticks: u64) -> u64 {
        self.day.map_or(0, |day| ticks / day) + 1
    }

    /// The world's time a new world starts at: its first day's `start`.
    pub fn start_ticks(&self) -> u64 {
        self.day
            .map_or(0, |day| (self.start * day as f64).round() as u64 % day)
    }

    /// The first time from `ticks` on that's `time` of the way through
    /// its day (0 to 1), so setting the time never takes the world back.
    /// With no days it's `ticks`: the time of day can't change.
    pub fn next(&self, ticks: u64, time: f64) -> u64 {
        let Some(day) = self.day else {
            return ticks;
        };
        let into = (time.clamp(0.0, 1.0) * day as f64).round() as u64 % day;
        let midnight = ticks - ticks % day;
        let at = midnight + into;
        if at >= ticks { at } else { at + day }
    }

    /// How bright the day is at time of day `time` (0 to 1): sky light's
    /// color's luminance then, 1 for white, 0 for black. What gameplay
    /// goes by, as the eye goes by the color: a solar panel makes
    /// `daylight` of what full sky light gives it.
    pub fn daylight(&self, time: f64) -> f32 {
        let light = self.at(time).light.to_linear();
        (0.2126 * light.red + 0.7152 * light.green + 0.0722 * light.blue).clamp(0.0, 1.0)
    }

    /// How the sky has turned at `turn`, a time of day (0 to 1): the
    /// rotation taking +X (east, where the star rises at 0.25) to where
    /// something at that point of its way round the sky is. Its path
    /// runs east, up and over (leaning `tilt` south) and down in the
    /// west, then round under the ground. The stars turn by it too.
    pub fn turning(&self, turn: f64) -> Quat {
        let angle = std::f64::consts::TAU * (turn - 0.25).rem_euclid(1.0);
        Quat::from_rotation_x(self.bodies.tilt) * Quat::from_rotation_z(angle as f32)
    }

    /// Which way the star is at the world's time `ticks`, a unit vector.
    pub fn star_direction(&self, ticks: f64) -> Vec3 {
        self.turning(self.time_of_day(ticks)) * Vec3::X
    }

    /// How far round its way `moon` is at the world's time `ticks`, as a
    /// time of day: at its `phase` and `period` days a trip, or at its
    /// `phase` for good with no days.
    pub fn moon_turn(&self, moon: &Moon, ticks: f64) -> f64 {
        let trips = self
            .day
            .map_or(0.0, |day| ticks.max(0.0) / (moon.period * day as f64));
        (moon.phase + trips).rem_euclid(1.0)
    }

    /// How much of a lit planet in the sky at `planet` (a unit vector)
    /// the star at `star` lights where its surface faces `normal` (both
    /// unit vectors, `normal` in the sky's frame), 0 to 1: as the moon is
    /// lit, from the star's direction, so it's dark between us and the
    /// star and full opposite it, with a soft edge between.
    pub fn lit(star: Vec3, normal: Vec3) -> f32 {
        let light = normal.dot(star);
        // A soft edge a few degrees wide.
        ((light + 0.05) / 0.2).clamp(0.0, 1.0)
    }

    /// Which way `moon` is at the world's time `ticks`, a unit vector.
    pub fn moon_direction(&self, moon: &Moon, ticks: f64) -> Vec3 {
        self.turning(self.moon_turn(moon, ticks)) * Vec3::X
    }

    /// How brightly the stars show at time of day `time`, 0 to 1: fully
    /// while the sky's color is as dark as [`STARS_FULL`], fading out as
    /// it lightens to [`STARS_GONE`] (luminances).
    pub fn starlight(&self, time: f64) -> f32 {
        let sky = self.at(time).color.to_linear();
        let luminance = 0.2126 * sky.red + 0.7152 * sky.green + 0.0722 * sky.blue;
        ((STARS_GONE - luminance) / (STARS_GONE - STARS_FULL)).clamp(0.0, 1.0)
    }

    /// The sky's colors at time of day `time` (0 to 1): those at the
    /// nearest times either side blended, around midnight too.
    pub fn at(&self, time: f64) -> SkyColors {
        let time = time.rem_euclid(1.0);
        let after = self.colors.iter().position(|key| key.time > time);
        let (before, after) = match after {
            Some(0) | None => (*self.colors.last().unwrap(), self.colors[0]),
            Some(i) => (self.colors[i - 1], self.colors[i]),
        };
        // Times measured from `before`, so a pair across midnight spans
        // it the same way.
        let since = (time - before.time).rem_euclid(1.0);
        let span = (after.time - before.time).rem_euclid(1.0);
        let t = if span > 0.0 {
            (since / span) as f32
        } else {
            0.0
        };
        let mix = |a: Color, b: Color| Color::from(Oklaba::from(a).mix(&Oklaba::from(b), t));
        SkyColors {
            time,
            color: mix(before.color, after.color),
            light: mix(before.light, after.light),
        }
    }
}

/// Bakes a planet's `sky`.
pub fn bake_sky(def: &SkyDef) -> Result<Sky, String> {
    let day = def
        .day
        .map(|seconds| {
            if !(1.0..=MAX_DAY).contains(&seconds) {
                return Err(format!(
                    "`sky.day` of {seconds}: it's 1 to {MAX_DAY} seconds"
                ));
            }
            Ok((seconds * TICKS_PER_SECOND as f64).round() as u64)
        })
        .transpose()?;
    if !(0.0..1.0).contains(&def.start) {
        return Err(format!(
            "`sky.start` of {}: it's at least 0 and less than 1",
            def.start
        ));
    }
    if def.colors.is_empty() {
        return Err("`sky.colors` is empty: give the sky a color".into());
    }
    let mut colors: Vec<SkyColors> = Vec::with_capacity(def.colors.len());
    for (i, key) in def.colors.iter().enumerate() {
        let at = |error: String| format!("`sky.colors` {}: {error}", i + 1);
        if !(0.0..1.0).contains(&key.time) {
            return Err(at(format!(
                "`time` of {}: it's at least 0 and less than 1",
                key.time
            )));
        }
        if colors.last().is_some_and(|last| last.time >= key.time) {
            return Err(at("the times go in order, each once".into()));
        }
        let hex = |field: &str, text: &str| {
            Srgba::hex(text)
                .map(Color::from)
                .map_err(|_| at(format!("`{field}`: `{text}` isn't a hex color")))
        };
        colors.push(SkyColors {
            time: key.time,
            color: hex("color", &key.color)?,
            light: hex("light", &key.light)?,
        });
    }
    Ok(Sky {
        day,
        start: def.start,
        colors,
        bodies: bake_bodies(def)?,
    })
}

/// Bakes a sky's star, moons and stars.
fn bake_bodies(def: &SkyDef) -> Result<SkyBodies, String> {
    if !(0.0..=80.0).contains(&def.tilt) {
        return Err(format!("`sky.tilt` of {}: it's 0 to 80 degrees", def.tilt));
    }
    if def.planets.len() > MAX_SKY_PLANETS {
        return Err(format!(
            "`sky.planets` has {}: a sky shows at most {MAX_SKY_PLANETS}",
            def.planets.len()
        ));
    }
    let planets = def
        .planets
        .iter()
        .enumerate()
        .map(|(i, planet)| {
            bake_sky_planet(planet).map_err(|error| format!("`sky.planets` {}: {error}", i + 1))
        })
        .collect::<Result<_, _>>()?;
    if def.moons.len() > MAX_MOONS {
        return Err(format!(
            "`sky.moons` has {}: a sky has at most {MAX_MOONS}",
            def.moons.len()
        ));
    }
    let star = def
        .star
        .as_ref()
        .map(|star| body(&star.color, star.size).map_err(|error| format!("`sky.star`: {error}")))
        .transpose()?;
    let moons = def
        .moons
        .iter()
        .enumerate()
        .map(|(i, moon)| bake_moon(moon).map_err(|error| format!("`sky.moons` {}: {error}", i + 1)))
        .collect::<Result<_, _>>()?;
    let stars = def
        .stars
        .as_ref()
        .map(|stars| bake_stars(stars).map_err(|error| format!("`sky.stars`: {error}")))
        .transpose()?;
    Ok(SkyBodies {
        star,
        moons,
        stars,
        tilt: (def.tilt as f32).to_radians(),
        planets,
    })
}

/// Bakes another planet in a sky; its id is qualified by the planet
/// that has it (`planet::bake_planet`).
fn bake_sky_planet(def: &SkyPlanetDef) -> Result<SkyPlanet, String> {
    let orbit = bake_moon(&MoonDef {
        color: def.color.clone(),
        size: def.size,
        period: def.period,
        phase: def.phase,
    })?;
    Ok(SkyPlanet {
        planet: def.planet.clone(),
        orbit,
        lit: def.lit,
    })
}

fn hex_color(text: &str) -> Result<Color, String> {
    Srgba::hex(text)
        .map(Color::from)
        .map_err(|_| format!("`color`: `{text}` isn't a hex color"))
}

fn body(color: &str, size: f64) -> Result<SkyBody, String> {
    if !(size > 0.0 && size <= 60.0) {
        return Err(format!(
            "`size` of {size}: it's more than 0 and at most 60 degrees"
        ));
    }
    Ok(SkyBody {
        color: hex_color(color)?,
        size: (size as f32).to_radians(),
    })
}

fn bake_moon(def: &MoonDef) -> Result<Moon, String> {
    if !(def.period >= 0.1 && def.period.is_finite()) {
        return Err(format!(
            "`period` of {}: it's at least 0.1 days",
            def.period
        ));
    }
    if !(0.0..=1.0).contains(&def.phase) {
        return Err(format!("`phase` of {}: it's 0 to 1", def.phase));
    }
    Ok(Moon {
        body: body(&def.color, def.size)?,
        period: def.period,
        phase: def.phase,
    })
}

fn bake_stars(def: &StarsDef) -> Result<Stars, String> {
    if !(1..=MAX_STARS).contains(&def.count) {
        return Err(format!("`count` of {}: it's 1 to {MAX_STARS}", def.count));
    }
    if !(def.size > 0.0 && def.size <= 2.0) {
        return Err(format!(
            "`size` of {}: it's more than 0 and at most 2 degrees",
            def.size
        ));
    }
    Ok(Stars {
        count: def.count,
        color: hex_color(&def.color)?,
        size: (def.size as f32).to_radians(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::schema::{SkyBodyDef, SkyColorDef};

    fn key(time: f64, color: &str, light: &str) -> SkyColorDef {
        SkyColorDef {
            time,
            color: color.into(),
            light: light.into(),
        }
    }

    fn sky(day: Option<f64>, start: f64, colors: Vec<SkyColorDef>) -> Result<Sky, String> {
        bake_sky(&SkyDef {
            day,
            start,
            colors,
            star: None,
            moons: vec![],
            stars: None,
            tilt: 0.0,
            planets: vec![],
        })
    }

    fn srgb(color: Color) -> [u8; 3] {
        let [r, g, b, _] = color.to_srgba().to_u8_array();
        [r, g, b]
    }

    /// Between two times, the colors blend; at a time, they're its own;
    /// and past the last they blend back into the first, across midnight.
    #[test]
    fn the_sky_blends_between_its_times_around_the_day() {
        let sky = sky(
            Some(100.0),
            0.5,
            vec![
                key(0.25, "#000000", "#202020"),
                key(0.5, "#ffffff", "#ffffff"),
            ],
        )
        .unwrap();
        assert_eq!(srgb(sky.at(0.25).color), [0, 0, 0]);
        assert_eq!(srgb(sky.at(0.25).light), [0x20; 3]);
        assert_eq!(srgb(sky.at(0.5).color), [255; 3]);
        let halfway = srgb(sky.at(0.375).color)[0];
        assert!((60..200).contains(&halfway), "{halfway}");
        // From 0.5 back round to 0.25 is three quarters of a day:
        // midnight is two thirds of the way.
        let midnight = srgb(sky.at(0.0).color)[0];
        let late = srgb(sky.at(0.1).color)[0];
        assert!(midnight > late && late > 0, "{midnight} {late}");
        assert_eq!(sky.at(1.25), sky.at(0.25));
    }

    /// Daylight is the light's luminance: full in white, none in black,
    /// a little in a dim blue.
    #[test]
    fn daylight_is_how_bright_the_light_is() {
        let sky = sky(
            Some(100.0),
            0.5,
            vec![
                key(0.0, "#000000", "#5a6a94"),
                key(0.5, "#ffffff", "#ffffff"),
            ],
        )
        .unwrap();
        assert_eq!(sky.daylight(0.5), 1.0);
        let night = sky.daylight(0.0);
        assert!((0.1..0.2).contains(&night), "{night}");
        let morning = sky.daylight(0.25);
        assert!(night < morning && morning < 1.0, "{morning}");
    }

    #[test]
    fn one_color_is_the_sky_all_day() {
        let sky = sky(None, 0.3, vec![key(0.0, "#87bff2", "#ffffff")]).unwrap();
        for time in [0.0, 0.3, 0.99] {
            assert_eq!(srgb(sky.at(time).color), [0x87, 0xbf, 0xf2]);
        }
        // With no days, it's always `start`.
        assert_eq!(sky.time_of_day(123_456.0), 0.3);
        assert_eq!(sky.start_ticks(), 0);
        assert_eq!(sky.next(500, 0.9), 500);
    }

    /// A day of 60 seconds is 1200 ticks; the world starts `start` of the
    /// way into it, and setting a time goes forward to its next one.
    #[test]
    fn days_are_counted_in_ticks() {
        let sky = sky(Some(60.0), 0.25, vec![key(0.0, "#000000", "#000000")]).unwrap();
        assert_eq!(sky.day, Some(1200));
        assert_eq!(sky.start_ticks(), 300);
        assert_eq!(sky.time_of_day(300.0), 0.25);
        assert_eq!(sky.time_of_day(1200.0 + 600.0), 0.5);
        // Noon of day 0 is still ahead at tick 300; at 700 it's passed,
        // so it's the next day's.
        assert_eq!(sky.next(300, 0.5), 600);
        assert_eq!(sky.next(700, 0.5), 1800);
        assert_eq!(sky.next(600, 0.5), 600);
        assert_eq!(sky.next(700, 1.0), 1200, "1 is the next midnight");
    }

    #[test]
    fn a_sky_with_a_mistake_says_which() {
        let fine = || vec![key(0.0, "#000000", "#000000")];
        for (result, error) in [
            (
                sky(Some(0.0), 0.0, fine()),
                "`sky.day` of 0: it's 1 to 10000000 seconds",
            ),
            (
                sky(None, 1.0, fine()),
                "`sky.start` of 1: it's at least 0 and less than 1",
            ),
            (
                sky(None, 0.0, vec![]),
                "`sky.colors` is empty: give the sky a color",
            ),
            (
                sky(
                    None,
                    0.0,
                    vec![
                        key(0.5, "#000000", "#000000"),
                        key(0.5, "#000000", "#000000"),
                    ],
                ),
                "`sky.colors` 2: the times go in order, each once",
            ),
            (
                sky(None, 0.0, vec![key(1.5, "#000000", "#000000")]),
                "`sky.colors` 1: `time` of 1.5: it's at least 0 and less than 1",
            ),
            (
                sky(None, 0.0, vec![key(0.0, "#000000", "night")]),
                "`sky.colors` 1: `light`: `night` isn't a hex color",
            ),
        ] {
            assert_eq!(result.unwrap_err(), error);
        }
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < 1e-4
    }

    fn bodies(tilt: f64, moons: Vec<MoonDef>) -> Result<Sky, String> {
        bake_sky(&SkyDef {
            day: Some(100.0),
            start: 0.5,
            colors: vec![
                key(0.0, "#000000", "#000000"),
                key(0.5, "#87bff2", "#ffffff"),
            ],
            star: Some(SkyBodyDef {
                color: "#fff0c0".into(),
                size: 8.0,
            }),
            moons,
            stars: Some(StarsDef {
                count: 100,
                color: "#ffffff".into(),
                size: 0.3,
            }),
            tilt,
            planets: Vec::new(),
        })
    }

    fn moon(period: f64, phase: f64) -> MoonDef {
        MoonDef {
            color: "#c0c0d0".into(),
            size: 4.0,
            period,
            phase,
        }
    }

    /// Other planets in the sky go round as moons do, lit by default, and
    /// a mistake in one says which.
    #[test]
    fn other_planets_go_round_as_moons_do() {
        let planet = |planet: &str, size: f64, lit: bool| SkyPlanetDef {
            planet: planet.into(),
            color: "#a080e0".into(),
            size,
            period: 1.0,
            phase: 0.25,
            lit,
        };
        let with = |planets: Vec<SkyPlanetDef>| {
            let mut def = SkyDef {
                planets,
                ..json5::from_str::<SkyDef>(
                    r##"{ colors: [{ time: 0, color: "#000000", light: "#ffffff" }] }"##,
                )
                .unwrap()
            };
            def.day = Some(100.0);
            bake_sky(&def)
        };
        let sky = with(vec![
            planet("a:far", 5.0, true),
            planet("a:near", 2.0, false),
        ])
        .unwrap();
        let planets = &sky.bodies.planets;
        assert_eq!(planets.len(), 2);
        assert_eq!(planets[0].planet, "a:far");
        assert!(planets[0].lit && !planets[1].lit);
        assert!((planets[0].orbit.body.size - 5_f32.to_radians()).abs() < 1e-6);
        // A quarter of the way round from the star.
        let at = sky.moon_direction(&planets[0].orbit, 0.0);
        assert!(close(at, sky.turning(0.25) * Vec3::X));
        let error = with(vec![planet("a:x", 0.0, true)]).unwrap_err();
        assert!(error.starts_with("`sky.planets` 1: `size`"), "{error}");
        let many = (0..=MAX_SKY_PLANETS)
            .map(|_| planet("a:x", 1.0, true))
            .collect();
        assert!(with(many).unwrap_err().contains("at most"));
        // Lit by default.
        let def: SkyPlanetDef =
            json5::from_str(r##"{ planet: "x", color: "#ffffff", size: 1, period: 1 }"##).unwrap();
        assert!(def.lit);
    }

    /// A planet in the sky is lit as a moon is: the side facing the star.
    #[test]
    fn the_star_lights_the_side_facing_it() {
        assert_eq!(Sky::lit(Vec3::X, Vec3::X), 1.0);
        assert_eq!(Sky::lit(Vec3::X, -Vec3::X), 0.0);
        let edge = Sky::lit(Vec3::X, Vec3::Y);
        assert!(edge > 0.0 && edge < 1.0, "a soft edge: {edge}");
    }

    /// The star rises in the east (+X) at 0.25, is overhead at noon,
    /// sets in the west at 0.75 and is under the ground at midnight.
    #[test]
    fn the_star_crosses_the_sky_through_the_day() {
        let sky = bodies(0.0, vec![]).unwrap();
        let day = 2000.0;
        assert!(close(sky.star_direction(0.25 * day), Vec3::X));
        assert!(close(sky.star_direction(0.5 * day), Vec3::Y));
        assert!(close(sky.star_direction(0.75 * day), -Vec3::X));
        assert!(close(sky.star_direction(day), -Vec3::Y));
        // The next day, the same again.
        assert!(close(sky.star_direction(1.5 * day), Vec3::Y));
    }

    /// A tilt leans the path south (+Z): at noon the star is `tilt` from
    /// overhead, and it still rises due east.
    #[test]
    fn a_tilted_path_leans_south() {
        let sky = bodies(30.0, vec![]).unwrap();
        let noon = sky.star_direction(1000.0);
        assert!(noon.z > 0.0 && noon.x.abs() < 1e-5, "{noon}");
        assert!((noon.angle_between(Vec3::Y).to_degrees() - 30.0).abs() < 1e-3);
        assert!(close(sky.star_direction(500.0), Vec3::X));
    }

    /// A moon goes round once every `period` days from its `phase`: one
    /// of a day exactly keeps its place against the star, a slower one
    /// falls behind it.
    #[test]
    fn moons_go_round_at_their_own_pace() {
        let sky = bodies(0.0, vec![moon(1.0, 0.5), moon(2.0, 0.0)]).unwrap();
        let (steady, slow) = (&sky.bodies.moons[0], &sky.bodies.moons[1]);
        assert!(close(sky.moon_direction(steady, 0.0), Vec3::Y));
        assert!(close(sky.moon_direction(steady, 2000.0 * 7.0), Vec3::Y));
        assert!(close(sky.moon_direction(steady, 500.0), -Vec3::X));
        // Half a trip in a day: from midnight's place to noon's.
        assert!(close(sky.moon_direction(slow, 0.0), -Vec3::Y));
        assert!(close(sky.moon_direction(slow, 2000.0), Vec3::Y));
        // With no days, a moon stays at its phase.
        let mut still = sky.clone();
        still.day = None;
        assert!(close(still.moon_direction(slow, 12345.0), -Vec3::Y));
    }

    /// Stars show fully in a black sky and not at all in a blue one.
    #[test]
    fn stars_show_as_the_sky_darkens() {
        let sky = bodies(0.0, vec![]).unwrap();
        assert_eq!(sky.starlight(0.0), 1.0);
        assert_eq!(sky.starlight(0.5), 0.0);
        let dusk = sky.starlight(0.2);
        assert!(dusk > 0.0 && dusk < 1.0, "{dusk}");
    }

    #[test]
    fn sky_bodies_with_a_mistake_say_which() {
        assert_eq!(
            bodies(90.0, vec![]).unwrap_err(),
            "`sky.tilt` of 90: it's 0 to 80 degrees"
        );
        assert_eq!(
            bodies(0.0, vec![moon(0.0, 0.0)]).unwrap_err(),
            "`sky.moons` 1: `period` of 0: it's at least 0.1 days"
        );
        assert_eq!(
            bodies(0.0, vec![moon(1.0, 0.0), moon(1.0, 2.0)]).unwrap_err(),
            "`sky.moons` 2: `phase` of 2: it's 0 to 1"
        );
        assert_eq!(
            bodies(0.0, vec![moon(1.0, 0.0); MAX_MOONS + 1]).unwrap_err(),
            "`sky.moons` has 17: a sky has at most 16"
        );
        let mut big = moon(1.0, 0.0);
        big.size = 0.0;
        assert_eq!(
            bodies(0.0, vec![big]).unwrap_err(),
            "`sky.moons` 1: `size` of 0: it's more than 0 and at most 60 degrees"
        );
        let mut def = SkyDef {
            day: None,
            start: 0.0,
            colors: vec![key(0.0, "#000000", "#000000")],
            star: Some(SkyBodyDef {
                color: "gold".into(),
                size: 5.0,
            }),
            moons: vec![],
            stars: None,
            tilt: 0.0,
            planets: vec![],
        };
        assert_eq!(
            bake_sky(&def).unwrap_err(),
            "`sky.star`: `color`: `gold` isn't a hex color"
        );
        def.star = None;
        def.stars = Some(StarsDef {
            count: 0,
            color: "#ffffff".into(),
            size: 1.0,
        });
        assert_eq!(
            bake_sky(&def).unwrap_err(),
            "`sky.stars`: `count` of 0: it's 1 to 10000"
        );
    }
}
