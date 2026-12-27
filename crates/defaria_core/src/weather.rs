//! The weather now: [`Weather`], whether and how hard it's raining and
//! when that changes, which the server keeps (`defaria_server::weather`),
//! saves with the world and sends to clients
//! ([`ServerMessage::Weather`](crate::net::ServerMessage::Weather)). How
//! it rains on the world's planet is its
//! [`Climate`](crate::content::Climate).

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// The world's weather.
#[derive(Resource, Reflect, Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq)]
#[reflect(Resource)]
#[serde(deny_unknown_fields)]
pub struct Weather {
    /// How hard it's raining, from 0 (not at all) to 1.
    pub rain: f32,
    /// The world's time (`day::WorldTime`'s ticks) it changes next: a
    /// rain stops, or a dry spell ends in one. None until it's decided,
    /// in a new world, and for good on a planet where it never rains.
    #[serde(default)]
    pub until: Option<u64>,
}

impl Weather {
    /// Whether it's raining.
    pub fn raining(&self) -> bool {
        self.rain > 0.0
    }
}

/// How much rain a planet's land has had, everywhere alike, in blocks deep:
/// what lies on it goes by this (`fluid::soak` on the server), so it's the
/// same wherever anyone was as it rained. Saved with the planet.
#[derive(Resource, Reflect, Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq)]
#[reflect(Resource)]
#[serde(deny_unknown_fields)]
pub struct Soaked {
    /// All that has ever fallen.
    pub fallen: f64,
    /// How much of it hasn't dried up, up to what covers the most of the
    /// land with puddles (`content::Puddles::after`).
    pub wet: f64,
}
