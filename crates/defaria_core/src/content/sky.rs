//! A planet's sky and its days, baked (`sky` in `planets/`, see "Days and
//! the sky" in `docs/modding.md`): how long a day is, when a new world's
//! first starts, and the sky's colors through it. The world's time is
//! `day::WorldTime`, which the server keeps; the client draws the sky
//! from it with [`Sky::at`].

use bevy::prelude::*;

use super::schema::SkyDef;
use crate::network::TICKS_PER_SECOND;

/// The longest a day may be, in seconds: about four months.
pub const MAX_DAY: f64 = 10_000_000.0;

/// A planet's sky, baked.
#[derive(Debug, Clone, PartialEq)]
pub struct Sky {
    /// Ticks ([`TICKS_PER_SECOND`] a second) from one midnight to the
    /// next; none if the time of day never changes.
    pub day: Option<u64>,
    /// The time of day a new world starts at, 0 to 1 (0 midnight, 0.5
    /// noon), and the one it stays at with no `day`.
    pub start: f64,
    /// The sky at times through the day, in order of time, at least one.
    pub colors: Vec<SkyColors>,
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::schema::SkyColorDef;

    fn key(time: f64, color: &str, light: &str) -> SkyColorDef {
        SkyColorDef {
            time,
            color: color.into(),
            light: light.into(),
        }
    }

    fn sky(day: Option<f64>, start: f64, colors: Vec<SkyColorDef>) -> Result<Sky, String> {
        bake_sky(&SkyDef { day, start, colors })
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
}
