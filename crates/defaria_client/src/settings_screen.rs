//! The Settings screen, from the pause menu's and the main menu's
//! **Settings** buttons, in the frame every menu opens in: groups of
//! settings to pick from on the left ([`Group`]), and the picked one's on
//! the right, as sliders ([`Amount`]), toggles ([`Switch`]) and choices
//! ([`Choice`]). They change the player's settings (`settings`) at once,
//! and follow them. What the pointer's on is explained under the groups,
//! over a button that puts the group's settings back as they were at first.
//!
//! A new setting goes in one of those three, with what it does
//! (`about`), and in its group's [`Group::rows`].
//!
//! It's one of the screens menus open (`pause::SubMenu`): playing, the game
//! stays paused, and leaving it goes back to the menu it's from. The key
//! bindings are a screen of their own (`controls_screen`).

use bevy::{
    ecs::system::SystemParam,
    picking::{events::PointerClick, hover::Hovered, pointer::PointerButton},
    prelude::*,
    ui::{Checked, InteractionDisabled},
    ui_widgets::{Activate, SliderRange, SliderStep, SliderValue, ValueChange},
};

use crate::{
    controls_screen::spawn_controls_screen,
    frame::{FrameTitle, dim_label, frame, frame_root},
    pause::{FromSettings, SubMenu},
    profiler::{SavedText, save_button},
    session::GameState,
    settings::PlayerSettings,
    ui::{
        PickRow, Prominent, UiTheme, UiWidgetSystems, button, pick_row, scroll_panel,
        set_prominent, set_toggle, slider, toggle,
    },
};
use defaria_core::{
    far::MAX_LEVELS,
    settings::{
        BRIGHTNESSES, FIELDS_OF_VIEW, FRAME_RATE_LIMITS, InterfaceSize, MOUSE_SENSITIVITIES,
        RENDER_DISTANCES, SIMULATION_DISTANCES, Settings, ToolSwitch, WindowKind,
    },
};

pub struct SettingsScreenPlugin;

impl Plugin for SettingsScreenPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<SettingsScreen>()
            .register_type::<Group>()
            .register_type::<Amount>()
            .register_type::<Switch>()
            .register_type::<Choice>()
            .init_resource::<PickedGroup>()
            .add_observer(slide)
            .add_observer(switch)
            .add_observer(choose)
            // Before the widgets are styled, so they show it this frame.
            .add_systems(
                PostUpdate,
                (show_group, (show_settings, enable_reset, explain))
                    .chain()
                    .before(UiWidgetSystems),
            );
    }
}

/// How wide a slider's name is, and what it's at.
const NAME_WIDTH: f32 = 136.0;
const AMOUNT_WIDTH: f32 = 84.0;
/// How tall a row is, and what's between it and the next.
const ROW_HEIGHT: f32 = 36.0;
const ROW_GAP: f32 = 4.0;
/// How many lines explain a setting at most.
const ABOUT_LINES: u32 = 5;

/// How much past the highest frame rate limit its slider ends, where there's
/// none.
const NO_LIMIT_AFTER: u32 = 10;

/// The Settings screen's root.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
#[require(SubMenu)]
pub struct SettingsScreen;

/// The settings that are on the screen together.
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[reflect(Component)]
pub enum Group {
    #[default]
    Video,
    Sound,
    Controls,
    Interface,
    /// What may make some players unwell.
    Accessibility,
    Debugging,
}

/// The group that's on the screen: the one the player last picked, while
/// the game runs.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PickedGroup(pub Group);

/// A line of a group's settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Amount(Amount),
    Switch(Switch),
    /// A name, and a button for each of its choices.
    Choices(&'static str, &'static [Choice]),
    /// The button that opens the Controls screen.
    Bindings,
}

