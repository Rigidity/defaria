//! The player's settings (`defaria_core::settings`), read from the data
//! folder as the game starts and written back whenever they change. The
//! Settings screen changes them (`settings_screen`).

use bevy::prelude::*;

use defaria_core::{save::DataFolder, settings::Settings};

pub struct SettingsPlugin;

impl Plugin for SettingsPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<PlayerSettings>()
            .init_resource::<PlayerSettings>()
            .add_systems(PreStartup, load_settings)
            .add_systems(
                Update,
                save_settings.run_if(resource_changed::<PlayerSettings>),
            );
    }
}

/// The player's settings.
#[derive(Resource, Reflect, Debug, Clone, Default, PartialEq)]
#[reflect(Resource)]
pub struct PlayerSettings(pub Settings);

fn load_settings(folder: Option<Res<DataFolder>>, mut settings: ResMut<PlayerSettings>) {
    let Some(folder) = folder else {
        return;
    };
    let (loaded, error) = Settings::load(&folder.0);
    if let Some(error) = error {
        warn!("{error}");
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

#[cfg(test)]
mod tests {
    use super::*;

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
        Settings {
            volume: 0.3,
            ..default()
        }
        .save(&folder)
        .unwrap();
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
