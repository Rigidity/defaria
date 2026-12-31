//! The weather on the client: how hard it's raining, as the server says
//! ([`ServerMessage::Weather`]), eased in and out over a few seconds
//! ([`Clouds`]), which greys and darkens the sky (`sky`), hides what's in
//! it (`sky_bodies`) and brings the raindrops (`rain`).

use bevy::prelude::*;

use crate::{
    net::{FromServer, ReceiveSystems},
    session::GameState,
};
use defaria_core::net::ServerMessage;

/// How long the sky takes to cloud over or clear, from none to the
/// heaviest rain or back, in seconds.
pub const CLOUDING_SECONDS: f32 = 8.0;

pub struct WeatherPlugin;

impl Plugin for WeatherPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Clouds>()
            .register_type::<Clouds>()
            .add_systems(OnExit(GameState::Playing), clear_up)
            .add_systems(
                PreUpdate,
                // The sky and its light use this frame's weather.
                (
                    hear_the_weather
                        .after(ReceiveSystems)
                        .after(crate::sky::hear_the_time),
                    drift,
                )
                    .chain()
                    .before(crate::sky::HearPlanet),
            );
    }
}

/// How hard it's raining as the client shows it.
#[derive(Resource, Reflect, Debug, Clone, Default, PartialEq)]
#[reflect(Resource)]
pub struct Clouds {
    /// What the server last said, 0 to 1.
    pub heard: f32,
    /// What's shown, easing toward `heard`: how much the sky is greyed,
    /// what's in it hidden and how much rain is drawn.
    pub rain: f32,
    /// Whether the server has said on this visit. Show the first weather
    /// at once, then ease through changes on the same planet.
    pub told: bool,
    /// Server's precipitation and the one still visible during a change.
    pub kind: Option<String>,
    pub shown: Option<String>,
    /// Seconds for one leg of a fade. Short spells budget for both
    /// the outgoing and incoming weather before the next change.
    pub fade_seconds: f32,
}

fn hear_the_weather(
    clock: Option<Res<crate::sky::SkyClock>>,
    mut messages: MessageReader<FromServer>,
    mut clouds: ResMut<Clouds>,
) {
    for message in messages.read() {
        match &message.0 {
            ServerMessage::Planet { .. } => *clouds = default(),
            ServerMessage::Weather(weather) => {
                clouds.heard = weather.rain.clamp(0.0, 1.0);
                clouds.kind.clone_from(&weather.kind);
                // A spell can be shorter than the interval between time
                // messages. Budget against the same clock the HUD shows.
                let now = clock
                    .as_ref()
                    .filter(|c| c.heard.is_some())
                    .map(|c| c.ticks as u64);
                clouds.fade_seconds =
                    weather
                        .until
                        .zip(now)
                        .map_or(CLOUDING_SECONDS, |(until, now)| {
                            let seconds = until.saturating_sub(now).max(1) as f32
                                / defaria_core::network::TICKS_PER_SECOND as f32;
                            (seconds / 3.0).min(CLOUDING_SECONDS)
                        });
                if !clouds.told || clouds.rain == 0.0 {
                    clouds.shown.clone_from(&weather.kind);
                }
                if !clouds.told {
                    clouds.rain = clouds.heard;
                    clouds.told = true;
                }
            }
            _ => {}
        }
    }
}

/// Eases what's shown toward what was heard.
fn drift(time: Res<Time>, mut clouds: ResMut<Clouds>) {
    if !clouds.told {
        return;
    }
    let step = time.delta_secs() / clouds.fade_seconds.max(f32::EPSILON);
    // A direct switch between two wet spells (usually a command) lets
    // the old particles die away before replacing their geometry.
    let rain = if clouds.shown != clouds.kind {
        let rain = (clouds.rain - step).max(0.0);
        if rain == 0.0 {
            clouds.shown = clouds.kind.clone();
        }
        rain
    } else if clouds.rain < clouds.heard {
        (clouds.rain + step).min(clouds.heard)
    } else {
        (clouds.rain - step).max(clouds.heard)
    };
    if rain != clouds.rain {
        clouds.rain = rain;
    }
}

