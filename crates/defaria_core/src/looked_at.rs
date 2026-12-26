//! What the server tells a player of the block they look at
//! ([`ServerMessage::LookedAt`](crate::net::ServerMessage::LookedAt)),
//! beyond what their client knows itself: what a machine holds and is
//! doing, and how the power line it or a wire is on is doing. It's kept
//! small, as it's sent several times a second: `defaria_server`'s
//! `server::looked_at` works it out, and `defaria_client::looked_at` words
//! it.

use bevy::prelude::*;

use crate::{
    content::{BlockState, Content, ItemState, Machine, Solver},
    machine::{Burning, EnergyBuffer, MachineStatus, Tanks},
    recipe::RecipeProgress,
};

/// How many kinds of item in a machine it names, at most.
pub const MOST_KINDS: usize = 5;

/// Whether the server has something to tell of blocks in `state`: the
/// client waits a moment for it, and the server says nothing of others.
pub fn has_more(content: &Content, state: BlockState) -> bool {
    content.machine(state).is_some() || is_power_line(content, state)
}

/// Whether `state` is a wire.
fn is_power_line(content: &Content, state: BlockState) -> bool {
    (content.conduit(state))
        .is_some_and(|conduit| content.networks[conduit.network].solver == Solver::Energy)
}

/// What the server knows of a block that the player looks at.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LookedAt {
    pub pos: IVec3,
    pub doing: Doing,
}

/// How a block is doing, by what it is.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Doing {
    Machine(Box<MachineDoing>),
    /// A wire: how the power line it's part of is doing.
    Line(PowerLine),
}

/// What a machine holds and how it's getting on.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MachineDoing {
    /// The kinds of item in its slots and how many of each, in the order
    /// of the slots: the first [`MOST_KINDS`].
    pub items: Vec<(ItemState, u32)>,
    /// How many kinds more there are.
    pub more_kinds: u32,
    pub tanks: Option<Tanks>,
    pub energy: Option<EnergyBuffer>,
    pub progress: Option<RecipeProgress>,
    pub burning: Option<Burning>,
    pub status: Option<MachineStatus>,
    /// For one that joins power lines ([`power_role`]).
    pub power: Option<MachinePower>,
    /// The power line it's joined to.
    pub line: Option<PowerLine>,
}

/// What a machine does on a power line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerRole {
    Makes,
    Uses,
    /// Takes what's left over, and gives it back when there's too little.
    Stores,
}

/// What `machine` does on power lines, by its ports for them, if it has
/// any.
pub fn power_role(content: &Content, machine: &Machine) -> Option<PowerRole> {
    let ports =
        || (machine.ports.iter()).filter(|p| content.networks[p.network].solver == Solver::Energy);
    let gives = ports().any(|port| port.role.gives());
    let takes = ports().any(|port| port.role.takes());
    match (gives, takes) {
        (true, true) => Some(PowerRole::Stores),
        (true, false) => Some(PowerRole::Makes),
        (false, true) => Some(PowerRole::Uses),
        (false, false) => None,
    }
}

/// What a machine gave power lines and got from them over the last second,
/// in joules, which is in watts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MachinePower {
    pub given: u64,
    pub got: u64,
    /// What it needed to keep running, if it uses power.
    pub needed: u64,
    pub supply: Supply,
}

/// Whether a machine got the power it needed over the last second.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Supply {
    #[default]
    Enough,
    /// It went without some of it.
    Short,
    /// It went without some of it by its own doing: it takes power no
    /// faster (its `max_in`), however much its line has.
    TooSlow,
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
    pub state: LineState,
    /// The nearest of its wires that carry the least, and hold it to its
    /// limit: none when they're all alike.
    pub weakest: Option<(IVec3, BlockState)>,
}

/// How a power line is doing: each more of a reason than the one before
/// for a machine on it to go without.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum LineState {
    /// It reaches into land that isn't loaded, so nothing moves on it.
    Stopped,
    #[default]
    Fine,
    /// Some of the machines on it went without, for want of power.
    Short,
    /// They did, and some of its machines are too far from any player to
    /// run, or in land that isn't loaded: maybe those that make its power.
    TooFar,
    /// Some went without because it carried all it can.
    HeldBack,
}
