//! The world's time ([`WorldTime`]) on the server: counted out of fixed
//! time ([`TICKS_PER_SECOND`] ticks a second, so it stops while the game
//! is paused), saved in `world.json5` whenever the chunks are (`streaming`
//! opens it with the world; a world's planets share it, `defaria::planets`
//! keeping their apps' in step), and sent to every client, which draws its
//! sky by it. The `time` command reads and sets it ([`report`], [`set`]).

use std::time::Duration;

use bevy::prelude::*;

use crate::{
    fluid::SeaBalance,
    network::TICK,
    server::{Connection, SendSystems},
    streaming::{BeforeChunkSave, ChunksSaving, SaveOnExit, WorldSource},
    worldgen::TerrainSettings,
};
use defaria_core::{
    content::Content,
    day::{WorldTime, clock},
    net::ServerMessage,
    network::TICKS_PER_SECOND,
    save::WorldFiles,
    weather::{Soaked, Weather},
};

pub struct DayPlugin;

impl Plugin for DayPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ClockSet>()
            .init_resource::<WorldFiles>()
            .add_systems(FixedUpdate, advance_time)
            .add_systems(Update, save_time.after(BeforeChunkSave))
            .add_systems(SaveOnExit, save_time.after(BeforeChunkSave))
            // The planet before the entities on it, which are drawn by its
            // clock.
            .add_systems(Last, (send_time, send_planet.before(SendSystems)));
    }
}

/// Marks a server app that doesn't count the world's time itself: one of
/// a world's planets but the first, whose time `defaria::planets` keeps
/// the first's, so the world has one clock. (Setting it still counts.)
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct FollowsClock;

/// Whether the world's time was set here (the `time` command) since
/// `defaria::planets` last looked: it's then every planet's.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct ClockSet(pub bool);

/// Counts the world's time out of fixed time, a tick each network tick's
/// length (`network::TICK`). Not the network clock itself: that one runs
/// only with the networks, and from 0 each time the server starts.
pub(crate) fn advance_time(
    time: Res<Time>,
    follows: Option<Res<FollowsClock>>,
    mut since: Local<Duration>,
    mut world_time: ResMut<WorldTime>,
) {
    if follows.is_some() {
        return;
    }
    *since += time.delta();
    while *since >= TICK {
        *since -= TICK;
        world_time.ticks += 1;
    }
}

/// Sends the time to clients that have just joined, and to every client
/// whenever it reaches another second: once a second, and at once when a
/// command moves it on (`set`, which goes to another day).
fn send_time(
    world_time: Res<WorldTime>,
    mut last_sent: Local<Option<u64>>,
    mut connections: Query<&mut Connection>,
) {
    let ticks = world_time.ticks;
    let second = u64::from(TICKS_PER_SECOND);
    let due = last_sent.is_none_or(|last| ticks / second != last / second);
    for mut connection in &mut connections {
        if due || connection.is_added() {
            connection.send(ServerMessage::Time(ticks));
        }
    }
    if due {
        *last_sent = Some(ticks);
    }
}

/// Tells each client that joins which planet the world is on.
fn send_planet(content: Res<Content>, mut connections: Query<&mut Connection, Added<Connection>>) {
    let Some(planet) = content.planet() else {
        return;
    };
    for mut connection in &mut connections {
        let visit = connection.visit;
        connection.send(ServerMessage::Planet {
            id: planet.id.clone(),
            visit,
        });
    }
}

/// Writes the time to `world.json5`, and the planet's sea balance
/// (`fluid::SeaBalance`), weather (`weather`) and how wet its land is
/// (`weather::Soaked`) to its `planet.json5`, whenever the chunks are
/// saved (an autosave, the `save` command, or the game stopping).
fn save_time(
    saving: Res<ChunksSaving>,
    source: Option<Res<WorldSource>>,
    settings: Res<TerrainSettings>,
    world_time: Res<WorldTime>,
    sea: Option<Res<SeaBalance>>,
    weather: Option<Res<Weather>>,
    soaked: Option<Res<Soaked>>,
    content: Res<Content>,
    files: Res<WorldFiles>,
) {
    if !saving.loaded {
        return;
    }
    let Some(source) = source else {
        return;
    };
    let (Some(world), Some(folder), Some(start)) = (&source.world, &source.folder, &source.start)
    else {
        return;
    };
    let Some(planet) = content.planet() else {
        return;
    };
    defaria_core::save::save_world_info(
        &files,
        world,
        settings.seed,
        start,
        world_time.ticks,
        source.generator,
    );
    defaria_core::save::save_planet_info(
        &files,
        folder,
        &planet.id,
        sea.map_or(0, |sea| sea.0),
        weather.map_or_else(Weather::default, |weather| weather.clone()),
        soaked.map_or_else(Soaked::default, |soaked| *soaked),
    );
}

