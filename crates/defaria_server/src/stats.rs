//! Players' stats on the server (the types are `defaria_core::stats`):
//! damage taking health, health coming back, dying and respawning, and
//! each client told its player's stats when they change.
//!
//! - **Damage** is a [`Damage`] message, from whatever hurts a player: a
//!   fall ([`fall`]) or a command, and later creatures, lava, the cold. It
//!   takes health from a survival player who's alive; creative players
//!   aren't hurt.
//! - **Health comes back** on its own, [`REGEN_AMOUNT`] every
//!   [`REGEN_INTERVAL`] seconds once a survival player hasn't been hurt
//!   for [`REGEN_DELAY`]. (When there's hunger, it should come from food.)
//! - **At no health a player dies** ([`Dead`]): everyone is told how, and
//!   their client shows it until they ask to respawn
//!   (`ClientMessage::Respawn`). They come back where players start, with
//!   every stat full and what they carried. A player saved dead (who left
//!   from the death screen) is dead again as they join.

pub mod fall;

use bevy::prelude::*;

use crate::server::{Connection, PlayerInputs, ReceiveSystems, TurnClient};
use defaria_core::{
    chat::{ChatKind, ChatLine},
    game_mode::GameMode,
    net::{ClientMessage, ServerMessage},
    physics::Body,
    player::{EYE_HEIGHT, Player, start_pose},
    stats::{DamageCause, StatKind, Stats},
};
use fall::Fall;

/// Seconds after being hurt before health starts coming back.
pub const REGEN_DELAY: f32 = 8.0;
/// Seconds between each [`REGEN_AMOUNT`] of health coming back.
pub const REGEN_INTERVAL: f32 = 1.0;
/// Health that comes back each [`REGEN_INTERVAL`]: from nothing to full
/// in under two minutes.
pub const REGEN_AMOUNT: f32 = 1.0;

pub struct StatsPlugin;

impl Plugin for StatsPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Stats>()
            .register_type::<Dead>()
            .register_type::<Hurt>()
            .add_message::<Damage>()
            .add_observer(give_stats)
            .add_systems(
                PreUpdate,
                (respawn, fall::hurt_by_falls).chain().after(ReceiveSystems),
            )
            .add_systems(
                Update,
                (take_damage, regenerate, die).chain().in_set(StatSystems),
            )
            .add_systems(Last, send_stats);
    }
}

/// Where damage is taken and players die, in `Update`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct StatSystems;

/// Something hurt a player: take `amount` of its health.
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct Damage {
    pub target: Entity,
    pub amount: f32,
    pub cause: DamageCause,
}

/// A player whose health ran out, until they respawn.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct Dead;

/// When a player was last hurt, and by what.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct Hurt {
    /// Seconds since they were last hurt (or since they joined).
    pub since: f32,
    /// What hurt them last, if anything has since they joined or
    /// respawned: what they died of, if they die.
    pub cause: Option<DamageCause>,
    /// Seconds toward the next [`REGEN_AMOUNT`] of health.
    regen: f32,
}

/// Every player has stats (full, unless `inventory::player` gives them
/// what they were saved with), and a fall and a hurt to keep track of.
fn give_stats(add: On<Add<Player>>, mut commands: Commands) {
    commands
        .entity(add.entity)
        .insert_if_new((Stats::default(), Fall::default(), Hurt::default()));
}

/// Takes the health damage says from survival players who are alive.
fn take_damage(
    mut damage: MessageReader<Damage>,
    mut players: Query<(&mut Stats, &mut Hurt, Option<&GameMode>), Without<Dead>>,
) {
    for &Damage {
        target,
        amount,
        cause,
    } in damage.read()
    {
        let Ok((mut stats, mut hurt, mode)) = players.get_mut(target) else {
            continue;
        };
        // Without a game mode, a player plays as in creative.
        if mode.is_none_or(|mode| mode.is_creative()) || amount <= 0.0 {
            continue;
        }
        if let Some(health) = stats.get_mut(StatKind::Health) {
            health.change(-amount);
        }
        *hurt = Hurt {
            since: 0.0,
            cause: Some(cause),
            regen: 0.0,
        };
    }
}

/// Health comes back to survival players a little at a time, once they
/// haven't been hurt for a while.
fn regenerate(
    time: Res<Time>,
    mut players: Query<(&mut Stats, &mut Hurt, Option<&GameMode>), Without<Dead>>,
) {
    let dt = time.delta_secs();
    for (mut stats, mut hurt, mode) in &mut players {
        hurt.since += dt;
        let Some(health) = stats.get(StatKind::Health) else {
            continue;
        };
        let healing = mode.is_some_and(|mode| !mode.is_creative())
            && hurt.since >= REGEN_DELAY
            && health.value < health.max;
        if !healing {
            hurt.regen = 0.0;
            continue;
        }
        hurt.regen += dt;
        let mut gained = 0.0;
        while hurt.regen >= REGEN_INTERVAL {
            hurt.regen -= REGEN_INTERVAL;
            gained += REGEN_AMOUNT;
        }
        if gained > 0.0
            && let Some(health) = stats.get_mut(StatKind::Health)
        {
            health.change(gained);
        }
    }
}

