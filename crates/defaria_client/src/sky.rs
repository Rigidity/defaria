//! The sky through the day: the colors of the planet the world is on
//! (`sky` in a mod's `planets/`), at the world's time of day, as the clear
//! color (which the fog fades into too, `fog`) and sky light's color
//! ([`SkyLight`], which the chunks are lit by).
//!
//! The server says the world's time ([`ServerMessage::Time`]) as the
//! client joins and every second after; [`SkyClock`] counts on from what
//! it last said, so the sky moves smoothly in between, but never more
//! than [`AHEAD`] beyond it, so a paused server's sky stays put. It
//! never goes back for a time a little behind what it's counted (a
//! message that took its time, or a server that paused): it waits for the
//! server to catch up instead, as the server's own time only goes
//! forward. The client's scripts read it as [`WorldTime`]. Read
//! from the content as it goes, so joining a server with other mods
//! changes it.

use bevy::prelude::*;

use crate::{
    net::{FromServer, ReceiveSystems},
    session::GameState,
    weather::Clouds,
};
use defaria_core::{
    content::{Content, Sky, overcast},
    day::WorldTime,
    light::SkyLight,
    net::ServerMessage,
    network::TICKS_PER_SECOND,
};

/// How far past the server's last word the client's clock may run, in
/// seconds: past the next one's due, so a slow message doesn't stop the
/// sky, but not much further.
pub const AHEAD: f64 = 2.0;

pub struct SkyPlugin;

/// Where the client's content is put on the planet the server says, in
/// `PreUpdate`: what goes by the planet as messages come (the player
/// stepping again under its gravity) goes after.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct HearPlanet;

impl Plugin for SkyPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ClearColor>()
            .init_resource::<SkyLight>()
            .init_resource::<SkyClock>()
            .init_resource::<WorldTime>()
            .register_type::<SkyClock>()
            .add_systems(OnExit(GameState::Playing), forget_the_time)
            .add_systems(
                PreUpdate,
                (
                    hear_the_time.after(ReceiveSystems),
                    hear_the_planet.in_set(HearPlanet).after(ReceiveSystems),
                    share_the_time,
                    color_the_sky,
                )
                    .chain(),
            );
    }
}

/// The world's time as the client counts it, in ticks
/// ([`TICKS_PER_SECOND`] a second).
#[derive(Resource, Reflect, Debug, Clone, Copy, Default, PartialEq)]
#[reflect(Resource)]
pub struct SkyClock {
    /// Now, counted on from `heard`.
    pub ticks: f64,
    /// What the server last said the time was; none before it has (in
    /// the menu), when the sky is its planet's at `start`.
    pub heard: Option<u64>,
}

impl SkyClock {
    /// The time of day (0 to 1) on a planet with `sky`.
    pub fn time_of_day(&self, sky: &Sky) -> f64 {
        match self.heard {
            Some(_) => sky.time_of_day(self.ticks),
            None => sky.start,
        }
    }

    /// The world's time on a planet with `sky`: as counted, or before
    /// the server has said, its `start`.
    pub fn ticks_on(&self, sky: &Sky) -> f64 {
        match self.heard {
            Some(_) => self.ticks,
            None => sky.start_ticks() as f64,
        }
    }
}

/// Puts the client's content on the planet the server says the world is
/// on, for its sky, gravity, player, kit and cracks. Changing it, which
/// redraws what depends on the content, happens only when it differs, as
/// the client joins.
fn hear_the_planet(mut messages: MessageReader<FromServer>, mut content: ResMut<Content>) {
    for message in messages.read() {
        if let ServerMessage::Planet { id, .. } = &message.0
            && content.planet().is_none_or(|planet| &planet.id != id)
            && let Err(error) = content.set_planet(id)
        {
            warn!("the server's world is on a planet this client hasn't got: {error}");
        }
    }
}

/// Takes the time the server says, and counts on from it.
pub(crate) fn hear_the_time(
    time: Res<Time>,
    mut messages: MessageReader<FromServer>,
    mut clock: ResMut<SkyClock>,
) {
    let mut heard = None;
    for message in messages.read() {
        if let ServerMessage::Time(ticks) = message.0 {
            heard = Some(ticks);
        }
    }
    let per_second = f64::from(TICKS_PER_SECOND);
    if let Some(ticks) = heard {
        // Behind what's been counted, by no more than it may run ahead:
        // kept, so the time doesn't go back. Anything else (ahead, far
        // behind, the first word) is taken as it is.
        let behind = clock.ticks - ticks as f64;
        let keep = clock.heard.is_some() && (0.0..=AHEAD * per_second).contains(&behind);
        *clock = SkyClock {
            ticks: if keep { clock.ticks } else { ticks as f64 },
            heard: Some(ticks),
        };
        return;
    }
    let Some(last) = clock.heard else {
        return;
    };
    let most = last as f64 + AHEAD * per_second;
    clock.ticks = (clock.ticks + time.delta_secs_f64() * per_second).min(most);
}