impl Group {
    pub const ALL: [Group; 6] = [
        Self::Video,
        Self::Sound,
        Self::Controls,
        Self::Interface,
        Self::Accessibility,
        Self::Debugging,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Video => "Video",
            Self::Sound => "Sound",
            Self::Controls => "Controls",
            Self::Interface => "Interface",
            Self::Accessibility => "Accessibility",
            Self::Debugging => "Debugging",
        }
    }

    fn rows(self) -> &'static [Row] {
        match self {
            Self::Video => &[
                Row::Choices(
                    "Window",
                    &[
                        Choice::Window(WindowKind::Windowed),
                        Choice::Window(WindowKind::Fullscreen),
                    ],
                ),
                Row::Switch(Switch::Vsync),
                Row::Amount(Amount::FrameRateLimit),
                Row::Amount(Amount::Brightness),
                Row::Amount(Amount::FieldOfView),
                Row::Amount(Amount::ViewDistance),
                Row::Amount(Amount::DistantLand),
                Row::Amount(Amount::SimulationDistance),
                Row::Switch(Switch::SmoothEdges),
            ],
            Self::Sound => &[Row::Amount(Amount::Volume), Row::Amount(Amount::Music)],
            Self::Controls => &[
                Row::Amount(Amount::MouseSensitivity),
                Row::Switch(Switch::InvertMouse),
                Row::Bindings,
                Row::Choices(
                    "Auto switch",
                    &[
                        Choice::Tool(ToolSwitch::ToolsOnly),
                        Choice::Tool(ToolSwitch::Always),
                        Choice::Tool(ToolSwitch::Never),
                    ],
                ),
            ],
            Self::Interface => &[
                Row::Choices(
                    "Interface size",
                    &[
                        Choice::Size(InterfaceSize::Small),
                        Choice::Size(InterfaceSize::Medium),
                        Choice::Size(InterfaceSize::Large),
                    ],
                ),
                Row::Switch(Switch::Minimap),
                Row::Switch(Switch::Waypoints),
                Row::Switch(Switch::Coordinates),
                Row::Switch(Switch::Direction),
                Row::Switch(Switch::LookedAt),
            ],
            Self::Accessibility => &[
                Row::Amount(Amount::SpeedWidening),
                Row::Amount(Amount::ViewBob),
                Row::Amount(Amount::ScreenFlashes),
            ],
            Self::Debugging => &[
                Row::Switch(Switch::FrameRate),
                Row::Switch(Switch::Profiler),
            ],
        }
    }

    /// Puts its settings back as they are for a new player.
    fn reset(self, settings: &mut Settings) {
        let mut first = Settings::default();
        for row in self.rows() {
            match *row {
                Row::Amount(amount) => amount.set(settings, amount.get(&first)),
                Row::Switch(switch) => *switch.of(settings) = *switch.of(&mut first),
                Row::Choices(_, choices) => {
                    if let Some(choice) = choices.iter().find(|choice| choice.is_on(&first)) {
                        choice.set(settings);
                    }
                }
                // Theirs is on their own screen.
                Row::Bindings => {}
            }
        }
    }
}

impl Row {
    /// What it's for, in a sentence or two.
    fn about(self) -> &'static str {
        match self {
            Self::Amount(amount) => amount.about(),
            Self::Switch(switch) => switch.about(),
            Self::Choices(_, choices) => choices[0].about(),
            Self::Bindings => "Which key or button does what.",
        }
    }
}

/// A setting that's an amount: on its slider, and on the words saying how
/// much it is.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub enum Amount {
    Volume,
    Music,
    FrameRateLimit,
    Brightness,
    FieldOfView,
    SpeedWidening,
    ViewBob,
    ScreenFlashes,
    MouseSensitivity,
    ViewDistance,
    DistantLand,
    SimulationDistance,
}

