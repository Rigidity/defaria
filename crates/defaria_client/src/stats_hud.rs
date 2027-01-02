//! The player's stats on the HUD (see `defaria_core::stats`): a line for
//! each, in the pod left of the hotbar (`hotbar_ui::StatsPod`), with its
//! name, a bar and how much of it the player has: health first, at the
//! top, then the mods' stats in their `order`, in their colours. They show
//! in survival only, since creative players aren't hurt. The lines are
//! built again when the content changes (joining a server with other
//! mods).
//!
//! The server sends the player's stats when they change
//! (`ServerMessage::Stats`), which this puts on the local player; losing
//! health flashes the screen for a moment, red unless the player's rules
//! say otherwise (`health.flash`). A stat that `warns`
//! (`content::StatWarns`) has its line pulse while it does, and flashes the
//! screen in its colour as it starts to. How strongly is the player's
//! `screen_flashes` setting.

use std::f32::consts::TAU;

use bevy::prelude::*;

use crate::{
    hotbar_ui::{StatsPod, pod_line, pod_row},
    net::FromServer,
    readouts::show_line,
    settings::PlayerSettings,
    ui::{Bar, UiTheme},
};
use defaria_core::{
    content::{Content, StatWarns},
    game_mode::GameMode,
    net::ServerMessage,
    player::LocalPlayer,
    stats::{HEALTH, Stats},
};

/// How long the screen flashes when the player is hurt, or a stat starts
/// to warn, in seconds.
const FLASH_TIME: f32 = 0.4;
/// How solid the flash starts.
const FLASH_ALPHA: f32 = 0.3;
/// How many times a second the bar of a stat that warns pulses.
const PULSES: f32 = 1.0;
/// How much of its colour a bar that pulses no other keeps at its dimmest.
const DIMMEST: f32 = 0.35;

pub struct StatsHudPlugin;

impl Plugin for StatsHudPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PlayerSettings>()
            .register_type::<Stats>()
            .register_type::<StatBar>()
            .register_type::<ScreenFlash>()
            .add_systems(Startup, spawn_flash)
            .add_systems(
                Update,
                (
                    take_stats,
                    build_stat_bars,
                    (show_stats, pulse_bars, fade_flash),
                )
                    .chain(),
            );
    }
}

/// The bar of one of the local player's stats.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Eq)]
#[reflect(Component)]
pub struct StatBar(pub String);

/// The number on a stat's line.
#[derive(Component, Debug, Clone)]
struct StatLabel(String);

/// A part of the line of a stat that warns, which pulses while it does.
#[derive(Component, Debug, Clone)]
struct Warning {
    stat: String,
    warns: StatWarns,
    /// The stat's own colour.
    color: Color,
}

/// The colour over the screen when the player is hurt or a stat starts to
/// warn: seconds left of it, and which.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct ScreenFlash {
    pub left: f32,
    pub color: Color,
}

/// A stat with a bar.
struct ShownStat {
    hide_when_full: bool,
    id: String,
    name: String,
    color: Color,
    warns: Option<StatWarns>,
}

/// What health is called, which no mod defines.
pub const HEALTH_NAME: &str = "Health";

/// The stats with a bar, in order: health, then each the content defines.
fn stat_bars(theme: &UiTheme, content: &Content) -> Vec<ShownStat> {
    let health = ShownStat {
        hide_when_full: false,
        id: HEALTH.to_string(),
        name: HEALTH_NAME.to_string(),
        color: theme.health,
        warns: content.health_warns(),
    };
    let others = content.stats.iter().map(|kind| ShownStat {
        hide_when_full: kind.hide_when_full,
        id: kind.id.clone(),
        name: kind.name.clone(),
        color: kind.color,
        warns: kind.warns,
    });
    std::iter::once(health).chain(others).collect()
}

/// What a stat's line says: how much there is, in whole numbers, rounded
/// up, so a player with any health left never reads 0.
pub fn stat_text(value: f32) -> String {
    format!("{}", value.ceil())
}

