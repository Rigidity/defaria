//! The readouts at the top right of the HUD: the frame rate, where the
//! local player is and which way it faces, each shown or not by its own
//! setting (`defaria_core::settings`, on the Settings screen).
//!
//! They're lines of one column ([`HudCorner`]), which other modules may
//! add lines of their own to (`noclip_hud`), and more than lines (the
//! minimap over them, the tracked quest under them): what's not shown
//! takes no room, so nothing in it overlaps.

use bevy::{
    math::{DVec3, I64Vec3},
    prelude::*,
    time::Real,
};

use crate::{
    settings::PlayerSettings,
    ui::{UiTheme, theme::ThemeSystems},
};
use defaria_core::{
    physics::{Body, EPSILON},
    player::{LocalPlayer, Look},
    settings::Settings,
};

/// How often the frame rate shown changes, in seconds: it's the mean over
/// that long, so it can be read.
const FRAME_RATE_PERIOD: f32 = 0.5;

pub struct ReadoutsPlugin;

impl Plugin for ReadoutsPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Readout>()
            .register_type::<CalendarLabel>()
            .init_resource::<FrameRate>()
            // Before `Startup`, when others add their lines.
            .add_systems(PreStartup, spawn_corner.after(ThemeSystems))
            .add_systems(
                Update,
                (measure_frame_rate, show_readouts, show_power, show_calendar).chain(),
            );
    }
}

/// The column at the top right of the HUD.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct HudCorner;

/// A line saying one thing, hidden while its setting's off or there's no
/// local player.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub enum Readout {
    FrameRate,
    Coordinates,
    Direction,
}

impl Readout {
    /// Every readout, from the top down.
    pub const ALL: [Readout; 3] = [Readout::FrameRate, Readout::Coordinates, Readout::Direction];

    fn is_on(self, settings: &Settings) -> bool {
        match self {
            Readout::FrameRate => settings.show_frame_rate,
            Readout::Coordinates => settings.show_coordinates,
            Readout::Direction => settings.show_direction,
        }
    }
}

/// The frames drawn a second, by the real clock.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct FrameRate {
    /// The mean over the last whole [`FRAME_RATE_PERIOD`]; `None` until
    /// there's been one.
    pub shown: Option<f32>,
    frames: u32,
    seconds: f32,
}

impl FrameRate {
    /// Counts a frame that took `seconds`.
    fn count(&mut self, seconds: f32) {
        self.frames += 1;
        self.seconds += seconds;
        if self.seconds >= FRAME_RATE_PERIOD {
            self.shown = Some(self.frames as f32 / self.seconds);
            self.frames = 0;
            self.seconds = 0.0;
        }
    }
}

/// The voxel a player's feet at `feet` are in. Feet resting on a block can
/// be a hair under its top.
pub fn feet_voxel(feet: DVec3) -> I64Vec3 {
    (feet + DVec3::Y * EPSILON).floor().as_i64vec3()
}

/// [`feet_voxel`] as the readout says it.
pub fn coordinates_text(feet: DVec3) -> String {
    let voxel = feet_voxel(feet);
    format!("X {}  Y {}  Z {}", voxel.x, voxel.y, voxel.z)
}

/// Which eighth of a turn an angle `clockwise` of north is nearest, from
/// above: 0 is north (-Z), 2 east (+X), as blocks' directions are.
pub fn eighth(clockwise: f32) -> usize {
    let eighths = (clockwise / std::f32::consts::FRAC_PI_4).round();
    eighths.rem_euclid(8.0) as usize % 8
}

/// The nearest eighth of a turn to a look's `yaw`.
pub fn direction_text(yaw: f32) -> &'static str {
    const EIGHTHS: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
    // Yaw turns left (anticlockwise from above), a compass right.
    EIGHTHS[eighth(-yaw)]
}

