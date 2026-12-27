//! What a network's conduits allow: how much it carries, held to that by
//! its slowest, and how hot. Worked out once for every solver, as the
//! networks change.

use bevy::{platform::collections::HashMap, prelude::*};

use super::{Network, NetworkId, Networks};
use defaria_core::content::{BlockState, Content};

/// What each network's conduits allow.
#[derive(Resource, Debug, Default)]
pub struct NetworkLimits(pub HashMap<NetworkId, Limits>);

/// What a network's conduits allow.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Limits {
    /// Its slowest conduits' throughput, in what the network carries a
    /// second.
    pub throughput: f32,
    /// Where they are, if others are faster: none when they're all alike,
    /// as no one of them is to blame.
    pub slowest: Vec<IVec3>,
    /// The coolest conduit's `max_temperature`, if any has one.
    pub max_temperature: Option<f32>,
}

impl Limits {
    /// Those of `network`, one of `networks`.
    fn of(network: &Network, networks: &Networks, content: &Content) -> Self {
        let mut limits = Self::default();
        // Whether any is faster than the slowest.
        let mut mixed = false;
        for &pos in network.conduits() {
            let Some(conduit) = networks.state(pos).and_then(|state| content.conduit(state)) else {
                continue;
            };
            let throughput = conduit.throughput.max(0.0);
            if limits.slowest.is_empty() || throughput < limits.throughput {
                mixed |= !limits.slowest.is_empty();
                limits.throughput = throughput;
                limits.slowest.clear();
            }
            if throughput == limits.throughput {
                limits.slowest.push(pos);
            } else {
                mixed = true;
            }
            if let Some(max) = conduit.max_temperature {
                let coolest = limits.max_temperature.unwrap_or(max);
                limits.max_temperature = Some(coolest.min(max));
            }
        }
        if !mixed {
            limits.slowest.clear();
        }
        limits
    }

    /// The most it carries in a second, in whole units, with `units` of
    /// them to one of what `throughput` counts.
    pub fn a_second(&self, units: u64) -> u64 {
        (self.throughput as f64 * units as f64).floor() as u64
    }

    /// Whether it stands what has this `temperature`, if it has one.
    pub fn stands(&self, temperature: Option<f32>) -> bool {
        match (self.max_temperature, temperature) {
            (Some(max), Some(hot)) => hot <= max,
            _ => true,
        }
    }

    /// The nearest of the slowest conduits to `pos`, and what's there.
    pub fn nearest_slowest(&self, networks: &Networks, pos: IVec3) -> Option<(IVec3, BlockState)> {
        (self.slowest.iter())
            .min_by_key(|at| (at.distance_squared(pos), at.to_array()))
            .and_then(|&at| Some((at, networks.state(at)?)))
    }
}

/// Works out [`NetworkLimits`] again when the networks change: a conduit
/// changed in place (another metal) may change them without changing
/// anything else of its network.
pub(super) fn find_limits(
    networks: Res<Networks>,
    content: Res<Content>,
    mut limits: ResMut<NetworkLimits>,
) {
    if networks.is_changed() {
        limits.0 = (networks.iter())
            .map(|(id, network)| (id, Limits::of(network, &networks, &content)))
            .collect();
    }
}
