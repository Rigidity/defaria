//! The frame profiler, for finding what makes the game stutter: a panel
//! at the top left (`view`) with a graph of the last frames' times, the
//! slowest of them and what each went on, and the same for the server's
//! ticks, which run on a thread of their own in single player.
//!
//! [`SHOW_KEY`] shows and hides it, as does its setting. Only while it's
//! shown is anything timed (`defaria_core::profile`), and it's there to be
//! handed over: [`SAVE_KEY`] saves the last minute to a file in the data
//! folder's `profiles/` ([`recording`]).

mod gpu;
mod graph;
mod view;

use std::{io, path::Path};

use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    time::TimeSystems,
    window::PrimaryWindow,
};

use crate::{notice::NoticeQueue, settings::PlayerSettings};
use defaria_core::{
    profile::{self, Counts, recording},
    save::DataFolder,
    streaming::StreamingSettings,
    world::ChunkMap,
};

pub use graph::COLUMNS;
pub use view::{Graph, ProfilerPanel};

/// Shows and hides the profiler. A function key, as it's a tool rather
/// than something played with, so it can't be rebound.
pub const SHOW_KEY: KeyCode = KeyCode::F9;
/// Saves what it has recorded, while it's shown.
pub const SAVE_KEY: KeyCode = KeyCode::F8;
/// Where recordings go, in the data folder.
pub const RECORDINGS: &str = "profiles";

pub struct ProfilerPlugin;

impl Plugin for ProfilerPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            First,
            begin_frame.before(TimeSystems).run_if(profile::is_on),
        )
        .add_systems(
            Update,
            (
                show_or_hide.run_if(resource_exists::<ButtonInput<KeyCode>>),
                record_while_shown,
                save_recording
                    .run_if(profile::is_on)
                    .run_if(resource_exists::<ButtonInput<KeyCode>>),
                say_its_saved.run_if(resource_exists::<Saving>),
            )
                .chain(),
        )
        .add_plugins((view::ViewPlugin, gpu::GpuTimePlugin));
    }
}

/// Records whether the profiler's shown or not, for a headless run that
/// reports frames.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct AlwaysRecord;

/// Exclusive, so it's on the thread the frames are.
fn begin_frame(_: &mut World) {
    profile::mark_frame();
}

fn show_or_hide(keys: Res<ButtonInput<KeyCode>>, mut settings: ResMut<PlayerSettings>) {
    if keys.just_pressed(SHOW_KEY) {
        settings.0.show_profiler ^= true;
    }
}

fn record_while_shown(settings: Res<PlayerSettings>, always: Option<Res<AlwaysRecord>>) {
    let on = settings.0.show_profiler || always.is_some();
    // Not in the frame the settings are saved for it, which would head the
    // list of the slowest.
    if on != profile::is_on() && !(on && settings.is_changed()) {
        profile::set_on(on);
    }
}

/// A recording being written, and where it went.
#[derive(Resource)]
struct Saving(Task<io::Result<String>>);

fn save_recording(
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    folder: Option<Res<DataFolder>>,
    saving: Option<Res<Saving>>,
    counted: Counted,
) {
    let Some(folder) = folder else {
        return;
    };
    if !keys.just_pressed(SAVE_KEY) || saving.is_some() {
        return;
    }
    let counts = counted.counts();
    let folder = folder.0.join(RECORDINGS);
    let task = IoTaskPool::get().spawn(async move {
        profile::catch_up();
        // Copied, so that nothing waits for it to be written.
        let history = profile::history().clone();
        write_new(&folder, &recording(&history, &counts))
    });
    commands.insert_resource(Saving(task));
}

fn say_its_saved(
    mut commands: Commands,
    mut saving: ResMut<Saving>,
    notices: Option<ResMut<NoticeQueue>>,
) {
    let Some(saved) = check_ready(&mut saving.0) else {
        return;
    };
    commands.remove_resource::<Saving>();
    let (heading, title) = match saved {
        Ok(path) => {
            info!("saved the frame times to {path}");
            ("Frame times saved", path)
        }
        Err(error) => {
            warn!("couldn't save the frame times: {error}");
            ("Couldn't save the frame times", error.to_string())
        }
    };
    if let Some(mut notices) = notices {
        notices.push(heading, &title);
    }
}

