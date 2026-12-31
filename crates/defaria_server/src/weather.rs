//! The weather on the server: [`Weather`], dry spells and rains one after
//! the other, as long and as hard as the planet's `weather` says
//! (`Climate`), each picked at random from the world's seed and the time
//! it starts, so a world plays the same weather every time. It's saved
//! in `world.json5` beside the time (`day`), sent to every client when
//! it changes and as they join, and read and set by the `weather`
//! command ([`report`], [`set`]). What rain does to the world is
//! `fluid::soak`, and to lava `fluid::rain`.

use bevy::prelude::*;

use crate::{
    server::{Connection, SendSystems},
    worldgen::TerrainSettings,
};
use defaria_core::{
    content::{Climate, Content, Planet, Season},
    day::WorldTime,
    net::ServerMessage,
    network::TICKS_PER_SECOND,
    perlin::splitmix64,
    weather::Weather,
};

pub struct WeatherPlugin;

impl Plugin for WeatherPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Weather>()
            .register_type::<Weather>()
            .add_systems(
                FixedUpdate,
                change_the_weather.after(crate::day::advance_time),
            )
            // After day::send_planet, so the first weather belongs to it.
            .add_systems(Last, send_weather.in_set(SendSystems));
    }
}

/// Starts and stops the rain when it's due, and decides the first dry
/// spell of a world that hasn't had one. On a planet where it never
/// rains, it's dry for good.
fn change_the_weather(
    content: Res<Content>,
    world_time: Res<WorldTime>,
    settings: Res<TerrainSettings>,
    mut weather: ResMut<Weather>,
) {
    let now = world_time.ticks;
    let Some((planet, climate)) = content
        .planet()
        .and_then(|p| Some((p, p.weather.as_ref()?)))
    else {
        if *weather != Weather::default() {
            *weather = Weather::default();
        }
        return;
    };
    if weather.kind.is_some() && climate.variant(weather.kind.as_deref()).is_none() {
        weather.kind = None;
    }
    match weather.until {
        None => {
            let raining = weather.raining();
            weather.until = Some(
                now + spell(
                    climate,
                    season(planet, now),
                    raining,
                    roll(settings.seed, now, 0),
                ),
            );
        }
        // From when it was due, not when it's seen, so the same world
        // has the same weather however its frames fall; but a jump in
        // the time (`time set`) changes it once, from where it lands.
        Some(until) if now >= until => {
            let late = now - until > climate.spell(true, 1.0).max(1);
            let from = if late { now } else { until };
            *weather = next(climate, season(planet, from), &weather, settings.seed, from);
        }
        Some(_) => {}
    }
}

fn season(planet: &Planet, ticks: u64) -> Option<&Season> {
    Some(
        planet
            .calendar
            .as_ref()?
            .date(planet.sky.day_number(ticks))
            .0,
    )
}

fn spell(climate: &Climate, season: Option<&Season>, wet: bool, roll: f64) -> u64 {
    if !wet && let Some(dry) = season.and_then(|s| s.dry.as_ref()) {
        return dry.start() + ((dry.end() - dry.start()) as f64 * roll).round() as u64;
    }
    climate.spell(wet, roll)
}

/// The weather after `weather` at `now`: rain after a dry spell, a dry
/// spell after rain, each for a time picked from the climate.
fn next(
    climate: &Climate,
    season: Option<&Season>,
    weather: &Weather,
    seed: u64,
    now: u64,
) -> Weather {
    let raining = !weather.raining();
    let rain = if raining {
        climate.strength_for(roll(seed, now, 1))
    } else {
        0.0
    };
    let kind = season.filter(|_| raining).and_then(|s| {
        let choices = &s.precipitation;
        choices
            .get((roll(seed, now, 4) * choices.len() as f64) as usize)
            .filter(|name| *name != "rain")
            .cloned()
    });
    Weather {
        kind,
        rain,
        until: Some(now + spell(climate, season, raining, roll(seed, now, 2))),
    }
}

/// A number from 0 to 1 for the world's `seed`, at `ticks`, for picking
/// `what`: the same every time.
fn roll(seed: u64, ticks: u64, what: u64) -> f64 {
    let mut state =
        seed ^ ticks.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ what.wrapping_mul(0xd1b5_4a32_d192_ed03);
    (splitmix64(&mut state) >> 11) as f64 / (1u64 << 53) as f64
}

