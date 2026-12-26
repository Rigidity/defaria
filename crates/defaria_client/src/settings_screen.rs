//! The Settings screen, from the pause menu's **Settings** button, in the
//! frame every menu opens in: sliders for how loud things are and how far
//! the land is drawn, a choice of how big the interface is, and toggles.
//! They change the player's settings (`settings`) at once, and follow them.
//!
//! It's one of the pause menu's screens (`pause::FromPauseMenu`): the game
//! stays paused, and leaving it goes back there.

use bevy::{
    prelude::*,
    ui::Checked,
    ui_widgets::{Activate, SliderRange, SliderStep, SliderValue, ValueChange},
};

use crate::{
    controls_screen::spawn_controls_screen,
    frame::{FrameTitle, frame, frame_root},
    inventory_screen::screen::rule,
    pause::{FromPauseMenu, GoBack},
    profiler::{SavedText, save_button},
    session::GameState,
    settings::PlayerSettings,
    ui::{Prominent, UiTheme, UiWidgetSystems, button, set_toggle, slider, toggle},
};
use defaria_core::{
    far::MAX_LEVELS,
    settings::{InterfaceSize, RENDER_DISTANCES, Settings},
};

pub struct SettingsScreenPlugin;

impl Plugin for SettingsScreenPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<SettingsScreen>()
            .register_type::<Amount>()
            .register_type::<Switch>()
            .register_type::<SizeChoice>()
            .add_observer(slide)
            .add_observer(switch)
            .add_observer(choose_size)
            // Before the widgets are styled, so they show it this frame.
            .add_systems(PostUpdate, show_settings.before(UiWidgetSystems));
    }
}

/// How wide a row's name is, and what its slider's at.
const NAME_WIDTH: f32 = 96.0;
const AMOUNT_WIDTH: f32 = 68.0;

/// The Settings screen's root.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
#[require(FromPauseMenu)]
pub struct SettingsScreen;

/// A setting that's an amount: on its slider, and on the words saying how
/// much it is.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub enum Amount {
    Volume,
    Music,
    ViewDistance,
    DistantLand,
}

impl Amount {
    fn name(self) -> &'static str {
        match self {
            Self::Volume => "Volume",
            Self::Music => "Music",
            Self::ViewDistance => "View distance",
            Self::DistantLand => "Distant land",
        }
    }

    /// From the least to the most, and what its slider stops at.
    fn range(self) -> (SliderRange, f32) {
        let chunks = RENDER_DISTANCES;
        match self {
            Self::Volume | Self::Music => (SliderRange::new(0.0, 1.0), 0.05),
            Self::ViewDistance => (
                SliderRange::new(*chunks.start() as f32, *chunks.end() as f32),
                1.0,
            ),
            Self::DistantLand => (SliderRange::new(0.0, MAX_LEVELS as f32), 1.0),
        }
    }

    fn get(self, settings: &Settings) -> f32 {
        match self {
            Self::Volume => settings.volume,
            Self::Music => settings.music,
            Self::ViewDistance => settings.render_distance as f32,
            Self::DistantLand => settings.distant_land as f32,
        }
    }

    /// Sets it to the stop nearest `value`.
    fn set(self, settings: &mut Settings, value: f32) {
        let (range, step) = self.range();
        // Divided by the stops in one rather than multiplied by the step,
        // so it's the float nearest the stop, and saves as one.
        let value = range.clamp((value / step).round() / (1.0 / step));
        match self {
            Self::Volume => settings.volume = value,
            Self::Music => settings.music = value,
            Self::ViewDistance => settings.render_distance = value as i32,
            Self::DistantLand => settings.distant_land = value as u8,
        }
    }

    /// How much it is, for people.
    pub fn text(self, settings: &Settings) -> String {
        let value = self.get(settings);
        match self {
            _ if value == 0.0 => "Off".to_owned(),
            Self::Volume | Self::Music => format!("{}%", (value * 100.0).round()),
            Self::ViewDistance => format!("{value} chunks"),
            Self::DistantLand if value == 1.0 => "1 level".to_owned(),
            Self::DistantLand => format!("{value} levels"),
        }
    }
}

/// The words saying how much an [`Amount`] is.
#[derive(Component, Debug, Clone, Copy)]
pub struct AmountText;

