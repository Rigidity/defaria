//! A planet's weather, baked (`weather` in `planets/`, see "Weather" in
//! `docs/modding.md`): what rain is, how much of it falls, how long dry
//! spells and rains last and how dark rain makes the sky. The weather
//! now is `weather::Weather`, which the server keeps.

use std::ops::RangeInclusive;

use bevy::prelude::*;

use super::{
    BlockState, FULL_FLUID,
    bake::hex_color,
    schema::{CalendarDef, HollowsDef, PuddlesDef, RainLookDef, WeatherDef},
};
use crate::network::TICKS_PER_SECOND;

/// The most rain a planet's heaviest may drop, in blocks a second on
/// each column.
pub const MAX_RATE: f64 = 0.1;
/// The longest a dry spell or a rain may last, in seconds: about four
/// months, as long as the longest day.
pub const MAX_SPELL: f64 = super::MAX_DAY;

/// The most streaks of rain drawn around the camera.
pub const MAX_STREAKS: usize = 2000;

/// How a planet's rain looks, baked. The default draws none.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RainLook {
    /// A streak's colour in full white sky light, with how solid it is.
    pub color: Color,
    /// How fast they fall, in blocks a second.
    pub speed: f32,
    /// A streak's width and length, in blocks.
    pub size: Vec2,
    /// How many there are in the heaviest rain.
    pub count: usize,
}

/// The puddles rain leaves on a planet's level ground, baked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Puddles {
    /// The share of the level ground under them at the most.
    pub cover: f32,
    /// How much rain, in blocks deep, it takes to cover that.
    pub after: f64,
    /// About how far apart they are, in blocks.
    pub spacing: f32,
}

/// How rain gathers in a planet's hollows, baked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hollows {
    /// How deep rain fills one, in thousandths of a block.
    pub depth: u16,
    /// The most voxels its floor may have.
    pub floor: usize,
}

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
    /// The puddles it leaves, if any.
    pub puddles: Option<Puddles>,
    /// How it gathers in hollows, if it does.
    pub hollows: Option<Hollows>,
    /// How the rain looks falling.
    pub look: RainLook,
    pub variants: Vec<Precipitation>,
}