impl Amount {
    fn name(self) -> &'static str {
        match self {
            Self::Volume => "Volume",
            Self::Music => "Music",
            Self::FrameRateLimit => "Frame limit",
            Self::Brightness => "Brightness",
            Self::FieldOfView => "Field of view",
            Self::SpeedWidening => "Wider at speed",
            Self::ViewBob => "View bobbing",
            Self::ScreenFlashes => "Screen flashes",
            Self::MouseSensitivity => "Sensitivity",
            Self::ViewDistance => "View distance",
            Self::DistantLand => "Distant land",
            Self::SimulationDistance => "Active distance",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Self::Volume => "How loud everything is.",
            Self::Music => "How loud the music is, beside the rest.",
            Self::FrameRateLimit => {
                "The most frames drawn a second. \
                 Fewer keep the computer cooler and its battery going longer."
            }
            Self::Brightness => "How bright the world is. Menus stay as they are.",
            Self::FieldOfView => "How much of the world you see at once, up and down.",
            Self::SpeedWidening => {
                "How much wider the view gets while you sprint or fly. \
                 Turn it down if it makes you queasy."
            }
            Self::ViewBob => {
                "How much the view sways as you walk. \
                 Turn it down if it makes you queasy."
            }
            Self::ScreenFlashes => {
                "How strongly the screen flashes when you're hurt \
                 or running low on something."
            }
            Self::MouseSensitivity => {
                "How far you turn as the mouse moves. \
                 A trackpad may want it higher."
            }
            Self::ViewDistance => {
                "How far out the land is drawn in full, in worlds of your own. \
                 Further takes more of the computer."
            }
            Self::DistantLand => {
                "How far the land goes on past that, less and less finely. \
                 Each level is twice as far again."
            }
            Self::SimulationDistance => {
                "How far out machines run and fluid flows, in worlds of your own. \
                 No further than the view distance."
            }
        }
    }

    /// From the least to the most, and what its slider stops at.
    fn range(self) -> (SliderRange, f32) {
        let chunks = RENDER_DISTANCES;
        match self {
            Self::Volume
            | Self::Music
            | Self::SpeedWidening
            | Self::ViewBob
            | Self::ScreenFlashes => (SliderRange::new(0.0, 1.0), 0.05),
            Self::FrameRateLimit => {
                let limits = FRAME_RATE_LIMITS;
                let none = *limits.end() + NO_LIMIT_AFTER;
                (SliderRange::new(*limits.start() as f32, none as f32), 10.0)
            }
            Self::Brightness => {
                let times = BRIGHTNESSES;
                (SliderRange::new(*times.start(), *times.end()), 0.05)
            }
            Self::SimulationDistance => {
                let chunks = SIMULATION_DISTANCES;
                (
                    SliderRange::new(*chunks.start() as f32, *chunks.end() as f32),
                    1.0,
                )
            }
            Self::FieldOfView => {
                let degrees = FIELDS_OF_VIEW;
                (SliderRange::new(*degrees.start(), *degrees.end()), 1.0)
            }
            Self::MouseSensitivity => {
                let times = MOUSE_SENSITIVITIES;
                (SliderRange::new(*times.start(), *times.end()), 0.1)
            }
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
            Self::FrameRateLimit => match settings.frame_rate_limit {
                0 => self.range().0.end(),
                limit => limit as f32,
            },
            Self::Brightness => settings.brightness,
            Self::SimulationDistance => settings.simulation_distance as f32,
            Self::FieldOfView => settings.field_of_view,
            Self::SpeedWidening => settings.speed_widening,
            Self::ViewBob => settings.view_bob,
            Self::ScreenFlashes => settings.screen_flashes,
            Self::MouseSensitivity => settings.mouse_sensitivity,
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
            Self::FrameRateLimit => {
                settings.frame_rate_limit = if value == range.end() {
                    0
                } else {
                    value.round() as u32
                };
            }
            Self::Brightness => settings.brightness = value,
            Self::SimulationDistance => {
                settings.simulation_distance = (value as i32).min(settings.render_distance);
            }
            Self::FieldOfView => settings.field_of_view = value,
            Self::SpeedWidening => settings.speed_widening = value,
            Self::ViewBob => settings.view_bob = value,
            Self::ScreenFlashes => settings.screen_flashes = value,
            Self::MouseSensitivity => settings.mouse_sensitivity = value,
            Self::ViewDistance => {
                settings.render_distance = value as i32;
                // Nothing runs further out than it's drawn.
                settings.simulation_distance =
                    settings.simulation_distance.min(settings.render_distance);
            }
            Self::DistantLand => settings.distant_land = value as u8,
        }
    }

    /// How much it is, for people.
    pub fn text(self, settings: &Settings) -> String {
        let value = self.get(settings);
        match self {
            _ if value == 0.0 => "Off".to_owned(),
            Self::Volume
            | Self::Music
            | Self::SpeedWidening
            | Self::ViewBob
            | Self::ScreenFlashes
            | Self::Brightness
            | Self::MouseSensitivity => format!("{}%", (value * 100.0).round()),
            Self::FieldOfView => format!("{value}°"),
            Self::ViewDistance | Self::SimulationDistance => format!("{value} chunks"),
            Self::FrameRateLimit if settings.frame_rate_limit == 0 => "None".to_owned(),
            Self::FrameRateLimit => format!("{value} fps"),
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
    InvertMouse,
    Vsync,
    SmoothEdges,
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
    /// What the player looks at (`looked_at`).
    LookedAt,
}

impl Switch {
    fn name(self) -> &'static str {
        match self {
            Self::InvertMouse => "Mouse up looks down",
            Self::Vsync => "VSync",
            Self::SmoothEdges => "Smooth edges",
            Self::FrameRate => "Frames a second",
            Self::Profiler => "Frame profiler",
            Self::Coordinates => "Coordinates",
            Self::Direction => "Which way you face",
            Self::Minimap => "Minimap",
            Self::Waypoints => "Waypoints",
            Self::LookedAt => "What you look at",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Self::InvertMouse => "Turns the mouse's up and down around.",
            Self::Vsync => {
                "Draws a frame each time the screen shows one, so moving is even \
                 and the picture never tears."
            }
            Self::SmoothEdges => {
                "Smooths the edges of blocks. \
                 Turning it off may give you more frames."
            }
            Self::FrameRate => "Shows how many frames are drawn a second, at the top right.",
            Self::Profiler => {
                "Shows how long frames take, and what they spend it on. \
                 The last minute can be saved, to look into later."
            }
            Self::Coordinates => "Shows where you are, at the top right.",
            Self::Direction => "Shows which way you face, at the top right.",
            Self::Minimap => "Shows the land around you, at the top right.",
            Self::Waypoints => {
                "Shows the places you've marked, in the world and on the minimap. \
                 The map always has them."
            }
            Self::LookedAt => {
                "Names what you look at, at the top of the screen, and says how \
                 machines and wires are doing."
            }
        }
    }

    fn of(self, settings: &mut Settings) -> &mut bool {
        match self {
            Self::InvertMouse => &mut settings.invert_mouse,
            Self::Vsync => &mut settings.vsync,
            Self::SmoothEdges => &mut settings.smooth_edges,
            Self::FrameRate => &mut settings.show_frame_rate,
            Self::Profiler => &mut settings.show_profiler,
            Self::Coordinates => &mut settings.show_coordinates,
            Self::Direction => &mut settings.show_direction,
            Self::Minimap => &mut settings.show_minimap,
            Self::Waypoints => &mut settings.show_waypoints,
            Self::LookedAt => &mut settings.show_looked_at,
        }
    }
}