/// A setting that's on or off, on its toggle.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub enum Switch {
    SwitchTools,
    /// The HUD's readouts (`readouts`).
    FrameRate,
    /// The frame profiler (`profiler`).
    Profiler,
    Coordinates,
    Direction,
    /// The HUD's minimap (`map::minimap`).
    Minimap,
    /// Waypoints in the world and on the minimap (`map::markers`).
    Waypoints,
}

impl Switch {
    /// What's on the screen while playing, from its top down.
    const ON_SCREEN: [Switch; 6] = [
        Self::Minimap,
        Self::Waypoints,
        Self::Coordinates,
        Self::Direction,
        Self::FrameRate,
        Self::Profiler,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::SwitchTools => "Switch to the right tool",
            Self::FrameRate => "Frames a second",
            Self::Profiler => "Frame profiler",
            Self::Coordinates => "Coordinates",
            Self::Direction => "Which way you face",
            Self::Minimap => "Minimap",
            Self::Waypoints => "Waypoints",
        }
    }

    fn of(self, settings: &mut Settings) -> &mut bool {
        match self {
            Self::SwitchTools => &mut settings.switch_tools,
            Self::FrameRate => &mut settings.show_frame_rate,
            Self::Profiler => &mut settings.show_profiler,
            Self::Coordinates => &mut settings.show_coordinates,
            Self::Direction => &mut settings.show_direction,
            Self::Minimap => &mut settings.show_minimap,
            Self::Waypoints => &mut settings.show_waypoints,
        }
    }
}

/// The button that makes the interface this size.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct SizeChoice(pub InterfaceSize);

fn size_name(size: InterfaceSize) -> &'static str {
    match size {
        InterfaceSize::Small => "Small",
        InterfaceSize::Medium => "Medium",
        InterfaceSize::Large => "Large",
    }
}

/// Opens the Settings screen, showing `settings`.
pub fn spawn_settings_screen(commands: &mut Commands, theme: &UiTheme, settings: &Settings) {
    let title = FrameTitle {
        name: "Settings".into(),
        back: true,
        close: "Esc".into(),
        ..default()
    };
    let left = |half: &mut ChildSpawnerCommands| {
        heading(half, theme, "Sound");
        amount_row(half, theme, Amount::Volume, settings);
        amount_row(half, theme, Amount::Music, settings);
        half.spawn(rule(theme));
        heading(half, theme, "Picture");
        amount_row(half, theme, Amount::ViewDistance, settings);
        note(half, theme, "Changes when you next open a world.");
        amount_row(half, theme, Amount::DistantLand, settings);
        half.spawn(rule(theme));
        heading(half, theme, "Interface size");
        half.spawn(Node {
            column_gap: px(8),
            ..default()
        })
        .with_children(|row| {
            for size in InterfaceSize::ALL {
                row.spawn((
                    Name::new(format!("{} interface", size_name(size))),
                    SizeChoice(size),
                    button(theme, size_name(size)),
                ));
            }
        });
    };
    let right = |half: &mut ChildSpawnerCommands| {
        heading(half, theme, "Playing");
        switch_row(half, theme, Switch::SwitchTools);
        note(
            half,
            theme,
            "Mining takes out the first tool on your hotbar that works.",
        );
        half.spawn(rule(theme));
        heading(half, theme, "On the screen");
        for switch in Switch::ON_SCREEN {
            switch_row(half, theme, switch);
        }
        // Where the profiler's recording went, once it's saved.
        half.spawn((
            SavedText,
            Text::default(),
            TextLayout::linebreak(LineBreak::WordOrCharacter),
            theme.text_font(),
            TextColor(theme.text_dim),
        ));
        half.spawn(Node {
            justify_content: JustifyContent::SpaceBetween,
            margin: UiRect::top(auto()),
            ..default()
        })
        .with_children(|row| {
            row.spawn((Name::new("Controls"), button(theme, "Controls")))
                .observe(open_controls);
            row.spawn((Name::new("Done"), Prominent, button(theme, "Done")))
                .observe(|_: On<Activate>, mut commands: Commands| commands.trigger(GoBack));
        });
    };
    commands
        .spawn((
            Name::new("Settings screen"),
            SettingsScreen,
            DespawnOnExit(GameState::Playing),
            frame_root(theme),
        ))
        .with_children(|root| frame(root, theme, title, (), left, right));
}

fn heading(half: &mut ChildSpawnerCommands, theme: &UiTheme, name: &str) {
    half.spawn((Text::new(name), theme.title_font(), TextColor(theme.text)));
}