/// A line for each stat, in the pod left of the hotbar, as it's spawned and
/// again when the content changes.
fn build_stat_bars(
    mut commands: Commands,
    theme: Res<UiTheme>,
    content: Res<Content>,
    pods: Query<(Entity, Ref<StatsPod>)>,
) {
    for (pod, added) in &pods {
        if !(added.is_added() || content.is_changed()) {
            continue;
        }
        commands.entity(pod).despawn_children();
        commands.entity(pod).with_children(|pod| {
            for stat in stat_bars(&theme, &content) {
                spawn_stat(pod, &theme, stat);
            }
        });
    }
}

#[derive(Component)]
struct HideWhenFull(String);

fn spawn_stat(pod: &mut ChildSpawnerCommands, theme: &UiTheme, stat: ShownStat) {
    let full = Bar {
        fraction: 1.0,
        color: stat.color,
        vertical: false,
    };
    let mut row = pod.spawn((Name::new(stat.name.clone()), pod_row(), Pickable::IGNORE));
    row.with_children(|row| {
        let parts = ((), StatBar(stat.id.clone()), StatLabel(stat.id.clone()));
        pod_line(row, theme, &stat.name, full, parts);
    });
    if stat.hide_when_full {
        row.insert(HideWhenFull(stat.id.clone()));
    }
    if let Some(warns) = stat.warns {
        row.insert(Warning {
            stat: stat.id,
            warns,
            color: stat.color,
        });
    }
}

/// Puts the stats the server sent on the local player, flashing the
/// screen when health went down, or one starts to warn in a colour.
fn take_stats(
    mut commands: Commands,
    mut messages: MessageReader<FromServer>,
    theme: Res<UiTheme>,
    content: Res<Content>,
    player: Option<Single<(Entity, Option<&Stats>), With<LocalPlayer>>>,
    mut flashes: Query<&mut ScreenFlash>,
) {
    let Some(player) = player else {
        return;
    };
    let (entity, had) = player.into_inner();
    let mut had = had.cloned();
    for FromServer(message) in messages.read() {
        let ServerMessage::Stats(stats) = message else {
            continue;
        };
        let color = (had.as_ref()).and_then(|had| flashed(&theme, &content, had, stats));
        if let Some(color) = color {
            for mut flash in &mut flashes {
                *flash = ScreenFlash {
                    left: FLASH_TIME,
                    color,
                };
            }
        }
        had = Some(stats.clone());
        commands.entity(entity).insert(stats.clone());
    }
}

/// What the screen flashes as a player's stats go from `before` to `now`,
/// if it does: the colour of a stat that starts to warn, or else, if
/// they're hurt, health's.
fn flashed(theme: &UiTheme, content: &Content, before: &Stats, now: &Stats) -> Option<Color> {
    let starts = |id: &str, warns: Option<StatWarns>| {
        let warns = warns?;
        let at = |stats: &Stats| stats.get(id).map(|stat| warns.at(stat.value));
        (at(before) == Some(false) && at(now) == Some(true)).then_some(warns.flash?)
    };
    starts(HEALTH, content.health_warns())
        .or_else(|| (content.stats.iter()).find_map(|kind| starts(&kind.id, kind.warns)))
        .or_else(|| {
            let hurt = now.health() < before.health();
            hurt.then(|| content.hurt_flash().unwrap_or(theme.health))
        })
}

/// The line of a stat that's warning pulses, its words too, for one at
/// none has little of a bar; any other's is its own colour.
fn pulse_bars(
    time: Res<Time>,
    theme: Res<UiTheme>,
    player: Option<Single<&Stats, With<LocalPlayer>>>,
    lines: Query<(Entity, &Warning)>,
    children: Query<&Children>,
    mut bars: Query<&mut Bar>,
    mut texts: Query<&mut TextColor>,
) {
    let Some(stats) = player else {
        return;
    };
    let along = 0.5 - 0.5 * (time.elapsed_secs_wrapped() * PULSES * TAU).cos();
    for (line, Warning { stat, warns, color }) in &lines {
        let low = (stats.get(stat)).is_some_and(|stat| warns.at(stat.value));
        let (bar_color, text_color) = if low {
            let to = (warns.flash).unwrap_or_else(|| Color::BLACK.mix(color, DIMMEST));
            let lit = warns.flash.unwrap_or(*color);
            (color.mix(&to, along), theme.text.mix(&lit, along))
        } else {
            (*color, theme.text)
        };
        for part in children.iter_descendants(line) {
            if let Ok(mut bar) = bars.get_mut(part)
                && bar.color != bar_color
            {
                bar.color = bar_color;
            }
            if let Ok(mut text) = texts.get_mut(part) {
                text.set_if_neq(TextColor(text_color));
            }
        }
    }
}