/// A line of the [`HudCorner`], not shown yet.
pub fn corner_line(theme: &UiTheme, text: impl Into<String>) -> impl Bundle {
    (
        Text::new(text),
        theme.text_font(),
        TextColor(theme.text),
        Node {
            display: Display::None,
            padding: UiRect::axes(px(10), px(2)),
            border_radius: BorderRadius::MAX,
            ..default()
        },
        BackgroundColor(theme.pod),
        Pickable::IGNORE,
    )
}

/// Shows a line, or hides it and gives its room up.
pub fn show_line(node: &mut Mut<Node>, on: bool) {
    let display = if on { Display::Flex } else { Display::None };
    if node.display != display {
        node.display = display;
    }
}

fn spawn_corner(mut commands: Commands, theme: Res<UiTheme>) {
    commands
        .spawn((
            Name::new("HUD corner"),
            HudCorner,
            Node {
                position_type: PositionType::Absolute,
                top: px(theme.slot_gap * 2.0),
                right: px(theme.slot_gap * 2.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::FlexEnd,
                row_gap: px(theme.slot_gap),
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|corner| {
            corner.spawn((CalendarLabel, corner_line(&theme, "")));
            corner.spawn((PowerLabel, corner_line(&theme, "")));
            for readout in Readout::ALL {
                corner.spawn((readout, corner_line(&theme, "")));
            }
        });
}

#[derive(Component, Reflect)]
#[reflect(Component)]
pub struct CalendarLabel;

fn show_calendar(
    content: Option<Res<defaria_core::content::Content>>,
    clock: Option<Res<crate::sky::SkyClock>>,
    player: Query<(), With<LocalPlayer>>,
    mut labels: Query<(&mut Node, &mut Text), With<CalendarLabel>>,
) {
    let label = content.as_deref().and_then(|content| {
        let planet = content.planet()?;
        let clock = clock.filter(|c| c.heard.is_some())?;
        player.single().ok()?;
        let time = defaria_core::day::clock(clock.time_of_day(&planet.sky));
        let day = planet.sky.day_number(clock.ticks as u64);
        Some(if let Some(calendar) = &planet.calendar {
            let (season, date, _) = calendar.date(day);
            format!("{time}  ·  {} {date}", season.name)
        } else if planet.sky.day.is_some() {
            format!("{time}  ·  Day {day}")
        } else {
            time
        })
    });
    for (mut node, mut text) in &mut labels {
        show_line(&mut node, label.is_some());
        if let Some(label) = &label
            && &text.0 != label
        {
            text.0.clone_from(label);
        }
    }
}

#[derive(Component)]
struct PowerLabel;

fn show_power(
    content: Option<Res<defaria_core::content::Content>>,
    player: Query<&defaria_core::worn::Worn, With<LocalPlayer>>,
    mut labels: Query<(&mut Node, &mut Text), With<PowerLabel>>,
) {
    let cell = content.as_deref().and_then(|c| {
        let (stack, cell) = defaria_core::portable::supply(c, player.single().ok()?)?;
        let warn = c.item_state(stack.item)?.stat("charge_warning");
        Some((cell, warn))
    });
    for (mut node, mut text) in &mut labels {
        show_line(&mut node, cell.is_some());
        if let Some((cell, warn)) = cell {
            let label = if cell.capacity == 0 {
                "Broken cell"
            } else if cell.charge == 0 {
                "Cell empty"
            } else if warn
                .is_some_and(|fraction| cell.charge as f32 <= fraction * cell.capacity as f32)
            {
                "Low power"
            } else {
                "Power"
            };
            let next = format!("{label}  {}", crate::ui::slot::charge_text(cell));
            if text.0 != next {
                text.0 = next;
            }
        }
    }
}

/// Counts every frame, shown or not, so it's right as soon as it's turned
/// on.
fn measure_frame_rate(time: Res<Time<Real>>, mut rate: ResMut<FrameRate>) {
    rate.count(time.delta_secs());
}

fn show_readouts(
    settings: Res<PlayerSettings>,
    rate: Res<FrameRate>,
    player: Option<Single<(&Body, &Look, Option<&crate::arrival::Region>), With<LocalPlayer>>>,
    screens: Query<(), With<crate::ui::UiScreen>>,
    mut lines: Query<(&Readout, &mut Text, &mut Node)>,
) {
    for (readout, mut text, mut node) in &mut lines {
        let said = match &player {
            Some(player) if readout.is_on(&settings.0) => {
                let (body, look, region) = **player;
                match readout {
                    Readout::FrameRate => rate.shown.map(|rate| format!("{rate:.0} FPS")),
                    Readout::Coordinates => Some({
                        let mut label = coordinates_text(body.position);
                        if let Some(region) = region {
                            label.push_str(if screens.is_empty() { "  ·  " } else { "\n" });
                            label.push_str(&region.name);
                        }
                        label
                    }),
                    Readout::Direction => Some(format!("Facing {}", direction_text(look.yaw))),
                }
            }
            _ => None,
        };
        show_line(&mut node, said.is_some());
        if let Some(said) = said
            && text.0 != said
        {
            text.0 = said;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::time::TimeUpdateStrategy;
    use defaria_core::player::local_player;
    use std::{
        f32::consts::{FRAC_PI_2, FRAC_PI_4, FRAC_PI_8, PI, TAU},
        time::Duration,
    };

    const FRAME: Duration = Duration::from_millis(20);

    /// Each eighth of a turn has its name, whichever way round and however
    /// many times the player has turned, and reaches a sixteenth of a turn
    /// to either side.
    #[test]
    fn directions_go_by_eighths_of_a_turn() {
        // Turning left from north: west comes first.
        let left = ["N", "NW", "W", "SW", "S", "SE", "E", "NE"];
        for (i, name) in left.into_iter().enumerate() {
            let yaw = i as f32 * FRAC_PI_4;
            for turns in [-3.0, 0.0, 2.0] {
                for off in [-0.9, 0.0, 0.9] {
                    let yaw = yaw + turns * TAU + off * FRAC_PI_8;
                    assert_eq!(direction_text(yaw), name, "{yaw}");
                }
            }
        }
        // The same north and east as the look's own.
        for (yaw, towards, name) in [
            (0.0, Vec3::NEG_Z, "N"),
            (-FRAC_PI_2, Vec3::X, "E"),
            (PI, Vec3::Z, "S"),
        ] {
            let ahead = Look { yaw, pitch: 0.0 }.rotation() * Vec3::NEG_Z;
            assert!(ahead.abs_diff_eq(towards, 1e-5), "{ahead}");
            assert_eq!(direction_text(yaw), name);
        }
    }

    /// Coordinates are the voxel's, rounded down below zero too.
    #[test]
    fn coordinates_are_the_voxel_the_feet_are_in() {
        assert_eq!(
            coordinates_text(DVec3::new(12.9, 64.0, -0.1)),
            "X 12  Y 64  Z -1"
        );
        // Resting on a block, as physics leaves a body.
        let resting = DVec3::new(0.5, 64.0 - 1e-14, 0.5);
        assert_eq!(coordinates_text(resting), "X 0  Y 64  Z 0");
    }

    /// The frame rate is the mean over each half second, and changes only
    /// that often.
    #[test]
    fn the_frame_rate_is_a_mean() {
        let mut rate = FrameRate::default();
        for _ in 0..4 {
            rate.count(0.1);
        }
        assert_eq!(rate.shown, None);
        rate.count(0.11);
        let first = rate.shown.unwrap();
        assert!((first - 5.0 / 0.51).abs() < 1e-3, "{first}");
        rate.count(0.02);
        assert_eq!(rate.shown, Some(first));
        rate.count(0.6);
        assert!((rate.shown.unwrap() - 2.0 / 0.62).abs() < 1e-3);
    }

    #[test]
    fn the_calendar_follows_the_sky_between_clock_messages() {
        use crate::sky::SkyClock;
        let content = defaria_core::content::fixture().clone();
        let day = content.planet().unwrap().sky.day.unwrap();
        let mut app = App::new();
        app.insert_resource(content)
            .init_resource::<SkyClock>()
            .add_systems(Update, show_calendar);
        let label = app
            .world_mut()
            .spawn((CalendarLabel, Node::default(), Text::default()))
            .id();
        app.world_mut()
            .spawn(local_player(DVec3::ZERO, Look::default()));
        app.update();
        assert_eq!(
            app.world().get::<Node>(label).unwrap().display,
            Display::None
        );
        app.insert_resource(SkyClock {
            heard: Some(3 * day - 10),
            ticks: (3 * day) as f64,
        });
        app.update();
        assert_eq!(
            app.world().get::<Text>(label).unwrap().0,
            "00:00  ·  Summer 1"
        );
    }

    fn line(app: &mut App, which: Readout) -> Option<String> {
        let mut lines = app.world_mut().query::<(&Readout, &Text, &Node)>();
        let (_, text, node) = lines
            .iter(app.world())
            .find(|(readout, ..)| **readout == which)
            .unwrap();
        (node.display != Display::None).then(|| text.0.clone())
    }

    /// Each readout goes by its own setting, follows the player (and the
    /// frame rate the clock), and is gone without one.
    #[test]
    fn each_readout_has_its_own_setting() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<UiTheme>()
            .init_resource::<PlayerSettings>()
            .insert_resource(TimeUpdateStrategy::ManualDuration(FRAME))
            .add_plugins(ReadoutsPlugin);
        // Into the third period: the first has a frame that took no time,
        // before the clock started.
        for _ in 0..55 {
            app.update();
        }
        let show = |app: &mut App, on: [bool; 3]| {
            let settings = &mut app.world_mut().resource_mut::<PlayerSettings>().0;
            [
                settings.show_frame_rate,
                settings.show_coordinates,
                settings.show_direction,
            ] = on;
            app.update();
            Readout::ALL.map(|readout| line(app, readout))
        };
        assert_eq!(show(&mut app, [true; 3]), [None, None, None], "no player");
        let player = app
            .world_mut()
            .spawn(local_player(DVec3::new(3.5, 70.0, -8.5), Look::default()))
            .id();
        let texts = ["50 FPS", "X 3  Y 70  Z -9", "Facing N"].map(|text| Some(text.to_owned()));
        assert_eq!(show(&mut app, [true; 3]), texts);
        for only in 0..3 {
            let on = std::array::from_fn(|i| i == only);
            let shown = show(&mut app, on);
            for i in 0..3 {
                assert_eq!(shown[i], texts[i].clone().filter(|_| i == only));
            }
        }
        app.world_mut().get_mut::<Look>(player).unwrap().yaw = -FRAC_PI_4;
        app.world_mut().get_mut::<Body>(player).unwrap().position.x = -20.5;
        let [_, coordinates, direction] = show(&mut app, [true; 3]);
        assert_eq!(coordinates.unwrap(), "X -21  Y 70  Z -9");
        assert_eq!(direction.unwrap(), "Facing NE");
        app.world_mut()
            .entity_mut(player)
            .insert(crate::arrival::Region {
                planet: "fixture:varied".into(),
                id: "fixture:highlands".into(),
                name: "Highlands".into(),
            });
        assert_eq!(
            show(&mut app, [true; 3])[1].as_deref(),
            Some("X -21  Y 70  Z -9  ·  Highlands")
        );
        app.world_mut().spawn(crate::ui::UiScreen);
        assert_eq!(
            show(&mut app, [true; 3])[1].as_deref(),
            Some("X -21  Y 70  Z -9\nHighlands")
        );
        assert_eq!(show(&mut app, [false; 3])[1], None);
    }
}
