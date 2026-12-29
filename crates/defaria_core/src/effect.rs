//! Things the server shows clients happening at a place, which change
//! nothing but how the world looks and sounds: a block broken, a block
//! placed ([`BlockEffect`]), a mod's particle effect (a reaction's steam,
//! [`ParticlesAt`]), a sound ([`SoundAt`]). The server writes one where
//! gameplay does the thing, and sends it to the clients that have its
//! chunk; each client shows it (`defaria_client::particles`) or plays it
//! (`defaria_client::sound`).

use bevy::prelude::*;

use crate::content::{BlockState, Content, GameSound, ItemState};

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
    /// A player's hit damaged it: chips fly off.
    Hit,
    /// A player hit it with something that can't damage it.
    Blocked,
}

/// A mod's particle effect ([`Content::particles`](crate::content::Content::particles))
/// shown at a place: written where it happens (a reaction, a script's
/// `world.show_particles`), and sent to the clients that have the chunk
/// ([`ServerMessage::Particles`](crate::net::ServerMessage::Particles)).
#[derive(Message, Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ParticlesAt {
    /// The middle of where it shows.
    pub at: bevy::math::DVec3,
    /// Which effect, by its index in `Content::particles`.
    pub effect: u32,
}

/// A mod's sound ([`Content::sounds`]) heard at a place: written where it
/// happens on the server (an item picked up, a tool breaking, a script's
/// `world.play_sound`) and sent to the clients that have the chunk
/// ([`ServerMessage::Sound`](crate::net::ServerMessage::Sound)), which
/// play it.
#[derive(Message, Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SoundAt {
    pub at: bevy::math::DVec3,
    /// Which sound, by its index in `Content::sounds`.
    pub sound: u32,
}

impl SoundAt {
    /// The sound that `plays` the engine's own `event`, heard at `at`, if
    /// any does.
    pub fn game(content: &Content, event: GameSound, at: bevy::math::DVec3) -> Option<Self> {
        let sound = content.game_sound(event)?;
        Some(Self { at, sound })
    }

    /// As [`game`](Self::game), for something that happened to `item`,
    /// which may have a sound of its own for it.
    pub fn item(
        content: &Content,
        item: ItemState,
        event: GameSound,
        at: bevy::math::DVec3,
    ) -> Option<Self> {
        let sound = content.item_sound(item, event)?;
        Some(Self { at, sound })
    }
}