/// One of the few things a setting may be, on its button.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub enum Choice {
    Tool(ToolSwitch),
    Window(WindowKind),
    Size(InterfaceSize),
}

impl Choice {
    fn name(self) -> &'static str {
        match self {
            Self::Tool(ToolSwitch::ToolsOnly) => "Tools Only",
            Self::Tool(ToolSwitch::Always) => "Always",
            Self::Tool(ToolSwitch::Never) => "Never",
            Self::Window(WindowKind::Windowed) => "In a window",
            Self::Window(WindowKind::Fullscreen) => "Full screen",
            Self::Size(InterfaceSize::Small) => "Small",
            Self::Size(InterfaceSize::Medium) => "Medium",
            Self::Size(InterfaceSize::Large) => "Large",
        }
    }

    /// What it's a choice of.
    fn about(self) -> &'static str {
        match self {
            Self::Tool(_) => {
                "Mining selects the first suitable tool on your hotbar. Tools Only switches when you already hold a tool. Always also switches from an empty hand or another item."
            }
            Self::Window(_) => "Whether the game has a window or the whole screen.",
            Self::Size(_) => {
                "How big menus and words are. They grow with the window. Words \
                 are never too small to read, so on some screens Small is \
                 the same as Medium."
            }
        }
    }

    fn is_on(self, settings: &Settings) -> bool {
        match self {
            Self::Tool(mode) => settings.switch_tools == mode,
            Self::Window(window) => settings.window == window,
            Self::Size(size) => settings.interface_size == size,
        }
    }

    fn set(self, settings: &mut Settings) {
        match self {
            Self::Tool(mode) => settings.switch_tools = mode,
            Self::Window(window) => settings.window = window,
            Self::Size(size) => settings.interface_size = size,
        }
    }
}

/// The right half's list, of the picked group's settings.
#[derive(Component, Debug, Clone, Copy)]
struct GroupRows;

