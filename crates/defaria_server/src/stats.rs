//! Players' stats on the server (the types are `defaria_core::stats`):
//! damage taking health, health coming back, dying and respawning, and
//! each client told its player's stats when they change.
//!
//! - **Damage** is a [`Damage`] message, from whatever hurts a player: a
//!   fall ([`fall`]) or a command, and later creatures, lava, the cold. It
//!   takes health from a survival player who's alive; creative players
//!   aren't hurt.
//! - **Health comes back** on its own, as the planet's player says (its
//!   `health.regen`): its `rate` a second, taken once each
//!   [`REGEN_INTERVAL`], once a survival player hasn't been hurt
//!   for its `delay`, while they're fed: while each stat with
//!   `heals` (hunger) is above its `above`, which each health uses
//!   `cost` of. With no such stat, it comes back for free.
//! - **Mods' stats** (`stats/`, `content::StatKind`) change by their
//!   `rate` once a second ([`STAT_TICK`]) for a survival player who's
//!   alive, plus what hazards where they've been added ([`HazardChanges`]), and by their `activity` for what it did meanwhile (sprinting,
//!   jumping, mining: [`exertion`]), and while one is at none, or at its
//!   most, it takes the health its `at_none` or `at_most` says, a
//!   [`Damage`] like any other.
//! - **At no health a player dies** ([`Dead`]): everyone is told how, and
//!   their client shows it until they ask to respawn
//!   (`ClientMessage::Respawn`). They come back on the ground at their
//!   respawn point (`respawn_point`), or where players start (`spawn`),
//!   with their stats as a new player's. A survival player leaves what they carried in
//!   a gravestone where they died (`grave`).
//!   A player saved dead (who left from the death screen) is dead again
//!   as they join (`inventory::player`).

pub mod exertion;
pub mod fall;

use bevy::prelude::*;

use crate::{
    mining::HitLanded,
    respawn_point::{CheckAir, CheckingRespawnPoint, RespawnPoint, put_at_start},
    server::{Connection, ReceiveSystems},
    spawn::{PlaceOnGround, SpawnSystems, put_player},
};
use defaria_core::{
    chat::{ChatKind, ChatLine},
    content::{Content, Heals},
    game_mode::GameMode,
    net::{ClientMessage, ServerMessage},
    player::Player,
    stats::Stats,
};
use exertion::Exertion;
use fall::Fall;

/// Seconds between each time health comes back, that many seconds' worth
/// at once, so a client is sent it at most this often.
pub const REGEN_INTERVAL: f32 = 1.0;
/// Seconds between each change of the mods' stats: each changes by its
/// `rate` (a second's worth) at once, so a client is sent them at most
/// this often.
pub const STAT_TICK: f32 = 1.0;

pub struct StatsPlugin;

impl Plugin for StatsPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Stats>()
            .register_type::<Dead>()
            .register_type::<Hurt>()
            .register_type::<Fall>()
            .register_type::<Exertion>()
            .register_type::<HazardChanges>()
            .add_message::<Damage>()
            .add_message::<PlayerDied>()
            .add_message::<HitLanded>()
            .init_resource::<IncomingDamage>()
            .add_observer(give_stats)
            .configure_sets(
                Update,
                DamageFilter
                    .after(collect_damage)
                    .before(take_damage)
                    .in_set(StatSystems),
            )
            .add_systems(
                PreUpdate,
                (
                    respawn.before(SpawnSystems),
                    fall::hurt_by_falls.after(SpawnSystems),
                )
                    .after(ReceiveSystems),
            )
            .add_systems(
                Update,
                (
                    exertion::count_mining,
                    tick_stats,
                    collect_damage,
                    take_damage,
                    regenerate,
                    die,
                )
                    .chain()
                    .in_set(StatSystems),
            )
            .add_systems(Last, (show_death, send_stats));
    }
}

/// Where damage is taken and players die, in `Update`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct StatSystems;

/// Where this frame's damage can be changed, or dropped, before it's
/// taken: between taking in the [`Damage`] messages and taking the
/// health, in [`IncomingDamage`]. Mods' main scripts' `on_damage` runs
/// here.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct DamageFilter;