/// Writes `text` to a new file in `folder`, numbered after those there.
fn write_new(folder: &Path, text: &str) -> io::Result<String> {
    std::fs::create_dir_all(folder)?;
    let number = |name: &str| -> Option<u32> {
        let number = name.strip_prefix("frames-")?.strip_suffix(".json")?;
        number.parse().ok()
    };
    let last = std::fs::read_dir(folder)?
        .filter_map(|file| number(file.ok()?.file_name().to_str()?))
        .max();
    let path = folder.join(format!("frames-{}.json", last.unwrap_or(0) + 1));
    std::fs::write(&path, text)?;
    Ok(path.display().to_string())
}

/// What's counted beside a recording's timings: how much there was to do.
#[derive(bevy::ecs::system::SystemParam)]
pub struct Counted<'w, 's> {
    settings: Res<'w, PlayerSettings>,
    streaming: Option<Res<'w, StreamingSettings>>,
    chunks: Option<Res<'w, ChunkMap>>,
    entities: Query<'w, 's, ()>,
    drawn: Query<'w, 's, &'static ViewVisibility, With<Mesh3d>>,
    window: Option<Single<'w, 's, &'static Window, With<PrimaryWindow>>>,
}

impl Counted<'_, '_> {
    pub fn counts(&self) -> Counts {
        let settings = &self.settings.0;
        let count = |count: usize| count as f64;
        let mut counts = vec![
            ("optimized_build", f64::from(!cfg!(debug_assertions))),
            ("dev_features", f64::from(cfg!(feature = "dev"))),
            ("entities", count(self.entities.iter().len())),
            (
                "meshes_drawn",
                count(self.drawn.iter().filter(|drawn| drawn.get()).count()),
            ),
            ("distant_land_setting", settings.distant_land.into()),
            ("render_distance_setting", settings.render_distance.into()),
            (
                "simulation_distance_setting",
                settings.simulation_distance.into(),
            ),
        ];
        if let Some(streaming) = &self.streaming {
            counts.push(("render_distance", streaming.surface.into()));
            counts.push(("simulation_distance", streaming.simulation.into()));
        }
        if let Some(chunks) = &self.chunks {
            counts.push(("chunks", count(chunks.len())));
        }
        if let Some(window) = &self.window {
            counts.push(("window_width", window.physical_width().into()));
            counts.push(("window_height", window.physical_height().into()));
        }
        counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(folder: &Path) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<PlayerSettings>()
            .init_resource::<NoticeQueue>()
            .insert_resource(DataFolder(folder.to_owned()))
            .init_resource::<ButtonInput<KeyCode>>()
            .add_plugins(ProfilerPlugin);
        app
    }

    fn press(app: &mut App, key: KeyCode) {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.press(key);
        app.update();
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release(key);
        keys.clear();
    }

    fn finish_saving(app: &mut App) {
        let started = std::time::Instant::now();
        while app.world().contains_resource::<Saving>() {
            assert!(started.elapsed().as_secs() < 20, "never saved");
            app.update();
        }
    }

    /// The key turns it, and the recording, on and off; saving writes a
    /// file only while it's on, a new one each time, and says where.
    #[test]
    fn its_keys_show_it_and_save_a_recording() {
        let folder = defaria_core::testing::temp_folder("profiler");
        let mut app = app(&folder);
        app.update();
        assert!(!profile::is_on());
        press(&mut app, SAVE_KEY);
        assert!(!app.world().contains_resource::<Saving>());

        press(&mut app, SHOW_KEY);
        assert!(!profile::is_on(), "not in the frame its setting's saved");
        app.update();
        assert!(profile::is_on());
        assert!(app.world().resource::<PlayerSettings>().0.show_profiler);
        for number in 1..=2 {
            app.update();
            press(&mut app, SAVE_KEY);
            finish_saving(&mut app);
            let path = folder.join(format!("{RECORDINGS}/frames-{number}.json"));
            let saved = std::fs::read_to_string(&path).unwrap();
            assert!(saved.contains("\"all\":[["), "has frames: {saved}");
            let notice = app.world().resource::<NoticeQueue>().0.back().cloned();
            assert_eq!(notice.unwrap().title, path.display().to_string());
        }

        // Where it can't be written, it says so.
        let recordings = folder.join(RECORDINGS);
        std::fs::remove_dir_all(&recordings).unwrap();
        std::fs::write(&recordings, "in the way").unwrap();
        press(&mut app, SAVE_KEY);
        finish_saving(&mut app);
        let notice = app.world().resource::<NoticeQueue>().0.back().cloned();
        assert_eq!(notice.unwrap().heading, "Couldn't save the frame times");

        press(&mut app, SHOW_KEY);
        assert!(!profile::is_on());
    }
}
