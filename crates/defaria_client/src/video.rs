//! The player's video settings (`settings::Settings`), put into effect as
//! they change: the window's mode and VSync, a limit on the frame rate, how
//! smooth edges are, and how bright the world is. (The field of view is
//! `fov`'s, and how far the land is drawn the server's, which the game's
//! own process passes on.)
//!
//! Brightness is a pass over what the [`EyeView`] draws, before the
//! interface is drawn on top, which it leaves alone ([`Brightness`],
//! `assets/shaders/brightness.wesl`). There's no pass at the usual
//! brightness.

use std::time::Duration;

use bevy::{
    core_pipeline::fullscreen_material::{FullscreenMaterial, FullscreenMaterialPlugin},
    prelude::*,
    render::{RenderApp, extract_component::ExtractComponent, render_resource::ShaderType},
    shader::ShaderRef,
    window::{MonitorSelection, PresentMode, PrimaryWindow, WindowMode},
    winit::{UpdateMode, WinitSettings},
};

use crate::{fly_camera::EyeView, settings::PlayerSettings};
use defaria_core::settings::{Settings, WindowKind};

/// The brightness shader, relative to `assets/`.
const SHADER_PATH: &str = "shaders/brightness.wesl";

pub struct VideoPlugin;

impl Plugin for VideoPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PlayerSettings>()
            .register_type::<Brightness>()
            .add_plugins(FullscreenMaterialPlugin::<Brightness>::default())
            .add_systems(
                Update,
                (
                    set_up_the_window.run_if(resource_changed::<PlayerSettings>),
                    limit_the_frame_rate.run_if(resource_changed::<PlayerSettings>),
                    set_up_the_view,
                ),
            );
    }
}

/// VSync is off and the frame rate has no limit, whatever the settings say:
/// `--no-vsync`, to measure how fast frames can go.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct NoVsync;

/// The window's mode and VSync, as `settings` have them.
fn window_settings(settings: &Settings, no_vsync: bool) -> (WindowMode, PresentMode) {
    let mode = match settings.window {
        WindowKind::Windowed => WindowMode::Windowed,
        WindowKind::Fullscreen => WindowMode::BorderlessFullscreen(MonitorSelection::Current),
    };
    let present = match settings.vsync && !no_vsync {
        true => PresentMode::AutoVsync,
        false => PresentMode::AutoNoVsync,
    };
    (mode, present)
}

fn set_up_the_window(
    settings: Res<PlayerSettings>,
    no_vsync: Option<Res<NoVsync>>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
    mut last: Local<Option<(WindowMode, PresentMode)>>,
) {
    let wanted = window_settings(&settings.0, no_vsync.is_some());
    // Only as the settings change, so the player may do what they like with
    // the window otherwise.
    if *last == Some(wanted) {
        return;
    }
    for mut window in &mut windows {
        (window.mode, window.present_mode) = wanted;
        *last = Some(wanted);
    }
}

/// How bright the world's drawn, on the [`EyeView`]: only while it isn't as
/// bright as usual.
#[derive(Component, Reflect, ExtractComponent, ShaderType, Debug, Clone, Copy, PartialEq)]
#[reflect(Component)]
#[extract_app(RenderApp)]
pub struct Brightness {
    /// What each colour's light, 0 to 1, is raised to the power of.
    pub power: f32,
}

impl Default for Brightness {
    fn default() -> Self {
        Self { power: 1.0 }
    }
}

impl Brightness {
    /// None at the usual brightness.
    fn of(settings: &Settings) -> Option<Self> {
        (settings.brightness != 1.0).then(|| Self {
            power: 1.0 / settings.brightness,
        })
    }
}

impl FullscreenMaterial for Brightness {
    fn fragment_shader() -> ShaderRef {
        SHADER_PATH.into()
    }
}

/// How bright the view is and how smooth its edges are.
fn set_up_the_view(
    mut commands: Commands,
    settings: Res<PlayerSettings>,
    views: Query<(Entity, Ref<EyeView>, Option<&Brightness>, Option<&Msaa>)>,
) {
    for (view, added, was, smoothing) in &views {
        if !(settings.is_changed() || added.is_added()) {
            continue;
        }
        match Brightness::of(&settings.0) {
            Some(brightness) if was != Some(&brightness) => {
                commands.entity(view).insert(brightness);
            }
            None if was.is_some() => {
                commands.entity(view).remove::<Brightness>();
            }
            _ => {}
        }
        let wanted = match settings.0.smooth_edges {
            true => Msaa::Sample4,
            false => Msaa::Off,
        };
        if smoothing != Some(&wanted) {
            commands.entity(view).insert(wanted);
        }
    }
}

/// Has the window's event loop start frames no sooner than the player's
/// `frame_rate_limit` allows. It waits before it hands over what the player
/// did, not between working a frame out and drawing it, so the limit adds no
/// lag. (Headless runs have no such loop.)
fn limit_the_frame_rate(
    settings: Res<PlayerSettings>,
    no_vsync: Option<Res<NoVsync>>,
    winit: Option<ResMut<WinitSettings>>,
) {
    let Some(mut winit) = winit else {
        return;
    };
    let limit = match no_vsync {
        Some(_) => 0,
        None => settings.0.frame_rate_limit,
    };
    let wanted = update_modes(limit);
    if (winit.focused_mode, winit.unfocused_mode) != (wanted.focused_mode, wanted.unfocused_mode) {
        *winit = wanted;
    }
}