/// This frame's damage, in the order it came, until it's taken.
#[derive(Resource, Debug, Default)]
pub struct IncomingDamage(pub Vec<Damage>);

/// Something hurt a player: take `amount` of its health.
#[derive(Message, Debug, Clone, PartialEq)]
pub struct Damage {
    pub target: Entity,
    pub amount: f32,
    pub cause: DamageCause,
}

/// How much more each of a player's stats changes, beside its own
/// `rate`, for the hazards where they've been (`hazard`): what they
/// touched and their planet's atmosphere, added up as it happens, and
/// taken as the stats next tick.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
#[reflect(Component)]
pub struct HazardChanges {
    pub amounts: Vec<(String, f32)>,
    /// Stats held at zero this frame, even between stat ticks.
    pub empties: Vec<String>,
}

impl HazardChanges {
    /// Adds `amount` to stat `id`'s.
    pub fn add(&mut self, id: &str, amount: f32) {
        match self.amounts.iter_mut().find(|(there, _)| there == id) {
            Some((_, there)) => *there += amount,
            None => self.amounts.push((id.to_string(), amount)),
        }
    }

    /// Stat `id`'s, and none left.
    fn take(&mut self, id: &str) -> f32 {
        (self.amounts.iter_mut())
            .find(|(there, _)| there == id)
            .map_or(0.0, |(_, amount)| std::mem::take(amount))
    }
}

/// What took a player's health, which says how they died.
#[derive(Reflect, Debug, Clone, PartialEq, Eq)]
pub enum DamageCause {
    /// Landing too hard: the planet's player's `fall.death`, with
    /// `{player}` for the player's name.
    Fall(String),
    /// A server command (`health`).
    Command,
    /// A mod's stat at none or at its most: its `at_none.death` or
    /// `at_most.death`, with `{player}` for the player's name.
    Stat(String),
    /// A script (`player:damage`), which says how they died, after their
    /// name: `"fell into the spikes"`.
    Script(String),
    /// A block or fluid they were in or touching (`hazard`): its
    /// `contact.death`, with `{player}` for the player's name.
    Contact(String),
}

impl DamageCause {
    /// What a script's `on_damage` is told it is: `"fall"`, `"command"`,
    /// `"stat"` (a mod's stat at none or at its most, starving), `"contact"` (lava), or a
    /// script's own words.
    pub fn name(&self) -> &str {
        match self {
            DamageCause::Fall(_) => "fall",
            DamageCause::Command => "command",
            DamageCause::Stat(_) => "stat",
            DamageCause::Contact(_) => "contact",
            DamageCause::Script(how) => how,
        }
    }

    /// How someone called `name` died of it, to tell everyone.
    pub fn death_message(&self, name: &str) -> String {
        match self {
            DamageCause::Command => format!("{name} died"),
            DamageCause::Fall(death) | DamageCause::Stat(death) | DamageCause::Contact(death) => {
                death.replace("{player}", name)
            }
            DamageCause::Script(how) => format!("{name} {how}"),
        }
    }
}

/// A player whose health ran out, until they respawn, and how they died,
/// to show them.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Eq)]
#[reflect(Component)]
pub struct Dead(pub String);

impl Dead {
    /// A player called `name` who was saved dead: how isn't saved.
    pub fn saved(name: Option<&Name>) -> Self {
        Self(format!("{} died", name.map_or("A player", Name::as_str)))
    }
}

/// When a player was last hurt, and by what.
#[derive(Component, Reflect, Debug, Clone, Default)]
#[reflect(Component)]
pub struct Hurt {
    /// Seconds since they were last hurt (or since they joined).
    pub since: f32,
    /// What hurt them last: what they die of, if they die.
    pub cause: Option<DamageCause>,
    /// Seconds toward the next time health comes back.
    regen: f32,
}

impl Hurt {
    /// Hurt just now, by `cause`.
    fn by(cause: DamageCause) -> Self {
        Self {
            since: 0.0,
            cause: Some(cause),
            regen: 0.0,
        }
    }
}

/// Every player has stats (a new player's, unless `inventory::player` gives them
/// what they were saved with), and a fall and a hurt to keep track of.
fn give_stats(add: On<Add<Player>>, mut commands: Commands, content: Res<Content>) {
    commands.entity(add.entity).insert_if_new((
        Stats::new(&content),
        Fall::default(),
        Hurt::default(),
        Exertion::default(),
    ));
}