/// A line on what the setting over it does.
fn note(half: &mut ChildSpawnerCommands, theme: &UiTheme, text: &str) {
    half.spawn((
        Text::new(text),
        theme.text_font(),
        TextColor(theme.text_dim),
    ));
}

fn row() -> Node {
    Node {
        align_items: AlignItems::Center,
        justify_content: JustifyContent::SpaceBetween,
        column_gap: px(12),
        min_height: px(28),
        ..default()
    }
}

fn amount_row(
    half: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    amount: Amount,
    settings: &Settings,
) {
    half.spawn(row()).with_children(|row| {
        row.spawn((
            Text::new(amount.name()),
            theme.text_font(),
            TextColor(theme.text),
            Node {
                width: px(NAME_WIDTH),
                flex_shrink: 0.0,
                ..default()
            },
        ));
        let (range, step) = amount.range();
        // Takes what the words leave.
        row.spawn(Node {
            flex_grow: 1.0,
            ..default()
        })
        .with_children(|space| {
            space.spawn((
                Name::new(amount.name()),
                amount,
                SliderStep(step),
                slider(theme, amount.get(settings), range, percent(100)),
            ));
        });
        row.spawn((
            amount,
            AmountText,
            Text::new(amount.text(settings)),
            TextLayout::justify(Justify::Right),
            theme.text_font(),
            TextColor(theme.text_dim),
            Node {
                width: px(AMOUNT_WIDTH),
                flex_shrink: 0.0,
                ..default()
            },
        ));
    });
}

fn switch_row(half: &mut ChildSpawnerCommands, theme: &UiTheme, switch: Switch) {
    half.spawn(row()).with_children(|row| {
        row.spawn((
            Text::new(switch.name()),
            theme.text_font(),
            TextColor(theme.text),
        ));
        row.spawn(Node {
            align_items: AlignItems::Center,
            column_gap: px(12),
            ..default()
        })
        .with_children(|end| {
            if switch == Switch::Profiler {
                end.spawn(save_button(theme));
            }
            end.spawn((Name::new(switch.name()), switch, toggle(theme)));
        });
    });
}

fn slide(
    change: On<ValueChange<f32>>,
    amounts: Query<&Amount>,
    mut settings: ResMut<PlayerSettings>,
) {
    let Ok(&amount) = amounts.get(change.source) else {
        return;
    };
    // Changed only as it passes a stop, since each change is saved.
    let mut changed = settings.0.clone();
    amount.set(&mut changed, change.value);
    settings.set_if_neq(PlayerSettings(changed));
}

fn switch(
    change: On<ValueChange<bool>>,
    switches: Query<&Switch>,
    mut settings: ResMut<PlayerSettings>,
) {
    if let Ok(switch) = switches.get(change.source) {
        *switch.of(&mut settings.0) = change.value;
    }
}

fn choose_size(
    pressed: On<Activate>,
    choices: Query<&SizeChoice>,
    mut settings: ResMut<PlayerSettings>,
) {
    if let Ok(&SizeChoice(size)) = choices.get(pressed.entity)
        && settings.0.interface_size != size
    {
        settings.0.interface_size = size;
    }
}

fn open_controls(
    _: On<Activate>,
    mut commands: Commands,
    theme: Res<UiTheme>,
    screens: Query<Entity, With<SettingsScreen>>,
) {
    // The new screen first, so no frame is without one (which would lock
    // the cursor) or unpaused.
    spawn_controls_screen(&mut commands, &theme);
    for screen in &screens {
        commands.entity(screen).try_despawn();
    }
}

