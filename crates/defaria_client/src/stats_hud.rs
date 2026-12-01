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
//! health flashes the screen red for a moment.

use bevy::prelude::*;

use crate::{
    hotbar_ui::{ABOVE_HOTBAR_HEIGHT, AboveHotbar, hotbar_width},
    net::FromServer,
    ui::{Bar, UiTheme, bar},
};
use defaria_core::{
    content::Content,
    game_mode::GameMode,
    net::ServerMessage,
    player::LocalPlayer,
    stats::{HEALTH, Stats},
};

/// How long the screen flashes red when the player is hurt, in seconds.
const FLASH_TIME: f32 = 0.4;
/// How red it starts.
const FLASH_ALPHA: f32 = 0.3;

pub struct StatsHudPlugin;

impl Plugin for StatsHudPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Stats>()
            .register_type::<StatBar>()
            .register_type::<HurtFlash>()
            .add_systems(Startup, spawn_flash)
            .add_systems(
                Update,
                (take_stats, build_stat_bars, (show_stats, fade_flash)).chain(),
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

/// The red over the screen when the player is hurt: seconds left of it.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct HurtFlash(pub f32);

/// The stats with a bar, in order, as their id, name and colour: health,
/// then each the content defines.
fn stat_bars(theme: &UiTheme, content: &Content) -> Vec<(String, String, Color)> {
    std::iter::once((HEALTH.to_string(), "Health".to_string(), theme.health))
        .chain((content.stats.iter()).map(|kind| (kind.id.clone(), kind.name.clone(), kind.color)))
        .collect()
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
            for (id, name, color) in stats {
                spawn_stat_bar(row, &theme, id, name, color, width);
            }
        });
    }
}

fn spawn_stat_bar(
    row: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    id: String,
    name: String,
    color: Color,
    width: f32,
) {
    let shown = Bar {
        fraction: 1.0,
        color,
        vertical: false,
    };
    row.spawn((
        Name::new(name),
        StatBar(id.clone()),
        bar(theme, shown, width, ABOVE_HOTBAR_HEIGHT),
        Pickable::IGNORE,
    ))
    .with_child((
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
/// screen when health went down.
fn take_stats(
    mut commands: Commands,
    mut messages: MessageReader<FromServer>,
    player: Option<Single<(Entity, Option<&Stats>), With<LocalPlayer>>>,
    mut flashes: Query<&mut HurtFlash>,
) {
    let Some(player) = player else {
        return;
    };
    let (entity, had) = player.into_inner();
    let mut health = had.map(Stats::health);
    for FromServer(message) in messages.read() {
        let ServerMessage::Stats(stats) = message else {
            continue;
        };
        if health.is_some_and(|before| stats.health() < before) {
            for mut flash in &mut flashes {
                flash.0 = FLASH_TIME;
            }
        }
        health = Some(stats.health());
        commands.entity(entity).insert(stats.clone());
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
        Name::new("Hurt flash"),
        HurtFlash::default(),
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

/// The red fades as the flash runs out.
fn fade_flash(
    time: Res<Time>,
    theme: Res<UiTheme>,
    mut flashes: Query<(&mut HurtFlash, &mut BackgroundColor)>,
) {
    for (mut flash, mut color) in &mut flashes {
        flash.0 = (flash.0 - time.delta_secs()).max(0.0);
        let alpha = FLASH_ALPHA * flash.0 / FLASH_TIME;
        color.set_if_neq(BackgroundColor(theme.health.with_alpha(alpha)));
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
        world.query::<&HurtFlash>().single(world).unwrap().0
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

    #[test]
    fn stats_read_in_whole_numbers_rounded_up() {
        assert_eq!(stat_text(100.0, 100.0), "100 / 100");
        assert_eq!(stat_text(0.2, 100.0), "1 / 100");
        assert_eq!(stat_text(0.0, 100.0), "0 / 100");
    }
}
