//! The server's side of replication (see `defaria_core::replication`): each
//! client is told of the replicated entities in the chunks it has, and
//! sent snapshots of where they are, and the light their hands give off
//! ([`HandLight`]) when they come into range and when it changes.

use bevy::{math::DVec3, platform::collections::HashSet, prelude::*};

use super::Connection;
use crate::{block_entity::BlockEntity, network::Carried, script::wander::WanderPose};
use defaria_core::{
    content::Content,
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    inventory::Inventory,
    net::ServerMessage,
    physics::Body,
    player::{Look, Player},
    replication::{EntityPose, HandLight, Pose, Replicated, Rig, SNAPSHOT_INTERVAL},
    world::ChunkCoord,
    worn::{Worn, light},
};

/// Keeps each player's [`HandLight`] the light of the item in its hand and
/// what it wears, as its own client lights it (`worn::light`).
pub(super) fn light_the_hands(
    content: Res<Content>,
    mut players: Query<(
        &Hotbar,
        &ActiveSlot,
        Option<&Inventory>,
        Option<&GameMode>,
        Option<&Worn>,
        &mut HandLight,
    )>,
) {
    for (hotbar, active, inventory, mode, worn, mut hand) in &mut players {
        let mode = mode.copied().unwrap_or_default();
        hand.set_if_neq(HandLight(light(
            &content, hotbar, *active, inventory, mode, worn,
        )));
    }
}

/// What a client knows of the replicated entities: which it's been told
/// of, and when its next snapshot is due.
#[derive(Component, Debug, Default)]
pub struct Interest {
    known: HashSet<u64>,
    next_snapshot: f64,
}

impl Interest {
    /// The entities the client's been told of, by id.
    pub fn known(&self) -> impl Iterator<Item = u64> + '_ {
        self.known.iter().copied()
    }
}

/// A replicated entity as clients are told of it.
struct Shown {
    id: u64,
    kind: Replicated,
    chunk: IVec3,
    pose: Pose,
    hand: HandLight,
    /// Whether `hand` changed since the last frame.
    hand_changed: bool,
}