/// A row of it, which the pointer's on when it's to be explained.
#[derive(Component, Debug, Clone, Copy)]
#[require(Hovered)]
struct Explained(&'static str);

/// Where it's explained.
#[derive(Component, Debug, Clone, Copy)]
pub struct AboutText;

/// The button that resets the group.
#[derive(Component, Debug, Clone, Copy)]
struct ResetButton;

/// What it takes to open the Settings screen and the Controls screen, from
/// whichever menu.
#[derive(SystemParam)]
pub struct OpenSettings<'w, 's> {
    commands: Commands<'w, 's>,
    theme: Res<'w, UiTheme>,
    state: Res<'w, State<GameState>>,
}

impl OpenSettings<'_, '_> {
    /// Opens the Settings screen in the place of `instead`.
    pub fn settings(&mut self, instead: impl IntoIterator<Item = Entity>) {
        // The new screen first, so no frame is without one (which would
        // lock the cursor) or unpaused.
        spawn_settings_screen(&mut self.commands, &self.theme, *self.state.get());
        self.close(instead);
    }

    /// Opens the Controls screen in the place of `instead`, with `extra` on
    /// it.
    pub fn controls(&mut self, instead: impl IntoIterator<Item = Entity>, extra: impl Bundle) {
        let state = *self.state.get();
        spawn_controls_screen(&mut self.commands, &self.theme, state, extra);
        self.close(instead);
    }

    fn close(&mut self, screens: impl IntoIterator<Item = Entity>) {
        for screen in screens {
            self.commands.entity(screen).try_despawn();
        }
    }
}

/// Opens the Settings screen, while in `state`.
fn spawn_settings_screen(commands: &mut Commands, theme: &UiTheme, state: GameState) {
    let title = FrameTitle {
        name: "Settings".into(),
        back: true,
        close: "Esc".into(),
        ..default()
    };
    let left = |half: &mut ChildSpawnerCommands| {
        for group in Group::ALL {
            half.spawn((group, pick_row(theme)))
                .insert(Name::new(group.name()))
                .with_child(dim_label(theme, group.name()))
                .observe(pick_group);
        }
        half.spawn((
            Node {
                height: px(theme.lines(ABOUT_LINES)),
                margin: UiRect::top(auto()),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::FlexEnd,
                flex_shrink: 0.0,
                ..default()
            },
            children![(AboutText, dim_label(theme, ""))],
        ));
        half.spawn(Node::default()).with_children(|row| {
            row.spawn((
                Name::new("Reset these"),
                ResetButton,
                button(theme, "Reset these"),
            ))
            .observe(reset_group);
        });
    };
    let right = |half: &mut ChildSpawnerCommands| {
        let list = Node {
            flex_direction: FlexDirection::Column,
            flex_grow: 1.0,
            height: percent(100),
            row_gap: px(ROW_GAP),
            ..default()
        };
        let extra = (Name::new("Picked settings"), GroupRows);
        scroll_panel(half, theme, list, ROW_HEIGHT + ROW_GAP, extra, |_| {});
    };
    commands
        .spawn((
            Name::new("Settings screen"),
            SettingsScreen,
            DespawnOnExit(state),
            frame_root(theme),
        ))
        .with_children(|root| frame(root, theme, title, (), left, right));
}

fn pick_group(click: On<PointerClick>, rows: Query<&Group>, mut picked: ResMut<PickedGroup>) {
    if click.button == PointerButton::Primary
        && let Ok(&group) = rows.get(click.entity)
    {
        picked.set_if_neq(PickedGroup(group));
    }
}

/// Fills the right half with the picked group's settings, and marks its
/// row.
fn show_group(
    mut commands: Commands,
    theme: Res<UiTheme>,
    settings: Res<PlayerSettings>,
    picked: Res<PickedGroup>,
    lists: Query<(Entity, Ref<GroupRows>)>,
    mut groups: Query<(&Group, &mut PickRow)>,
) {
    for (list, added) in &lists {
        if !(picked.is_changed() || added.is_added()) {
            continue;
        }
        for (group, mut row) in &mut groups {
            row.set_if_neq(PickRow {
                picked: *group == picked.0,
            });
        }
        commands
            .entity(list)
            .despawn_related::<Children>()
            .insert(ScrollPosition::default())
            .with_children(|list| {
                for &row in picked.0.rows() {
                    spawn_row(list, &theme, row, &settings.0);
                }
                if picked.0 == Group::Debugging {
                    save_recording_row(list, &theme);
                }
            });
    }
}

/// The button that saves what the profiler's recorded, and where it went.
fn save_recording_row(list: &mut ChildSpawnerCommands, theme: &UiTheme) {
    let about = Explained(Switch::Profiler.about());
    list.spawn((about, row_node())).with_children(|row| {
        row.spawn(dim_label(theme, "What the profiler has"));
        row.spawn(save_button(theme));
    });
    list.spawn((
        SavedText,
        Text::default(),
        TextLayout::linebreak(LineBreak::WordOrCharacter),
        theme.text_font(),
        TextColor(theme.text_dim),
    ));
}

fn row_node() -> Node {
    Node {
        align_items: AlignItems::Center,
        justify_content: JustifyContent::SpaceBetween,
        column_gap: px(12),
        min_height: px(ROW_HEIGHT),
        flex_shrink: 0.0,
        ..default()
    }
}

fn spawn_row(list: &mut ChildSpawnerCommands, theme: &UiTheme, row: Row, settings: &Settings) {
    let name = |name: &str, width: Val| {
        (
            Text::new(name),
            theme.text_font(),
            TextColor(theme.text),
            Node {
                width,
                flex_shrink: 0.0,
                ..default()
            },
            Pickable::IGNORE,
        )
    };
    let mut line = list.spawn((Explained(row.about()), row_node()));
    line.with_children(|line| match row {
        Row::Amount(amount) => {
            line.spawn(name(amount.name(), px(NAME_WIDTH)));
            let (range, step) = amount.range();
            // Takes what the words leave.
            let space = Node {
                flex_grow: 1.0,
                ..default()
            };
            line.spawn(space).with_child((
                Name::new(amount.name()),
                amount,
                SliderStep(step),
                slider(theme, amount.get(settings), range, percent(100)),
            ));
            line.spawn((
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
        }
        Row::Switch(switch) => {
            line.spawn(name(switch.name(), auto()));
            line.spawn((Name::new(switch.name()), switch, toggle(theme)));
        }
        Row::Choices(what, choices) => {
            line.spawn(name(what, auto()));
            let buttons = Node {
                column_gap: px(8),
                ..default()
            };
            line.spawn(buttons).with_children(|buttons| {
                for &choice in choices {
                    let named = Name::new(format!("{what}: {}", choice.name()));
                    buttons.spawn((named, choice, button(theme, choice.name())));
                }
            });
        }
        Row::Bindings => {
            line.spawn(name("Keys and buttons", auto()));
            line.spawn((Name::new("Key bindings"), button(theme, "Change")))
                .observe(open_controls);
        }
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

fn choose(pressed: On<Activate>, choices: Query<&Choice>, mut settings: ResMut<PlayerSettings>) {
    if let Ok(choice) = choices.get(pressed.entity)
        && !choice.is_on(&settings.0)
    {
        choice.set(&mut settings.0);
    }
}

fn reset_group(_: On<Activate>, picked: Res<PickedGroup>, mut settings: ResMut<PlayerSettings>) {
    let mut reset = settings.0.clone();
    picked.0.reset(&mut reset);
    settings.set_if_neq(PlayerSettings(reset));
}

/// Resetting is for a group that isn't as it was at first.
fn enable_reset(
    mut commands: Commands,
    settings: Res<PlayerSettings>,
    picked: Res<PickedGroup>,
    buttons: Query<(Entity, Ref<ResetButton>, Has<InteractionDisabled>)>,
) {
    for (button, added, disabled) in &buttons {
        if !(settings.is_changed() || picked.is_changed() || added.is_added()) {
            continue;
        }
        let mut reset = settings.0.clone();
        picked.0.reset(&mut reset);
        match (reset == settings.0, disabled) {
            (true, false) => {
                commands.entity(button).insert(InteractionDisabled);
            }
            (false, true) => {
                commands.entity(button).remove::<InteractionDisabled>();
            }
            _ => {}
        }
    }
}

/// Explains what the pointer's on.
fn explain(rows: Query<(&Explained, &Hovered)>, mut texts: Query<&mut Text, With<AboutText>>) {
    let about = (rows.iter()).find(|(_, hovered)| hovered.get());
    let about = about.map_or("", |(row, _)| row.0);
    for mut text in &mut texts {
        if text.0 != about {
            text.0 = about.to_owned();
        }
    }
}

fn open_controls(
    _: On<Activate>,
    mut open: OpenSettings,
    screens: Query<Entity, With<SettingsScreen>>,
) {
    open.controls(screens, FromSettings);
}

/// Keeps the screen's widgets in step with the settings.
fn show_settings(
    mut commands: Commands,
    mut settings: ResMut<PlayerSettings>,
    // What's new, of the group that's just been picked.
    new: Query<(), Or<(Added<Amount>, Added<Switch>, Added<Choice>)>>,
    sliders: Query<(Entity, &Amount, &SliderValue)>,
    mut texts: Query<(&Amount, &mut Text), With<AmountText>>,
    switches: Query<(Entity, &Switch, Has<Checked>)>,
    choices: Query<(Entity, &Choice, Has<Prominent>)>,
) {
    if !settings.is_changed() && new.is_empty() {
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
    for (button, choice, prominent) in &choices {
        set_prominent(&mut commands, button, choice.is_on(settings), prominent);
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
        let theme = UiTheme::default();
        let mut commands = app.world_mut().commands();
        spawn_settings_screen(&mut commands, &theme, GameState::Playing);
        app.update();
        app
    }

    fn pick(app: &mut App, group: Group) {
        app.insert_resource(PickedGroup(group));
        app.update();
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
        let group = (Group::ALL.into_iter())
            .find(|group| group.rows().contains(&Row::Amount(amount)))
            .unwrap();
        pick(app, group);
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
        // No further run than drawn, whichever's moved.
        assert_eq!(settings(&app).simulation_distance, 6);
        assert_eq!(
            slide_to(&mut app, Amount::SimulationDistance, 20.0),
            "6 chunks"
        );
        assert_eq!(slide_to(&mut app, Amount::FieldOfView, 90.2), "90°");
        assert_eq!(slide_to(&mut app, Amount::MouseSensitivity, 0.0), "10%");
        assert_eq!(slide_to(&mut app, Amount::Brightness, 1.26), "125%");
        // The far end of the frame limit is none.
        assert_eq!(slide_to(&mut app, Amount::FrameRateLimit, 118.0), "120 fps");
        assert_eq!(settings(&app).frame_rate_limit, 120);
        assert_eq!(slide_to(&mut app, Amount::FrameRateLimit, 249.0), "None");
        assert_eq!(settings(&app).frame_rate_limit, 0);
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
        let switches = Group::ALL.into_iter().flat_map(|group| {
            (group.rows().iter()).filter_map(move |row| match row {
                Row::Switch(switch) => Some((group, *switch)),
                _ => None,
            })
        });
        for (group, switch) in switches {
            pick(&mut app, group);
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
        pick(&mut app, Group::Interface);
        let [small, large] =
            ["Interface size: Small", "Interface size: Large"].map(|name| named(&mut app, name));
        let chosen = |app: &App, button: Entity| app.world().entity(button).contains::<Prominent>();
        assert!(chosen(&app, large) && !chosen(&app, small));
        app.world_mut().trigger(Activate { entity: small });
        app.update();
        assert_eq!(settings(&app).interface_size, InterfaceSize::Small);
        assert!(chosen(&app, small) && !chosen(&app, large));
    }

    /// Resetting puts back the group that's on the screen, and no other, and
    /// there's nothing to press while it's as it was.
    #[test]
    fn a_group_resets_on_its_own() {
        let mut app = app();
        let changed = Settings {
            volume: 0.1,
            music: 0.9,
            show_minimap: false,
            show_looked_at: false,
            interface_size: InterfaceSize::Small,
            ..default()
        };
        app.insert_resource(PlayerSettings(changed.clone()));
        let reset = named(&mut app, "Reset these");
        let disabled = |app: &App| app.world().entity(reset).contains::<InteractionDisabled>();
        pick(&mut app, Group::Video);
        assert!(disabled(&app));
        pick(&mut app, Group::Interface);
        assert!(!disabled(&app));
        app.world_mut().trigger(Activate { entity: reset });
        app.update();
        let expected = Settings {
            show_minimap: true,
            show_looked_at: true,
            interface_size: InterfaceSize::Large,
            ..changed
        };
        assert_eq!(*settings(&app), expected);
        assert!(disabled(&app));
    }

    /// Every setting on the screen is in one group, and says what it does in
    /// the room there is for it.
    #[test]
    fn every_setting_is_explained() {
        let rows: Vec<Row> = (Group::ALL.iter())
            .flat_map(|group| group.rows())
            .copied()
            .collect();
        for (n, row) in rows.iter().enumerate() {
            assert!(!rows[..n].contains(row), "{row:?} is there twice");
            assert!(row.about().ends_with('.'), "{row:?}");
            assert!(row.about().len() < 160, "{row:?}");
        }
    }
}