/// Keeps the screen's widgets in step with the settings.
fn show_settings(
    mut commands: Commands,
    mut settings: ResMut<PlayerSettings>,
    opened: Query<(), Added<SettingsScreen>>,
    sliders: Query<(Entity, &Amount, &SliderValue)>,
    mut texts: Query<(&Amount, &mut Text), With<AmountText>>,
    switches: Query<(Entity, &Switch, Has<Checked>)>,
    choices: Query<(Entity, &SizeChoice, Has<Prominent>)>,
) {
    if !settings.is_changed() && opened.is_empty() {
        return;
    }
    let settings = &mut settings.bypass_change_detection().0;
    for (slider, amount, value) in &sliders {
        let wanted = amount.get(settings);
        if value.0 != wanted {
            commands.entity(slider).insert(SliderValue(wanted));
        }
    }
    for (amount, mut text) in &mut texts {
        text.set_if_neq(Text(amount.text(settings)));
    }
    for (toggle, switch, on) in &switches {
        set_toggle(&mut commands, toggle, *switch.of(settings), on);
    }
    for (button, choice, chosen) in &choices {
        match (choice.0 == settings.interface_size, chosen) {
            (true, false) => {
                commands.entity(button).insert(Prominent);
            }
            (false, true) => {
                commands.entity(button).remove::<Prominent>();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<UiTheme>()
            .init_resource::<PlayerSettings>()
            .add_plugins(SettingsScreenPlugin);
        let settings = Settings::default();
        let theme = UiTheme::default();
        spawn_settings_screen(&mut app.world_mut().commands(), &theme, &settings);
        app.update();
        app
    }

    fn settings(app: &App) -> &Settings {
        &app.world().resource::<PlayerSettings>().0
    }

    fn named(app: &mut App, name: &str) -> Entity {
        let mut names = app.world_mut().query::<(Entity, &Name)>();
        (names.iter(app.world()))
            .find(|(_, there)| there.as_str() == name)
            .unwrap()
            .0
    }

    fn slide_to(app: &mut App, amount: Amount, value: f32) -> String {
        let source = named(app, amount.name());
        app.world_mut().trigger(ValueChange {
            source,
            value,
            is_final: false,
        });
        app.update();
        let at = app.world().get::<SliderValue>(source).unwrap().0;
        assert_eq!(at, amount.get(settings(app)), "the slider follows");
        let world = app.world_mut();
        let mut texts = world.query_filtered::<(&Amount, &Text), With<AmountText>>();
        let (_, text) = (texts.iter(world)).find(|(a, _)| **a == amount).unwrap();
        text.0.clone()
    }

    /// Sliders stop at whole steps in range, and say what they're at.
    #[test]
    fn sliders_set_what_theyre_for() {
        let mut app = app();
        assert_eq!(slide_to(&mut app, Amount::Volume, 0.43), "45%");
        assert_eq!(settings(&app).volume, 0.45);
        assert_eq!(slide_to(&mut app, Amount::Music, 0.01), "Off");
        assert_eq!((settings(&app).music, settings(&app).volume), (0.0, 0.45));
        assert_eq!(slide_to(&mut app, Amount::DistantLand, 1.2), "1 level");
        assert_eq!(slide_to(&mut app, Amount::DistantLand, 99.0), "5 levels");
        assert_eq!(settings(&app).distant_land, MAX_LEVELS);
        assert_eq!(slide_to(&mut app, Amount::ViewDistance, 0.0), "6 chunks");
        assert_eq!(settings(&app).render_distance, 6);
    }

    /// Moving a slider within a step changes, and so saves, nothing.
    #[test]
    fn a_slider_within_a_step_changes_nothing() {
        let mut app = app();
        slide_to(&mut app, Amount::Volume, 0.5);
        let source = named(&mut app, "Volume");
        app.world_mut().trigger(ValueChange {
            source,
            value: 0.51_f32,
            is_final: false,
        });
        assert!(!app.world().is_resource_changed::<PlayerSettings>());
    }

    /// Each toggle shows what's set as it opens, and sets that alone.
    #[test]
    fn toggles_set_what_theyre_for() {
        let mut app = app();
        for switch in [Switch::SwitchTools].into_iter().chain(Switch::ON_SCREEN) {
            let toggle = named(&mut app, switch.name());
            let mut expected = settings(&app).clone();
            let was = *switch.of(&mut expected);
            let shown = |app: &App| app.world().entity(toggle).contains::<Checked>();
            assert_eq!(shown(&app), was, "{switch:?}");
            app.world_mut().trigger(ValueChange {
                source: toggle,
                value: !was,
                is_final: true,
            });
            app.update();
            *switch.of(&mut expected) = !was;
            assert_eq!(*settings(&app), expected);
            assert_eq!(shown(&app), !was, "{switch:?}");
        }
    }

    /// The sizes show which is set as it opens, and set it.
    #[test]
    fn sizes_set_the_interfaces() {
        let mut app = app();
        let [small, large] =
            ["Small interface", "Large interface"].map(|name| named(&mut app, name));
        let chosen = |app: &App, button: Entity| app.world().entity(button).contains::<Prominent>();
        assert!(chosen(&app, large) && !chosen(&app, small));
        app.world_mut().trigger(Activate { entity: small });
        app.update();
        assert_eq!(settings(&app).interface_size, InterfaceSize::Small);
        assert!(chosen(&app, small) && !chosen(&app, large));
    }
}
