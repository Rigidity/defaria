//! How big the interface is: it grows with the window, so it takes up
//! about the same share of it on any screen, and the player may have it
//! smaller ([`InterfaceSize`], in the settings).
//!
//! Screens are laid out to fit in [`ROOM`]. The scale is the most that
//! leaves that much, in steps of half a pixel of the screen for each of
//! the UI's, so lines and icons stay sharp. Whatever the player picks, text
//! is never too small to read ([`LEAST_TEXT`]), so on a small screen two of
//! the sizes may be the same, and the window can't be made too small for
//! screens to fit at the least size.

use bevy::{prelude::*, window::PrimaryWindow};
use defaria_core::settings::InterfaceSize;

use super::UiTheme;
use crate::settings::PlayerSettings;

pub struct ScalePlugin;

impl Plugin for ScalePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<UiScale>()
            .init_resource::<UiTheme>()
            .add_systems(PreUpdate, scale_with_the_window);
    }
}

/// The least room screens are laid out in, in the UI's pixels.
pub const ROOM: Vec2 = Vec2::new(1280.0, 720.0);

/// Steps a scale goes in, for each of the screen's pixels.
const STEPS: f32 = 2.0;

/// The least tall text's capitals get on screen, in the window's logical
/// pixels, which are as big to the eye on any display: about what 11-point
/// type has, the smallest that interface guidelines (Apple's) allow.
pub const LEAST_TEXT: f32 = 8.0;

/// How many of the screen's pixels one of the UI's takes, in a window
/// `physical` of them big, `density` of them to one of its logical pixels.
/// Never so few that `text`, capitals so tall in the UI's pixels, are
/// smaller than [`LEAST_TEXT`], even where that's more than fits.
pub fn pixel_size(physical: Vec2, density: f32, size: InterfaceSize, text: f32) -> f32 {
    let fits = (physical / ROOM).min_element();
    let share = match size {
        InterfaceSize::Large => 1.0,
        InterfaceSize::Medium => 0.75,
        InterfaceSize::Small => 0.5,
    };
    let wanted = (fits * share * STEPS).floor() / STEPS;
    wanted.max(least_pixel_size(density, text))
}

/// The least [`pixel_size`] there is, whatever the window.
fn least_pixel_size(density: f32, text: f32) -> f32 {
    (LEAST_TEXT * density / text * STEPS).ceil() / STEPS
}

/// The interface's scale, and how small the window may be made: to where
/// screens have their [`ROOM`] at the least size, and no smaller.
fn scale_with_the_window(
    window: Option<Single<&mut Window, With<PrimaryWindow>>>,
    settings: Option<Res<PlayerSettings>>,
    theme: Res<UiTheme>,
    mut scale: ResMut<UiScale>,
) {
    let Some(mut window) = window else {
        return;
    };
    let size = settings.map_or_else(InterfaceSize::default, |s| s.0.interface_size);
    let (physical, density) = (window.physical_size().as_vec2(), window.scale_factor());
    let pixel = pixel_size(physical, density, size, theme.text_height);
    // Bevy scales the UI by the window's own factor too.
    let wanted = pixel / density;
    if scale.0 != wanted {
        scale.0 = wanted;
    }
    let least = ROOM * least_pixel_size(density, theme.text_height) / density;
    let limits = window.resize_constraints;
    if Vec2::new(limits.min_width, limits.min_height) != least {
        window.resize_constraints.min_width = least.x;
        window.resize_constraints.min_height = least.y;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The game's own.
    fn text() -> f32 {
        UiTheme::default().text_height
    }

    #[test]
    fn the_interface_grows_with_the_window() {
        let large = |x, y| pixel_size(Vec2::new(x, y), 1.0, InterfaceSize::Large, text());
        assert_eq!(large(1280.0, 720.0), 1.0);
        assert_eq!(large(1920.0, 1080.0), 1.5);
        assert_eq!(large(2560.0, 1440.0), 2.0);
        assert_eq!(large(3840.0, 2160.0), 3.0);
        // As much as the shorter way fits.
        assert_eq!(large(5120.0, 1440.0), 2.0);
        let of = |size| pixel_size(Vec2::new(3840.0, 2160.0), 1.0, size, text());
        assert_eq!(of(InterfaceSize::Medium), 2.0);
        assert_eq!(of(InterfaceSize::Small), 1.5);
    }

    /// Text is never too small to read, in a tiny window, on a dense display
    /// or with the smallest interface.
    #[test]
    fn text_is_always_big_enough_to_read() {
        for (x, y) in [(640, 360), (1280, 720), (2560, 1600), (3024, 1964)] {
            for density in [1.0, 1.25, 1.5, 2.0, 3.0] {
                for size in InterfaceSize::ALL {
                    let window = UVec2::new(x, y).as_vec2();
                    let pixel = pixel_size(window, density, size, text());
                    // What's on a slot's badges is the smallest.
                    let shown = UiTheme::default().badge_height * pixel / density;
                    assert!(shown >= LEAST_TEXT, "{shown} in {window} at {density}");
                }
            }
        }
        // A laptop's full screen, two pixels to one: small is still smaller.
        let laptop = |size| pixel_size(Vec2::new(3024.0, 1964.0), 2.0, size, text());
        assert_eq!(laptop(InterfaceSize::Large), 2.0);
        assert_eq!(laptop(InterfaceSize::Small), 1.5);
        // Any smaller couldn't be read, so medium's no bigger.
        assert_eq!(laptop(InterfaceSize::Medium), 1.5);
    }

    /// The scale follows the window and the setting, on top of the
    /// window's own.
    #[test]
    fn the_scale_follows_the_window_and_the_setting() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, ScalePlugin))
            .init_resource::<PlayerSettings>();
        let mut window = Window::default();
        window.resolution.set_physical_resolution(3840, 2160);
        window.resolution.set_scale_factor_override(Some(2.0));
        app.world_mut().spawn((window, PrimaryWindow));
        app.update();
        assert_eq!(app.world().resource::<UiScale>().0, 1.5);
        let mut settings = app.world_mut().resource_mut::<PlayerSettings>();
        settings.0.interface_size = InterfaceSize::Medium;
        app.update();
        assert_eq!(app.world().resource::<UiScale>().0, 1.0);

        // Here the least size text may be decides, which goes by the
        // window's density.
        let mut windows = app.world_mut().query::<&mut Window>();
        let mut window = windows.single_mut(app.world_mut()).unwrap();
        window.resolution.set_physical_resolution(2560, 1440);
        let mut settings = app.world_mut().resource_mut::<PlayerSettings>();
        settings.0.interface_size = InterfaceSize::Small;
        app.update();
        assert_eq!(app.world().resource::<UiScale>().0, 0.75);
        // The window can't be made smaller than fits that.
        let window = windows.single(app.world()).unwrap();
        let limits = window.resize_constraints;
        assert_eq!((limits.min_width, limits.min_height), (960.0, 540.0));
    }
}