/// Puts the clock's whole ticks in [`WorldTime`], which the client's
/// scripts read the time from (`world.time()`).
fn share_the_time(clock: Res<SkyClock>, mut world_time: ResMut<WorldTime>) {
    let ticks = clock.ticks as u64;
    if world_time.ticks != ticks {
        world_time.ticks = ticks;
    }
}

/// Leaving the world, the time goes with it.
fn forget_the_time(mut clock: ResMut<SkyClock>) {
    *clock = SkyClock::default();
}

/// Puts the planet's sky at the time of day in the clear color and sky
/// light, if it has changed by a step of 8-bit color, so the chunks'
/// lighting isn't uploaded again every frame. With no planet, they're
/// left as they are.
fn color_the_sky(
    content: Res<Content>,
    clock: Res<SkyClock>,
    clouds: Option<Res<Clouds>>,
    mut clear: ResMut<ClearColor>,
    mut light: ResMut<SkyLight>,
) {
    let Some(planet) = content.planet() else {
        return;
    };
    let mut colors = planet.sky.at(clock.time_of_day(&planet.sky));
    if let Some(calendar) = &planet.calendar {
        let day = planet.sky.day_number(clock.ticks_on(&planet.sky) as u64);
        let season = calendar.date(day).0;
        // Leave twilight and night alone, including the midnight change.
        let daylight = planet.sky.daylight(clock.time_of_day(&planet.sky));
        let amount = ((daylight - 0.25) / 0.75).clamp(0.0, 1.0).powi(2);
        colors.color = Color::from(
            colors
                .color
                .to_linear()
                .mix(&season.sky.to_linear(), amount),
        );
        colors.light = tint(colors.light, season.light, amount);
    }
    if let (Some(climate), Some(clouds)) = (&planet.weather, clouds) {
        let variant = climate.variant(clouds.shown.as_deref());
        let gloom = clouds.rain * variant.map_or(climate.gloom, |v| v.gloom);
        colors.color = overcast(colors.color, gloom);
        colors.light = overcast(colors.light, gloom);
        if let Some(v) = variant {
            colors.color = tint(colors.color, v.tint, clouds.rain);
            colors.light = tint(colors.light, v.tint, clouds.rain);
        }
    }
    let color = in_steps(colors.color);
    if clear.0 != color {
        clear.0 = color;
    }
    let sky_light = in_steps(colors.light);
    if light.0 != sky_light {
        light.0 = sky_light;
    }
}

fn tint(color: Color, filter: Color, amount: f32) -> Color {
    let filter = LinearRgba::WHITE.mix(&filter.to_linear(), amount);
    let base = color.to_linear();
    Color::linear_rgb(
        base.red * filter.red,
        base.green * filter.green,
        base.blue * filter.blue,
    )
}

