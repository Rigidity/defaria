//! Respawn points: a block a player uses to come back there when they
//! die, rather than where new players start.
//!
//! - **Setting:** using a block with `respawn` (right click, without
//!   Shift) makes it the player's [`RespawnPoint`], saved with the player
//!   (`inventory::player`), and tells them so.
//! - **Respawning:** a player with a respawn point comes back to it
//!   (`stats` puts them above it, waiting for the ground, and marks them
//!   [`CheckingRespawnPoint`]). Once its chunk has loaded, if the block
//!   is there they're put on top of it (if there's room; otherwise on
//!   the ground above, as at the start), and if it isn't (broken, or its
//!   mod changed), they forget it and go where new players start
//!   instead, and are told. One no loaded mod defines they keep, but
//!   they go to the start all the same. A player who leaves meanwhile comes back to
//!   it when they join (`inventory::player`).

use bevy::{math::DVec3, prelude::*};

use crate::{
    server::{Connection, ReceiveSystems},
    spawn::{PlaceOnGround, SpawnSystems, Start, place_player},
};
use defaria_core::{
    chat::{ChatKind, ChatLine},
    content::Content,
    net::ServerMessage,
    physics::{Aabb, Shapes, WorldShapes, collides},
    player::{Look, SIZE},
    use_action::{UseAction, UseStep},
    world::{Chunk, ChunkCoord, ChunkMap, KeptVoxel, Voxels},
};

pub struct RespawnPointPlugin;

impl Plugin for RespawnPointPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<RespawnPoint>()
            .register_type::<CheckAir>()
            .add_systems(PreUpdate, check_air.after(SpawnSystems))
            .register_type::<CheckingRespawnPoint>()
            .add_systems(Update, set_respawn_points.in_set(UseStep::Screen))
            .add_systems(
                PreUpdate,
                // After `stats` respawns them, before they're put on the
                // ground there.
                check_respawn_points
                    .after(ReceiveSystems)
                    .after(crate::stats::respawn)
                    .before(SpawnSystems),
            );
    }
}

/// The block a player comes back to when they respawn, while it stands.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct RespawnPoint(pub IVec3);

/// A player's respawn point on another planet than the one they're on:
/// it doesn't count here, but is kept, and saved with them, for when
/// they're back there. One set here takes its place.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct RespawnElsewhere {
    pub planet: String,
    pub point: IVec3,
}

impl RespawnPoint {
    /// Where a player respawning at it starts: on top of it, to be put on
    /// the ground from there.
    pub fn feet(self) -> DVec3 {
        self.0.as_dvec3() + DVec3::new(0.5, 1.0, 0.5)
    }
}

/// A player respawned at their [`RespawnPoint`], until its chunk has
/// loaded and it's been checked that it still stands.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct CheckingRespawnPoint;

/// Tells a player `text`, as the server.
fn tell(connection: Option<Mut<Connection>>, text: String) {
    if let Some(mut connection) = connection {
        connection.send(ServerMessage::Chat(ChatLine {
            kind: ChatKind::Notice,
            from: None,
            text,
        }));
    }
}

/// A player using a respawn block makes it their respawn point.
fn set_respawn_points(
    content: Res<Content>,
    voxels: Voxels,
    mut commands: Commands,
    mut players: Query<(
        Entity,
        &mut UseAction,
        Option<&RespawnPoint>,
        Option<&mut Connection>,
    )>,
) {
    for (entity, mut action, point, connection) in &mut players {
        let Some(using) = action.pending() else {
            continue;
        };
        let Some(hit) = using.target.filter(|_| !using.sneak) else {
            continue;
        };
        if !voxels
            .get(hit.block)
            .is_some_and(|state| content.is_respawn(state))
        {
            continue;
        }
        // Used: nothing is placed against it.
        action.claim();
        if point == Some(&RespawnPoint(hit.block)) {
            tell(connection, "This is already your respawn point".into());
            continue;
        }
        commands.entity(entity).insert(RespawnPoint(hit.block));
        tell(connection, "Respawn point set".into());
    }
}

/// Once a respawned player's respawn point has loaded: they're put on
/// top of its block if they fit there, or, if it's gone, they forget it
/// (but while no loaded mod defines it) and go where new players start.
fn check_respawn_points(
    content: Res<Content>,
    map: Res<ChunkMap>,
    chunks: Query<&Chunk>,
    shapes: WorldShapes,
    mut commands: Commands,
    mut players: Query<
        (
            Entity,
            Option<&RespawnPoint>,
            Has<PlaceOnGround>,
            Option<&mut Connection>,
        ),
        With<CheckingRespawnPoint>,
    >,
) {
    for (entity, point, waiting, connection) in &mut players {
        // Put somewhere else meanwhile (a `tp`): they stay there.
        let (Some(&RespawnPoint(pos)), true) = (point, waiting) else {
            commands.entity(entity).remove::<CheckingRespawnPoint>();
            continue;
        };
        let (coord, local) = ChunkCoord::split(pos);
        let Some(chunk) = map.get(coord).and_then(|chunk| chunks.get(chunk).ok()) else {
            // Not loaded yet.
            continue;
        };
        let state = chunk.at(local);
        let mut player = commands.entity(entity);
        player.remove::<CheckingRespawnPoint>();
        if content.is_respawn(state) {
            player.insert(CheckAir::Bed);
            // On its top, rather than dropped from the block above it,
            // which a low ceiling would push up through the roof.
            let top = (shapes.shape(pos).iter().flat_map(|boxes| boxes.iter()))
                .map(|b| b.max.y)
                .fold(0.0, f32::max);
            let feet = pos.as_dvec3() + DVec3::new(0.5, f64::from(top), 0.5);
            if !collides(Aabb::standing(feet, SIZE), &shapes) {
                player.queue(move |mut entity: EntityWorldMut| {
                    place_player(&mut entity, feet, false, None);
                });
            }
            continue;
        }
        player.insert(CheckAir::Start);
        put_at_start(&mut player);
        let missing = chunk.kept_at(local).is_some_and(KeptVoxel::has_block);
        let text = if missing {
            "Your respawn point is from a mod that isn't loaded; you're back where you started \
             until it is"
        } else {
            player.remove::<RespawnPoint>();
            "Your respawn point is gone; you're back where you started"
        };
        tell(connection, text.into());
    }
}