/// Tells clients how hard it's raining as they join and whenever that
/// changes.
fn send_weather(weather: Res<Weather>, mut connections: Query<&mut Connection>) {
    let changed = weather.is_changed();
    for mut connection in &mut connections {
        if changed || connection.is_added() {
            connection.send(ServerMessage::Weather(weather.clone()));
        }
    }
}

/// What the `weather` command says: whether it's raining, how hard, and
/// for how much longer.
pub fn report(world: &World) -> String {
    let weather = world.resource::<Weather>();
    let rains = world
        .resource::<Content>()
        .planet()
        .is_some_and(|planet| planet.weather.is_some());
    if !rains {
        return "it never rains on this planet".into();
    }
    let now = world.resource::<WorldTime>().ticks;
    let left = weather.until.map_or(String::new(), |until| {
        format!(" for {}", duration(until.saturating_sub(now)))
    });
    if weather.raining() {
        format!(
            "{}, {:.2} hard,{left}",
            weather.kind.as_deref().unwrap_or("raining"),
            weather.rain
        )
        .trim_end_matches(',')
        .into()
    } else {
        format!("dry{left}")
    }
}

/// `ticks` as minutes and seconds: `12m 05s`.
fn duration(ticks: u64) -> String {
    let seconds = ticks / u64::from(TICKS_PER_SECOND);
    format!("{}m {:02}s", seconds / 60, seconds % 60)
}