/// What the `time` command says: which day it is and the time of day.
pub fn report(world: &World) -> String {
    let ticks = world.resource::<WorldTime>().ticks;
    let Some(sky) = world
        .resource::<Content>()
        .planet()
        .map(|planet| &planet.sky)
    else {
        return "there's no planet, so no time of day".into();
    };
    let now = clock(sky.time_of_day(ticks as f64));
    match sky.day {
        Some(_) => format!("day {}, {now}", sky.day_number(ticks)),
        None => format!("it's always {now} on this planet"),
    }
}

/// Moves the world's time on to the next `time` of day (0 to 1), and says
/// what it is now. A planet with no days can't change it.
pub fn set(world: &mut World, time: f64) -> Result<String, String> {
    let sky = world
        .resource::<Content>()
        .planet()
        .map(|planet| planet.sky.clone())
        .ok_or("there's no planet, so no time of day to set")?;
    if sky.day.is_none() {
        return Err(format!(
            "the time of day never changes on this planet: it's always {}",
            clock(sky.start)
        ));
    }
    let ticks = sky.next(world.resource::<WorldTime>().ticks, time);
    set_ticks(world, ticks);
    Ok(format!("set the time to {}", report(world)))
}

/// Move to this date at the current local time, going forward as /time set does.
pub fn set_season(world: &mut World, name: &str, day: u16) -> Result<String, String> {
    let planet = world.resource::<Content>().planet().ok_or("no planet")?;
    let calendar = planet
        .calendar
        .as_ref()
        .ok_or("no seasons on this planet")?;
    let length = planet.sky.day.ok_or("no days on this planet")?;
    let index = calendar
        .seasons
        .iter()
        .position(|s| s.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| format!("unknown season {name}"))?;
    if !(1..=calendar.days).contains(&day) {
        return Err(format!("season day must be 1 to {}", calendar.days));
    }
    let year = calendar.seasons.len() as u64 * u64::from(calendar.days);
    let target = index as u64 * u64::from(calendar.days) + u64::from(day - 1);
    let now = world.resource::<WorldTime>().ticks;
    let ahead = (target + year - (now / length) % year) % year;
    let ticks = now
        .checked_add(ahead * length)
        .ok_or("date too far ahead")?;
    set_ticks(world, ticks);
    Ok(format!("set the date to {name}, day {day}"))
}