/// Puts a player on the ground where new players start.
pub fn put_at_start(player: &mut EntityCommands) {
    player
        .queue(move |mut entity: EntityWorldMut| {
            let start = entity.world().get_resource::<Start>().copied();
            let Start { feet, look } = start.unwrap_or_default();
            // Facing the start's way, but level: on the ground, the start's
            // look (down from above the hills) would be at their feet.
            let look = Look { pitch: 0.0, ..look };
            place_player(&mut entity, feet, false, Some(look));
        })
        .insert(PlaceOnGround);
}

/// Checked only after final ground placement, including a low bed or its roof.
#[derive(
    Component, Reflect, Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize,
)]
#[reflect(Component)]
#[serde(rename_all = "snake_case")]
pub enum CheckAir {
    Bed,
    Start,
    #[serde(skip)]
    Leaving,
}

/// The player reached a safe landing, possibly on another planet.
#[derive(Event)]
pub(crate) struct Respawned(pub Entity);

fn check_air(
    mut commands: Commands,
    air: crate::hazard::Air,
    fluids: defaria_core::fluid::FluidView,
    shapes: WorldShapes,
    source: Option<Res<crate::streaming::WorldSource>>,
    mut departures: Option<ResMut<crate::planet::Departures>>,
    mut players: Query<
        (
            Entity,
            &CheckAir,
            Has<crate::spawn::NoGround>,
            &defaria_core::physics::Body,
            &defaria_core::player::Player,
            &mut defaria_core::stats::Stats,
            Option<&mut Connection>,
        ),
        (Without<PlaceOnGround>, Without<crate::stats::Dead>),
    >,
) {
    let content = &fluids.content;
    let Some(planet) = content.planet() else {
        return;
    };
    for (entity, check, no_ground, body, player, mut stats, connection) in &mut players {
        let mut target = commands.entity(entity);
        if no_ground {
            target.remove::<crate::spawn::NoGround>();
        }
        let around = air.at(&fluids, body.position, player.eye_height);
        let contacts = crate::hazard::contacts(content, &shapes, &fluids, body.aabb());
        let breathable = !around.submerged
            && content.stats.iter().filter(|s| s.breath).all(|stat| {
                let mut rate = stat.rate;
                for effect in &planet.atmosphere {
                    if effect.stat == stat.id && effect.when.holds(&around) {
                        rate += effect.rate;
                    }
                }
                for (_, contact) in &contacts {
                    if contact.empties.as_ref() == Some(&stat.id) {
                        return false;
                    }
                    for (id, amount) in &contact.stats {
                        if id == &stat.id {
                            rate += amount;
                        }
                    }
                }
                rate >= 0.
            });
        // find_ground also returns the top of a fluid. A standing player
        // would sink immediately, even though their eyes are dry this frame.
        let supported = defaria_core::physics::collides(
            Aabb::standing(body.position - DVec3::Y * 0.01, SIZE),
            &shapes,
        );
        if !no_ground && supported && breathable && contacts.iter().all(|(_, c)| c.damage == 0.) {
            target.remove::<CheckAir>();
            commands.trigger(Respawned(entity));
            continue;
        }
        if *check == CheckAir::Bed {
            tell(
                connection,
                if breathable {
                    "Your respawn point is unsafe. It stays set."
                } else {
                    "No air at your respawn point. It stays set."
                }
                .into(),
            );
            put_at_start(&mut target);
            target.insert(CheckAir::Start);
            continue;
        }
        let refuge = content
            .planets
            .iter()
            .find(|p| p.respawn_refuge)
            .map(|p| &p.id)
            .or_else(|| source.as_ref()?.start.as_ref());
        if *check == CheckAir::Start
            && let Some(to) = refuge.filter(|id| **id != planet.id)
            && let Some(queue) = departures.as_mut()
        {
            tell(
                connection,
                "No safe air here. Returning to a refuge.".into(),
            );
            queue.0.push((entity, to.clone()));
            target.insert(CheckAir::Leaving);
            continue;
        }
        // No breathable start, or the refuge couldn't open. Leave the original
        // death pending for retry, without another death event or grave.
        stats.health_mut().value = 0.;
        target.remove::<CheckAir>().insert(crate::stats::Dead(
            "No safe air at spawn. Try again when conditions change.".into(),
        ));
    }
}

#[cfg(test)]
mod tests;