/// A different appearance for the same counted fluid.
#[derive(Debug, Clone, PartialEq)]
pub struct Precipitation {
    pub name: String,
    pub look: RainLook,
    pub wind: Vec2,
    pub drift: f32,
    pub gloom: f32,
    pub tint: Color,
    pub rain_volume: f32,
    pub sound: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Calendar {
    pub days: u16,
    pub seasons: Vec<Season>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Season {
    pub name: String,
    pub temperature: Option<f32>,
    pub sky: Color,
    pub light: Color,
    pub precipitation: Vec<String>,
    pub dry: Option<RangeInclusive<u64>>,
}

impl Calendar {
    /// Local days and years start at one, like Sky::day_number.
    pub fn date(&self, day: u64) -> (&Season, u64, u64) {
        let days = u64::from(self.days);
        let slot = (day - 1) / days;
        let count = self.seasons.len() as u64;
        (
            &self.seasons[(slot % count) as usize],
            (day - 1) % days + 1,
            slot / count + 1,
        )
    }
}

fn check_name(field: &str, name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.chars().count() > 16
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
    {
        return Err(format!(
            "invalid {field} name {name:?}, expected a word of 1–16 characters"
        ));
    }
    Ok(())
}

pub(super) fn bake_calendar(
    def: &CalendarDef,
    sky: &super::Sky,
    weather: Option<&Climate>,
) -> Result<Calendar, String> {
    if sky.day.is_none() || def.days == 0 || def.seasons.is_empty() || def.seasons.len() > 256 {
        return Err("calendar needs sky.day, positive days and 1–256 seasons".into());
    }
    let mut seasons = Vec::new();
    for (index, season) in def.seasons.iter().enumerate() {
        check_name("season", &season.name)?;
        if seasons
            .iter()
            .any(|s: &Season| s.name.eq_ignore_ascii_case(&season.name))
        {
            return Err(format!("duplicate season {}", season.name));
        }
        for name in &season.precipitation {
            if !weather.is_some_and(|w| name == "rain" || w.variant(Some(name)).is_some()) {
                return Err(format!(
                    "unknown precipitation {name} in season {}",
                    season.name
                ));
            }
        }
        if season.temperature.is_some_and(|t| !t.is_finite()) {
            return Err(format!("invalid temperature in season {}", season.name));
        }
        seasons.push(Season {
            temperature: season.temperature,
            name: season.name.clone(),
            sky: hex_color("calendar.seasons.sky", &season.sky)?,
            light: hex_color("calendar.seasons.light", &season.light)?,
            dry: season
                .dry
                .map(|range| spell(&format!("calendar.seasons[{index}].dry"), range))
                .transpose()?,
            precipitation: season.precipitation.clone(),
        });
    }
    Ok(Calendar {
        days: def.days,
        seasons,
    })
}

impl Climate {
    pub fn variant(&self, name: Option<&str>) -> Option<&Precipitation> {
        let name = name?;
        self.variants.iter().find(|v| v.name == name)
    }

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

/// How much paler than its fluid's `view` rain is, unless it says: that's
/// the fluid seen from deep inside it.
const PALER: f32 = 0.7;

/// Bakes the `look` of a planet's rain, of a fluid that's `view_color`
/// from inside.
fn bake_look(path: &str, def: &RainLookDef, view_color: Color) -> Result<RainLook, String> {
    let number = |field: &str, value: f64, least: f64, most: f64| {
        if (least..=most).contains(&value) {
            Ok(value as f32)
        } else {
            Err(format!(
                "`{path}.{field}` of {value}: it's {least} to {most}"
            ))
        }
    };
    let color = match &def.color {
        Some(text) => hex_color(&format!("{path}.color"), text)?,
        None => Color::from(view_color.to_srgba().mix(&Srgba::WHITE, PALER)),
    };
    let [width, length] = def.size;
    let count = def.count;
    if count > MAX_STREAKS {
        return Err(format!(
            "`{path}.count` of {count}: it's 0 to {MAX_STREAKS}"
        ));
    }
    Ok(RainLook {
        color: color.with_alpha(number("opacity", def.opacity, 0.0, 1.0)?),
        speed: number("speed", def.speed, 0.1, 60.0)?,
        size: Vec2::new(
            number("size", width, 0.005, 1.0)?,
            number("size", length, 0.005, 4.0)?,
        ),
        count,
    })
}

fn bake_puddles(def: &PuddlesDef) -> Result<Puddles, String> {
    let &PuddlesDef {
        cover,
        after,
        spacing,
    } = def;
    if !(cover > 0.0 && cover <= 1.0) {
        return Err(format!(
            "`weather.puddles.cover` of {cover}: it's more than 0 and at most 1"
        ));
    }
    if !(0.001..=10.0).contains(&after) {
        return Err(format!(
            "`weather.puddles.after` of {after}: it's 0.001 to 10 blocks of rain"
        ));
    }
    if !(2.0..=64.0).contains(&spacing) {
        return Err(format!(
            "`weather.puddles.spacing` of {spacing}: it's 2 to 64 blocks"
        ));
    }
    Ok(Puddles {
        cover: cover as f32,
        after,
        spacing: spacing as f32,
    })
}

/// Bakes `hollows`, for rain that's a film under `film` deep: less than
/// that wouldn't gather, but dry up as films do.
fn bake_hollows(def: &HollowsDef, film: u16) -> Result<Hollows, String> {
    let &HollowsDef { depth, floor } = def;
    let units = (depth * f64::from(FULL_FLUID)).round();
    if !(units >= f64::from(film.max(1)) && depth <= 1.0) {
        return Err(format!(
            "`weather.hollows.depth` of {depth}: it's at least the fluid's `film` and at most 1"
        ));
    }
    if !(1..=256).contains(&floor) {
        return Err(format!(
            "`weather.hollows.floor` of {floor}: it's 1 to 256 blocks"
        ));
    }
    Ok(Hollows {
        depth: units as u16,
        floor,
    })
}

fn spell(field: &str, [low, high]: [f64; 2]) -> Result<RangeInclusive<u64>, String> {
    if !(1.0..=MAX_SPELL).contains(&low) || !(low..=MAX_SPELL).contains(&high) {
        return Err(format!(
            "`{field}` of [{low}, {high}]: each is 1 to {MAX_SPELL} seconds, the \
                 first no more than the second"
        ));
    }
    let ticks = |seconds: f64| (seconds * TICKS_PER_SECOND as f64).round() as u64;
    Ok(ticks(low)..=ticks(high))
}

/// Bakes a planet's `weather`, its rain being `fluid`, which is
/// `view_color` from inside and spreads from `film` deep, and sounding
/// like `sound`.
pub fn bake_climate(
    def: &WeatherDef,
    fluid: BlockState,
    view_color: Color,
    film: u16,
    sound: Option<u32>,
    resolve: impl Fn(&str) -> Result<u32, String>,
) -> Result<Climate, String> {
    if !(def.rate > 0.0 && def.rate <= MAX_RATE) {
        return Err(format!(
            "`weather.rate` of {}: it's more than 0 and at most {MAX_RATE} blocks a second",
            def.rate
        ));
    }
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
    let mut variants = Vec::new();
    for (index, v) in def.variants.iter().enumerate() {
        check_name("weather", &v.name)?;
        if matches!(v.name.as_str(), "clear" | "rain")
            || variants
                .iter()
                .any(|other: &Precipitation| other.name == v.name)
        {
            return Err(format!("reserved or duplicate weather name {}", v.name));
        }
        if !v.wind.iter().all(|x| (-30.0..=30.0).contains(x))
            || !(0.0..=5.0).contains(&v.drift)
            || !(0.0..=1.0).contains(&v.gloom)
            || !(0.0..=1.0).contains(&v.rain_volume)
        {
            return Err(format!(
                "invalid wind, drift, gloom or rain_volume for weather {}",
                v.name
            ));
        }
        variants.push(Precipitation {
            name: v.name.clone(),
            look: bake_look(
                &format!("weather.variants[{index}].look"),
                &v.look,
                view_color,
            )?,
            wind: Vec2::from(v.wind),
            drift: v.drift,
            gloom: v.gloom,
            tint: hex_color(&format!("weather.variants[{index}].tint"), &v.tint)?,
            rain_volume: v.rain_volume,
            sound: v.sound.as_deref().map(&resolve).transpose()?,
        });
    }
    Ok(Climate {
        variants,
        fluid,
        rate: def.rate,
        dry: spell("weather.dry", def.dry)?,
        wet: spell("weather.wet", def.wet)?,
        strength: soft as f32..=hard as f32,
        gloom: def.gloom as f32,
        sound,
        puddles: def.puddles.as_ref().map(bake_puddles).transpose()?,
        hollows: (def.hollows.as_ref())
            .map(|hollows| bake_hollows(hollows, film))
            .transpose()?,
        look: bake_look("weather.look", &def.look, view_color)?,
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
            puddles: Some(PuddlesDef {
                cover: 0.2,
                after: 0.1,
                spacing: 8.0,
            }),
            hollows: Some(HollowsDef {
                depth: 0.5,
                floor: 64,
            }),
            look: RainLookDef::default(),
            variants: vec![],
        }
    }

    #[test]
    fn spells_and_strengths_are_picked_between_their_two() {
        let climate = bake_climate(
            &def(),
            BlockState::AIR,
            Color::BLACK,
            62,
            None,
            |_| unreachable!(),
        )
        .unwrap();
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
                bake_climate(
                    &def,
                    BlockState::AIR,
                    Color::BLACK,
                    62,
                    None,
                    |_| unreachable!()
                )
                .unwrap_err(),
                error
            );
        };
        fails(
            |def| {
                def.variants.push(
                    json5::from_str(
                        r##"{
                name: "mist", wind: [0,0], drift: 0, gloom: 0, tint: "#fffaaa",
                rain_volume: 0, look: { speed: 0 }
            }"##,
                    )
                    .unwrap(),
                )
            },
            "`weather.variants[0].look.speed` of 0: it's 0.1 to 60",
        );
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
        fails(
            |def| def.puddles.as_mut().unwrap().cover = 0.0,
            "`weather.puddles.cover` of 0: it's more than 0 and at most 1",
        );
        fails(
            |def| def.puddles.as_mut().unwrap().after = 0.0,
            "`weather.puddles.after` of 0: it's 0.001 to 10 blocks of rain",
        );
        fails(
            |def| def.puddles.as_mut().unwrap().spacing = 1.0,
            "`weather.puddles.spacing` of 1: it's 2 to 64 blocks",
        );
        fails(
            |def| def.hollows.as_mut().unwrap().depth = 0.06,
            "`weather.hollows.depth` of 0.06: it's at least the fluid's `film` and at most 1",
        );
        fails(
            |def| def.hollows.as_mut().unwrap().floor = 0,
            "`weather.hollows.floor` of 0: it's 1 to 256 blocks",
        );
        fails(
            |def| def.look.color = Some("wet".into()),
            "`weather.look.color`: `wet` isn't a hex color",
        );
        fails(
            |def| def.look.speed = 0.0,
            "`weather.look.speed` of 0: it's 0.1 to 60",
        );
        fails(
            |def| def.look.size = [0.1, 5.0],
            "`weather.look.size` of 5: it's 0.005 to 4",
        );
        fails(
            |def| def.look.count = 2001,
            "`weather.look.count` of 2001: it's 0 to 2000",
        );
    }

