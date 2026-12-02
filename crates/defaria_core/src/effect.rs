//! Things the server shows clients happening at a place, which change
//! nothing but how the world looks (and later sounds): a block broken, a
//! block placed, a mod's particle effect (a reaction's steam). The server writes a [`BlockEffect`] where gameplay does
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
    /// A blow of a player mining it: one as they start, and every
    /// [`HIT_INTERVAL`] seconds while they hold on, whatever they aim at,
    /// for its sound.
    Hit,
}

/// Seconds between the blows of mining a block ([`BlockEffectKind::Hit`]).
pub const HIT_INTERVAL: f32 = 0.25;

/// A mod's particle effect ([`Content::particles`](crate::content::Content::particles))
/// shown at a place: written where it happens (a reaction), and sent to
/// the clients that have the chunk
/// ([`ServerMessage::Particles`](crate::net::ServerMessage::Particles)).
#[derive(Message, Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ParticlesAt {
    /// The middle of where it shows.
    pub at: Vec3,
    /// Which effect, by its index in `Content::particles`.
    pub effect: u32,
}

/// A [`GameSound`](crate::content::GameSound) heard at a place: written
/// where it happens on the server (an item picked up, a tool breaking)
/// and sent to the clients that have the chunk
/// ([`ServerMessage::Sound`](crate::net::ServerMessage::Sound)), which
/// play the sound that `plays` it.
#[derive(Message, Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SoundAt {
    pub at: Vec3,
    pub sound: crate::content::GameSound,
}
