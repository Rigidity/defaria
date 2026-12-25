//! The player's settings (`defaria_core::settings`), read from the data
//! folder as the game starts and written back whenever they change, and
//! the controls that change them: the volume, the music's, distant land,
//! the interface's size and what's on or off ([`ToggleButton`]), on the
//! pause menu.

use bevy::{
    picking::{events::PointerClick, pointer::PointerButton},
    prelude::*,
};

use crate::ui::{UiTheme, button};
use defaria_core::{
    far::MAX_LEVELS,
    save::DataFolder,
    settings::{InterfaceSize, Settings},
};

/// How much each press of the volume buttons changes it.
pub const VOLUME_STEP: f32 = 0.1;

pub struct SettingsPlugin;

impl Plugin for SettingsPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<VolumeLabel>()
            .register_type::<MusicLabel>()
            .register_type::<DistantLandLabel>()
            .register_type::<InterfaceSizeLabel>()
            .register_type::<ToggleButton>()
            .register_type::<PlayerSettings>()
            .init_resource::<PlayerSettings>()
            .add_systems(PreStartup, load_settings)
            .add_systems(
                Update,
                (
                    save_settings,
                    show_the_volume,
                    show_the_music,
                    show_distant_land,
                    show_interface_size,
                    show_toggles,
                )
                    .run_if(resource_changed::<PlayerSettings>),
            );
    }
}

/// The player's settings.
#[derive(Resource, Reflect, Debug, Clone, Default, PartialEq)]
#[reflect(Resource)]
pub struct PlayerSettings(pub Settings);

/// The text showing the volume.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct VolumeLabel;

/// The text showing the music's volume.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct MusicLabel;

/// The text showing how many levels of distant land are drawn.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct DistantLandLabel;

/// The text showing how big the interface is.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct InterfaceSizeLabel;

/// The button of a setting that's on or off, which it shows and turns.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub enum ToggleButton {
    /// Whether mining switches to a tool that works.
    SwitchTools,
    /// The HUD's readouts (`readouts`).
    FrameRate,
    Coordinates,
    Direction,
    /// The HUD's minimap (`map::minimap`).
    Minimap,
    /// Waypoints in the world and on the minimap (`map::markers`).
    Waypoints,
}

impl ToggleButton {
    /// Every one, in the order the pause menu has them.
    pub const ALL: [ToggleButton; 6] = [
        ToggleButton::SwitchTools,
        ToggleButton::FrameRate,
        ToggleButton::Coordinates,
        ToggleButton::Direction,
        ToggleButton::Minimap,
        ToggleButton::Waypoints,
    ];

    /// What it's called on the button, and by its [`Name`].
    pub fn name(self) -> &'static str {
        match self {
            ToggleButton::SwitchTools => "Auto-switch tools",
            ToggleButton::FrameRate => "Show FPS",
            ToggleButton::Coordinates => "Show coordinates",
            ToggleButton::Direction => "Show direction",
            ToggleButton::Minimap => "Show minimap",
            ToggleButton::Waypoints => "Show waypoints",
        }
    }

    /// The setting it turns.
    pub fn setting(self, settings: &mut Settings) -> &mut bool {
        match self {
            ToggleButton::SwitchTools => &mut settings.switch_tools,
            ToggleButton::FrameRate => &mut settings.show_frame_rate,
            ToggleButton::Coordinates => &mut settings.show_coordinates,
            ToggleButton::Direction => &mut settings.show_direction,
            ToggleButton::Minimap => &mut settings.show_minimap,
            ToggleButton::Waypoints => &mut settings.show_waypoints,
        }
    }

    /// What the button says: `Auto-switch tools: on`.
    pub fn text(self, settings: &Settings) -> String {
        let on = *self.setting(&mut settings.clone());
        format!("{}: {}", self.name(), if on { "on" } else { "off" })
    }
}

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
    let label = (VolumeLabel, Text::new(volume_text(volume)));
    stepper_row(panel, theme, ["Quieter", "Louder"], label, turn_volume);
}

/// The music's volume as the pause menu shows it: `Music 50%`, or
/// `Music off`.
pub fn music_text(music: f32) -> String {
    match (music * 100.0).round() as u32 {
        0 => "Music off".into(),
        percent => format!("Music {percent}%"),
    }
}

/// A row of the music's volume, with buttons turning it down and up,
/// for a menu.
pub fn music_row(panel: &mut ChildSpawnerCommands, theme: &UiTheme, music: f32) {
    let label = (MusicLabel, Text::new(music_text(music)));
    stepper_row(
        panel,
        theme,
        ["Quieter music", "Louder music"],
        label,
        turn_music,
    );
}

