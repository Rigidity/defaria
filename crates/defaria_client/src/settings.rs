//! The player's settings (`defaria_core::settings`), read from the data
//! folder as the game starts and written back whenever they change, and
//! the controls that change them: the volume, on the pause menu.

use bevy::{
    picking::{events::PointerClick, pointer::PointerButton},
    prelude::*,
};

use crate::ui::{UiTheme, button};
use defaria_core::{save::DataFolder, settings::Settings};

/// How much each press of the volume buttons changes it.
pub const VOLUME_STEP: f32 = 0.1;

pub struct SettingsPlugin;

impl Plugin for SettingsPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<VolumeLabel>()
            .register_type::<PlayerSettings>()
            .init_resource::<PlayerSettings>()
            .add_systems(PreStartup, load_settings)
            .add_systems(
                Update,
                (save_settings, show_the_volume).run_if(resource_changed::<PlayerSettings>),
            );
    }
}

/// The player's settings.
#[derive(Resource, Reflect, Debug, Clone, Copy, Default, PartialEq)]
#[reflect(Resource)]
pub struct PlayerSettings(pub Settings);

/// The text showing the volume.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct VolumeLabel;

fn load_settings(folder: Option<Res<DataFolder>>, mut settings: ResMut<PlayerSettings>) {
    let Some(folder) = folder else {
        return;
    };
    let (loaded, error) = Settings::load(&folder.0);
    if let Some(error) = error {
        warn!("{error}; using the default settings");
    }
    // Loading isn't a change to save.
    *settings.bypass_change_detection() = PlayerSettings(loaded);
}

fn save_settings(folder: Option<Res<DataFolder>>, settings: Res<PlayerSettings>) {
    if settings.is_added() {
        return;
    }
    if let Some(folder) = folder
        && let Err(error) = settings.0.save(&folder.0)
    {
        warn!("couldn't save the settings: {error}");
    }
}

/// The volume as the pause menu shows it: `Volume 80%`.
pub fn volume_text(volume: f32) -> String {
    format!("Volume {}%", (volume * 100.0).round() as u32)
}

/// The volume one step up (`steps` 1) or down (-1), kept in range and on
/// whole steps.
pub fn step_volume(volume: f32, steps: i32) -> f32 {
    let tenths = (volume / VOLUME_STEP).round() as i32 + steps;
    // Divided rather than multiplied, so it's the float nearest the
    // tenth, and saves as one.
    (tenths as f32 / (1.0 / VOLUME_STEP)).clamp(0.0, 1.0)
}

/// A row of the volume, with buttons turning it down and up, for a menu.
pub fn volume_row(panel: &mut ChildSpawnerCommands, theme: &UiTheme, volume: f32) {
    panel
        .spawn(Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::SpaceBetween,
            column_gap: px(8),
            ..default()
        })
        .with_children(|row| {
            row.spawn((Name::new("Quieter"), button(theme, "-")))
                .observe(turn_volume(-1));
            row.spawn((
                VolumeLabel,
                Text::new(volume_text(volume)),
                theme.text_font(),
                TextColor(theme.text),
            ));
            row.spawn((Name::new("Louder"), button(theme, "+")))
                .observe(turn_volume(1));
        });
}

fn turn_volume(steps: i32) -> impl Fn(On<PointerClick>, ResMut<PlayerSettings>) {
    move |click: On<PointerClick>, mut settings: ResMut<PlayerSettings>| {
        if click.button == PointerButton::Primary {
            settings.0.volume = step_volume(settings.0.volume, steps);
        }
    }
}

fn show_the_volume(settings: Res<PlayerSettings>, mut labels: Query<&mut Text, With<VolumeLabel>>) {
    for mut text in &mut labels {
        text.0 = volume_text(settings.0.volume);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_volume_steps_in_tenths_and_stays_in_range() {
        assert_eq!(step_volume(0.8, 1), 0.9);
        assert_eq!(step_volume(1.0, 1), 1.0);
        assert_eq!(step_volume(0.0, -1), 0.0);
        assert_eq!(step_volume(0.33, -1), 0.2);
        assert_eq!(volume_text(0.8), "Volume 80%");
        assert_eq!(volume_text(0.9), "Volume 90%");
    }

    /// The volume row's buttons turn it down and up a step, and its label
    /// follows.
    #[test]
    fn the_buttons_turn_the_volume() {
        use bevy::{
            camera::NormalizedRenderTarget,
            picking::{
                backend::HitData,
                events::Pointer,
                pointer::{Location, PointerId},
            },
        };
        let mut app = App::new();
        app.add_plugins(MinimalPlugins).add_plugins(SettingsPlugin);
        app.world_mut()
            .commands()
            .spawn(Node::default())
            .with_children(|panel| {
                volume_row(panel, &UiTheme::default(), 0.8);
            });
        app.update();
        let named = |app: &mut App, name: &str| {
            let mut names = app.world_mut().query::<(Entity, &Name)>();
            names
                .iter(app.world())
                .find(|(_, n)| n.as_str() == name)
                .unwrap()
                .0
        };
        let click = |app: &mut App, entity: Entity, button: PointerButton| {
            app.world_mut().trigger(PointerClick {
                entity,
                pointer: Pointer::new(
                    PointerId::Mouse,
                    Location {
                        target: NormalizedRenderTarget::None {
                            width: 1280,
                            height: 720,
                        },
                        position: Vec2::ZERO,
                    },
                ),
                button,
                hit: HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
                duration: std::time::Duration::ZERO,
                count: 1,
            });
            app.update();
        };
        let volume = |app: &App| app.world().resource::<PlayerSettings>().0.volume;
        let louder = named(&mut app, "Louder");
        let quieter = named(&mut app, "Quieter");
        click(&mut app, louder, PointerButton::Primary);
        assert_eq!(volume(&app), 0.9);
        // Only the left button.
        click(&mut app, louder, PointerButton::Secondary);
        assert_eq!(volume(&app), 0.9);
        for _ in 0..3 {
            click(&mut app, quieter, PointerButton::Primary);
        }
        assert_eq!(volume(&app), 0.6);
        let mut labels = app.world_mut().query_filtered::<&Text, With<VolumeLabel>>();
        assert_eq!(labels.single(app.world()).unwrap().0, "Volume 60%");
    }

    /// Starting without a settings file writes none: only a change does.
    #[test]
    fn starting_writes_no_settings() {
        let folder = defaria_core::testing::temp_folder("client-settings-none");
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(DataFolder(folder.clone()))
            .add_plugins(SettingsPlugin);
        app.update();
        app.update();
        assert!(!folder.join(defaria_core::settings::SETTINGS_FILE).exists());
    }

    /// Settings come from the data folder at startup, and a change is
    /// saved there.
    #[test]
    fn settings_load_and_save_in_the_data_folder() {
        let folder = defaria_core::testing::temp_folder("client-settings");
        Settings { volume: 0.3 }.save(&folder).unwrap();
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(DataFolder(folder.clone()))
            .add_plugins(SettingsPlugin);
        app.update();
        assert_eq!(app.world().resource::<PlayerSettings>().0.volume, 0.3);
        app.world_mut().resource_mut::<PlayerSettings>().0.volume = 0.6;
        app.update();
        assert_eq!(Settings::load(&folder).0.volume, 0.6);
    }
}