/// Leaving the world, its weather goes with it.
fn clear_up(mut clouds: ResMut<Clouds>) {
    *clouds = Clouds::default();
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::{state::app::StatesPlugin, time::TimeUpdateStrategy};
    use std::time::Duration;

    /// The clouds come in over [`CLOUDING_SECONDS`], and go again.
    #[test]
    fn the_clouds_ease_in_and_out() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .init_state::<GameState>()
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .add_message::<FromServer>()
            .add_plugins(WeatherPlugin);
        app.update();
        // Coming into a world, it's as the server first says at once.
        app.world_mut()
            .write_message(FromServer(ServerMessage::Weather(
                defaria_core::weather::Weather {
                    rain: 0.0,
                    ..default()
                },
            )));
        app.update();
        app.world_mut()
            .write_message(FromServer(ServerMessage::Weather(
                defaria_core::weather::Weather {
                    rain: 0.5,
                    ..default()
                },
            )));
        app.update();
        assert_eq!(app.world().resource::<Clouds>().heard, 0.5);
        // Half the way, at 1/8 a second: four seconds.
        for _ in 0..20 {
            app.update();
        }
        let rain = app.world().resource::<Clouds>().rain;
        assert!(rain > 0.2 && rain < 0.5, "{rain}");
        for _ in 0..30 {
            app.update();
        }
        assert_eq!(app.world().resource::<Clouds>().rain, 0.5);
        app.world_mut()
            .write_message(FromServer(ServerMessage::Weather(
                defaria_core::weather::Weather {
                    rain: 0.0,
                    ..default()
                },
            )));
        for _ in 0..50 {
            app.update();
        }
        assert_eq!(app.world().resource::<Clouds>().rain, 0.0);
    }

    #[test]
    fn changing_kind_fades_the_old_particles_before_switching() {
        use defaria_core::weather::Weather;
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .init_state::<GameState>()
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .add_message::<FromServer>()
            .add_plugins(WeatherPlugin);
        let tell = |app: &mut App, name: &str| {
            app.world_mut()
                .write_message(FromServer(ServerMessage::Weather(Weather {
                    kind: Some(name.into()),
                    rain: 0.5,
                    until: None,
                })));
            app.update();
        };
        tell(&mut app, "hail");
        assert_eq!(app.world().resource::<Clouds>().rain, 0.5);
        tell(&mut app, "snow");
        let c = app.world().resource::<Clouds>();
        assert_eq!(c.kind.as_deref(), Some("snow"));
        assert_eq!(c.shown.as_deref(), Some("hail"));
        assert!(c.rain > 0.45 && c.rain < 0.5);
        for _ in 0..45 {
            app.update();
        }
        let c = app.world().resource::<Clouds>();
        assert_eq!(c.shown.as_deref(), Some("snow"));
        assert!(c.rain > 0.0 && c.rain < 0.1);
    }

    /// Coming into a world while it rains, the rain is there at once.
    #[test]
    fn joining_in_the_rain_shows_it_at_once() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .init_state::<GameState>()
            .add_message::<FromServer>()
            .add_plugins(WeatherPlugin);
        app.update();
        app.world_mut()
            .write_message(FromServer(ServerMessage::Weather(
                defaria_core::weather::Weather {
                    rain: 0.8,
                    ..default()
                },
            )));
        app.update();
        assert_eq!(app.world().resource::<Clouds>().rain, 0.8);

        // The next planet can be announced a frame before its weather.
        app.world_mut()
            .write_message(FromServer(ServerMessage::Planet {
                id: "fixture:pools".into(),
                visit: 1,
            }));
        app.update();
        assert_eq!(*app.world().resource::<Clouds>(), Clouds::default());
        app.world_mut()
            .write_message(FromServer(ServerMessage::Weather(
                defaria_core::weather::Weather {
                    rain: 0.5,
                    ..default()
                },
            )));
        app.update();
        assert_eq!(app.world().resource::<Clouds>().rain, 0.5);
    }

    #[test]
    fn short_hail_replaces_heavy_snow_before_the_spell_expires() {
        use defaria_core::weather::Weather;
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .init_state::<GameState>()
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                10,
            )))
            .add_message::<FromServer>()
            .insert_resource(crate::sky::SkyClock {
                heard: Some(1200),
                ticks: 1215.0,
            })
            .add_plugins(WeatherPlugin);
        for (name, until) in [("snow", 13200), ("hail", 1220)] {
            app.world_mut()
                .write_message(FromServer(ServerMessage::Weather(Weather {
                    kind: Some(name.into()),
                    rain: 1.0,
                    until: Some(until),
                })));
            app.update();
        }
        for _ in 0..19 {
            app.update();
        }
        let c = app.world().resource::<Clouds>();
        assert_eq!(c.shown.as_deref(), Some("hail"));
        assert_eq!(c.rain, 1.0);

        app.world_mut()
            .write_message(FromServer(ServerMessage::Weather(Weather {
                until: Some(1220),
                ..default()
            })));
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(app.world().resource::<Clouds>().rain, 0.0);
    }
}