/// Makes it rain (`rain` more than 0, up to 1) or stop (0), for
/// `seconds`, or for a time picked from the planet's climate. A planet
/// where it never rains can't.
pub fn set(
    world: &mut World,
    name: &str,
    rain: f32,
    seconds: Option<f64>,
) -> Result<String, String> {
    let planet = world.resource::<Content>().planet().ok_or("no planet")?;
    let climate = planet
        .weather
        .as_ref()
        .ok_or("it never rains on this planet")?;
    let kind = match name {
        "rain" | "clear" => None,
        _ if climate.variant(Some(name)).is_some() => Some(name.to_owned()),
        _ => return Err(format!("unknown weather {name} on {}", planet.name)),
    };
    let now = world.resource::<WorldTime>().ticks;
    let seed = world.resource::<TerrainSettings>().seed;
    let length = match seconds {
        Some(seconds) => (seconds * f64::from(TICKS_PER_SECOND)).round() as u64,
        None => spell(climate, season(planet, now), rain > 0.0, roll(seed, now, 3)),
    };
    *world.resource_mut::<Weather>() = Weather {
        kind,
        rain,
        until: Some(now + length.max(1)),
    };
    Ok(format!("set the weather: {}", report(world)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::time::TimeUpdateStrategy;
    use defaria_core::content::{BlockState, RainLook, fixture};
    use std::time::Duration;

    /// The fixture's planet, raining from 10 to 20 seconds, between dry
    /// spells of 30 to 60.
    fn content() -> Content {
        let mut content = fixture().clone();
        content.planets.first_mut().unwrap().calendar = None;
        content.planets.first_mut().unwrap().weather = Some(Climate {
            fluid: BlockState::AIR,
            rate: 0.001,
            dry: 600..=1200,
            wet: 200..=400,
            strength: 0.5..=1.0,
            gloom: 0.5,
            sound: None,
            puddles: None,
            hollows: None,
            look: RainLook::default(),
            variants: vec![],
        });
        content
    }

    fn app(content: Content) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(content)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                50,
            )))
            .init_resource::<WorldTime>()
            .init_resource::<TerrainSettings>()
            .add_plugins(WeatherPlugin);
        app
    }

    fn weather(app: &App) -> Weather {
        app.world().resource::<Weather>().clone()
    }

    /// A new world starts dry, for a dry spell's time; then it rains, as
    /// hard and as long as the climate allows, and stops again.
    #[test]
    fn dry_spells_and_rain_take_turns() {
        let mut app = app(content());
        app.update();
        app.update();
        let first = weather(&app);
        assert!(!first.raining());
        let until = first.until.expect("a dry spell decided");
        assert!((600..=1200).contains(&until), "{until}");

        app.world_mut().resource_mut::<WorldTime>().ticks = until;
        app.update();
        let rain = weather(&app);
        assert!((0.5..=1.0).contains(&rain.rain), "{rain:?}");
        let stops = rain.until.unwrap();
        assert!((until + 200..=until + 400).contains(&stops), "{rain:?}");

        app.world_mut().resource_mut::<WorldTime>().ticks = stops;
        app.update();
        let dry = weather(&app);
        assert!(!dry.raining());
        assert!(dry.until.unwrap() >= stops + 600);
    }

    /// The same world's weather comes out the same every time.
    #[test]
    fn the_weather_is_the_same_every_time() {
        let run = || {
            let mut app = app(content());
            app.update();
            app.update();
            let until = weather(&app).until.unwrap();
            app.world_mut().resource_mut::<WorldTime>().ticks = until;
            app.update();
            weather(&app)
        };
        assert_eq!(run(), run());
    }

    /// On a planet where it never rains, it's dry, and the command says
    /// it can't rain.
    #[test]
    fn some_planets_never_see_rain() {
        let mut bare = content();
        bare.planets.first_mut().unwrap().weather = None;
        let mut app = app(bare);
        app.world_mut().insert_resource(Weather {
            kind: None,
            rain: 1.0,
            until: Some(5),
        });
        app.update();
        app.update();
        assert_eq!(weather(&app), Weather::default());
        assert_eq!(report(app.world()), "it never rains on this planet");
        assert_eq!(
            set(app.world_mut(), "rain", 1.0, None).unwrap_err(),
            "it never rains on this planet"
        );
    }

    /// The command makes it rain for as long as it says, and reports it.
    #[test]
    fn the_command_sets_and_says_the_weather() {
        let mut app = app(content());
        app.update();
        app.world_mut().resource_mut::<WorldTime>().ticks = 1000;
        let said = set(app.world_mut(), "rain", 0.8, Some(90.0)).unwrap();
        assert_eq!(said, "set the weather: raining, 0.80 hard, for 1m 30s");
        assert_eq!(
            weather(&app),
            Weather {
                kind: None,
                rain: 0.8,
                until: Some(1000 + 1800)
            }
        );
        set(app.world_mut(), "clear", 0.0, Some(5.0)).unwrap();
        assert_eq!(report(app.world()), "dry for 0m 05s");
    }

    /// A client is told how hard it's raining as it joins, and again
    /// only when that changes.
    #[test]
    fn clients_are_told_the_weather() {
        let mut app = app(content());
        app.world_mut().insert_resource(Weather {
            kind: None,
            rain: 0.7,
            until: Some(100_000),
        });
        app.update();
        let (mut client, server) = defaria_core::net::link();
        app.world_mut().spawn(Connection::new(server));
        app.update();
        let told = |client: &mut defaria_core::net::ClientLink| -> Vec<f32> {
            client
                .receive()
                .into_iter()
                .filter_map(|message| match message {
                    ServerMessage::Weather(weather) => Some(weather.rain),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(told(&mut client), [0.7], "told as it joins");
        app.update();
        app.update();
        assert!(
            told(&mut client).is_empty(),
            "not again while it's the same"
        );
        set(app.world_mut(), "clear", 0.0, Some(60.0)).unwrap();
        app.update();
        assert_eq!(told(&mut client), [0.0], "told as it stops");
    }

    /// A spell starts when it was due, not when it was seen, so the
    /// weather after it is the same however late the frame came.
    #[test]
    fn a_spell_starts_when_it_was_due() {
        let after = |late: u64| {
            let mut app = app(content());
            app.world_mut().insert_resource(Weather {
                kind: None,
                rain: 0.0,
                until: Some(1000),
            });
            app.world_mut().resource_mut::<WorldTime>().ticks = 1000 + late;
            // The first update has no time to step fixed time with.
            app.update();
            app.update();
            weather(&app)
        };
        assert!(after(0).raining());
        assert_eq!(after(0), after(3));
    }

    #[test]
    fn seasonal_spells_use_the_calendar_when_they_start() {
        let mut app = app(fixture().clone());
        let day = app
            .world()
            .resource::<Content>()
            .planet()
            .unwrap()
            .sky
            .day
            .unwrap();
        let winter = 9 * day;
        app.world_mut().resource_mut::<Weather>().until = Some(winter);
        app.world_mut().resource_mut::<WorldTime>().ticks = winter + 2;
        app.update();
        app.update();
        let snow = weather(&app);
        assert_eq!(snow.name(), "snow");
        assert_eq!(snow.rain, 1.0);
        let stops = snow.until.unwrap();
        app.world_mut().resource_mut::<WorldTime>().ticks = stops;
        app.update();
        let clear = weather(&app);
        assert_eq!(clear.name(), "clear");
        assert!((1200 * 20..=2400 * 20).contains(&(clear.until.unwrap() - stops)));
        assert!(set(app.world_mut(), "missing", 1.0, None).is_err());
        assert_eq!(weather(&app), clear);
    }
}