/// Tells each client of the replicated entities that came into or left
/// the chunks it has (its own player aside), with the light their hands
/// give off when they come and when it changes, and sends it snapshots of
/// them while there are any that move.
pub(super) fn send_entities(
    time: Res<Time>,
    entities: Query<(
        Entity,
        &Replicated,
        Option<&Transform>,
        Option<&BlockEntity>,
        Option<&Carried>,
        Option<&Body>,
        Option<&Look>,
        Option<&Player>,
        Ref<HandLight>,
        Option<&WanderPose>,
    )>,
    rigs: Query<&Rig>,
    mut connections: Query<(Entity, &mut Connection, &mut Interest)>,
) {
    let now = time.elapsed_secs_f64();
    let all: Vec<Shown> = entities
        .iter()
        .map(
            |(entity, replicated, transform, block, carried, body, look, player, hand, wander)| {
                // A block entity is at the middle of its voxel's bottom.
                let feet = (body.map(|body| body.position))
                    .or_else(|| Some(block?.pos.as_dvec3() + DVec3::new(0.5, 0.0, 0.5)))
                    .or_else(|| carried.map(Carried::position))
                    .or_else(|| wander.map(|w| w.feet))
                    .or_else(|| Some(transform?.translation.as_dvec3()))
                    .unwrap_or_default();
                let pose = Pose {
                    feet,
                    extension: wander.map_or(0, |w| (w.extension * 255.).round() as u8),
                    look: look.copied().unwrap_or_default(),
                    crouched: player.is_some_and(|player| player.sneaking),
                    swimming: player.is_some_and(|player| player.swimming),
                };
                Shown {
                    id: entity.to_bits(),
                    kind: *replicated,
                    chunk: ChunkCoord::split(feet.floor().as_ivec3()).0.0,
                    pose,
                    hand: *hand,
                    hand_changed: hand.is_changed(),
                }
            },
        )
        .collect();
    for (me, mut connection, mut interest) in &mut connections {
        let me = me.to_bits();
        let seen: Vec<&Shown> = all
            .iter()
            .filter(|shown| shown.id != me && connection.sent.contains(&shown.chunk))
            .collect();
        let ids: HashSet<u64> = seen.iter().map(|shown| shown.id).collect();
        let gone: Vec<u64> = interest.known.difference(&ids).copied().collect();
        for id in gone {
            interest.known.remove(&id);
            connection.send(ServerMessage::Despawn(id));
        }
        let mut new = false;
        for shown in &seen {
            let came = interest.known.insert(shown.id);
            if came {
                new |= !shown.kind.0.is_still();
                connection.send(ServerMessage::Spawn {
                    id: shown.id,
                    kind: shown.kind.0,
                    pose: shown.pose,
                    rig: rigs.get(Entity::from_bits(shown.id)).ok().cloned(),
                });
            }
            // One that's just come is told its hand's light if it has
            // any; one already known, when it changes.
            let tell = if came {
                shown.hand != HandLight::default()
            } else {
                shown.hand_changed
            };
            if tell {
                connection.send(ServerMessage::HandLight {
                    id: shown.id,
                    light: shown.hand.0,
                });
            }
        }
        let mut moving = (seen.iter())
            .filter(|shown| !shown.kind.0.is_still())
            .peekable();
        if moving.peek().is_none() || !(snapshot_due(&mut interest.next_snapshot, now) || new) {
            continue;
        }
        let entities = moving
            .map(|shown| EntityPose {
                id: shown.id,
                pose: shown.pose,
            })
            .collect();
        let visit = connection.visit;
        connection.send(ServerMessage::Snapshot {
            visit,
            time: now,
            entities,
        });
    }
}

/// How close to its time a snapshot must be to be sent, for rounding.
const EPSILON: f64 = 1e-6;