    /// Rain looks as its planet says, and else like a pale streak of its
    /// fluid.
    #[test]
    fn rain_looks_as_it_says_or_like_its_fluid() {
        let mut def = def();
        let look = |def: &WeatherDef| {
            bake_climate(
                def,
                BlockState::AIR,
                Color::srgb(1.0, 0.0, 0.0),
                62,
                None,
                |_| unreachable!(),
            )
            .unwrap()
            .look
        };
        let plain = look(&def);
        let red = plain.color.to_srgba();
        assert!(red.red == 1.0 && (0.5..0.9).contains(&red.green), "{red:?}");
        assert_eq!(red.alpha, 0.55);
        assert_eq!(
            (plain.speed, plain.size, plain.count),
            (22.0, Vec2::new(0.03, 0.7), 700)
        );
        def.look = RainLookDef {
            color: Some("#00ff00".into()),
            opacity: 1.0,
            speed: 5.0,
            size: [0.1, 0.2],
            count: 50,
        };
        assert_eq!(
            look(&def),
            RainLook {
                color: Color::srgb(0.0, 1.0, 0.0),
                speed: 5.0,
                size: Vec2::new(0.1, 0.2),
                count: 50,
            }
        );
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

    #[test]
    fn dates_wrap_at_local_midnight() {
        let p = crate::content::fixture().planet().unwrap();
        let calendar = p.calendar.as_ref().unwrap();
        let day = p.sky.day.unwrap();
        let date = |ticks| {
            let (s, d, y) = calendar.date(p.sky.day_number(ticks));
            (s.name.as_str(), d, y)
        };
        assert_eq!(date(0), ("Spring", 1, 1));
        assert_eq!(date(3 * day - 1), ("Spring", 3, 1));
        assert_eq!(date(3 * day), ("Summer", 1, 1));
        assert_eq!(date(12 * day - 1), ("Winter", 3, 1));
        assert_eq!(date(12 * day), ("Spring", 1, 2));
    }

    #[test]
    fn calendar_checks_the_climate_and_the_clock() {
        let p = crate::content::fixture().planet().unwrap();
        let mut def: CalendarDef = json5::from_str(r##"{days:2,seasons:[{name:"Dry",sky:"#ffeebb",light:"#ffeecc",precipitation:["snow"]}]}"##).unwrap();
        assert!(bake_calendar(&def, &p.sky, p.weather.as_ref()).is_ok());
        assert!(bake_calendar(&def, &p.sky, None).is_err());
        assert!(bake_calendar(&def, &super::super::Sky::default(), p.weather.as_ref()).is_err());
        def.seasons[0].dry = Some([10.0, 5.0]);
        assert!(
            bake_calendar(&def, &p.sky, p.weather.as_ref())
                .unwrap_err()
                .contains("calendar.seasons[0].dry")
        );
        def.seasons[0].dry = None;
        def.days = 0;
        assert!(bake_calendar(&def, &p.sky, p.weather.as_ref()).is_err());
        def.days = 1;
        def.seasons.push(def.seasons[0].clone());
        assert!(bake_calendar(&def, &p.sky, p.weather.as_ref()).is_err());
        def.seasons.clear();
        assert!(bake_calendar(&def, &p.sky, p.weather.as_ref()).is_err());
    }
}
