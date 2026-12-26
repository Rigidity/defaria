//! What the server tells a player of the block they look at
//! ([`ServerMessage::LookedAt`](crate::net::ServerMessage::LookedAt)),
//! beyond what their client knows itself: what a machine holds and is
//! doing, and how the power line it or a wire is on is doing. It's kept
//! small, as it's sent several times a second: `defaria_server`'s
//! `server::looked_at` works it out, and `defaria_client::looked_at` words
//! it.

use bevy::prelude::*;

use crate::{
    content::{BlockState, ItemState},
    net::MachineContents,
};

/// How many kinds of item in a machine it names, at most.
pub const MOST_KINDS: usize = 5;

/// What the server knows of a block that the player looks at.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LookedAt {
    pub pos: IVec3,
    /// A machine's parts but its slots, which are `items`.
    pub machine: MachineContents,
    /// The kinds of item in a machine's slots and how many of each, in the
    /// order of the slots: the first [`MOST_KINDS`].
    pub items: Vec<(ItemState, u32)>,
    /// How many kinds more there are.
    pub more_kinds: u32,
    /// For a machine that joins power lines.
    pub energy: Option<MachinePower>,
    /// The power line a wire is part of, or a machine is joined to.
    pub line: Option<PowerLine>,
}

/// What a machine does on a power line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PowerRole {
    Makes,
    Uses,
    /// Takes what's left over, and gives it back when there's too little.
    Stores,
}

/// What a machine gave power lines and got from them over the last second,
/// in joules, which is in watts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MachinePower {
    pub does: PowerRole,
    pub given: u64,
    pub got: u64,
    /// What it needed to keep running, if it uses power.
    pub needed: u64,
    /// Whether it went without some of that.
    pub short: bool,
}

/// A power line, everything joined by the same wires: what it did over the
/// last second, in joules, which is in watts.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PowerLine {
    /// All that moved along it, and the most that may.
    pub carried: u64,
    pub limit: u64,
    pub made: u64,
    /// What the machines on it needed to keep running.
    pub needed: u64,
    /// What's stored on it, and the most that may be, in joules.
    pub stored: u64,
    pub capacity: u64,
    /// Whether some of the machines on it went without.
    pub short: bool,
    /// Whether it's stopped, as it reaches into land that isn't loaded.
    pub frozen: bool,
    /// The nearest of its wires that carry the least, and hold it to its
    /// limit: none when they're all alike.
    pub weakest: Option<(IVec3, BlockState)>,
}

impl PowerLine {
    /// Whether it carries all it can.
    pub fn is_full(&self) -> bool {
        self.limit > 0 && self.carried >= self.limit
    }
}