/// Each bar shows its stat, in survival, once the server's sent them.
fn show_stats(
    player: Option<Single<(Option<Ref<Stats>>, Option<Ref<GameMode>>), With<LocalPlayer>>>,
    mut pods: Query<&mut Node, With<StatsPod>>,
    mut rows: Query<(&HideWhenFull, &mut Node), Without<StatsPod>>,
    mut bars: Query<(&StatBar, &mut Bar)>,
    mut labels: Query<(&StatLabel, &mut Text)>,
) {
    let (stats, mode) = match player {
        Some(player) => player.into_inner(),
        None => (None, None),
    };
    let survival = mode.as_ref().is_some_and(|mode| !mode.is_creative());
    let shown = survival && stats.is_some();
    for mut pod in &mut pods {
        show_line(&mut pod, shown);
    }
    let Some(stats) = stats else {
        return;
    };
    for (id, mut node) in &mut rows {
        show_line(&mut node, stats.get(&id.0).is_some_and(|s| s.value < s.max));
    }
    for (StatBar(id), mut bar) in &mut bars {
        let Some(stat) = stats.get(id) else {
            continue;
        };
        let fraction = stat.fraction();
        if bar.fraction != fraction {
            bar.fraction = fraction;
        }
    }
    for (StatLabel(id), mut text) in &mut labels {
        let Some(stat) = stats.get(id) else {
            continue;
        };
        let wanted = stat_text(stat.value);
        if text.0 != wanted {
            text.0 = wanted;
        }
    }
}

fn spawn_flash(mut commands: Commands) {
    commands.spawn((
        Name::new("Screen flash"),
        ScreenFlash::default(),
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            ..default()
        },
        BackgroundColor(Color::NONE),
        // Under everything else on screen.
        GlobalZIndex(-1),
        Pickable::IGNORE,
    ));
}

