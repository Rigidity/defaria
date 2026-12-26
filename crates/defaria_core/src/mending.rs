//! Damaged blocks mending by themselves.
//!
//! A block that hasn't been hit for its planet's `mending.delay` mends,
//! steadily, until it's whole ([`Mending`]). Nothing runs for it: each
//! damaged block keeps how damaged it was left and the world's time it
//! mends from ([`PartDamage`]), and how damaged it is now is worked out as
//! it's read ([`MendClock`]). So it costs nothing where nobody looks, a
//! chunk that was unloaded or frozen has mended for as long as it was, and
//! the client works out the same as the server, which tells it only of
//! hits.
//!
//! A hit puts the mending off by the delay again, from when that player's
//! next could land ([`MendClock::after_hit`]), so steady hits never lose
//! anything between them, however slow the tool.

use bevy::prelude::*;

use crate::{content::Content, day::WorldTime, mining::FULL_DAMAGE, network::TICKS_PER_SECOND};

/// How damaged each part of a voxel's block is, as a share of
/// [`FULL_DAMAGE`], which would break it: its one block's first, or each of
/// its two halves'.
pub type Damage = [u16; 2];

/// How damaged blocks mend on a planet (its `mending`), in ticks of the
/// world's time ([`WorldTime`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mending {
    /// From its last hit until a block starts to.
    pub delay: u64,
    /// How long one about to break takes to be whole, at least 1.
    pub time: u64,
}

/// `seconds` in ticks, rounded up.
pub fn ticks(seconds: f32) -> u64 {
    (f64::from(seconds) * f64::from(TICKS_PER_SECOND)).ceil() as u64
}

/// How damaged a block, or one of two halves, was left, and when it starts
/// to mend. What a chunk keeps, and is sent to clients.
#[derive(
    Reflect, Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize,
)]
pub struct PartDamage {
    /// Of [`FULL_DAMAGE`], until `mends_from`.
    pub share: u16,
    /// The world's time, in ticks.
    pub mends_from: u64,
}

impl PartDamage {
    /// A part left `share` damaged that mends from `mends_from`: the
    /// default for one that isn't damaged, whenever that is.
    pub fn new(share: u16, mends_from: u64) -> Self {
        match share {
            0 => Self::default(),
            _ => Self { share, mends_from },
        }
    }

    /// Damage that never mends.
    #[cfg(any(test, feature = "test-support"))]
    pub fn lasting(share: u16) -> Self {
        Self {
            share,
            mends_from: u64::MAX,
        }
    }
}

/// The world's time, and how blocks have mended by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MendClock {
    pub now: u64,
    /// `None` where they don't.
    pub mending: Option<Mending>,
}

impl MendClock {
    pub fn new(content: &Content, time: &WorldTime) -> Self {
        Self {
            now: time.ticks,
            mending: content.mending(),
        }
    }

    /// How damaged a part is now.
    pub fn left(&self, part: PartDamage) -> u16 {
        let Some(mending) = self.mending else {
            return part.share;
        };
        let spent = self.now.saturating_sub(part.mends_from).min(mending.time);
        let mended = spent * u64::from(FULL_DAMAGE) / mending.time;
        part.share.saturating_sub(mended as u16)
    }

    /// How damaged both are now.
    pub fn damage(&self, parts: [PartDamage; 2]) -> Damage {
        parts.map(|part| self.left(part))
    }

    /// When what's damaged now starts to mend.
    pub fn after_damage(&self) -> u64 {
        self.now + self.mending.map_or(0, |mending| mending.delay)
    }

    /// When what's hit now starts to mend, if the player who hit it can hit
    /// again in `busy` seconds.
    pub fn after_hit(&self, busy: f32) -> u64 {
        self.after_damage().saturating_add(ticks(busy))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MENDING: Mending = Mending {
        delay: 200,
        time: 1200,
    };

    fn at(now: u64) -> MendClock {
        MendClock {
            now,
            mending: Some(MENDING),
        }
    }

    /// Whole until its time comes, then steadily less: as much a second
    /// however damaged it was.
    #[test]
    fn damage_goes_steadily_from_when_it_mends() {
        let part = |share| PartDamage {
            share,
            mends_from: at(1000).after_damage(),
        };
        let full = part(FULL_DAMAGE - 1);
        for now in [0, 1000, 1100, 1200] {
            assert_eq!(at(now).left(full), FULL_DAMAGE - 1, "at {now}");
        }
        let share = |now| f32::from(at(now).left(full)) / f32::from(FULL_DAMAGE);
        assert!((share(1500) - 0.75).abs() < 0.001, "{}", share(1500));
        assert!((share(1800) - 0.5).abs() < 0.001, "{}", share(1800));
        assert!(at(2399).left(full) > 0);
        assert_eq!(at(2400).left(full), 0);
        assert_eq!(at(u64::MAX).left(full), 0);
        // Half as damaged, whole in half the time.
        assert!(at(1799).left(part(FULL_DAMAGE / 2)) > 0);
        assert_eq!(at(1801).left(part(FULL_DAMAGE / 2)), 0);
        assert_eq!(at(u64::MAX).left(PartDamage::lasting(5)), 5);
    }

    /// The delay's counted from when the player could hit again.
    #[test]
    fn a_slow_tools_hits_put_it_off_for_longer() {
        assert_eq!(at(100).after_hit(0.25), 100 + 200 + 5);
        assert_eq!(at(100).after_hit(30.0), 100 + 200 + 600);
    }

    #[test]
    fn nothing_mends_on_a_planet_that_doesnt_say() {
        let clock = MendClock {
            now: u64::MAX,
            mending: None,
        };
        let part = PartDamage {
            share: 7,
            mends_from: 0,
        };
        assert_eq!(clock.left(part), 7);
    }
}
