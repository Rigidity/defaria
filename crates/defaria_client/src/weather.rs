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
                (hear_the_weather.after(ReceiveSystems), drift)
                    .chain()
                    .before(crate::sky::HearPlanet),
            );
    }
}

/// How hard it's raining as the client shows it.
#[derive(Resource, Reflect, Debug, Clone, Copy, Default, PartialEq)]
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
}

fn hear_the_weather(mut messages: MessageReader<FromServer>, mut clouds: ResMut<Clouds>) {
    for message in messages.read() {
        match message.0 {
            ServerMessage::Planet { .. } => *clouds = default(),
            ServerMessage::Weather(rain) => {
                clouds.heard = rain.clamp(0.0, 1.0);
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
    let step = time.delta_secs() / CLOUDING_SECONDS;
    let rain = if clouds.rain < clouds.heard {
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
            .write_message(FromServer(ServerMessage::Weather(0.0)));
        app.update();
        app.world_mut()
            .write_message(FromServer(ServerMessage::Weather(0.5)));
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
            .write_message(FromServer(ServerMessage::Weather(0.0)));
        for _ in 0..50 {
            app.update();
        }
        assert_eq!(app.world().resource::<Clouds>().rain, 0.0);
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
            .write_message(FromServer(ServerMessage::Weather(0.8)));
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
            .write_message(FromServer(ServerMessage::Weather(0.5)));
        app.update();
        assert_eq!(app.world().resource::<Clouds>().rain, 0.5);
    }
}