/// A player whose health ran out dies: everyone is told how (unless
/// they were dead already as they joined), and their client shows it.
fn die(
    mut commands: Commands,
    players: Query<(Entity, &Stats, &Hurt, Option<&Name>), Without<Dead>>,
    mut connections: Query<(Entity, &mut Connection)>,
) {
    for (entity, stats, hurt, name) in &players {
        if !stats.is_dead() {
            continue;
        }
        commands.entity(entity).insert(Dead);
        let name = name.map_or("A player", Name::as_str);
        let text = hurt
            .cause
            .unwrap_or(DamageCause::Command)
            .death_message(name);
        if let Ok((_, mut connection)) = connections.get_mut(entity) {
            connection.send(ServerMessage::Died(text.clone()));
        }
        if hurt.cause.is_none() {
            continue;
        }
        info!("{text}");
        let line = ChatLine {
            kind: ChatKind::Notice,
            from: None,
            text,
        };
        for (_, mut connection) in &mut connections {
            connection.send(ServerMessage::Chat(line.clone()));
        }
    }
}

/// A dead player who asks to respawn comes back where players start,
/// standing, with every stat full.
fn respawn(
    mut commands: Commands,
    mut players: Query<
        (
            Entity,
            &Connection,
            &mut Stats,
            &mut Hurt,
            &mut Body,
            &mut Player,
            &mut Transform,
            Option<&mut Fall>,
            Option<&mut PlayerInputs>,
        ),
        With<Dead>,
    >,
) {
    for (
        entity,
        connection,
        mut stats,
        mut hurt,
        mut body,
        mut player,
        mut transform,
        fall,
        inputs,
    ) in &mut players
    {
        let asked = connection.inbox().contains(&ClientMessage::Respawn);
        if !asked {
            continue;
        }
        commands.entity(entity).remove::<Dead>();
        stats.restore();
        *hurt = Hurt::default();
        let (feet, look) = start_pose();
        body.teleport(feet);
        body.velocity = default();
        transform.translation = feet.as_vec3();
        player.flying = false;
        player.eye_height = EYE_HEIGHT;
        player.previous_eye_height = EYE_HEIGHT;
        player.drawn_eye_height = EYE_HEIGHT;
        if let Some(mut fall) = fall {
            fall.reset();
        }
        if let Some(mut inputs) = inputs {
            inputs.moved_now();
        }
        commands.entity(entity).insert(TurnClient(look));
    }
}

/// Sends each client its player's stats as it joins and when they
/// change.
fn send_stats(mut players: Query<(&mut Connection, Ref<Stats>)>) {
    for (mut connection, stats) in &mut players {
        if stats.is_changed() {
            connection.send(ServerMessage::Stats((*stats).clone()));
        }
    }
}

/// Sets `player`'s health to `value` (kept within its most), as the
/// `health` command does: lowering it counts as being hurt, and at none
/// they die. Returns the health they have now.
pub fn set_health(world: &mut World, player: Entity, value: f32) -> Result<f32, String> {
    let mut entity = world
        .get_entity_mut(player)
        .map_err(|_| "health: there's no player".to_string())?;
    if entity.contains::<Dead>() {
        return Err("health: the player is dead; they respawn with full health".into());
    }
    let mut stats = entity
        .get_mut::<Stats>()
        .ok_or("health: the player has no health")?;
    let health = stats
        .get_mut(StatKind::Health)
        .ok_or("health: the player has no health")?;
    let before = health.value;
    health.change(value - before);
    let now = health.value;
    if now < before
        && let Some(mut hurt) = entity.get_mut::<Hurt>()
    {
        *hurt = Hurt {
            since: 0.0,
            cause: Some(DamageCause::Command),
            regen: 0.0,
        };
    }
    Ok(now)
}