/// A row of how many levels of distant land are drawn, with buttons for
/// fewer and more, for a menu.
pub fn distant_land_row(panel: &mut ChildSpawnerCommands, theme: &UiTheme, levels: u8) {
    let label = (DistantLandLabel, Text::new(distant_land_text(levels)));
    stepper_row(
        panel,
        theme,
        ["Nearer", "Further"],
        label,
        step_distant_land,
    );
}

/// Distant land as the pause menu shows it: `Distant land off`, or how
/// many levels.
pub fn distant_land_text(levels: u8) -> String {
    match levels {
        0 => "Distant land off".into(),
        levels => format!("Distant land {levels}"),
    }
}

/// A row of how big the interface is, with buttons for smaller and
/// bigger, for a menu.
pub fn interface_size_row(panel: &mut ChildSpawnerCommands, theme: &UiTheme, size: InterfaceSize) {
    let label = (InterfaceSizeLabel, Text::new(interface_size_text(size)));
    let names = ["Smaller interface", "Bigger interface"];
    stepper_row(panel, theme, names, label, step_interface_size);
}

/// The interface's size as the pause menu shows it: `Interface large`.
pub fn interface_size_text(size: InterfaceSize) -> String {
    let size = match size {
        InterfaceSize::Small => "small",
        InterfaceSize::Medium => "medium",
        InterfaceSize::Large => "large",
    };
    format!("Interface {size}")
}

/// Every setting that's on or off, as buttons two to a row, so they stay
/// short enough for a small window.
pub fn toggle_rows(panel: &mut ChildSpawnerCommands, theme: &UiTheme, settings: &Settings) {
    panel
        .spawn(Node {
            display: Display::Grid,
            grid_template_columns: RepeatedGridTrack::flex(2, 1.0),
            column_gap: px(10),
            row_gap: px(10),
            ..default()
        })
        .with_children(|rows| {
            for toggle in ToggleButton::ALL {
                toggle_button(rows, theme, toggle, settings);
            }
        });
}

/// A button showing whether a setting is on, which turns it on and off,
/// for a menu.
fn toggle_button(
    panel: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    toggle: ToggleButton,
    settings: &Settings,
) {
    panel
        .spawn((
            Name::new(toggle.name()),
            toggle,
            button(theme, toggle.text(settings)),
        ))
        .observe(
            move |click: On<PointerClick>, mut settings: ResMut<PlayerSettings>| {
                if click.button == PointerButton::Primary {
                    let on = toggle.setting(&mut settings.0);
                    *on = !*on;
                }
            },
        );
}

/// A row of a setting: its `label` between a button named `names[0]`
/// that steps it down (`step(settings, -1)`) and one named `names[1]`
/// that steps it up (`step(settings, 1)`), on the left button.
fn stepper_row(
    panel: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    names: [&'static str; 2],
    label: impl Bundle,
    step: fn(&mut Settings, i32),
) {
    let on_click = move |steps: i32| {
        move |click: On<PointerClick>, mut settings: ResMut<PlayerSettings>| {
            if click.button == PointerButton::Primary {
                step(&mut settings.0, steps);
            }
        }
    };
    panel
        .spawn(Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::SpaceBetween,
            column_gap: px(8),
            ..default()
        })
        .with_children(|row| {
            row.spawn((Name::new(names[0]), button(theme, "-")))
                .observe(on_click(-1));
            row.spawn((label, theme.text_font(), TextColor(theme.text)));
            row.spawn((Name::new(names[1]), button(theme, "+")))
                .observe(on_click(1));
        });
}

fn turn_volume(settings: &mut Settings, steps: i32) {
    settings.volume = step_volume(settings.volume, steps);
}

fn turn_music(settings: &mut Settings, steps: i32) {
    settings.music = step_volume(settings.music, steps);
}

fn show_the_music(settings: Res<PlayerSettings>, mut labels: Query<&mut Text, With<MusicLabel>>) {
    for mut text in &mut labels {
        text.0 = music_text(settings.0.music);
    }
}

fn step_distant_land(settings: &mut Settings, steps: i32) {
    let levels = (settings.distant_land as i32 + steps).clamp(0, MAX_LEVELS as i32);
    settings.distant_land = levels as u8;
}

fn show_distant_land(
    settings: Res<PlayerSettings>,
    mut labels: Query<&mut Text, With<DistantLandLabel>>,
) {
    for mut text in &mut labels {
        text.0 = distant_land_text(settings.0.distant_land);
    }
}

