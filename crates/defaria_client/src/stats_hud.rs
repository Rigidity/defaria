//! The player's stats on the HUD (see `defaria_core::stats`): a bar for
//! each, in the row above the hotbar (`hotbar_ui::AboveHotbar`), with
//! how much of it the player has. Two fit side by side, health on the
//! left (a third needs the row to grow). They show in survival only,
//! since creative players aren't hurt; in creative the row takes no
//! room.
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
    game_mode::GameMode,
    net::ServerMessage,
    player::LocalPlayer,
    stats::{StatKind, Stats},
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
            .add_observer(spawn_stat_bars)
            .add_systems(Startup, spawn_flash)
            .add_systems(Update, (take_stats, (show_stats, fade_flash)).chain());
    }
}

/// The bar of one of the local player's stats.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct StatBar(pub StatKind);

/// The numbers on a [`StatBar`].
#[derive(Component, Debug, Clone, Copy)]
struct StatLabel(StatKind);

/// The red over the screen when the player is hurt: seconds left of it.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct HurtFlash(pub f32);

/// The colour of a stat's bar.
pub fn stat_color(theme: &UiTheme, kind: StatKind) -> Color {
    match kind {
        StatKind::Health => theme.health,
    }
}

/// What a stat's bar says: how much, of how much. Shown in whole
/// numbers, rounded up, so a player with any health left never reads 0.
pub fn stat_text(value: f32, max: f32) -> String {
    format!("{} / {}", value.ceil(), max.ceil())
}

/// A bar for each kind of stat, in the row above the hotbar, hidden until
/// there's something to show.
fn spawn_stat_bars(add: On<Add<AboveHotbar>>, mut commands: Commands, theme: Res<UiTheme>) {
    let width = (hotbar_width(&theme) - theme.slot_gap) / 2.0;
    commands.entity(add.entity).with_children(|row| {
        for kind in StatKind::ALL {
            let shown = Bar {
                fraction: 1.0,
                color: stat_color(&theme, kind),
                vertical: false,
            };
            row.spawn((
                Name::new(kind.name()),
                StatBar(kind),
                bar(&theme, shown, width, ABOVE_HOTBAR_HEIGHT),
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
                    StatLabel(kind),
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
    });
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
    for (&StatBar(kind), mut bar) in &mut bars {
        let fraction = stats.get(kind).fraction();
        if bar.fraction != fraction {
            bar.fraction = fraction;
        }
    }
    for (&StatLabel(kind), mut text) in &mut labels {
        let stat = stats.get(kind);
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
    use defaria_core::stats::StatKind;

    fn app() -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .init_resource::<UiTheme>()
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
        Stats::with_values(&[(StatKind::Health, health)].into())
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
            .query::<(Entity, &Bar)>()
            .single(world)
            .map(|(entity, bar)| (entity, *bar))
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

    #[test]
    fn stats_read_in_whole_numbers_rounded_up() {
        assert_eq!(stat_text(100.0, 100.0), "100 / 100");
        assert_eq!(stat_text(0.2, 100.0), "1 / 100");
        assert_eq!(stat_text(0.0, 100.0), "0 / 100");
    }
}