/// The colour fades as the flash runs out, from as strong as the player's
/// settings have it.
fn fade_flash(
    time: Res<Time>,
    settings: Res<PlayerSettings>,
    mut flashes: Query<(&mut ScreenFlash, &mut BackgroundColor)>,
) {
    for (mut flash, mut color) in &mut flashes {
        flash.left = (flash.left - time.delta_secs()).max(0.0);
        let alpha = FLASH_ALPHA * settings.0.screen_flashes * flash.left / FLASH_TIME;
        color.set_if_neq(BackgroundColor(flash.color.with_alpha(alpha)));
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;

    use super::*;

    fn app() -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .init_resource::<UiTheme>()
            .insert_resource(defaria_core::content::fixture().clone())
            .add_message::<FromServer>()
            .add_plugins((crate::ui::bar::BarPlugin, StatsHudPlugin));
        app.world_mut().spawn((StatsPod, Node::default()));
        let player = app
            .world_mut()
            .spawn((LocalPlayer, GameMode::Survival))
            .id();
        app.update();
        (app, player)
    }

    fn send(app: &mut App, stats: Stats) {
        app.world_mut()
            .write_message(FromServer(ServerMessage::Stats(stats)));
        app.update();
    }

    fn with_health(health: f32) -> Stats {
        let content = defaria_core::content::fixture();
        Stats::with_values(&[(HEALTH.to_string(), health)].into(), content)
    }

    /// The health bar, whether its pod shows, and what it says.
    fn health_bar(app: &mut App) -> (Bar, bool, String) {
        let world = app.world_mut();
        let shown = world
            .query_filtered::<&Node, With<StatsPod>>()
            .single(world)
            .unwrap()
            .display
            != Display::None;
        let bar = (world.query::<(&Bar, &StatBar)>().iter(world))
            .find(|(_, stat)| stat.0 == HEALTH)
            .map(|(bar, _)| *bar)
            .unwrap();
        let text = (world.query::<(&Text, &StatLabel)>().iter(world))
            .find(|(_, stat)| stat.0 == HEALTH)
            .map(|(text, _)| text.0.clone())
            .unwrap();
        (bar, shown, text)
    }

    fn flash(app: &mut App) -> f32 {
        let world = app.world_mut();
        world.query::<&ScreenFlash>().single(world).unwrap().left
    }

    /// The health bar shows what the server sent, in survival; and losing
    /// health flashes the screen, but gaining it doesn't.
    #[test]
    fn the_health_bar_shows_the_players_health() {
        let (mut app, player) = app();
        assert!(!health_bar(&mut app).1, "nothing yet");
        send(&mut app, with_health(100.0));
        assert_eq!(flash(&mut app), 0.0, "not for the first");
        send(&mut app, with_health(64.2));
        let (bar, shown, text) = health_bar(&mut app);
        assert!(shown);
        assert!((bar.fraction - 0.642).abs() < 1e-6);
        assert_eq!(text, "65");
        assert!(flash(&mut app) > 0.0);
        // As strong as the player has it, down to nothing.
        let alpha = |app: &mut App| {
            let world = app.world_mut();
            let mut flashes = world.query_filtered::<&BackgroundColor, With<ScreenFlash>>();
            flashes.single(world).unwrap().0.alpha()
        };
        assert!(alpha(&mut app) > 0.0);
        app.world_mut()
            .resource_mut::<PlayerSettings>()
            .0
            .screen_flashes = 0.0;
        app.update();
        assert!(flash(&mut app) > 0.0);
        assert_eq!(alpha(&mut app), 0.0);
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(flash(&mut app), 0.0, "it fades");
        send(&mut app, with_health(80.0));
        assert_eq!(flash(&mut app), 0.0);

        *app.world_mut().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
        app.update();
        assert!(!health_bar(&mut app).1);
    }

    /// Health's bar, then under it each of the content's stats', in its
    /// colour; built again for other content.
    #[test]
    fn a_bar_for_each_stat() {
        let (mut app, _) = app();
        let bars = |app: &mut App| {
            let world = app.world_mut();
            let pod = world
                .query_filtered::<Entity, With<StatsPod>>()
                .single(world)
                .unwrap();
            let mut children = world.query::<&Children>();
            let children = children.query(world);
            (children.iter_descendants_depth_first(pod))
                .filter_map(|part| {
                    let id = world.get::<StatBar>(part)?.0.clone();
                    Some((id, world.get::<Bar>(part)?.color))
                })
                .collect::<Vec<_>>()
        };
        let theme = UiTheme::default();
        let hunger = defaria_core::content::fixture()
            .stat("fixture:hunger")
            .unwrap();
        let recovery = defaria_core::content::fixture()
            .stat("fixture:recovery")
            .unwrap();
        let warmth = defaria_core::content::fixture()
            .stat("fixture:warmth")
            .unwrap();
        assert_eq!(
            bars(&mut app),
            [
                (HEALTH.into(), theme.health),
                (hunger.id.clone(), hunger.color),
                (recovery.id.clone(), recovery.color),
                (warmth.id.clone(), warmth.color)
            ]
        );
        let mut content = defaria_core::content::fixture().clone();
        content.stats.clear();
        app.insert_resource(content);
        app.update();
        assert_eq!(bars(&mut app), [(HEALTH.into(), theme.health)]);
    }

    /// The fixture's hunger: its bar pulses while it's low, in its flash's
    /// colour, and the screen flashes that as it gets there, once.
    #[test]
    fn a_low_stat_warns() {
        let content = defaria_core::content::fixture();
        let hunger = content.stat("fixture:hunger").unwrap();
        let flash_color = hunger.warns.unwrap().flash.unwrap();
        let with = |health: f32, amount: f32| {
            let values = [(HEALTH.to_string(), health), (hunger.id.clone(), amount)];
            Stats::with_values(&values.into(), content)
        };
        let (mut app, _) = app();
        let color = |app: &mut App| {
            let world = app.world_mut();
            (world.query::<(&StatBar, &Bar)>().iter(world))
                .find(|(stat, _)| stat.0 == hunger.id)
                .map(|(_, bar)| bar.color)
                .unwrap()
        };
        let screen = |app: &mut App| {
            let world = app.world_mut();
            *world.query::<&ScreenFlash>().single(world).unwrap()
        };
        // The most its colour gets from its own in a second of it.
        let pulse = |app: &mut App| {
            let colors = (0..10).map(|_| {
                app.update();
                let off = color(app).to_linear().to_vec4() - hunger.color.to_linear().to_vec4();
                off.length()
            });
            colors.fold(0.0, f32::max)
        };
        send(&mut app, with(100.0, 25.0));
        assert_eq!(pulse(&mut app), 0.0);
        assert_eq!(screen(&mut app).left, 0.0);
        send(&mut app, with(100.0, 24.0));
        let shown = screen(&mut app);
        assert!(shown.left > 0.0);
        assert_eq!(shown.color, flash_color);
        assert!(pulse(&mut app) > 0.1);
        send(&mut app, with(100.0, 23.0));
        assert_eq!(screen(&mut app).left, 0.0, "only as it starts");
        // Fed again, and hurt as it gets low: its warning is what shows.
        send(&mut app, with(100.0, 25.0));
        send(&mut app, with(95.0, 24.0));
        assert_eq!(screen(&mut app).color, flash_color);
        // Hurt, in health's own colour, whatever hunger's at.
        send(&mut app, with(90.0, 22.0));
        assert_eq!(Some(screen(&mut app).color), content.hurt_flash());
        // At none, the bar's empty: its words pulse.
        let words = |app: &mut App| {
            let world = app.world_mut();
            (world.query::<(&StatLabel, &TextColor)>().iter(world))
                .find(|(stat, _)| stat.0 == hunger.id)
                .map(|(_, color)| *color)
                .unwrap()
        };
        let still = TextColor(UiTheme::default().text);
        send(&mut app, with(90.0, 0.0));
        let pulsed = (0..10).filter(|_| {
            app.update();
            words(&mut app) != still
        });
        assert!(pulsed.count() > 5);
        send(&mut app, with(90.0, 80.0));
        assert_eq!(pulse(&mut app), 0.0, "fed");
        assert_eq!(words(&mut app), still);
    }

    /// Health warns too, and with no colour of its own only its bar does,
    /// dimmer; hurt, the screen flashes the bar's red unless told another.
    #[test]
    fn health_warns_as_its_player_says() {
        let theme = UiTheme::default();
        let flash_of = |patch: &str| {
            let content = defaria_core::testing::test_content(&[(
                "patches/fixture/players/human.json5",
                patch,
            )]);
            let stats =
                |health: f32| Stats::with_values(&[(HEALTH.to_string(), health)].into(), &content);
            let flash = |from, to| flashed(&theme, &content, &stats(from), &stats(to));
            [flash(50.0, 30.0), flash(30.0, 15.0), flash(15.0, 40.0)]
        };
        let hex = |text: &str| Some(Color::from(Srgba::hex(text).unwrap()));
        let red = Some(theme.health);
        assert_eq!(
            flash_of(r#"{ health: { flash: null, warns: { below: 20 } } }"#),
            [red, red, None]
        );
        assert_eq!(
            flash_of(
                r##"{ health: { flash: "#102030", warns: { below: 20, flash: "#ffffff" } } }"##
            ),
            [hex("#102030"), hex("#ffffff"), None]
        );
        let (mut app, _) = app();
        send(&mut app, with_health(10.0));
        let mut dimmest = f32::MAX;
        for _ in 0..10 {
            app.update();
            dimmest = dimmest.min(health_bar(&mut app).0.color.to_linear().red);
        }
        assert!(dimmest < theme.health.to_linear().red * 0.6, "{dimmest}");
    }

    #[test]
    fn stats_read_in_whole_numbers_rounded_up() {
        assert_eq!(stat_text(100.0), "100");
        assert_eq!(stat_text(0.2), "1");
        assert_eq!(stat_text(0.0), "0");
    }

    #[test]
    fn a_reserve_only_takes_space_until_full() {
        let (mut app, _) = app();
        for (value, visible) in [(10., false), (9., true), (0., true), (10., false)] {
            let stats = Stats::with_values(
                &[("fixture:recovery".into(), value)].into(),
                defaria_core::content::fixture(),
            );
            send(&mut app, stats);
            let world = app.world_mut();
            let mut rows = world.query::<(&HideWhenFull, &Node)>();
            for (id, shown) in [("fixture:recovery", visible), ("fixture:warmth", false)] {
                let (_, node) = rows.iter(world).find(|(row, _)| row.0 == id).unwrap();
                assert_eq!(node.display != Display::None, shown);
            }
        }
    }
}
