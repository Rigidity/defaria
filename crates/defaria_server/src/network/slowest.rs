//! What holds a network to its rate: its slowest conduits.

use bevy::prelude::*;

use super::{Network, Networks};
use defaria_core::content::{BlockState, Content};

/// The slowest of a network's conduits, whose throughput is the network's.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Slowest {
    /// Their throughput, in what the network carries a second.
    pub throughput: f32,
    /// Where they are, if others are faster: none when they're all alike,
    /// as no one of them is to blame.
    pub at: Vec<IVec3>,
}

impl Slowest {
    /// Those of `network`, one of `networks`.
    pub fn of(network: &Network, networks: &Networks, content: &Content) -> Self {
        let mut slowest = Self::default();
        // Whether any is faster than the slowest.
        let mut mixed = false;
        for &pos in network.conduits() {
            let Some(conduit) = networks.state(pos).and_then(|state| content.conduit(state)) else {
                continue;
            };
            let throughput = conduit.throughput.max(0.0);
            if slowest.at.is_empty() || throughput < slowest.throughput {
                mixed |= !slowest.at.is_empty();
                slowest.throughput = throughput;
                slowest.at.clear();
            }
            if throughput == slowest.throughput {
                slowest.at.push(pos);
            } else {
                mixed = true;
            }
        }
        if !mixed {
            slowest.at.clear();
        }
        slowest
    }

    /// The nearest of them to `pos`, and what's there.
    pub fn nearest(&self, networks: &Networks, pos: IVec3) -> Option<(IVec3, BlockState)> {
        (self.at.iter())
            .min_by_key(|at| (at.distance_squared(pos), at.to_array()))
            .and_then(|&at| Some((at, networks.state(at)?)))
    }
}
