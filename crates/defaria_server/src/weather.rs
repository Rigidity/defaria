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
    content::{Climate, Content},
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
            .add_systems(FixedUpdate, change_the_weather)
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
    let Some(climate) = content.planet().and_then(|planet| planet.weather.as_ref()) else {
        if *weather != Weather::default() {
            *weather = Weather::default();
        }
        return;
    };
    match weather.until {
        None => {
            let raining = weather.raining();
            weather.until = Some(now + climate.spell(raining, roll(settings.seed, now, 0)));
        }
        // From when it was due, not when it's seen, so the same world
        // has the same weather however its frames fall; but a jump in
        // the time (`time set`) changes it once, from where it lands.
        Some(until) if now >= until => {
            let late = now - until > climate.spell(true, 1.0).max(1);
            let from = if late { now } else { until };
            *weather = next(climate, &weather, settings.seed, from);
        }
        Some(_) => {}
    }
}

/// The weather after `weather` at `now`: rain after a dry spell, a dry
/// spell after rain, each for a time picked from the climate.
fn next(climate: &Climate, weather: &Weather, seed: u64, now: u64) -> Weather {
    let raining = !weather.raining();
    let rain = if raining {
        climate.strength_for(roll(seed, now, 1))
    } else {
        0.0
    };
    Weather {
        rain,
        until: Some(now + climate.spell(raining, roll(seed, now, 2))),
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
fn send_weather(
    weather: Res<Weather>,
    mut last_sent: Local<Option<f32>>,
    mut connections: Query<&mut Connection>,
) {
    let changed = *last_sent != Some(weather.rain);
    for mut connection in &mut connections {
        if changed || connection.is_added() {
            connection.send(ServerMessage::Weather(weather.rain));
        }
    }
    *last_sent = Some(weather.rain);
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
        format!("raining, {:.2} hard,{left}", weather.rain)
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
pub fn set(world: &mut World, rain: f32, seconds: Option<f64>) -> Result<String, String> {
    let climate = world
        .resource::<Content>()
        .planet()
        .and_then(|planet| planet.weather.clone())
        .ok_or("it never rains on this planet")?;
    let now = world.resource::<WorldTime>().ticks;
    let seed = world.resource::<TerrainSettings>().seed;
    let length = match seconds {
        Some(seconds) => (seconds * f64::from(TICKS_PER_SECOND)).round() as u64,
        None => climate.spell(rain > 0.0, roll(seed, now, 3)),
    };
    *world.resource_mut::<Weather>() = Weather {
        rain,
        until: Some(now + length),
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
        *app.world().resource::<Weather>()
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
            rain: 1.0,
            until: Some(5),
        });
        app.update();
        app.update();
        assert_eq!(weather(&app), Weather::default());
        assert_eq!(report(app.world()), "it never rains on this planet");
        assert_eq!(
            set(app.world_mut(), 1.0, None).unwrap_err(),
            "it never rains on this planet"
        );
    }

    /// The command makes it rain for as long as it says, and reports it.
    #[test]
    fn the_command_sets_and_says_the_weather() {
        let mut app = app(content());
        app.update();
        app.world_mut().resource_mut::<WorldTime>().ticks = 1000;
        let said = set(app.world_mut(), 0.8, Some(90.0)).unwrap();
        assert_eq!(said, "set the weather: raining, 0.80 hard, for 1m 30s");
        assert_eq!(
            weather(&app),
            Weather {
                rain: 0.8,
                until: Some(1000 + 1800)
            }
        );
        set(app.world_mut(), 0.0, Some(5.0)).unwrap();
        assert_eq!(report(app.world()), "dry for 0m 05s");
    }

    /// A client is told how hard it's raining as it joins, and again
    /// only when that changes.
    #[test]
    fn clients_are_told_the_weather() {
        let mut app = app(content());
        app.world_mut().insert_resource(Weather {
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
                    ServerMessage::Weather(rain) => Some(rain),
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
        set(app.world_mut(), 0.0, Some(60.0)).unwrap();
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
}