/// Once each [`STAT_TICK`], each survival player's mod stats change by
/// their rate, and those at none or at their most hurt them as they say.
fn tick_stats(
    time: Res<Time>,
    content: Res<Content>,
    mut since: Local<f32>,
    mut players: Query<
        (
            Entity,
            &mut Stats,
            Option<&mut Exertion>,
            Option<&mut HazardChanges>,
            Option<&GameMode>,
        ),
        (Without<Dead>, Without<CheckAir>),
    >,
    mut damage: MessageWriter<Damage>,
) {
    *since += time.delta_secs();
    let mut ticks = 0;
    while *since >= STAT_TICK {
        *since -= STAT_TICK;
        ticks += 1;
    }
    if content.stats.is_empty() {
        return;
    }
    for (entity, mut stats, exertion, mut hazards, mode) in &mut players {
        let emptied = hazards
            .as_mut()
            .map(|h| std::mem::take(&mut h.empties))
            .unwrap_or_default();
        if ticks == 0 {
            for id in emptied {
                if let Some(stat) = stats.bypass_change_detection().get_mut(&id)
                    && stat.value != 0.0
                {
                    stat.value = 0.0;
                    stats.set_changed();
                }
            }
            continue;
        }
        let exertion = exertion
            .map(|mut exertion| exertion.take())
            .unwrap_or_default();
        if mode.is_none_or(|mode| mode.is_creative()) {
            continue;
        }
        for kind in &content.stats {
            let Some(stat) = stats.bypass_change_detection().get_mut(&kind.id) else {
                continue;
            };
            let (mut empty_ticks, mut full_ticks) = (0, 0);
            let before = *stat;
            let activity = &kind.activity;
            let exerted = activity.sprinting * exertion.sprinting
                + activity.jumping * exertion.jumps as f32
                + activity.mining * exertion.mining;
            // What the player did and hazards changed it by since the last
            // tick, together with the first: so one they fill or drain
            // reaches its most or none whatever its own rate.
            let mut owed = exerted
                + hazards
                    .as_mut()
                    .map_or(0.0, |hazards| hazards.take(&kind.id));
            for _ in 0..ticks {
                if emptied.contains(&kind.id) {
                    stat.value = 0.0;
                } else {
                    stat.change(kind.rate * STAT_TICK + std::mem::take(&mut owed));
                }
                if stat.value <= 0.0 {
                    empty_ticks += 1;
                }
                if stat.value >= stat.max {
                    full_ticks += 1;
                }
            }
            let changed = *stat != before;
            if changed {
                stats.set_changed();
            }
            for (at_limit, ticks) in [(&kind.at_none, empty_ticks), (&kind.at_most, full_ticks)] {
                if let Some(at_limit) = at_limit
                    && ticks > 0
                    && at_limit.damage > 0.0
                {
                    damage.write(Damage {
                        target: entity,
                        amount: at_limit.damage * STAT_TICK * ticks as f32,
                        cause: DamageCause::Stat(at_limit.death.clone()),
                    });
                }
            }
        }
    }
}

/// Takes in this frame's damage, to be taken.
fn collect_damage(mut damage: MessageReader<Damage>, mut incoming: ResMut<IncomingDamage>) {
    incoming.0.extend(damage.read().cloned());
}

/// Takes the health damage says from survival players who are alive.
fn take_damage(
    mut incoming: ResMut<IncomingDamage>,
    mut players: Query<
        (&mut Stats, &mut Hurt, Option<&GameMode>),
        (Without<Dead>, Without<CheckAir>),
    >,
) {
    for Damage {
        target,
        amount,
        cause,
    } in incoming.0.drain(..)
    {
        let Ok((mut stats, mut hurt, mode)) = players.get_mut(target) else {
            continue;
        };
        // Without a game mode, a player plays as in creative.
        if mode.is_none_or(|mode| mode.is_creative()) || amount <= 0.0 {
            continue;
        }
        stats.health_mut().change(-amount);
        *hurt = Hurt::by(cause);
    }
}

