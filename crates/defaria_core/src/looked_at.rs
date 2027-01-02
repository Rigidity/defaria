//! What the server tells a player of the block they look at
//! ([`ServerMessage::LookedAt`](crate::net::ServerMessage::LookedAt)),
//! beyond what their client knows itself: what a machine holds and is
//! doing, how the power line it or a wire is on is doing, and what the
//! network a pipe or a tube is part of carries. It's kept
//! small, as it's sent several times a second: `defaria_server`'s
//! `server::looked_at` works it out, and `defaria_client::looked_at` words
//! it.

use bevy::prelude::*;

use crate::{
    content::{BlockState, Content, ItemState, Machine, Solver},
    fluid::FluidAmount,
    machine::{Burning, EnergyBuffer, MachineStatus, Tanks},
    recipe::RecipeProgress,
};

/// How many kinds of item in a machine, or on a network of tubes, it names,
/// at most.
pub const MOST_KINDS: usize = 5;

/// Whether the server has something to tell of blocks in `state`: the
/// client waits a moment for it, and the server says nothing of others.
pub fn has_more(content: &Content, state: BlockState) -> bool {
    content.machine(state).is_some() || content.conduit(state).is_some()
}

/// A plant and the soil it stands on share a readout and watering target.
pub fn soil_at(content: &Content, voxels: &crate::world::Voxels, pos: IVec3) -> Option<IVec3> {
    let state = voxels.get(pos)?;
    let soil = if content.state(state).rests_on == Some(crate::content::Direction::Down)
        && !has_more(content, state)
        && content
            .block_of(state)
            .support
            .as_ref()
            .is_some_and(|support| matches!(support.by, crate::content::SupportBy::States(_)))
    {
        pos - IVec3::Y
    } else {
        pos
    };
    (content.machine(voxels.get(soil)?)?.irrigation == Some(crate::content::Irrigation::Soil))
        .then_some(soil)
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
    Wire(PowerLine),
    /// A pipe: how the pipes it's joined to are doing.
    Pipe(FluidLine),
    /// A tube: how the tubes it's joined to are doing.
    Tube(ItemLine),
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
    /// What it's been told to make, if that's the player's to choose and
    /// they have.
    pub makes: Option<Chosen>,
    /// What tubes bring it, if it's storage that's been told.
    pub keeps: Option<Keeps>,
}

/// What a player has tubes bring storage (a `Keep`).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Keeps {
    /// The first [`MOST_KINDS`] kinds it's kept to, and how many more there
    /// are. `None` for any.
    pub only: Option<(Vec<ItemState>, u32)>,
    /// How many of each it stops at.
    pub most: Option<u32>,
}

/// What a player has a machine make.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Chosen {
    pub item: ItemState,
    /// The first thing it takes that it hasn't enough of, and how many
    /// more.
    pub lacks: Option<(ItemState, u32)>,
    /// How many other things it hasn't enough of.
    pub more_lacks: u32,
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

/// A power line, everything joined by the same wires, as seen from one of
/// them or a machine on it: what it did over the last second, in joules,
/// which is in watts.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PowerLine {
    /// What went through the wire looked at, and the most that may. From a
    /// machine, all that moved along the line, and what its weakest wire
    /// carries.
    pub carried: u64,
    pub limit: u64,
    pub made: u64,
    /// What the machines on it needed to keep running.
    pub needed: u64,
    /// What's stored on it, and the most that may be, in joules.
    pub stored: u64,
    pub capacity: u64,
    pub state: LineState,
    /// The nearest of the full wires that hold it back, if some do.
    pub weakest: Option<(IVec3, BlockState)>,
    /// How far a cable can go from it, if it's from a power pole that holds
    /// none and so joins nothing yet.
    pub no_cables: Option<u32>,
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

/// Pipes joined together, and what they moved over the last second. They
/// share what they hold.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FluidLine {
    pub state: FluidState,
    /// What they hold, two fluids or more only where others were joined to
    /// them, and how much they may, in fluid units. None of one that
    /// something takes as fast as it comes.
    pub held: Vec<FluidAmount>,
    pub capacity: u64,
    /// How much went in or came out of them, whichever is more, and the
    /// most that may.
    pub moved: u64,
    pub limit: u64,
    /// The nearest of the pipes that carry the least, and hold them to
    /// that limit: none when they're all alike.
    pub slowest: Option<(IVec3, BlockState)>,
}

/// What stops pipes, if anything does.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FluidState {
    #[default]
    Fine,
    /// They reach into land that isn't loaded, so nothing moves in them.
    Stopped,
    /// They hold several fluids, and take none in until one's left.
    Mixed,
    /// A machine on them holds this fluid, by its id, which is too hot for
    /// them.
    TooHot(String),
    /// A machine on them holds this `fluid`, by its id, which they don't
    /// take while they hold another.
    Refuses { fluid: String, holds: String },
    /// Nothing moves, and a machine on them is too far from any player to
    /// run, or in land that isn't loaded.
    TooFar,
    /// They're full, and nothing on them would ever take it.
    Full,
}

/// Tubes joined together, and what they moved over the last second.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ItemLine {
    pub state: ItemLineState,
    /// The kinds of item on their way through them, and how many of each:
    /// the first [`MOST_KINDS`].
    pub items: Vec<(ItemState, u32)>,
    /// How many kinds more there are.
    pub more_kinds: u32,
    /// How many items a second are sent on their way, and the most that
    /// are.
    pub sent: f32,
    pub limit: f32,
    /// The nearest of the tubes that carry the least, and hold them to
    /// that limit: none when they're all alike.
    pub slowest: Option<(IVec3, BlockState)>,
}

/// What stops tubes, if anything does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ItemLineState {
    #[default]
    Fine,
    /// They reach into land that isn't loaded, so nothing moves in them.
    Stopped,
    /// Nothing's sent, and a machine on them is too far from any player to
    /// run, or in land that isn't loaded.
    TooFar,
    /// An item in them has nowhere to go: which, and in which tube.
    Stuck(ItemState, IVec3),
    /// A machine on them has this item to send, and nothing on them would
    /// ever take it.
    Unwanted(ItemState),
    /// It has, and what takes it is full for now.
    NoRoom(ItemState),
}
