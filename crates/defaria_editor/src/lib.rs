//! The content editor: mods' definition files edited in forms built from
//! their schema, and checked as they're edited by the game's own loader.
//!
//! It edits the files on disk; a running game's mod hot reload picks up
//! every save. [`EditorPlugin`] is the whole editor, drawn with egui on
//! the app's primary egui context, so the game could add it to its own app
//! one day; for now `defaria editor` (`cargo editor`) opens it in a window
//! of its own. [`headless`] runs it without a window, from a script.

pub mod check;
pub mod code;
pub mod editor;
pub mod form;
pub mod headless;
pub mod image;
pub mod pixels;
pub mod preview;
pub mod preview3d;
pub mod project;
pub mod refs;
pub mod schema;
pub mod ui;
pub mod value;
pub mod write;

use std::{path::PathBuf, time::Duration};

use bevy::{prelude::*, window::WindowCloseRequested};
use bevy_egui::{
    EguiContexts, EguiGlobalSettings, EguiPlugin, EguiPrimaryContextPass, PrimaryEguiContext,
};

pub use bevy_egui;
use editor::Editor;
use project::Project;
use ui::EditorUi;

/// How often the mods folder is read again, to notice files changed
/// elsewhere.
const RESCAN_EVERY: Duration = Duration::from_secs(2);

/// The editor, editing the mods in `mods` (a folder on disk).
pub struct EditorPlugin {
    pub mods: PathBuf,
}

impl Plugin for EditorPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<EguiPlugin>() {
            app.add_plugins(EguiPlugin::default());
        }
        // Egui draws on the editor's camera (`spawn_camera`), not on
        // whichever camera spawns first.
        app.world_mut()
            .get_resource_or_init::<EguiGlobalSettings>()
            .auto_create_primary_context = false;
        let project = Project::scan(&self.mods);
        // The block texture and model table are built from content as the
        // app starts, so the preview starts with the mods as they are.
        let content = check::load_with(&project, &[], &[]);
        app.insert_resource(Editor::new(project))
            .init_resource::<EditorUi>()
            .add_plugins(preview3d::Preview3dPlugin { content })
            .insert_resource(ClearColor(Color::srgb(0.1, 0.1, 0.1)))
            .add_systems(Startup, spawn_camera)
            .add_systems(EguiPrimaryContextPass, draw)
            .add_systems(Update, (check, rescan, ask_before_closing, exit_when_done));
    }
}

/// The editor's own camera, which egui draws on.
#[derive(Component)]
pub struct EditorCamera;

/// The camera egui draws on. It's made egui's primary context by hand:
/// egui would otherwise take whichever camera spawned first, and the 3D
/// preview's (drawing into an image) may be first.
fn spawn_camera(mut commands: Commands) {
    commands.spawn((Camera2d, EditorCamera, PrimaryEguiContext));
}

fn draw(
    mut contexts: EguiContexts,
    mut editor: ResMut<Editor>,
    mut ui_state: ResMut<EditorUi>,
    time: Res<Time<Real>>,
) -> Result {
    if ui_state.preview.texture.is_none()
        && let Some(image) = ui_state.preview.image.clone()
    {
        ui_state.preview.texture =
            Some(contexts.add_image(bevy_egui::EguiTextureHandle::Strong(image)));
    }
    let ctx = contexts.ctx_mut()?.clone();
    ui::draw(&ctx, &mut editor, &mut ui_state, time.elapsed_secs_f64());
    Ok(())
}

/// Keeps the loader's check up to date with the files as edited.
fn check(editor: Res<Editor>, mut ui_state: ResMut<EditorUi>) {
    let editor = &*editor;
    ui_state
        .checker
        .update(editor.generation, &editor.project, || {
            let images = editor
                .images
                .values()
                .filter(|image| image.dirty())
                .map(|image| (image.file.clone(), image.png()))
                .collect();
            (editor.unsaved(), images)
        });
}

fn rescan(mut editor: ResMut<Editor>, time: Res<Time<Real>>, mut last: Local<Duration>) {
    if time.elapsed() - *last >= RESCAN_EVERY {
        *last = time.elapsed();
        editor.rescan();
    }
}

/// Closing the window asks about unsaved changes first (with
/// `close_when_requested` off, as `defaria editor` sets it).
fn ask_before_closing(
    mut requests: MessageReader<WindowCloseRequested>,
    mut ui_state: ResMut<EditorUi>,
) {
    if requests.read().count() > 0 {
        ui_state.quitting = true;
    }
}

fn exit_when_done(ui_state: Res<EditorUi>, mut exit: MessageWriter<AppExit>) {
    if ui_state.quit {
        exit.write(AppExit::Success);
    }
}
