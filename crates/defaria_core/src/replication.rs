//! Entities the server shows its clients as they move: players,
//! dropped items, items in tubes and items put down now, mobs later, by one
//! mechanism rather than one per kind.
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

use crate::{light::MAX_LIGHT, player::Look};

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
///
/// Lights at the same point with the same peak and curve fade together and can be
/// merged at the source. Keep different curves and peaks separate until shading.
/// A single light (or none) takes just four bytes on the wire.
#[derive(
    Component, Reflect, Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize,
)]
#[reflect(Component)]
pub enum HandLight {
    Single([u8; 3]),
    ByReach([[u8; 3]; MAX_LIGHT as usize]),
    Extended([u8; 3]),
    Mixed([[u8; 3]; MAX_LIGHT as usize * 2]),
}

impl Default for HandLight {
    fn default() -> Self {
        Self::Single([0; 3])
    }
}

impl HandLight {
    /// Group only identical falloffs. The second half of Mixed holds
    /// extended sources, in the same peak order as the first half.
    pub fn visual_sources(&self) -> impl Iterator<Item = ([u8; 3], bool)> + '_ {
        let all: &[[u8; 3]] = match self {
            Self::Single(rgb) | Self::Extended(rgb) => std::slice::from_ref(rgb),
            Self::ByReach(rows) => rows,
            Self::Mixed(rows) => rows,
        };
        let extended = matches!(self, Self::Extended(_));
        all.iter()
            .enumerate()
            .filter(|(_, rgb)| **rgb != [0; 3])
            .map(move |(i, rgb)| {
                (
                    rgb.map(|level| level.min(MAX_LIGHT)),
                    extended || i >= MAX_LIGHT as usize,
                )
            })
    }

    pub fn sources(&self) -> impl Iterator<Item = [u8; 3]> + '_ {
        self.visual_sources().map(|(rgb, _)| rgb)
    }

    pub fn single(rgb: [u8; 3], extended: bool) -> Self {
        if extended && rgb != [0; 3] {
            Self::Extended(rgb)
        } else {
            Self::Single(rgb)
        }
    }

    /// At the eyes, before any distance or filters.
    pub fn emission(&self) -> [u8; 3] {
        self.sources()
            .fold([0; 3], |a, b| std::array::from_fn(|i| a[i].max(b[i])))
    }

    pub(crate) fn combine(lights: impl Iterator<Item = ([u8; 3], bool)>) -> Self {
        let mut by_reach = [[0; 3]; MAX_LIGHT as usize * 2];
        let mut any_extended = false;
        let mut count = 0;
        let mut last = 0;
        for (rgb, extended) in lights {
            let reach = rgb.into_iter().max().unwrap().min(MAX_LIGHT);
            if reach == 0 {
                continue;
            }
            any_extended |= extended;
            last = usize::from(reach - 1) + usize::from(extended) * MAX_LIGHT as usize;
            let row = &mut by_reach[last];
            if *row == [0; 3] {
                count += 1;
            }
            for i in 0..3 {
                row[i] = row[i].max(rgb[i]);
            }
        }
        if count <= 1 {
            Self::single(by_reach[last], any_extended)
        } else if any_extended {
            Self::Mixed(by_reach)
        } else {
            Self::ByReach(std::array::from_fn(|i| by_reach[i]))
        }
    }
}

#[cfg(test)]
#[test]
fn equipment_only_combines_equal_reaches_and_bounds_the_wire_size() {
    use crate::net::{decode, encode};
    let mixed = HandLight::combine([([8, 0, 0], false), ([0, 0, 8], true)].into_iter());
    assert_eq!(
        mixed.visual_sources().collect::<Vec<_>>(),
        [([8, 0, 0], false), ([0, 0, 8], true)]
    );
    assert_eq!(decode::<HandLight>(&encode(&mixed)).unwrap(), mixed);
    let same = HandLight::combine([[15, 2, 0], [1, 15, 0]].into_iter().map(|rgb| (rgb, false)));
    assert_eq!(same, HandLight::Single([15, 15, 0]));
    assert_eq!(encode(&same).len(), 4);
    let both = HandLight::combine(
        [[15, 0, 0], [0, 0, 8], [0; 3]]
            .into_iter()
            .map(|rgb| (rgb, false)),
    );
    assert_eq!(both.emission(), [15, 0, 8]);
    assert_eq!(both.sources().collect::<Vec<_>>(), [[0, 0, 8], [15, 0, 0]]);
    assert_eq!(encode(&both).len(), 46);
    assert_eq!(decode::<HandLight>(&encode(&both)).unwrap(), both);
    assert_eq!(HandLight::Single([255, 0, 0]).emission(), [15, 0, 0]);
}

/// What kind of entity a replicated one is: what a client draws.
#[derive(
    Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum Kind {
    Player,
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

    fn pose(x: f64, yaw: f32) -> Pose {
        Pose {
            feet: DVec3::new(x, 0.0, 0.0),
            look: Look { yaw, pitch: 0.0 },
            crouched: false,
            swimming: false,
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