/// `color` rounded to 8-bit sRGB.
fn in_steps(color: Color) -> Color {
    let [r, g, b, _] = color.to_srgba().to_u8_array();
    Color::srgb_u8(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::{state::app::StatesPlugin, time::TimeUpdateStrategy};
    use defaria_core::content::{SkyColors, fixture};
    use std::time::Duration;

    fn app(content: Content) -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .init_state::<GameState>()
            .insert_resource(content)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .add_message::<FromServer>()
            .add_plugins(SkyPlugin);
        app
    }

    /// The clear color and sky light, as 8-bit sRGB.
    fn colors(app: &App) -> ([u8; 3], [u8; 3]) {
        (
            srgb(app.world().resource::<ClearColor>().0),
            srgb(app.world().resource::<SkyLight>().0),
        )
    }

    fn srgb(color: Color) -> [u8; 3] {
        let [r, g, b, _] = color.to_srgba().to_u8_array();
        [r, g, b]
    }

    const BLACK: [u8; 3] = [0; 3];
    const WHITE: [u8; 3] = [255; 3];

    /// The sky is the planet's, and follows the content when it's
    /// replaced.
    #[test]
    fn the_sky_is_the_planets_colour() {
        let mut app = app(fixture().clone());
        app.update();
        let planet = fixture().planet().unwrap();
        // Before the server says the time, the planet's `start`: noon.
        assert_eq!(colors(&app).0, srgb(planet.sky.colors[1].color));
        assert_eq!(colors(&app).0, [0x87, 0xbf, 0xf2]);
        assert_eq!(colors(&app).1, WHITE);

        let mut other = fixture().clone();
        other.planets[0].calendar = None;
        let red = Color::srgb(1.0, 0.0, 0.0);
        for key in &mut other.planets.first_mut().unwrap().sky.colors {
            key.color = red;
        }
        app.insert_resource(other);
        app.update();
        assert_eq!(colors(&app).0, [255, 0, 0]);
    }

    /// The sky is the planet's the server says the world is on.
    #[test]
    fn the_sky_is_the_servers_planets() {
        let mut content = fixture().clone();
        let mut red = content.planets[0].clone();
        red.calendar = None;
        red.id = "test:red".into();
        for key in &mut red.sky.colors {
            key.color = Color::srgb(1.0, 0.0, 0.0);
        }
        content.planets.push(red);
        let mut app = app(content);
        app.update();
        assert_ne!(colors(&app).0, [255, 0, 0]);
        app.world_mut()
            .write_message(FromServer(ServerMessage::Planet {
                id: "test:red".into(),
                visit: 0,
            }));
        app.update();
        app.update();
        assert_eq!(colors(&app).0, [255, 0, 0]);
        let content = app.world().resource::<Content>();
        assert_eq!(content.planet().unwrap().id, "test:red");
    }

    /// A planet whose days last 100 seconds, black at midnight and white
    /// at noon, starting at sunrise.
    fn days() -> Content {
        let mut content = fixture().clone();
        content.planets[0].calendar = None;
        content.planets.first_mut().unwrap().sky = Sky {
            day: Some(100 * u64::from(TICKS_PER_SECOND)),
            start: 0.25,
            colors: vec![
                SkyColors {
                    time: 0.0,
                    color: Color::BLACK,
                    light: Color::srgb(0.2, 0.2, 0.2),
                },
                SkyColors {
                    time: 0.5,
                    color: Color::WHITE,
                    light: Color::WHITE,
                },
            ],
            ..default()
        };
        content
    }

    fn tell_the_time(app: &mut App, ticks: u64) {
        app.world_mut()
            .write_message(FromServer(ServerMessage::Time(ticks)));
        app.update();
    }

    /// The sky follows the time the server says, counting on from it, but
    /// not past [`AHEAD`] of it.
    #[test]
    fn the_sky_follows_the_servers_time() {
        let mut app = app(days());
        app.update();
        let sunrise = colors(&app);
        assert_ne!(sunrise.0, BLACK, "the start, before any word");
        assert_ne!(sunrise.0, WHITE);

        // Noon of day 3: 2000 ticks a day.
        tell_the_time(&mut app, 2 * 2000 + 1000);
        assert_eq!(colors(&app), (WHITE, WHITE));
        tell_the_time(&mut app, 2 * 2000);
        assert_eq!(colors(&app), (BLACK, [51; 3]));

        // Ten frames of 100 ms count on a second; then it holds at
        // two seconds past what the server last said.
        for _ in 0..10 {
            app.update();
        }
        let clock = *app.world().resource::<SkyClock>();
        assert!((clock.ticks - 4020.0).abs() < 2.5, "{clock:?}");
        for _ in 0..50 {
            app.update();
        }
        let clock = *app.world().resource::<SkyClock>();
        assert_eq!(clock.ticks, 4000.0 + AHEAD * 20.0);
        // The client's scripts read the same time.
        assert_eq!(app.world().resource::<WorldTime>().ticks, 4040);

        // A word a second behind what's been counted (the server paused,
        // or the message was slow) doesn't take the time back; one from
        // ahead moves it on.
        tell_the_time(&mut app, 4020);
        assert_eq!(app.world().resource::<SkyClock>().ticks, 4040.0);
        assert_eq!(app.world().resource::<WorldTime>().ticks, 4040);
        tell_the_time(&mut app, 4100);
        assert_eq!(app.world().resource::<SkyClock>().ticks, 4100.0);
    }

    #[test]
    fn seasonal_light_and_storm_tint_leave_midnight_alone_when_clear() {
        let mut app = app(fixture().clone());
        let day = 1200 * u64::from(TICKS_PER_SECOND);
        tell_the_time(&mut app, 9 * day);
        assert_eq!(colors(&app), ([10, 15, 36], [80, 90, 120]));
        tell_the_time(&mut app, 9 * day + day / 2);
        let clear = colors(&app);
        assert_eq!(clear, ([191, 216, 238], [184, 216, 255]));
        app.insert_resource(Clouds {
            rain: 1.,
            ..default()
        });
        app.update();
        let rain = colors(&app);
        app.world_mut().resource_mut::<Clouds>().shown = Some("storm".into());
        app.update();
        let storm = colors(&app);
        assert!(storm.1[1] < rain.1[1] && rain.1[1] < clear.1[1]);
        assert!(storm.0[2] > storm.0[0] + 10, "blue storm filter");
    }
}
