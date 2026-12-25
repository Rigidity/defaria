//! How big the interface is: it grows with the window, so it takes up
//! about the same share of it on any screen, and the player may have it
//! smaller ([`InterfaceSize`], in the settings).
//!
//! Screens are laid out to fit in [`ROOM`]. The scale is the most that
//! leaves that much, in steps of half a pixel of the screen for each of
//! the UI's, so the pixel font stays even: whole steps are exact, and half
//! ones close to it.

use bevy::{prelude::*, window::PrimaryWindow};
use defaria_core::settings::InterfaceSize;

use crate::settings::PlayerSettings;

pub struct ScalePlugin;

impl Plugin for ScalePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<UiScale>()
            .add_systems(PreUpdate, scale_with_the_window);
    }
}

/// The least room screens are laid out in, in the UI's pixels.
pub const ROOM: Vec2 = Vec2::new(1280.0, 720.0);

/// Steps a scale goes in, for each of the screen's pixels.
const STEPS: f32 = 2.0;

/// How many of the screen's pixels one of the UI's takes, in a window
/// `physical` of them big. Never less than one, even where that's more
/// than fits.
pub fn pixel_size(physical: Vec2, size: InterfaceSize) -> f32 {
    let fits = (physical / ROOM).min_element();
    let share = match size {
        InterfaceSize::Large => 1.0,
        InterfaceSize::Medium => 0.75,
        InterfaceSize::Small => 0.5,
    };
    ((fits * share * STEPS).floor() / STEPS).max(1.0)
}

fn scale_with_the_window(
    window: Option<Single<&Window, With<PrimaryWindow>>>,
    settings: Option<Res<PlayerSettings>>,
    mut scale: ResMut<UiScale>,
) {
    let Some(window) = window else {
        return;
    };
    let size = settings.map_or_else(InterfaceSize::default, |s| s.0.interface_size);
    let pixel = pixel_size(window.physical_size().as_vec2(), size);
    // Bevy scales the UI by the window's own factor too.
    let wanted = pixel / window.scale_factor();
    if scale.0 != wanted {
        scale.0 = wanted;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_interface_grows_with_the_window() {
        let large = |x, y| pixel_size(Vec2::new(x, y), InterfaceSize::Large);
        assert_eq!(large(1280.0, 720.0), 1.0);
        assert_eq!(large(1920.0, 1080.0), 1.5);
        assert_eq!(large(2560.0, 1440.0), 2.0);
        assert_eq!(large(3840.0, 2160.0), 3.0);
        // As much as the shorter way fits.
        assert_eq!(large(5120.0, 1440.0), 2.0);
        // Not blurred away in a tiny window.
        assert_eq!(large(640.0, 360.0), 1.0);
        let of = |size| pixel_size(Vec2::new(3840.0, 2160.0), size);
        assert_eq!(of(InterfaceSize::Medium), 2.0);
        assert_eq!(of(InterfaceSize::Small), 1.5);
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
    }
}
