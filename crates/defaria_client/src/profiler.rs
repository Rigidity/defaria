//! The frame profiler, for finding what makes the game stutter: a panel
//! at the top left (`view`) with a graph of the last frames' times, the
//! slowest of them and what each went on, and the same for the server's
//! ticks, which run on a thread of their own in single player.
//!
//! Its setting shows and hides it. Only while it's shown is anything timed
//! (`defaria_core::profile`), and it's there to be handed over: the button
//! beside the setting ([`SaveButton`]) saves the last minute to a file in
//! the data folder's `profiles/` ([`recording`]). That's the last minute of
//! playing: what's recorded is held while a menu's open, so that going there
//! to save it loses nothing.

mod gpu;
mod graph;
mod view;

use std::{io, path::Path};

use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    time::TimeSystems,
    ui::InteractionDisabled,
    ui_widgets::Activate,
    window::PrimaryWindow,
};

use crate::{
    pause::{NotePaused, Paused},
    session::GameState,
    settings::PlayerSettings,
    ui::{UiTheme, button},
};
use defaria_core::{
    profile::{self, Counts, recording},
    save::DataFolder,
    streaming::StreamingSettings,
    world::ChunkMap,
};

pub use graph::COLUMNS;
pub use view::{Graph, ProfilerPanel};

/// Where recordings go, in the data folder.
pub const RECORDINGS: &str = "profiles";

pub struct ProfilerPlugin;

impl Plugin for ProfilerPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            First,
            begin_frame.before(TimeSystems).run_if(profile::is_on),
        )
        .register_type::<SaveButton>()
        .add_observer(save_recording)
        .add_systems(
            Update,
            (
                record_while_shown,
                say_its_saved.run_if(resource_exists::<Saving>),
                enable_saving.run_if(any_with_component::<SaveButton>),
            )
                .chain()
                // Held from the frame a menu opens in.
                .after(NotePaused),
        )
        .add_plugins((view::ViewPlugin, gpu::GpuTimePlugin));
    }
}

/// Records whether the profiler's shown or not, in menus too, for a headless
/// run that reports frames.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct AlwaysRecord;

/// Exclusive, so it's on the thread the frames are.
fn begin_frame(_: &mut World) {
    profile::mark_frame();
}

fn record_while_shown(
    settings: Res<PlayerSettings>,
    always: Option<Res<AlwaysRecord>>,
    paused: Option<Res<Paused>>,
    state: Option<Res<State<GameState>>>,
) {
    let on = settings.0.show_profiler || always.is_some();
    // Not in the frame the settings are saved for it, which would head the
    // list of the slowest.
    if on != profile::is_on() && !(on && settings.is_changed()) {
        profile::set_on(on);
    }
    if profile::is_on() {
        let playing = state.is_none_or(|state| *state.get() == GameState::Playing);
        let in_a_menu = paused.is_some_and(|paused| paused.0) || !playing;
        profile::hold(in_a_menu && always.is_none());
    }
}

/// A recording being written, and where it went.
#[derive(Resource)]
struct Saving(Task<io::Result<String>>);

/// The button that saves what's recorded, on the Settings screen.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct SaveButton;

/// Where it says where that went.
#[derive(Component, Debug, Clone, Copy)]
pub struct SavedText;

pub fn save_button(theme: &UiTheme) -> impl Bundle {
    let label = "Save the last minute";
    (Name::new(label), SaveButton, button(theme, label))
}

/// There has to be something to save, and one's saved at a time.
fn enable_saving(
    mut commands: Commands,
    buttons: Query<(Entity, Has<InteractionDisabled>), With<SaveButton>>,
    saving: Option<Res<Saving>>,
) {
    let disable = saving.is_some() || profile::history().frames.is_empty();
    for (button, disabled) in &buttons {
        if disable && !disabled {
            commands.entity(button).insert(InteractionDisabled);
        } else if !disable && disabled {
            commands.entity(button).remove::<InteractionDisabled>();
        }
    }
}