/// When frames start at `limit` frames a second at most, 0 for as many as
/// there can be: Bevy's own for games then, which has an unfocused window
/// draw 60 at most.
fn update_modes(limit: u32) -> WinitSettings {
    let game = WinitSettings::game();
    if limit == 0 {
        return game;
    }
    let frame = Duration::from_secs(1) / limit;
    // Only the time starts one: a mouse moving would too, otherwise.
    let every = |wait| UpdateMode::Reactive {
        wait,
        react_to_device_events: false,
        react_to_user_events: false,
        react_to_window_events: false,
    };
    let unfocused = match game.unfocused_mode {
        UpdateMode::Reactive { wait, .. } => wait.max(frame),
        UpdateMode::Continuous => frame,
    };
    WinitSettings {
        focused_mode: every(frame),
        unfocused_mode: every(unfocused),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::assets_dir;

    fn app() -> (App, Entity, Entity) {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<PlayerSettings>()
            .add_systems(
                Update,
                (
                    set_up_the_window.run_if(resource_changed::<PlayerSettings>),
                    set_up_the_view,
                ),
            );
        let window = app
            .world_mut()
            .spawn((Window::default(), PrimaryWindow))
            .id();
        let view = app.world_mut().spawn(EyeView).id();
        app.update();
        (app, window, view)
    }

    fn set(app: &mut App, change: impl FnOnce(&mut Settings)) {
        change(&mut app.world_mut().resource_mut::<PlayerSettings>().0);
        app.update();
    }

    /// The window follows the settings as they change, and is otherwise
    /// left as the player has it. `--no-vsync` wins.
    #[test]
    fn the_window_follows_the_settings() {
        let (mut app, window, _) = app();
        let shown = |app: &App| {
            let window = app.world().get::<Window>(window).unwrap();
            (window.mode, window.present_mode)
        };
        assert_eq!(shown(&app), (WindowMode::Windowed, PresentMode::AutoVsync));
        set(&mut app, |settings| {
            settings.window = WindowKind::Fullscreen
        });
        let full = WindowMode::BorderlessFullscreen(MonitorSelection::Current);
        assert_eq!(shown(&app), (full, PresentMode::AutoVsync));
        // Put in a window some other way: another setting leaves it there.
        app.world_mut().get_mut::<Window>(window).unwrap().mode = WindowMode::Windowed;
        set(&mut app, |settings| settings.volume = 0.1);
        assert_eq!(shown(&app).0, WindowMode::Windowed);
        set(&mut app, |settings| settings.vsync = false);
        assert_eq!(shown(&app).1, PresentMode::AutoNoVsync);
        let vsync = window_settings(&Settings::default(), true).1;
        assert_eq!(vsync, PresentMode::AutoNoVsync);
    }

    /// The view has a brightness only when it isn't the usual, and smooth
    /// edges or not, whenever it's spawned.
    #[test]
    fn the_view_follows_the_settings() {
        let (mut app, _, view) = app();
        assert_eq!(app.world().get::<Brightness>(view), None);
        assert_eq!(app.world().get::<Msaa>(view), Some(&Msaa::Sample4));
        set(&mut app, |settings| {
            settings.brightness = 2.0;
            settings.smooth_edges = false;
        });
        let later = app.world_mut().spawn(EyeView).id();
        app.update();
        for view in [view, later] {
            let brightness = app.world().get::<Brightness>(view);
            assert_eq!(brightness, Some(&Brightness { power: 0.5 }));
            assert_eq!(app.world().get::<Msaa>(view), Some(&Msaa::Off));
        }
        set(&mut app, |settings| settings.brightness = 1.0);
        assert_eq!(app.world().get::<Brightness>(view), None);
    }

    /// The window's frames start no closer together than the limit, focused
    /// or not, whatever the player does; with none, or for measuring, as
    /// Bevy has them for a game.
    #[test]
    fn frames_are_held_to_the_limit() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<PlayerSettings>()
            .init_resource::<WinitSettings>()
            .add_systems(
                Update,
                limit_the_frame_rate.run_if(resource_changed::<PlayerSettings>),
            );
        app.update();
        let modes = |app: &App| {
            let winit = app.world().resource::<WinitSettings>();
            (winit.focused_mode, winit.unfocused_mode)
        };
        let game = WinitSettings::game();
        let game = (game.focused_mode, game.unfocused_mode);
        assert_eq!(modes(&app), game);
        let every = |ms: u64| UpdateMode::Reactive {
            wait: Duration::from_millis(ms),
            react_to_device_events: false,
            react_to_user_events: false,
            react_to_window_events: false,
        };
        set(&mut app, |settings| settings.frame_rate_limit = 50);
        assert_eq!(modes(&app), (every(20), every(20)));
        set(&mut app, |settings| settings.frame_rate_limit = 125);
        assert_eq!(modes(&app).0, every(8));
        assert_ne!(modes(&app).1, every(8), "no faster in the background");
        app.insert_resource(NoVsync);
        set(&mut app, |settings| settings.volume = 0.2);
        assert_eq!(modes(&app), game);
        app.world_mut().remove_resource::<NoVsync>();
        set(&mut app, |settings| settings.frame_rate_limit = 0);
        assert_eq!(modes(&app), game);
    }

    /// The shader declares the bindings the pass provides.
    #[test]
    fn the_shader_matches_the_pass() {
        let shader = std::fs::read_to_string(assets_dir().join(SHADER_PATH)).unwrap();
        for line in [
            "@group(0) @binding(0) var picture: texture_2d<f32>;",
            "@group(0) @binding(1) var picture_sampler: sampler;",
            "@group(0) @binding(2) var<uniform> brightness: Brightness;",
        ] {
            assert!(shader.contains(line), "the shader doesn't say {line}");
        }
    }
}
