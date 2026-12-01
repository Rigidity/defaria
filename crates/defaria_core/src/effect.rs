//! Things the server shows clients happening at a place, which change
//! nothing but how the world looks (and later sounds): a block broken, a
//! block placed. The server writes a [`BlockEffect`] where gameplay does
//! the thing, and sends it to the clients that have its chunk
//! ([`ServerMessage::BlockEffect`](crate::net::ServerMessage::BlockEffect));
//! each client shows it (`defaria_client::particles`).

use bevy::prelude::*;

use crate::content::BlockState;

/// Something that happened to a block, to be shown.
#[derive(Message, Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BlockEffect {
    pub pos: IVec3,
    /// The block it happened to: the one broken, or placed.
    pub state: BlockState,
    pub kind: BlockEffectKind,
}

/// What happened to the block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BlockEffectKind {
    /// A player broke it: bits of it fly off.
    Broken,
    /// A player placed it: a puff around it.
    Placed,
}