/// What `player`'s health is, for the `health` command.
pub fn report_health(world: &World, player: Entity) -> Result<String, String> {
    let entity = world
        .get_entity(player)
        .map_err(|_| "health: there's no player".to_string())?;
    let health = entity
        .get::<Stats>()
        .and_then(|stats| stats.get(StatKind::Health))
        .ok_or("health: the player has no health")?;
    let dead = if entity.contains::<Dead>() {
        " (dead)"
    } else {
        ""
    };
    Ok(format!("health {} of {}{dead}", health.value, health.max))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::{math::DVec3, time::TimeUpdateStrategy};

    use super::*;
    use defaria_core::{
        net::{ClientLink, link},
        player::{Look, player},
        stats::MAX_HEALTH,
    };

    /// An app with stats and a survival player connected to a client.
    fn app() -> (App, Entity, ClientLink) {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .add_plugins(StatsPlugin);
        let (client, server) = link();
        let player = app
            .world_mut()
            .spawn((
                Name::new("Ada"),
                player(DVec3::new(0.0, 500.0, 0.0), Look::default()),
                GameMode::Survival,
                Connection::new(server),
                PlayerInputs::new(true),
            ))
            .id();
        app.update();
        (app, player, client)
    }

    fn health(app: &App, player: Entity) -> f32 {
        app.world().get::<Stats>(player).unwrap().health()
    }

    fn hurt(app: &mut App, player: Entity, amount: f32) {
        app.world_mut().write_message(Damage {
            target: player,
            amount,
            cause: DamageCause::Fall,
        });
        app.update();
    }

    #[test]
    fn damage_takes_health_in_survival_only() {
        let (mut app, player, mut client) = app();
        assert!(
            (client.receive().iter()).any(|message| matches!(message, ServerMessage::Stats(_))),
            "sent as it joins"
        );
        hurt(&mut app, player, 30.0);
        assert_eq!(health(&app, player), MAX_HEALTH - 30.0);
        let sent = client.receive();
        assert!(sent.contains(&ServerMessage::Stats(
            app.world().get::<Stats>(player).unwrap().clone()
        )));

        *app.world_mut().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
        hurt(&mut app, player, 30.0);
        assert_eq!(health(&app, player), MAX_HEALTH - 30.0);
    }

    /// Health comes back once a player hasn't been hurt for a while, a
    /// little at a time, up to full; being hurt again starts the wait
    /// over.
    #[test]
    fn health_comes_back_after_a_while() {
        let (mut app, player, _client) = app();
        hurt(&mut app, player, 10.0);
        let frames = |seconds: f32| (seconds / 0.1).round() as usize;
        for _ in 0..frames(REGEN_DELAY - 0.5) {
            app.update();
        }
        assert_eq!(health(&app, player), MAX_HEALTH - 10.0, "not yet");
        for _ in 0..frames(0.5 + 3.0 * REGEN_INTERVAL) + 1 {
            app.update();
        }
        let healed = health(&app, player);
        assert_eq!(healed, MAX_HEALTH - 10.0 + 3.0 * REGEN_AMOUNT);
        hurt(&mut app, player, 1.0);
        for _ in 0..frames(REGEN_DELAY - 0.5) {
            app.update();
        }
        assert_eq!(health(&app, player), healed - 1.0, "the wait starts over");
        for _ in 0..frames(200.0) {
            app.update();
        }
        assert_eq!(health(&app, player), MAX_HEALTH);
    }

    /// At no health the player dies: they and everyone are told how, and
    /// they take no more damage until they respawn where players start,
    /// full.
    #[test]
    fn a_player_dies_and_respawns() {
        let (mut app, player, mut client) = app();
        client.receive();
        hurt(&mut app, player, MAX_HEALTH + 50.0);
        assert!(app.world().get::<Dead>(player).is_some());
        let sent = client.receive();
        let died = "Ada hit the ground too hard";
        assert!(sent.contains(&ServerMessage::Died(died.into())), "{sent:?}");
        assert!(
            (sent.iter())
                .any(|message| matches!(message, ServerMessage::Chat(line) if line.text == died))
        );
        hurt(&mut app, player, 5.0);
        assert_eq!(health(&app, player), 0.0);

        // Its connection takes what the client sent at the start of a
        // frame (`server::receive`), which this app hasn't got.
        let world = app.world_mut();
        world
            .get_mut::<Connection>(player)
            .unwrap()
            .set_inbox(vec![ClientMessage::Respawn]);
        app.update();
        assert!(app.world().get::<Dead>(player).is_none());
        assert_eq!(health(&app, player), MAX_HEALTH);
        let (feet, _) = start_pose();
        assert_eq!(app.world().get::<Body>(player).unwrap().position, feet);
        assert!(app.world().get::<TurnClient>(player).is_some());
    }

    /// A player saved dead is dead again as they join: they're shown it,
    /// but nobody else is told they died again.
    #[test]
    fn a_player_saved_dead_joins_dead() {
        let (mut app, player, mut client) = app();
        client.receive();
        let mut stats = Stats::default();
        stats.get_mut(StatKind::Health).unwrap().value = 0.0;
        let world = app.world_mut();
        world.entity_mut(player).insert((stats, Hurt::default()));
        app.update();
        assert!(app.world().get::<Dead>(player).is_some());
        let sent = client.receive();
        assert!(sent.contains(&ServerMessage::Died("Ada died".into())));
        assert!(
            !(sent.iter()).any(|message| matches!(message, ServerMessage::Chat(_))),
            "{sent:?}"
        );
    }

    #[test]
    fn the_health_command_sets_it() {
        let (mut app, player, _client) = app();
        assert_eq!(set_health(app.world_mut(), player, 40.0), Ok(40.0));
        assert_eq!(set_health(app.world_mut(), player, 400.0), Ok(MAX_HEALTH));
        assert_eq!(
            report_health(app.world(), player),
            Ok(format!("health {MAX_HEALTH} of {MAX_HEALTH}"))
        );
        assert_eq!(set_health(app.world_mut(), player, 0.0), Ok(0.0));
        app.update();
        assert!(app.world().get::<Dead>(player).is_some());
        assert!(set_health(app.world_mut(), player, 10.0).is_err());
    }
}