/// Whether a snapshot is due at `now`, with the next due at `next`; if so,
/// the one after is set an interval on, so they keep to twenty a second
/// whatever the frame rate (at 60 fps, every third frame), unless they've
/// fallen more than an interval behind (the first, or after a long
/// frame), when it's an interval from now.
fn snapshot_due(next: &mut f64, now: f64) -> bool {
    if now + EPSILON < *next {
        return false;
    }
    *next = if now - *next < SNAPSHOT_INTERVAL {
        *next + SNAPSHOT_INTERVAL
    } else {
        now + SNAPSHOT_INTERVAL
    };
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hand lights a client is sent this frame.
    fn hand_lights(client: &mut defaria_core::net::ClientLink) -> Vec<[u8; 3]> {
        client
            .receive()
            .into_iter()
            .filter_map(|message| match message {
                ServerMessage::HandLight { light, .. } => Some(light),
                _ => None,
            })
            .collect()
    }

    /// A server with a client that has no chunks yet, and a player in the
    /// chunk at the origin with `hand` in its hand.
    fn watched(hand: [u8; 3]) -> (App, defaria_core::net::ClientLink, Entity, Entity) {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_systems(Update, send_entities);
        let (client, server) = defaria_core::net::link();
        let connection = app
            .world_mut()
            .spawn((Connection::new(server), Interest::default()))
            .id();
        let player = app
            .world_mut()
            .spawn((
                Replicated(defaria_core::replication::Kind::Player),
                HandLight(hand),
                Transform::from_xyz(1.0, 1.0, 1.0),
            ))
            .id();
        (app, client, connection, player)
    }

    /// The client gets the chunk at the origin, so it sees the player.
    fn send_the_chunk(app: &mut App, connection: Entity) {
        app.world_mut()
            .get_mut::<Connection>(connection)
            .unwrap()
            .sent
            .insert(IVec3::ZERO);
    }

    #[test]
    fn a_late_observer_gets_the_current_pose_and_rig() {
        use defaria_core::replication::{Kind, Part};
        let (mut app, mut first, connection, entity) = watched([0; 3]);
        let item = defaria_core::content::fixture()
            .default_item("fixture:stone")
            .unwrap();
        let rig = Rig(vec![Part {
            size: Vec3::ONE,
            rest: Vec3::ZERO,
            moving: Vec3::Y,
            rotation: Quat::IDENTITY,
            turn: Quat::from_rotation_y(1.),
        }]);
        app.world_mut().entity_mut(entity).insert((
            Replicated(Kind::Wanderer(item)),
            WanderPose {
                feet: DVec3::new(1.125, 1., 1.5),
                extension: 0.,
            },
            rig.clone(),
        ));
        send_the_chunk(&mut app, connection);
        app.update();
        first.receive();
        app.world_mut()
            .get_mut::<WanderPose>(entity)
            .unwrap()
            .extension = 0.5;
        let (mut late, server) = defaria_core::net::link();
        let connection = app
            .world_mut()
            .spawn((Connection::new(server), Interest::default()))
            .id();
        send_the_chunk(&mut app, connection);
        app.update();
        let pose = late
            .receive()
            .into_iter()
            .find_map(|m| match m {
                ServerMessage::Spawn {
                    pose,
                    rig: Some(parts),
                    ..
                } if parts == rig => Some(pose),
                _ => None,
            })
            .unwrap();
        assert_eq!(pose.extension, 128);
        assert_eq!(pose.feet, DVec3::new(1.125, 1., 1.5));
        assert!(
            first
                .receive()
                .into_iter()
                .all(|m| !matches!(m, ServerMessage::Spawn { .. }))
        );
    }

    #[test]
    fn a_carried_item_keeps_its_fraction_in_a_far_snapshot() {
        use defaria_core::{content::fixture, inventory::ItemStack, replication::Kind};
        let (mut app, mut client, connection, _) = watched([0; 3]);
        let tube = IVec3::new(9_999_900, 0, 0);
        let item = fixture().default_item("fixture:stone").unwrap();
        let carried = Carried {
            tube,
            behind: tube - IVec3::X,
            stack: ItemStack::new(item, 1),
            along: 0.125,
            ahead: vec![],
            to: None,
        };
        let feet = carried.position();
        app.world_mut().spawn((
            Replicated(Kind::Carried(item)),
            Transform::from_translation(feet.as_vec3()),
            carried,
        ));
        app.world_mut()
            .get_mut::<Connection>(connection)
            .unwrap()
            .sent
            .insert(ChunkCoord::split(tube).0.0);
        app.update();
        assert!(client.receive().into_iter().any(|message| {
            matches!(message, ServerMessage::Spawn { pose, .. } if pose.feet == feet)
        }));
    }

    /// A client is told of the light in a player's hand as the player
    /// comes into range holding it, though it didn't change then, and
    /// after that only when it changes.
    #[test]
    fn a_hands_light_is_told_as_it_comes_and_changes() {
        let (mut app, mut client, connection, player) = watched([14, 12, 8]);
        // Out of range a while, so the light is long unchanged when the
        // player comes.
        app.update();
        app.update();
        assert!(hand_lights(&mut client).is_empty(), "out of range");
        send_the_chunk(&mut app, connection);
        app.update();
        assert_eq!(hand_lights(&mut client), [[14, 12, 8]], "told as it comes");
        app.update();
        assert!(hand_lights(&mut client).is_empty(), "not again");
        app.world_mut().get_mut::<HandLight>(player).unwrap().0 = [0; 3];
        app.update();
        assert_eq!(hand_lights(&mut client), [[0; 3]], "told it went out");
    }

    /// A player with nothing lit in hand comes into range with no word of
    /// it.
    #[test]
    fn a_dark_hand_isnt_told() {
        let (mut app, mut client, connection, _) = watched([0; 3]);
        app.update();
        send_the_chunk(&mut app, connection);
        app.update();
        assert!(hand_lights(&mut client).is_empty());
    }

    /// A player holding a lamp has its hand's light kept from it, and a
    /// client that sees it is told once, not every frame it holds it.
    #[test]
    fn a_held_lamp_lights_the_hand_and_is_told_once() {
        use defaria_core::content::fixture;
        let (mut app, mut client, connection, player) = watched([0; 3]);
        app.insert_resource(fixture().clone())
            .add_systems(Update, light_the_hands.before(send_entities));
        let lamp = fixture().default_item("fixture:lamp").unwrap();
        let mut hotbar = Hotbar::default();
        hotbar.assign(0, Some(lamp));
        app.world_mut()
            .entity_mut(player)
            .insert((hotbar, ActiveSlot(0), GameMode::Creative));
        send_the_chunk(&mut app, connection);
        app.update();
        assert_eq!(hand_lights(&mut client), [[15, 14, 12]]);
        for _ in 0..3 {
            app.update();
        }
        assert!(hand_lights(&mut client).is_empty(), "not again");
    }

    /// An item put down is told once as it comes into range, at the middle
    /// of its voxel's bottom, and is in no snapshot, though one goes for
    /// the player there; alone, none goes at all.
    #[test]
    fn what_never_moves_is_in_no_snapshot() {
        use defaria_core::content::fixture;
        let (mut app, mut client, connection, player) = watched([0; 3]);
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(50),
        ));
        let kind = defaria_core::replication::Kind::Laid(
            fixture().default_item("fixture:pickaxe").unwrap(),
        );
        let block = BlockEntity {
            pos: IVec3::new(3, 0, 5),
        };
        let laid = app.world_mut().spawn((Replicated(kind), block)).id();
        send_the_chunk(&mut app, connection);
        let (mut came, mut snapshots) = (Vec::new(), Vec::new());
        let mut run = |app: &mut App, came: &mut Vec<_>, snapshots: &mut Vec<_>| {
            for _ in 0..5 {
                app.update();
            }
            for message in client.receive() {
                match message {
                    ServerMessage::Spawn { id, kind, pose, .. } => came.push((id, kind, pose.feet)),
                    ServerMessage::Snapshot { entities, .. } => {
                        snapshots.push(entities.iter().map(|at| at.id).collect::<Vec<_>>());
                    }
                    _ => {}
                }
            }
        };
        run(&mut app, &mut came, &mut snapshots);
        assert_eq!(came.len(), 2, "{came:?}");
        assert!(came.contains(&(laid.to_bits(), kind, DVec3::new(3.5, 0.0, 5.5))));
        assert!(snapshots.len() >= 4);
        assert!(snapshots.iter().all(|ids| *ids == [player.to_bits()]));
        app.world_mut().despawn(player);
        snapshots.clear();
        run(&mut app, &mut came, &mut snapshots);
        assert_eq!((came.len(), snapshots.len()), (2, 0));
    }

    /// A snapshot goes every third frame at 60 frames a second, twenty a
    /// second, however the frames' times round; every seventh or eighth
    /// at 144, and every frame or two at 30: twenty a second still.
    #[test]
    fn snapshots_keep_to_twenty_a_second() {
        for (fps, gaps) in [(60.0, &[3][..]), (144.0, &[7, 8][..]), (30.0, &[1, 2][..])] {
            let (mut next, mut now, mut sent) = (0.0, 0.0, Vec::new());
            for frame in 0..(fps as usize * 10) {
                if snapshot_due(&mut next, now) {
                    sent.push(frame);
                }
                now += 1.0 / fps;
            }
            assert!(
                (199..=201).contains(&sent.len()),
                "{fps} fps: {}",
                sent.len()
            );
            for pair in sent.windows(2) {
                assert!(gaps.contains(&(pair[1] - pair[0])), "{fps} fps: {sent:?}");
            }
        }
    }
}