/// The stats that say when health comes back (`heals`), by id.
fn healers(content: &Content) -> impl Iterator<Item = (&str, Heals)> {
    (content.stats.iter()).filter_map(|kind| Some((kind.id.as_str(), kind.heals?)))
}

/// Whether the player is fed: each stat that says when health comes back
/// is above its `above`.
fn fed(content: &Content, stats: &Stats) -> bool {
    healers(content).all(|(id, heals)| stats.get(id).is_some_and(|stat| stat.value > heals.above))
}

/// Health comes back to survival players a little at a time, once they
/// haven't been hurt for a while, while they're fed, using what feeds
/// them.
fn regenerate(
    time: Res<Time>,
    content: Res<Content>,
    mut players: Query<
        (&mut Stats, &mut Hurt, Option<&GameMode>),
        (Without<Dead>, Without<CheckAir>),
    >,
) {
    let dt = time.delta_secs();
    let regen = content.player_rules().health.regen;
    for (mut stats, mut hurt, mode) in &mut players {
        hurt.since += dt;
        let Some(regen) = regen else {
            continue;
        };
        let health = stats.health_stat();
        let healing = mode.is_some_and(|mode| !mode.is_creative())
            && hurt.since >= regen.delay
            && health.value < health.max
            && fed(&content, &stats);
        if !healing {
            hurt.regen = 0.0;
            continue;
        }
        hurt.regen += dt;
        while hurt.regen >= REGEN_INTERVAL
            && stats.health_stat().value < health.max
            && fed(&content, &stats)
        {
            hurt.regen -= REGEN_INTERVAL;
            // What came back, which may be less than a whole point.
            let gained = stats.health_mut().change(regen.rate * REGEN_INTERVAL);
            for (id, heals) in healers(&content) {
                if let Some(stat) = stats.get_mut(id) {
                    stat.change(-heals.cost * gained);
                }
            }
        }
    }
}

/// A player's health ran out just now (not sent for one who joins
/// dead).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerDied {
    pub player: Entity,
}

/// A player whose health ran out dies, and everyone is told how.
fn die(
    mut commands: Commands,
    players: Query<(Entity, &Stats, &Hurt, Option<&Name>), (Without<Dead>, Without<CheckAir>)>,
    mut connections: Query<&mut Connection>,
    mut died: MessageWriter<PlayerDied>,
) {
    for (entity, stats, hurt, name) in &players {
        if !stats.is_dead() {
            continue;
        }
        let name = name.map_or("A player", Name::as_str);
        let text = hurt
            .cause
            .as_ref()
            .unwrap_or(&DamageCause::Command)
            .death_message(name);
        info!("{text}");
        let line = ChatLine {
            kind: ChatKind::Notice,
            from: None,
            text: text.clone(),
        };
        for mut connection in &mut connections {
            connection.send(ServerMessage::Chat(line.clone()));
        }
        commands.entity(entity).insert(Dead(text));
        died.write(PlayerDied { player: entity });
    }
}

/// Shows each player who died (or joined dead) that they did.
fn show_death(mut players: Query<(&mut Connection, &Dead), Added<Dead>>) {
    for (mut connection, dead) in &mut players {
        connection.send(ServerMessage::Died(dead.0.clone()));
    }
}

