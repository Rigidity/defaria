//! A planet's weather, baked (`weather` in `planets/`, see "Weather" in
//! `docs/modding.md`): what rain is, how much of it falls, how long dry
//! spells and rains last and how dark rain makes the sky. The weather
//! now is `weather::Weather`, which the server keeps.

use std::ops::RangeInclusive;

use bevy::prelude::*;

use super::{BlockState, schema::WeatherDef};
use crate::network::TICKS_PER_SECOND;

/// The most rain a planet's heaviest may drop, in blocks a second on
/// each column.
pub const MAX_RATE: f64 = 0.1;
/// The longest a dry spell or a rain may last, in seconds: about four
/// months, as long as the longest day.
pub const MAX_SPELL: f64 = super::MAX_DAY;

/// A planet's weather, baked.
#[derive(Debug, Clone, PartialEq)]
pub struct Climate {
    /// The fluid rain is.
    pub fluid: BlockState,
    /// How much lands on each open column in the heaviest rain, in
    /// blocks a second.
    pub rate: f64,
    /// How long a dry spell lasts, in ticks.
    pub dry: RangeInclusive<u64>,
    /// How long a rain lasts, in ticks.
    pub wet: RangeInclusive<u64>,
    /// How hard a rain falls, more than 0 to 1.
    pub strength: RangeInclusive<f32>,
    /// How much the heaviest rain darkens the sky, 0 to 1.
    pub gloom: f32,
    /// The rain's sound, looped while it rains, by its index in
    /// [`Content::sounds`](super::Content::sounds).
    pub sound: Option<u32>,
}

impl Climate {
    /// How long a dry spell (`raining` false) or a rain lasts, in ticks,
    /// for `roll` (0 to 1) of the way between the shortest and longest.
    pub fn spell(&self, raining: bool, roll: f64) -> u64 {
        let range = if raining { &self.wet } else { &self.dry };
        let (low, high) = (*range.start() as f64, *range.end() as f64);
        (low + (high - low) * roll.clamp(0.0, 1.0)).round() as u64
    }

    /// How hard a rain falls for `roll` (0 to 1) of the way between the
    /// softest and hardest.
    pub fn strength_for(&self, roll: f64) -> f32 {
        let (low, high) = (*self.strength.start(), *self.strength.end());
        low + (high - low) * roll.clamp(0.0, 1.0) as f32
    }
}

/// The sky's `color` darkened and greyed by `gloom` (0 to 1): at 1, a
/// grey half as bright as it was.
pub fn overcast(color: Color, gloom: f32) -> Color {
    if gloom <= 0.0 {
        return color;
    }
    let linear = color.to_linear();
    let luminance = 0.2126 * linear.red + 0.7152 * linear.green + 0.0722 * linear.blue;
    let grey = Color::linear_rgb(luminance * 0.5, luminance * 0.5, luminance * 0.5);
    Color::from(Oklaba::from(color).mix(&Oklaba::from(grey), gloom.min(1.0)))
}

/// Bakes a planet's `weather`, its rain being `fluid` and sounding like
/// `sound`.
pub fn bake_climate(
    def: &WeatherDef,
    fluid: BlockState,
    sound: Option<u32>,
) -> Result<Climate, String> {
    if !(def.rate > 0.0 && def.rate <= MAX_RATE) {
        return Err(format!(
            "`weather.rate` of {}: it's more than 0 and at most {MAX_RATE} blocks a second",
            def.rate
        ));
    }
    let spell = |field: &str, [low, high]: [f64; 2]| {
        if !(1.0..=MAX_SPELL).contains(&low) || !(low..=MAX_SPELL).contains(&high) {
            return Err(format!(
                "`weather.{field}` of [{low}, {high}]: each is 1 to {MAX_SPELL} seconds, the \
                 first no more than the second"
            ));
        }
        let ticks = |seconds: f64| (seconds * TICKS_PER_SECOND as f64).round() as u64;
        Ok(ticks(low)..=ticks(high))
    };
    let [soft, hard] = def.strength;
    if !(soft > 0.0 && soft <= 1.0 && hard >= soft && hard <= 1.0) {
        return Err(format!(
            "`weather.strength` of [{soft}, {hard}]: each is more than 0 and at most 1, the \
             first no more than the second"
        ));
    }
    if !(0.0..=1.0).contains(&def.gloom) {
        return Err(format!("`weather.gloom` of {}: it's 0 to 1", def.gloom));
    }
    Ok(Climate {
        fluid,
        rate: def.rate,
        dry: spell("dry", def.dry)?,
        wet: spell("wet", def.wet)?,
        strength: soft as f32..=hard as f32,
        gloom: def.gloom as f32,
        sound,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::schema::StateDef;

    fn def() -> WeatherDef {
        WeatherDef {
            fluid: StateDef {
                block: "water".into(),
                properties: Default::default(),
            },
            rate: 0.001,
            dry: [60.0, 120.0],
            wet: [10.0, 30.0],
            strength: [0.5, 1.0],
            gloom: 0.4,
            sound: None,
        }
    }

    #[test]
    fn spells_and_strengths_are_picked_between_their_two() {
        let climate = bake_climate(&def(), BlockState::AIR, None).unwrap();
        assert_eq!(climate.dry, 1200..=2400);
        assert_eq!(climate.spell(false, 0.0), 1200);
        assert_eq!(climate.spell(false, 1.0), 2400);
        assert_eq!(climate.spell(true, 0.5), 400);
        assert_eq!(climate.strength_for(0.0), 0.5);
        assert_eq!(climate.strength_for(0.5), 0.75);
    }

    #[test]
    fn weather_with_a_mistake_says_which() {
        let fails = |change: fn(&mut WeatherDef), error: &str| {
            let mut def = def();
            change(&mut def);
            assert_eq!(
                bake_climate(&def, BlockState::AIR, None).unwrap_err(),
                error
            );
        };
        fails(
            |def| def.rate = 0.0,
            "`weather.rate` of 0: it's more than 0 and at most 0.1 blocks a second",
        );
        fails(
            |def| def.dry = [100.0, 50.0],
            "`weather.dry` of [100, 50]: each is 1 to 10000000 seconds, the first no more \
             than the second",
        );
        fails(
            |def| def.strength = [0.0, 1.0],
            "`weather.strength` of [0, 1]: each is more than 0 and at most 1, the first no \
             more than the second",
        );
        fails(|def| def.gloom = 2.0, "`weather.gloom` of 2: it's 0 to 1");
    }

    /// Gloom greys and darkens the sky; none leaves it be.
    #[test]
    fn rain_darkens_the_sky() {
        let blue = Color::srgb_u8(0x87, 0xbf, 0xf2);
        assert_eq!(overcast(blue, 0.0), blue);
        let grey = overcast(blue, 1.0).to_srgba();
        assert!((grey.red - grey.blue).abs() < 0.01, "{grey:?}");
        let lum = |c: Color| c.to_linear().green;
        assert!(lum(overcast(blue, 1.0)) < lum(blue));
        assert!(lum(overcast(blue, 0.5)) < lum(blue));
    }
}
