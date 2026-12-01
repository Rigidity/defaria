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
    /// A blow of a player mining it: one every [`HIT_INTERVAL`] seconds
    /// from when they start, for its sound.
    Hit,
}

/// Seconds between the blows of mining a block ([`BlockEffectKind::Hit`]).
pub const HIT_INTERVAL: f32 = 0.25;

/// Whether mining that has gone on for `elapsed` seconds, `delta` of them
/// this frame, struck a blow this frame: at the start, and each
/// [`HIT_INTERVAL`] after.
pub fn struck(elapsed: f32, delta: f32) -> bool {
    if elapsed <= 0.0 {
        return true;
    }
    ((elapsed - delta) / HIT_INTERVAL).floor() < (elapsed / HIT_INTERVAL).floor()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mining at 60 frames a second strikes on its first frame and every
    /// quarter second after, and never twice in a frame.
    #[test]
    fn blows_come_at_the_start_and_then_evenly() {
        let delta = 1.0 / 60.0;
        let blows: Vec<usize> = (0..120)
            .filter(|&frame| struck(frame as f32 * delta, delta))
            .collect();
        // Two seconds: eight blows, a quarter second (15 frames, give or
        // take rounding) apart.
        assert_eq!(blows.len(), 8, "{blows:?}");
        assert_eq!(blows[0], 0);
        assert!(
            blows.windows(2).all(|w| (14..=16).contains(&(w[1] - w[0]))),
            "{blows:?}"
        );
    }
}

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