fn save_recording(
    pressed: On<Activate>,
    mut commands: Commands,
    buttons: Query<(), With<SaveButton>>,
    folder: Option<Res<DataFolder>>,
    saving: Option<Res<Saving>>,
    counted: Counted,
) {
    let Some(folder) = folder else {
        return;
    };
    if !buttons.contains(pressed.entity) || saving.is_some() {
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
    mut texts: Query<&mut Text, With<SavedText>>,
) {
    let Some(saved) = check_ready(&mut saving.0) else {
        return;
    };
    commands.remove_resource::<Saving>();
    let said = match saved {
        Ok(path) => {
            info!("saved the frame times to {path}");
            format!("Saved to {path}")
        }
        Err(error) => {
            warn!("couldn't save the frame times: {error}");
            format!("Couldn't save it: {error}")
        }
    };
    for mut text in &mut texts {
        text.0.clone_from(&said);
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
            .init_resource::<Paused>()
            .insert_resource(DataFolder(folder.to_owned()))
            .add_plugins(ProfilerPlugin);
        app
    }

    fn show(app: &mut App, on: bool) {
        app.world_mut()
            .resource_mut::<PlayerSettings>()
            .0
            .show_profiler = on;
        app.update();
        assert!(!profile::is_on(), "not on in the frame its setting's saved");
        app.update();
        assert_eq!(profile::is_on(), on);
    }

    fn pause(app: &mut App, paused: bool) {
        app.world_mut().resource_mut::<Paused>().0 = paused;
        app.update();
    }

    fn numbers() -> Vec<u64> {
        profile::catch_up();
        (profile::history().frames.iter())
            .map(|frame| frame.number)
            .collect()
    }

    /// Its setting starts and stops the recording, which is held in a menu.
    /// The button there saves it, once there's any, to a new file each time,
    /// and it says where.
    #[test]
    fn whats_played_is_saved_from_the_menu() {
        let folder = defaria_core::testing::temp_folder("profiler");
        let mut app = app(&folder);
        app.update();
        assert!(!profile::is_on());
        let button = app.world_mut().spawn(SaveButton).id();
        let text = app.world_mut().spawn((SavedText, Text::default())).id();
        let disabled = |app: &App| app.world().entity(button).contains::<InteractionDisabled>();
        let save = |app: &mut App| {
            app.world_mut().trigger(Activate { entity: button });
            app.world_mut().flush();
            let started = std::time::Instant::now();
            while app.world().contains_resource::<Saving>() {
                assert!(started.elapsed().as_secs() < 20, "never saved");
                app.update();
            }
            app.world().get::<Text>(text).unwrap().0.clone()
        };
        app.update();
        assert!(disabled(&app), "nothing's recorded");

        // Turned on in the menu, it records once that's closed.
        pause(&mut app, true);
        show(&mut app, true);
        app.update();
        assert!(numbers().is_empty());
        pause(&mut app, false);
        for _ in 0..5 {
            app.update();
        }
        pause(&mut app, true);
        let played = numbers();
        assert!((4..=5).contains(&played.len()), "{played:?}");
        for number in 1..=2 {
            for _ in 0..3 {
                app.update();
            }
            assert!(!disabled(&app));
            let said = save(&mut app);
            let path = folder.join(format!("{RECORDINGS}/frames-{number}.json"));
            assert_eq!(said, format!("Saved to {}", path.display()));
            let saved = std::fs::read_to_string(&path).unwrap();
            // The first is the game's own frames; no server's here.
            let all = saved.split_once("\"all\":[[").unwrap().1;
            let all = all.split_once("]]").unwrap().0.split("],[").count();
            assert_eq!(all, played.len(), "none of the menu's");
        }
        assert_eq!(numbers(), played);

        // Where it can't be written, it says so.
        let recordings = folder.join(RECORDINGS);
        std::fs::remove_dir_all(&recordings).unwrap();
        std::fs::write(&recordings, "in the way").unwrap();
        assert!(save(&mut app).starts_with("Couldn't save it: "));

        // Back playing, it goes on from there.
        pause(&mut app, false);
        app.update();
        app.update();
        let after = numbers();
        assert!(after.starts_with(&played) && after.len() > played.len());
        show(&mut app, false);
    }
}