fn step_interface_size(settings: &mut Settings, steps: i32) {
    let all = InterfaceSize::ALL;
    let at = all.iter().position(|&size| size == settings.interface_size);
    let to = at.unwrap_or_default() as i32 + steps;
    settings.interface_size = all[to.clamp(0, all.len() as i32 - 1) as usize];
}

fn show_interface_size(
    settings: Res<PlayerSettings>,
    mut labels: Query<&mut Text, With<InterfaceSizeLabel>>,
) {
    for mut text in &mut labels {
        text.0 = interface_size_text(settings.0.interface_size);
    }
}

fn show_toggles(
    settings: Res<PlayerSettings>,
    buttons: Query<(&ToggleButton, &Children)>,
    mut labels: Query<&mut Text>,
) {
    for (toggle, children) in &buttons {
        if let Ok(mut text) = labels.get_mut(children[0]) {
            text.0 = toggle.text(&settings.0);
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

    /// The volume row's buttons turn it down and up a step, and the
    /// distant land row's give a level fewer or more, in range; their
    /// labels follow; and the music's.
    #[test]
    fn the_buttons_turn_the_volume_and_distant_land() {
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
                music_row(panel, &UiTheme::default(), 0.5);
                distant_land_row(panel, &UiTheme::default(), 0);
                interface_size_row(panel, &UiTheme::default(), InterfaceSize::Large);
                toggle_rows(panel, &UiTheme::default(), &Settings::default());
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
        let levels = |app: &App| app.world().resource::<PlayerSettings>().0.distant_land;
        let further = named(&mut app, "Further");
        let nearer = named(&mut app, "Nearer");
        let mut label = app
            .world_mut()
            .query_filtered::<&Text, With<DistantLandLabel>>();
        assert_eq!(label.single(app.world()).unwrap().0, "Distant land off");
        click(&mut app, nearer, PointerButton::Primary);
        assert_eq!(levels(&app), 0);
        for _ in 0..(MAX_LEVELS + 2) {
            click(&mut app, further, PointerButton::Primary);
        }
        assert_eq!(levels(&app), MAX_LEVELS);
        click(&mut app, nearer, PointerButton::Primary);
        let fewer = MAX_LEVELS - 1;
        assert_eq!(levels(&app), fewer);
        let text = format!("Distant land {fewer}");
        assert_eq!(label.single(app.world()).unwrap().0, text);

        // The music's, apart from the volume, down to off.
        let music = |app: &App| app.world().resource::<PlayerSettings>().0.music;
        let louder_music = named(&mut app, "Louder music");
        let quieter_music = named(&mut app, "Quieter music");
        click(&mut app, louder_music, PointerButton::Primary);
        assert_eq!((music(&app), volume(&app)), (0.6, 0.6));
        for _ in 0..8 {
            click(&mut app, quieter_music, PointerButton::Primary);
        }
        assert_eq!(music(&app), 0.0);
        let mut label = app.world_mut().query_filtered::<&Text, With<MusicLabel>>();
        assert_eq!(label.single(app.world()).unwrap().0, "Music off");

        // The interface's size, smaller and back, and no further.
        let smaller = named(&mut app, "Smaller interface");
        let bigger = named(&mut app, "Bigger interface");
        let sizes = [
            (bigger, InterfaceSize::Large),
            (smaller, InterfaceSize::Medium),
            (smaller, InterfaceSize::Small),
            (smaller, InterfaceSize::Small),
            (bigger, InterfaceSize::Medium),
        ];
        for (button, size) in sizes {
            click(&mut app, button, PointerButton::Primary);
            let settings = app.world().resource::<PlayerSettings>();
            assert_eq!(settings.0.interface_size, size);
        }
        let mut label = app
            .world_mut()
            .query_filtered::<&Text, With<InterfaceSizeLabel>>();
        assert_eq!(label.single(app.world()).unwrap().0, "Interface medium");

        // Each toggle turns its own setting, and says so.
        for toggle in ToggleButton::ALL {
            let button = named(&mut app, toggle.name());
            let mut expected = app.world().resource::<PlayerSettings>().0.clone();
            for _ in 0..2 {
                let on = toggle.setting(&mut expected);
                *on = !*on;
                let says = format!("{}: {}", toggle.name(), if *on { "on" } else { "off" });
                click(&mut app, button, PointerButton::Primary);
                assert_eq!(app.world().resource::<PlayerSettings>().0, expected);
                let label = app.world().get::<Children>(button).unwrap()[0];
                assert_eq!(app.world().get::<Text>(label).unwrap().0, says);
            }
        }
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
