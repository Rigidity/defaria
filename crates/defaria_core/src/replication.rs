//! Entities the server shows its clients as they move: players,
//! dropped items, items in tubes, items put down and wandering creatures.
//!
//! An entity marked [`Replicated`] is sent to each client that has the
//! chunk it's in: once, reliably, when it comes into the client's range
//! ([`ServerMessage::Spawn`](crate::net::ServerMessage::Spawn)) and when
//! it leaves it ([`ServerMessage::Despawn`](crate::net::ServerMessage::Despawn)),
//! and in between as snapshots of where it is, many times a second, which
//! may be lost ([`ServerMessage::Snapshot`](crate::net::ServerMessage::Snapshot)).
//! A client draws it a little in the past, between the two snapshots
//! around that moment, so it moves smoothly whatever gets lost
//! (`defaria_client::replication`). One that never moves
//! ([`Kind::is_still`]) is in no snapshot: where it came into range is
//! where it stays.

use bevy::{math::DVec3, prelude::*};

use crate::player::Look;

/// How often the server sends snapshots: twenty a second. A client draws
/// entities a couple of these behind.
pub const SNAPSHOT_INTERVAL: f64 = 1.0 / 20.0;

/// An entity clients are shown, and what kind it is.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
#[require(HandLight)]
pub struct Replicated(pub Kind);

/// The red, green and blue light (0 to 15 each, as a block's `light`) a
/// replicated entity gives off: for a player, the light of the item in its
/// hand and of what it wears (`worn::light`), and for an item put down,
/// what it gives off in hand. The server keeps it and sends it to the clients
/// that see the entity
/// ([`ServerMessage::HandLight`](crate::net::ServerMessage::HandLight)) as
/// it comes into range and when it changes; a client puts it on the
/// entity's replica, which lights the world around it from its eyes
/// (`defaria_client::dynamic_light`).
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[reflect(Component)]
pub struct HandLight(pub [u8; 3]);

/// What kind of entity a replicated one is: what a client draws.
#[derive(
    Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum Kind {
    Player,
    /// An assembly of moving copies of an item's mesh.
    Wanderer(crate::content::ItemState),
    /// A dropped item, of this item state: drawn as its icon, small and
    /// turning.
    Item(crate::content::ItemState),
    /// An item travelling through tubes, of this item state: drawn as its
    /// icon, smaller, at the middle of the tube.
    Carried(crate::content::ItemState),
    /// An item put down, of this item state, in a block that holds it
    /// (`Content::lays`): drawn a block across, lying flat, its top away
    /// from whoever put it down.
    Laid(crate::content::ItemState),
}

impl Kind {
    /// Whether it stays where it is as long as it's there, so its place is
    /// sent only as it comes into range.
    pub fn is_still(self) -> bool {
        matches!(self, Kind::Laid(_))
    }
}

/// Received once on entering range. Offsets are from the feet.
#[derive(Component, Reflect, Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[reflect(Component)]
#[serde(try_from = "Vec<Part>")]
pub struct Rig(pub Vec<Part>);

impl Rig {
    pub const MAX_PARTS: usize = 12;
}

// Apply the same limits before a script spawns anything and when a
// remote server sends the rig, before constructing any child meshes.
impl TryFrom<Vec<Part>> for Rig {
    type Error = &'static str;

    fn try_from(parts: Vec<Part>) -> Result<Self, Self::Error> {
        if !(1..=Self::MAX_PARTS).contains(&parts.len()) {
            return Err("a wanderer needs 1 to 12 parts");
        }
        for p in &parts {
            if !p.size.cmpge(Vec3::splat(0.001)).all()
                || !p.size.cmple(Vec3::ONE).all()
                || !p.rest.abs().cmple(Vec3::ONE).all()
                || !p.moving.abs().cmple(Vec3::ONE).all()
                || !p.rotation.is_normalized()
                || !p.turn.is_normalized()
            {
                return Err("invalid wanderer part transform");
            }
        }
        Ok(Self(parts))
    }
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Part {
    pub size: Vec3,
    pub rest: Vec3,
    pub moving: Vec3,
    pub rotation: Quat,
    pub turn: Quat,
}

/// Where a replicated entity is at a moment, and which way it looks.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Pose {
    /// Its feet.
    pub feet: DVec3,
    pub look: Look,
    /// Lower, as a sneaking player is.
    pub crouched: bool,
    /// Lying flat, as a player swimming fast is.
    pub swimming: bool,
    /// Extension, quantized from zero to 255.
    pub extension: u8,
}

impl Pose {
    /// The pose `t` of the way from this one to `next` (0 to 1): the feet
    /// and look between them, the shorter way round, and crouched or
    /// swimming as this one is.
    pub fn lerp(&self, next: &Pose, t: f64) -> Pose {
        let turn = (next.look.yaw - self.look.yaw + std::f32::consts::PI)
            .rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        Pose {
            feet: self.feet.lerp(next.feet, t),
            look: Look {
                yaw: self.look.yaw + turn * t as f32,
                pitch: self.look.pitch + (next.look.pitch - self.look.pitch) * t as f32,
            },
            crouched: self.crouched,
            swimming: self.swimming,
            extension: (self.extension as f64)
                .lerp(next.extension as f64, t)
                .round() as u8,
        }
    }
}

/// One entity in a snapshot: which, and its pose.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EntityPose {
    pub id: u64,
    pub pose: Pose,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bounded_rigs_round_trip() {
        use crate::net::{decode, encode};
        let part = Part {
            size: Vec3::ONE,
            rest: Vec3::ZERO,
            moving: Vec3::Y,
            rotation: Quat::IDENTITY,
            turn: Quat::from_rotation_x(0.5),
        };
        let rig = Rig(vec![part]);
        assert_eq!(decode::<Rig>(&encode(&rig)).unwrap(), rig);
        for invalid in [
            vec![],
            vec![part; Rig::MAX_PARTS + 1],
            vec![Part {
                size: Vec3::ZERO,
                ..part
            }],
            vec![Part {
                rest: Vec3::splat(f32::NAN),
                ..part
            }],
            vec![Part {
                turn: Quat::from_xyzw(0., 0., 0., 0.),
                ..part
            }],
        ] {
            assert!(decode::<Rig>(&encode(&Rig(invalid))).is_err());
        }
    }

    fn pose(x: f64, yaw: f32) -> Pose {
        Pose {
            feet: DVec3::new(x, 0.0, 0.0),
            look: Look { yaw, pitch: 0.0 },
            crouched: false,
            swimming: false,
            extension: 0,
        }
    }

    /// Between two poses: halfway along, and turning the short way across
    /// the half turn where yaw wraps.
    #[test]
    fn poses_blend_the_short_way_round() {
        let a = pose(0.0, 3.0);
        let b = pose(2.0, -3.0);
        let half = a.lerp(&b, 0.5);
        assert_eq!(half.feet.x, 1.0);
        // From 3 to -3 radians is about 0.28 the short way, through π.
        let expected = 3.0 + (std::f32::consts::TAU - 6.0) / 2.0;
        assert!((half.look.yaw - expected).abs() < 1e-5, "{}", half.look.yaw);
        assert_eq!(a.lerp(&b, 0.0), a);
    }
}