fn set_ticks(world: &mut World, ticks: u64) {
    world.resource_mut::<WorldTime>().ticks = ticks;
    if let Some(mut set) = world.get_resource_mut::<ClockSet>() {
        set.0 = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::time::TimeUpdateStrategy;
    use defaria_core::{
        content::{Content, Sky, SkyColors, fixture},
        testing::temp_folder,
    };

    /// The fixture's planet, with a day of `seconds` that starts at noon.
    fn content_with_days(seconds: u64) -> Content {
        let mut content = fixture().clone();
        content.planets.first_mut().unwrap().sky = Sky {
            day: Some(seconds * u64::from(TICKS_PER_SECOND)),
            start: 0.5,
            colors: vec![SkyColors {
                time: 0.0,
                color: Color::BLACK,
                light: Color::WHITE,
            }],
            ..default()
        };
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
            .init_resource::<ChunksSaving>()
            .init_resource::<TerrainSettings>()
            .init_schedule(SaveOnExit)
            .add_plugins(DayPlugin);
        app
    }

    /// The world's time goes on 20 ticks a second of game time.
    #[test]
    fn the_time_counts_twenty_ticks_a_second() {
        let mut app = app(content_with_days(60));
        app.update();
        let start = app.world().resource::<WorldTime>().ticks;
        // Two seconds, in steps of 50 ms.
        for _ in 0..40 {
            app.update();
        }
        let ticks = app.world().resource::<WorldTime>().ticks - start;
        assert!((39..=41).contains(&ticks), "{ticks}");
    }

    /// Setting a time of day goes forward to it, and `time` says the day.
    #[test]
    fn setting_the_time_goes_forward_to_it() {
        let mut app = app(content_with_days(60));
        app.world_mut().resource_mut::<WorldTime>().ticks = 600;
        assert_eq!(report(app.world()), "day 1, 12:00");
        assert_eq!(
            set(app.world_mut(), 0.25).unwrap(),
            "set the time to day 2, 06:00"
        );
        assert_eq!(app.world().resource::<WorldTime>().ticks, 1200 + 300);
        assert_eq!(
            set(app.world_mut(), 0.75).unwrap(),
            "set the time to day 2, 18:00"
        );

        // A planet whose time never changes keeps it.
        let mut app = app_without_days();
        assert!(
            set(app.world_mut(), 0.5)
                .unwrap_err()
                .contains("never changes")
        );
        assert_eq!(report(app.world()), "it's always 00:00 on this planet");
    }

    /// The time goes to a client the frame it joins, and to every client
    /// once a second after, not every frame.
    #[test]
    fn a_joining_client_is_told_the_time_at_once() {
        let mut app = app(content_with_days(60));
        // Partway through a second.
        while app.world().resource::<WorldTime>().ticks % u64::from(TICKS_PER_SECOND) != 7 {
            app.update();
        }
        let (mut client, server) = defaria_core::net::link();
        app.world_mut().spawn(Connection::new(server));
        app.update();
        let now = app.world().resource::<WorldTime>().ticks;
        let times = |client: &mut defaria_core::net::ClientLink| -> Vec<u64> {
            client
                .receive()
                .into_iter()
                .filter_map(|message| match message {
                    ServerMessage::Time(ticks) => Some(ticks),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(times(&mut client), [now], "told as it joins");
        app.update();
        assert!(times(&mut client).is_empty(), "not again the next frame");
        for _ in 0..20 {
            app.update();
        }
        assert_eq!(times(&mut client).len(), 1, "again a second later");
        // Set partway through a second: told at once, not at the next
        // second.
        while app.world().resource::<WorldTime>().ticks % u64::from(TICKS_PER_SECOND) != 3 {
            app.update();
        }
        times(&mut client);
        set(app.world_mut(), 0.25).unwrap();
        app.update();
        let now = app.world().resource::<WorldTime>().ticks;
        assert_eq!(times(&mut client), [now], "told as it's set");
    }

    fn app_without_days() -> App {
        let mut content = content_with_days(60);
        let sky = &mut content.planets.first_mut().unwrap().sky;
        sky.day = None;
        sky.start = 0.0;
        app(content)
    }

    /// Saving the chunks writes the time to `world.json5`, and the sea's
    /// balance, the weather and how wet the land is to the planet's
    /// `planet.json5`, which open with them again.
    #[test]
    fn the_time_the_sea_and_the_weather_are_saved_with_the_world() {
        let folder = temp_folder("day-save");
        // Time stands still, so the numbers are exact.
        let still = || TimeUpdateStrategy::ManualDuration(Duration::ZERO);
        let mut app = crate::testing::world_app(content_with_days(60))
            .plugins(DayPlugin)
            .resource(still())
            .folder(Some(&folder))
            .build();
        let start = app.world().resource::<WorldTime>().ticks;
        assert_eq!(start, 600, "a new world starts at noon");
        // An autosave (here the `save` command's) writes it.
        app.world_mut().resource_mut::<WorldTime>().ticks = 5_000;
        *app.world_mut().resource_mut::<crate::streaming::SaveNow>() =
            crate::streaming::SaveNow::Now;
        app.update();
        let text = std::fs::read_to_string(folder.join(defaria_core::save::WORLD_FILE)).unwrap();
        let autosaved: defaria_core::save::WorldInfo = json5::from_str(&text).unwrap();
        let autosaved = autosaved.time.unwrap();
        assert_eq!(autosaved, 5_000);
        // And so does stopping.
        app.world_mut().resource_mut::<WorldTime>().ticks = 12_345;
        app.world_mut().resource_mut::<SeaBalance>().0 = -777;
        let rain = Weather {
            kind: Some("snow".into()),
            rain: 0.5,
            until: Some(20_000),
        };
        app.world_mut().insert_resource(rain.clone());
        let soaked = Soaked {
            fallen: 1.5,
            wet: 0.25,
        };
        app.world_mut().insert_resource(soaked);
        app.world_mut().write_message(AppExit::Success);
        app.update();
        let info = defaria_core::save::open_world(&folder, 0, "fixture:home").unwrap();
        let saved = info.time.unwrap();
        assert_eq!(saved, 12_345);
        let (_, planet) = defaria_core::save::open_planet(&folder, "fixture:home").unwrap();
        assert_eq!(
            (planet.sea, planet.weather),
            (Some(-777), Some(rain.clone()))
        );
        assert_eq!(planet.soaked, Some(soaked));
        // And it opens with it.
        let app = crate::testing::world_app(content_with_days(60))
            .plugins(DayPlugin)
            .resource(still())
            .folder(Some(&folder))
            .build();
        assert_eq!(app.world().resource::<WorldTime>().ticks, saved);
        assert_eq!(*app.world().resource::<SeaBalance>(), SeaBalance(-777));
        assert_eq!(*app.world().resource::<Weather>(), rain);
        assert_eq!(*app.world().resource::<Soaked>(), soaked);
    }

    #[test]
    fn saving_a_generator_eight_world_keeps_its_terrain_version() {
        use defaria_core::save::{WORLD_FILE, WORLD_FORMAT, read_world};
        let folder = temp_folder("generator-eight");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join(WORLD_FILE),
            format!(
                r#"{{ format: {WORLD_FORMAT}, seed: 233808922, generator: 8, planet: "fixture:underground" }}"#
            ),
        )
        .unwrap();
        let mut app = crate::testing::world_app(fixture().clone())
            .plugins(DayPlugin)
            .folder(Some(&folder))
            .build();
        // A new chunk in the world we actually opened, where a
        // generator 9 world would have the first underground pool.
        use crate::worldgen::Terrain;
        let content = app.world().resource::<Content>();
        let planet = content.planet().unwrap();
        assert_eq!(planet.id, "fixture:underground");
        let coord = defaria_core::world::ChunkCoord(IVec3::new(2, -1, 2));
        let source = app.world().resource::<WorldSource>();
        let generated = source.terrain.as_ref().unwrap().chunk(coord);
        assert_eq!(
            generated,
            Terrain::for_generator(233808922, planet, 8).chunk(coord)
        );
        assert_ne!(generated, Terrain::new(233808922, planet).chunk(coord));
        app.world_mut().write_message(AppExit::Success);
        app.update();
        let info = read_world(&folder).unwrap().unwrap();
        assert!(info.time.is_some());
        assert_eq!(info.generator, 8);
    }

    /// A world opens on the planet its `world.json5` names, which the
    /// server's content is then on, and saves it again; clients are told.
    #[test]
    fn a_world_opens_on_its_planet() {
        let mut content = fixture().clone();
        let mut far = content.planets[0].clone();
        far.id = "test:far".into();
        far.sky.start = 0.25;
        content.planets.push(far);
        let folder = defaria_core::testing::temp_folder("world-planet");
        defaria_core::save::open_world(&folder, 3, "test:far").unwrap();
        let app = crate::testing::world_app(content)
            .plugins(DayPlugin)
            .resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO))
            .folder(Some(&folder))
            .build();
        let content = app.world().resource::<Content>();
        assert_eq!(content.planet().unwrap().id, "test:far");
        // A new world starts at its own planet's start.
        assert_eq!(
            app.world().resource::<WorldTime>().ticks,
            content.planet().unwrap().sky.start_ticks()
        );
        let info = defaria_core::save::open_world(&folder, 0, "fixture:home").unwrap();
        assert_eq!(info.planet, "test:far");
    }

    #[test]
    fn season_skips_preserve_local_time_and_wrap_forward() {
        let mut app = app(content_with_days(60));
        app.world_mut().resource_mut::<WorldTime>().ticks = 777;
        for (name, date, elapsed_days) in [
            ("winter", 3, 11),
            ("Spring", 1, 12),
            ("SPRING", 1, 12),
            ("Summer", 2, 16),
        ] {
            set_season(app.world_mut(), name, date).unwrap();
            assert_eq!(
                app.world().resource::<WorldTime>().ticks,
                elapsed_days * 1200 + 777
            );
            assert!(app.world().resource::<ClockSet>().0);
        }
        for (name, date) in [("winter", 0), ("winter", 4), ("fifth", 1)] {
            assert!(set_season(app.world_mut(), name, date).is_err());
        }
    }
}
