//! The world's time: [`WorldTime`], ticks ([`TICKS_PER_SECOND`] a second)
//! that only go forward, saved with the world. How far into its day that
//! is, and what the sky looks like then, is the planet's
//! ([`Sky`](crate::content::Sky)). The server keeps it
//! (`defaria_server::day`) and sends it to clients
//! ([`ServerMessage::Time`](crate::net::ServerMessage::Time)), which draw
//! the sky by it.

use bevy::prelude::*;

use crate::network::TICKS_PER_SECOND;

/// The world's time, in ticks since it began (from its planet's `start`):
/// day `ticks / day`, and `ticks % day` into it. Setting the time of day
/// moves it forward, never back.
#[derive(Resource, Reflect, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[reflect(Resource)]
pub struct WorldTime {
    pub ticks: u64,
}

/// How bright the day is (0 to 1) at `ticks` of the world's time on the
/// world's planet ([`Sky::daylight`](crate::content::Sky::daylight)):
/// what gameplay that depends on the sun goes by. Full with no planet.
pub fn daylight(content: &crate::content::Content, ticks: u64) -> f32 {
    content.planet().map_or(1.0, |planet| {
        planet.sky.daylight(planet.sky.time_of_day(ticks as f64))
    })
}

/// A time of day (0 to 1, 0 midnight) as the clock on a wall says it:
/// `07:12`.
pub fn clock(time: f64) -> String {
    // A hair over, so a time that's a whole minute in floating point
    // (0.3, 07:12) isn't printed as the minute before.
    let minutes = (time.rem_euclid(1.0) * 24.0 * 60.0 + 1e-6).floor() as u32 % (24 * 60);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// A time of day as a command names it: `midnight`, `sunrise`, `noon`
/// or `sunset`, a clock's `HH:MM`, or a number from 0 to 1.
pub fn parse_time_of_day(text: &str) -> Option<f64> {
    match text {
        "midnight" => return Some(0.0),
        "sunrise" => return Some(0.25),
        "noon" => return Some(0.5),
        "sunset" => return Some(0.75),
        _ => {}
    }
    if let Some((hours, minutes)) = text.split_once(':') {
        let hours: u32 = hours.parse().ok().filter(|h| *h < 24)?;
        let minutes: u32 = minutes.parse().ok().filter(|m| *m < 60)?;
        return Some(f64::from(hours * 60 + minutes) / (24.0 * 60.0));
    }
    text.parse::<f64>()
        .ok()
        .filter(|time| (0.0..=1.0).contains(time))
}

/// Seconds of `ticks`.
pub fn seconds(ticks: u64) -> f64 {
    ticks as f64 / TICKS_PER_SECOND as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_of_day_read_and_print_as_a_clock() {
        assert_eq!(clock(0.0), "00:00");
        assert_eq!(clock(0.3), "07:12");
        assert_eq!(clock(0.5), "12:00");
        assert_eq!(clock(0.999_999), "23:59");
        assert_eq!(parse_time_of_day("noon"), Some(0.5));
        assert_eq!(parse_time_of_day("sunrise"), Some(0.25));
        assert_eq!(parse_time_of_day("18:00"), Some(0.75));
        assert_eq!(parse_time_of_day("0.3"), Some(0.3));
        for wrong in ["24:00", "12:60", "1.5", "-0.1", "later", "NaN"] {
            assert_eq!(parse_time_of_day(wrong), None, "{wrong}");
        }
    }
}
