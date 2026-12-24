//! The player's stats on the HUD (see `defaria_core::stats`): a bar for
//! each, in the row above the hotbar (`hotbar_ui::AboveHotbar`), with
//! how much of it the player has: health first, on the left, then the
//! mods' stats in their `order`, in their colours. The row is shared
//! out between them, at most half of it each. They show in survival
//! only, since creative players aren't hurt; in creative the row takes
//! no room. The bars are built again when the content changes (joining
//! a server with other mods).
//!
//! The server sends the player's stats when they change
//! (`ServerMessage::Stats`), which this puts on the local player; losing
//! health flashes the screen for a moment, red unless the player's rules
//! say otherwise (`health.flash`). A stat that `warns`
//! (`content::StatWarns`) has its bar pulse while it does, and flashes the
//! screen in its colour as it starts to.

use std::f32::consts::TAU;

use bevy::prelude::*;

use crate::{
    hotbar_ui::{ABOVE_HOTBAR_HEIGHT, AboveHotbar, hotbar_width},
    net::FromServer,
    ui::{Bar, UiTheme, bar},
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
        app.register_type::<Stats>()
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

/// The numbers on a [`StatBar`].
#[derive(Component, Debug, Clone)]
struct StatLabel(String);

/// A [`StatBar`] whose stat warns: when, and the bar's own colour, which it
/// pulses from.
#[derive(Component, Debug, Clone, Copy)]
struct WarningBar {
    warns: StatWarns,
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
    id: String,
    name: String,
    color: Color,
    warns: Option<StatWarns>,
}

/// The stats with a bar, in order: health, then each the content defines.
fn stat_bars(theme: &UiTheme, content: &Content) -> Vec<ShownStat> {
    let health = ShownStat {
        id: HEALTH.to_string(),
        name: "Health".to_string(),
        color: theme.health,
        warns: content.health_warns(),
    };
    let others = content.stats.iter().map(|kind| ShownStat {
        id: kind.id.clone(),
        name: kind.name.clone(),
        color: kind.color,
        warns: kind.warns,
    });
    std::iter::once(health).chain(others).collect()
}

/// What a stat's bar says: how much, of how much. Shown in whole
/// numbers, rounded up, so a player with any health left never reads 0.
pub fn stat_text(value: f32, max: f32) -> String {
    format!("{} / {}", value.ceil(), max.ceil())
}

/// A bar for each stat, in the row above the hotbar, as it's spawned and
/// again when the content changes.
fn build_stat_bars(
    mut commands: Commands,
    theme: Res<UiTheme>,
    content: Res<Content>,
    rows: Query<(Entity, Ref<AboveHotbar>)>,
    bars: Query<Entity, With<StatBar>>,
) {
    for (row, added) in &rows {
        if !(added.is_added() || content.is_changed()) {
            continue;
        }
        for bar in &bars {
            commands.entity(bar).despawn();
        }
        let stats = stat_bars(&theme, &content);
        let columns = stats.len().max(2) as f32;
        let width = (hotbar_width(&theme) - (columns - 1.0) * theme.slot_gap) / columns;
        commands.entity(row).with_children(|row| {
            for stat in stats {
                spawn_stat_bar(row, &theme, stat, width);
            }
        });
    }
}

fn spawn_stat_bar(row: &mut ChildSpawnerCommands, theme: &UiTheme, stat: ShownStat, width: f32) {
    let ShownStat {
        id,
        name,
        color,
        warns,
    } = stat;
    let shown = Bar {
        fraction: 1.0,
        color,
        vertical: false,
    };
    let mut spawned = row.spawn((
        Name::new(name),
        StatBar(id.clone()),
        bar(theme, shown, width, ABOVE_HOTBAR_HEIGHT),
        Pickable::IGNORE,
    ));
    if let Some(warns) = warns {
        spawned.insert(WarningBar { warns, color });
    }
    spawned.with_child((
        // Centred over the bar.
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        Pickable::IGNORE,
        children![(
            StatLabel(id),
            Text::default(),
            theme.text_font(),
            TextColor(theme.text),
            TextShadow {
                offset: Vec2::splat(1.0),
                ..default()
            },
            Pickable::IGNORE,
        )],
    ));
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

/// The bar of a stat that's warning pulses, its frame too, which is all
/// that shows of one at none; any other is its own colour.
fn pulse_bars(
    time: Res<Time>,
    theme: Res<UiTheme>,
    player: Option<Single<&Stats, With<LocalPlayer>>>,
    mut bars: Query<(&StatBar, &WarningBar, &mut Bar, &mut BorderColor)>,
) {
    let Some(stats) = player else {
        return;
    };
    let along = 0.5 - 0.5 * (time.elapsed_secs_wrapped() * PULSES * TAU).cos();
    for (StatBar(id), warning, mut bar, mut frame) in &mut bars {
        let warns = (stats.get(id)).is_some_and(|stat| warning.warns.at(stat.value));
        let (color, edge) = if warns {
            let flash = warning.warns.flash;
            let to = flash.unwrap_or_else(|| Color::BLACK.mix(&warning.color, DIMMEST));
            let lit = flash.unwrap_or(warning.color);
            (
                warning.color.mix(&to, along),
                theme.slot_edge.mix(&lit, along),
            )
        } else {
            (warning.color, theme.slot_edge)
        };
        frame.set_if_neq(BorderColor::all(edge));
        if bar.color != color {
            bar.color = color;
        }
    }
}

/// Each bar shows its stat, in survival, once the server's sent them.
fn show_stats(
    player: Option<Single<(Option<Ref<Stats>>, Option<Ref<GameMode>>), With<LocalPlayer>>>,
    mut rows: Query<&mut Node, With<AboveHotbar>>,
    mut bars: Query<(&StatBar, &mut Bar)>,
    mut labels: Query<(&StatLabel, &mut Text)>,
) {
    let (stats, mode) = match player {
        Some(player) => player.into_inner(),
        None => (None, None),
    };
    let survival = mode.as_ref().is_some_and(|mode| !mode.is_creative());
    let shown = survival && stats.is_some();
    let display = if shown { Display::Flex } else { Display::None };
    for mut row in &mut rows {
        if row.display != display {
            row.display = display;
        }
    }
    let Some(stats) = stats else {
        return;
    };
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
        let wanted = stat_text(stat.value, stat.max);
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

/// The colour fades as the flash runs out.
fn fade_flash(time: Res<Time>, mut flashes: Query<(&mut ScreenFlash, &mut BackgroundColor)>) {
    for (mut flash, mut color) in &mut flashes {
        flash.left = (flash.left - time.delta_secs()).max(0.0);
        let alpha = FLASH_ALPHA * flash.left / FLASH_TIME;
        color.set_if_neq(BackgroundColor(flash.color.with_alpha(alpha)));
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;

    use super::*;
    use crate::{hotbar_ui::AboveHotbar, net::FromServer};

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
        app.world_mut().spawn((AboveHotbar, Node::default()));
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

    /// The health bar, whether its row shows, and what it says.
    fn health_bar(app: &mut App) -> (Bar, bool, String) {
        let world = app.world_mut();
        let shown = world
            .query_filtered::<&Node, With<AboveHotbar>>()
            .single(world)
            .unwrap()
            .display
            != Display::None;
        let (entity, bar) = world
            .query::<(Entity, &Bar, &StatBar)>()
            .iter(world)
            .find(|(_, _, stat)| stat.0 == HEALTH)
            .map(|(entity, bar, _)| (entity, *bar))
            .unwrap();
        let label = world.get::<Children>(entity).unwrap()[1];
        let label = world.get::<Children>(label).unwrap()[0];
        let text = world.get::<Text>(label).unwrap().0.clone();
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
        assert_eq!(text, "65 / 100");
        assert!(flash(&mut app) > 0.0);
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

    /// Health's bar, then each of the content's stats', in its colour,
    /// sharing the row; built again for other content.
    #[test]
    fn a_bar_for_each_stat() {
        let (mut app, _) = app();
        let bars = |app: &mut App| {
            let world = app.world_mut();
            let row = world
                .query_filtered::<&Children, With<AboveHotbar>>()
                .single(world)
                .unwrap()
                .to_vec();
            (row.iter())
                .map(|&bar| {
                    let world = app.world();
                    let id = world.get::<StatBar>(bar).unwrap().0.clone();
                    (id, world.get::<Bar>(bar).unwrap().color)
                })
                .collect::<Vec<_>>()
        };
        let theme = UiTheme::default();
        let hunger = defaria_core::content::fixture()
            .stat("fixture:hunger")
            .unwrap();
        assert_eq!(
            bars(&mut app),
            [
                (HEALTH.into(), theme.health),
                (hunger.id.clone(), hunger.color)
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
        // At none, the bar's empty: its frame pulses.
        let frame = |app: &mut App| {
            let world = app.world_mut();
            (world.query::<(&StatBar, &BorderColor)>().iter(world))
                .find(|(stat, _)| stat.0 == hunger.id)
                .map(|(_, frame)| *frame)
                .unwrap()
        };
        let still = BorderColor::all(UiTheme::default().slot_edge);
        send(&mut app, with(90.0, 0.0));
        let frames = (0..10).map(|_| {
            app.update();
            frame(&mut app)
        });
        assert!(frames.filter(|&frame| frame != still).count() > 5);
        send(&mut app, with(90.0, 80.0));
        assert_eq!(pulse(&mut app), 0.0, "fed");
        assert_eq!(frame(&mut app), still);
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
        assert_eq!(stat_text(100.0, 100.0), "100 / 100");
        assert_eq!(stat_text(0.2, 100.0), "1 / 100");
        assert_eq!(stat_text(0.0, 100.0), "0 / 100");
    }
}