/// A dead player who asks to respawn comes back, with a new player's stats,
/// on the ground at their respawn point if they have one (checked once
/// it's loaded: `respawn_point`), or where players start.
pub fn respawn(
    mut commands: Commands,
    content: Res<Content>,
    mut players: Query<
        (
            Entity,
            &Connection,
            &mut Stats,
            &mut Hurt,
            Option<&mut Exertion>,
            Option<&RespawnPoint>,
        ),
        With<Dead>,
    >,
) {
    for (entity, connection, mut stats, mut hurt, exertion, point) in &mut players {
        if !connection.inbox().contains(&ClientMessage::Respawn) {
            continue;
        }
        *stats = Stats::new(&content);
        *hurt = Hurt::default();
        if let Some(mut exertion) = exertion {
            exertion.take();
        }
        let mut player = commands.entity(entity);
        // Where they died isn't where they are now.
        player.remove::<(Dead, HazardChanges, crate::hazard::ContactHits)>();
        match point {
            Some(&point) => {
                player
                    .queue(move |mut entity: EntityWorldMut| {
                        put_player(&mut entity, point.feet(), false, None);
                    })
                    .insert((PlaceOnGround, CheckingRespawnPoint, CheckAir::Bed));
            }
            None => {
                put_at_start(&mut player);
                player.insert(crate::respawn_point::CheckAir::Start);
            }
        }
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
        .ok_or("health: the player has no stats")?;
    let health = stats.health_mut();
    let before = health.value;
    health.change(value - before);
    let now = health.value;
    if now < before
        && let Some(mut hurt) = entity.get_mut::<Hurt>()
    {
        *hurt = Hurt::by(DamageCause::Command);
    }
    Ok(now)
}

/// The id of the stat `name` names: `health`, a mod's stat's id, or a
/// name with no mod, which is the first mod's stat so named.
fn stat_id(world: &World, name: &str) -> Result<String, String> {
    if name == defaria_core::stats::HEALTH {
        return Ok(name.into());
    }
    let content = world.resource::<Content>();
    let found = if name.contains(':') {
        content.stat(name)
    } else {
        // The first mod's, in load order (not the HUD's).
        (content.mods.iter()).find_map(|loaded| content.stat(&format!("{}:{name}", loaded.id)))
    };
    found
        .map(|kind| kind.id.clone())
        .ok_or_else(|| format!("stat: there's no stat `{name}`"))
}

/// Sets `player`'s stat `name` to `value` (kept within its most), as the
/// `stat` command does; health as the `health` command sets it. Returns
/// the stat's id and what it is now.
pub fn set_stat(
    world: &mut World,
    player: Entity,
    name: &str,
    value: f32,
) -> Result<(String, f32), String> {
    let id = stat_id(world, name)?;
    if id == defaria_core::stats::HEALTH {
        return Ok((id, set_health(world, player, value)?));
    }
    let mut entity = world
        .get_entity_mut(player)
        .map_err(|_| "stat: there's no player".to_string())?;
    let mut stats = entity
        .get_mut::<Stats>()
        .ok_or("stat: the player has no stats")?;
    let stat = stats
        .get_mut(&id)
        .ok_or_else(|| format!("stat: the player has no `{id}`"))?;
    let before = stat.value;
    stat.change(value - before);
    Ok((id, stat.value))
}

/// What `player`'s stat `name` is, for the `stat` command.
pub fn report_stat(world: &World, player: Entity, name: &str) -> Result<String, String> {
    let id = stat_id(world, name)?;
    let stat = world
        .get_entity(player)
        .map_err(|_| "stat: there's no player".to_string())?
        .get::<Stats>()
        .ok_or("stat: the player has no stats")?
        .get(&id)
        .ok_or_else(|| format!("stat: the player has no `{id}`"))?;
    Ok(format!("{id} {} of {}", stat.value, stat.max))
}

/// What `player`'s health is, for the `health` command.
pub fn report_health(world: &World, player: Entity) -> Result<String, String> {
    let entity = world
        .get_entity(player)
        .map_err(|_| "health: there's no player".to_string())?;
    let health = entity
        .get::<Stats>()
        .ok_or("health: the player has no stats")?
        .health_stat();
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
    use crate::server::{PlayerInputs, TurnClient};
    use defaria_core::{
        net::{ClientLink, link},
        physics::Body,
        player::{Look, player, start_pose},
        testing::MAX_HEALTH,
    };

    /// The fixture's player's wait before health comes back, and how much
    /// does a second.
    const REGEN_DELAY: f32 = 8.0;
    const REGEN_RATE: f32 = 1.0;

    /// An app with stats and a survival player connected to a client.
    fn app() -> (App, Entity, ClientLink) {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .insert_resource(defaria_core::content::fixture().clone())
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
            cause: DamageCause::Fall("{player} hit the ground too hard".into()),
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
        assert_eq!(healed, MAX_HEALTH - 10.0 + 3.0 * REGEN_RATE);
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

    /// The fixture's hunger feeds health (`heals`: above 50, half a hunger
    /// a health): health comes back only while hunger is over 50, using
    /// it up; at 50 or below it stops. Content with no such stat heals for
    /// free.
    #[test]
    fn health_comes_back_only_while_fed() {
        let (mut app, player, _client) = app();
        let set = |app: &mut App, health: f32, hunger_at: f32| {
            let mut stats = app.world_mut().get_mut::<Stats>(player).unwrap();
            stats.health_mut().value = health;
            stats.get_mut("fixture:hunger").unwrap().value = hunger_at;
        };
        let frames = |seconds: f32| (seconds / 0.1).round() as usize;
        set(&mut app, 50.0, 60.0);
        for _ in 0..frames(REGEN_DELAY + 4.0 * REGEN_INTERVAL) + 1 {
            app.update();
        }
        let healed = health(&app, player) - 50.0;
        assert_eq!(healed, 4.0 * REGEN_RATE, "fed");
        // Half a hunger each, and the rate's 0.05 a second for 12 seconds.
        let used = 60.0 - hunger(&app, player);
        assert!((used - (2.0 + 0.6)).abs() < 0.11, "{used}");

        // Just over the line: one point, which takes it under.
        set(&mut app, 50.0, 50.3);
        for _ in 0..frames(30.0) {
            app.update();
        }
        assert_eq!(health(&app, player), 51.0, "fed only while over 50");

        let mut content = defaria_core::content::fixture().clone();
        for kind in &mut content.stats {
            kind.heals = None;
        }
        app.insert_resource(content);
        for _ in 0..frames(3.0) {
            app.update();
        }
        assert!(
            health(&app, player) > 50.0,
            "no stat feeds health: for free"
        );
    }

    /// How health comes back is the planet's player's: its wait and rate,
    /// and with no `regen`, it doesn't.
    #[test]
    fn health_comes_back_as_the_player_says() {
        for (regen, healed) in [("{ delay: 2, rate: 4 }", 12.0), ("null", 0.0)] {
            let (mut app, player, _client) = app();
            app.insert_resource(defaria_core::testing::test_content(&[(
                "patches/fixture/players/human.json5",
                &format!("{{ health: {{ regen: {regen} }} }}"),
            )]));
            hurt(&mut app, player, 50.0);
            // The wait, three seconds of healing, and half of another.
            for _ in 0..55 {
                app.update();
            }
            assert_eq!(health(&app, player), 50.0 + healed, "{regen}");
        }
    }

    /// At no health the player dies: they and everyone are told how. Dead,
    /// they take no damage and don't heal, however long they wait, until
    /// they respawn where players start, full, to be put on the ground.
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
        let hurt_since = app.world().get::<Hurt>(player).unwrap().since;
        assert!(hurt_since > 0.0, "not hurt again while dead");
        for _ in 0..((REGEN_DELAY + 3.0 * REGEN_INTERVAL) / 0.1) as usize {
            app.update();
        }
        assert_eq!(health(&app, player), 0.0, "no healing while dead");
        assert!(app.world().get::<Dead>(player).is_some());

        app.world_mut()
            .entity_mut(player)
            .insert(crate::hazard::ContactHits::default());
        // Its connection takes what the client sent at the start of a
        // frame (`server::receive`), which this app hasn't got.
        let world = app.world_mut();
        world
            .get_mut::<Connection>(player)
            .unwrap()
            .set_inbox(vec![ClientMessage::Respawn]);
        app.update();
        assert!(app.world().get::<Dead>(player).is_none());
        assert!(
            app.world()
                .get::<crate::hazard::ContactHits>(player)
                .is_none()
        );
        assert_eq!(health(&app, player), MAX_HEALTH);
        let (feet, _) = start_pose();
        let world = app.world();
        assert_eq!(world.get::<Body>(player).unwrap().position, feet);
        assert!(world.get::<TurnClient>(player).is_some());
        assert!(world.get::<PlaceOnGround>(player).is_some());
    }

    /// A player who joins dead (`Dead` as they're loaded) is shown it, but
    /// nobody is told they died again.
    #[test]
    fn a_player_who_joins_dead_is_shown_it() {
        let (mut app, player, mut client) = app();
        client.receive();
        let mut stats = Stats::new(defaria_core::content::fixture());
        stats.health_mut().value = 0.0;
        let world = app.world_mut();
        world
            .entity_mut(player)
            .insert((stats, Dead::saved(Some(&Name::new("Ada")))));
        app.update();
        let sent = client.receive();
        assert!(sent.contains(&ServerMessage::Died("Ada died".into())));
        assert!(
            !(sent.iter()).any(|message| matches!(message, ServerMessage::Chat(_))),
            "{sent:?}"
        );
    }

    fn hunger(app: &App, player: Entity) -> f32 {
        let stats = app.world().get::<Stats>(player).unwrap();
        stats.get("fixture:hunger").unwrap().value
    }

    /// A mod's stat (the fixture's hunger: 100, -0.05 a second, at none
    /// 1 health a second) changes by its rate once a second, in survival
    /// only; at none it hurts, and can kill, saying how.
    #[test]
    fn a_mods_stat_changes_at_its_rate_and_hurts_at_none() {
        let (mut app, player, mut client) = app();
        client.receive();
        for _ in 0..9 {
            app.update();
        }
        assert_eq!(hunger(&app, player), 100.0, "not a second yet");
        let sent = |client: &mut ClientLink| {
            (client.receive().iter())
                .filter(|message| matches!(message, ServerMessage::Stats(_)))
                .count()
        };
        assert_eq!(sent(&mut client), 0, "nothing changed, nothing sent");
        for _ in 0..20 {
            app.update();
        }
        assert!((hunger(&app, player) - 99.9).abs() < 1e-4);
        assert_eq!(sent(&mut client), 2, "once a second");

        *app.world_mut().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
        for _ in 0..20 {
            app.update();
        }
        assert!(
            (hunger(&app, player) - 99.9).abs() < 1e-4,
            "not in creative"
        );
        *app.world_mut().get_mut::<GameMode>(player).unwrap() = GameMode::Survival;

        let mut stats = app.world_mut().get_mut::<Stats>(player).unwrap();
        stats.get_mut("fixture:hunger").unwrap().value = 0.0;
        stats.health_mut().value = 2.5;
        for _ in 0..20 {
            app.update();
        }
        assert_eq!(health(&app, player), 0.5, "1 a second at none");
        assert!(app.world().get::<Dead>(player).is_none());
        client.receive();
        for _ in 0..10 {
            app.update();
        }
        assert!(app.world().get::<Dead>(player).is_some());
        let died = ServerMessage::Died("Ada starved".into());
        assert!(client.receive().contains(&died));
    }

    /// A stat that builds up (`start`, `at_most`) starts where it says,
    /// hurts only at its most, can kill, saying how, and starts there
    /// again after.
    #[test]
    fn a_stat_that_builds_up_hurts_at_its_most() {
        let (mut app, player, mut client) = app();
        let content = defaria_core::testing::test_content(&[(
            "stats/dose.json5",
            r##"{ name: "Dose", max: 10, start: 0, rate: 5, color: "#00ff00",
                  at_most: { damage: 2, death: "{player} glowed" } }"##,
        )]);
        let stats = Stats::new(&content);
        app.insert_resource(content);
        app.world_mut().entity_mut(player).insert(stats);
        let dose = |app: &App| {
            let stats = app.world().get::<Stats>(player).unwrap();
            stats.get("test:dose").unwrap().value
        };
        let second = |app: &mut App| {
            for _ in 0..10 {
                app.update();
            }
            (dose(app), health(app, player))
        };
        assert_eq!(second(&mut app), (5.0, MAX_HEALTH));
        assert_eq!(second(&mut app), (10.0, MAX_HEALTH - 2.0));
        assert_eq!(second(&mut app), (10.0, MAX_HEALTH - 4.0));
        let mut stats = app.world_mut().get_mut::<Stats>(player).unwrap();
        stats.health_mut().value = 1.0;
        second(&mut app);
        assert!(app.world().get::<Dead>(player).is_some());
        let died = ServerMessage::Died("Ada glowed".into());
        assert!(client.receive().contains(&died));
        // (This app hasn't got what takes a client's messages.)
        let mut connection = app.world_mut().get_mut::<Connection>(player).unwrap();
        connection.set_inbox(vec![ClientMessage::Respawn]);
        app.update();
        assert!(app.world().get::<Dead>(player).is_none());
        assert_eq!((dose(&app), health(&app, player)), (0.0, MAX_HEALTH));
    }

    /// What the player did since the last tick costs it, as each stat's
    /// `activity` says (a test mod's thirst here), and is counted afresh
    /// after; in creative it's forgotten.
    #[test]
    fn activity_changes_stats() {
        let (mut app, player, _client) = app();
        let content = defaria_core::testing::test_content(&[(
            "stats/thirst.json5",
            r##"{ name: "Thirst", max: 100, color: "#2040ff",
                  activity: { sprinting: -2, jumping: -1, mining: -0.5 } }"##,
        )]);
        let stats = Stats::new(&content);
        app.insert_resource(content);
        app.world_mut().entity_mut(player).insert(stats);
        let thirst = |app: &App| {
            let stats = app.world().get::<Stats>(player).unwrap();
            stats.get("test:thirst").unwrap().value
        };
        *app.world_mut().get_mut::<Exertion>(player).unwrap() = Exertion {
            sprinting: 3.0,
            jumps: 4,
            mining: 2.0,
        };
        for _ in 0..10 {
            app.update();
        }
        // 6 + 4 + 1.
        assert!((thirst(&app) - 89.0).abs() < 1e-4, "{}", thirst(&app));
        for _ in 0..10 {
            app.update();
        }
        assert!((thirst(&app) - 89.0).abs() < 1e-4, "counted once");

        *app.world_mut().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
        app.world_mut().get_mut::<Exertion>(player).unwrap().jumps = 5;
        for _ in 0..10 {
            app.update();
        }
        *app.world_mut().get_mut::<GameMode>(player).unwrap() = GameMode::Survival;
        for _ in 0..10 {
            app.update();
        }
        assert!((thirst(&app) - 89.0).abs() < 1e-4, "creative's forgotten");
    }

    /// A stat the player's activity fills reaches its most, and hurts, even
    /// one whose own rate sheds it; and one it drains reaches none.
    #[test]
    fn activity_outweighs_a_stats_own_rate() {
        for (start, activity, rate, at, end) in
            [(0, 3, -0.5, "at_most", 10.0), (10, -3, 0.5, "at_none", 0.0)]
        {
            let (mut app, player, _client) = app();
            let content = defaria_core::testing::test_content(&[(
                "stats/heat.json5",
                &format!(
                    r##"{{ name: "Heat", max: 10, start: {start}, color: "#ff4020",
                          rate: {rate}, activity: {{ sprinting: {activity} }},
                          {at}: {{ damage: 2 }} }}"##
                ),
            )]);
            let stats = Stats::new(&content);
            app.insert_resource(content);
            app.world_mut().entity_mut(player).insert(stats);
            let full = health(&app, player);
            for _ in 0..60 {
                // Sprinting all along: a tenth of a second each frame.
                app.world_mut()
                    .get_mut::<Exertion>(player)
                    .unwrap()
                    .sprinting += 0.1;
                app.update();
            }
            let stats = app.world().get::<Stats>(player).unwrap();
            assert_eq!(stats.get("test:heat").unwrap().value, end, "{at}");
            assert!(health(&app, player) < full, "{at} hurts");
        }
    }

    /// Each hit counts for as long as it keeps the player from the next.
    #[test]
    fn mining_counts() {
        let (mut app, player, _client) = app();
        for _ in 0..2 {
            app.world_mut().write_message(HitLanded {
                player,
                item: None,
                copy: None,
                wear: 0,
                seconds: 0.25,
            });
            app.update();
        }
        let exertion = app.world().get::<Exertion>(player).unwrap();
        assert!((exertion.mining - 0.5).abs() < 1e-5);
    }

    #[test]
    fn the_stat_command_sets_and_says_stats() {
        let (mut app, player, _client) = app();
        let world = app.world_mut();
        assert_eq!(
            set_stat(world, player, "hunger", 30.0),
            Ok(("fixture:hunger".into(), 30.0))
        );
        assert_eq!(
            report_stat(world, player, "fixture:hunger"),
            Ok("fixture:hunger 30 of 100".into())
        );
        assert_eq!(
            set_stat(world, player, "health", 400.0),
            Ok(("health".into(), MAX_HEALTH))
        );
        assert!(set_stat(world, player, "thirst", 1.0).is_err());
        assert!(report_stat(world, player, "fixture:thirst").is_err());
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
