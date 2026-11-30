//! The world's time ([`WorldTime`]) on the server: counted out of fixed
//! time ([`TICKS_PER_SECOND`] ticks a second, so it stops while the game
//! is paused), saved in `world.json5` whenever the chunks are (`streaming`
//! opens it with the world), and sent to every client, which draws its
//! sky by it. The `time` command reads and sets it ([`report`], [`set`]).

use std::time::Duration;

use bevy::prelude::*;

use crate::{
    server::Connection,
    streaming::{BeforeChunkSave, ChunksSaving, SaveOnExit, WorldSource},
    worldgen::TerrainSettings,
};
use defaria_core::{
    content::Content,
    day::{WorldTime, clock},
    net::ServerMessage,
    network::TICKS_PER_SECOND,
};

/// How long a tick of the world's time is.
const TICK: Duration = Duration::from_millis(1000 / TICKS_PER_SECOND as u64);

pub struct DayPlugin;

impl Plugin for DayPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WorldTime>()
            .register_type::<WorldTime>()
            .add_systems(FixedUpdate, advance_time)
            .add_systems(Update, save_time.after(BeforeChunkSave))
            .add_systems(SaveOnExit, save_time.after(BeforeChunkSave))
            .add_systems(Last, send_time);
    }
}

/// Counts the world's time out of fixed time.
fn advance_time(time: Res<Time>, mut since: Local<Duration>, mut world_time: ResMut<WorldTime>) {
    *since += time.delta();
    while *since >= TICK {
        *since -= TICK;
        world_time.ticks += 1;
    }
}

/// Sends the time to clients that have just joined, and to every client
/// once a second and whenever it jumps (a command set it).
fn send_time(
    world_time: Res<WorldTime>,
    mut last_sent: Local<Option<u64>>,
    mut connections: Query<&mut Connection>,
) {
    let ticks = world_time.ticks;
    let second = u64::from(TICKS_PER_SECOND);
    let due = last_sent.is_none_or(|last| ticks / second != last / second || ticks < last);
    for mut connection in &mut connections {
        if due || connection.is_added() {
            connection.send(ServerMessage::Time(ticks));
        }
    }
    if due {
        *last_sent = Some(ticks);
    }
}

/// Writes the time to `world.json5` whenever the chunks are saved (an
/// autosave, the `save` command, or the game stopping).
fn save_time(
    saving: Res<ChunksSaving>,
    source: Option<Res<WorldSource>>,
    settings: Res<TerrainSettings>,
    world_time: Res<WorldTime>,
) {
    if !saving.loaded {
        return;
    }
    let Some(folder) = source.as_ref().and_then(|source| source.folder.as_ref()) else {
        return;
    };
    if let Err(error) = defaria_core::save::save_world_info(folder, settings.seed, world_time.ticks)
    {
        error!("{error}");
    }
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
        Some(day) => format!("day {}, {now}", ticks / day + 1),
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
    let mut world_time = world.resource_mut::<WorldTime>();
    world_time.ticks = sky.next(world_time.ticks, time);
    Ok(format!("set the time to {}", report(world)))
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
        content.planets.last_mut().unwrap().sky = Sky {
            day: Some(seconds * u64::from(TICKS_PER_SECOND)),
            start: 0.5,
            colors: vec![SkyColors {
                time: 0.0,
                color: Color::BLACK,
                light: Color::WHITE,
            }],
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

    fn app_without_days() -> App {
        let mut content = content_with_days(60);
        let sky = &mut content.planets.last_mut().unwrap().sky;
        sky.day = None;
        sky.start = 0.0;
        app(content)
    }

    /// Saving the chunks writes the time to `world.json5`, which opens
    /// with it again.
    #[test]
    fn the_time_is_saved_with_the_world() {
        let folder = temp_folder("day-save");
        let mut app = crate::testing::world_app(content_with_days(60))
            .plugins(DayPlugin)
            .folder(Some(&folder))
            .build();
        // Settling took some time.
        let start = app.world().resource::<WorldTime>().ticks;
        assert!(
            (600..700).contains(&start),
            "a new world starts at noon: {start}"
        );
        app.world_mut().resource_mut::<WorldTime>().ticks = 12_345;
        app.world_mut().write_message(AppExit::Success);
        app.update();
        let info = defaria_core::save::open_world(&folder, 0).unwrap();
        let saved = info.time.unwrap();
        assert!((12_345..12_350).contains(&saved), "{saved}");
        // And it opens with it.
        let app = crate::testing::world_app(content_with_days(60))
            .plugins(DayPlugin)
            .folder(Some(&folder))
            .build();
        assert!(app.world().resource::<WorldTime>().ticks >= saved);
    }
}
