//! What moved on each network tick of the last second, and so how much
//! moves in a second.

use std::ops::AddAssign;

use bevy::{platform::collections::HashMap, prelude::*};
use defaria_core::network::TICKS_PER_SECOND;

use super::{Limits, NetworkId, Networks};

const TICKS: usize = TICKS_PER_SECOND as usize;

/// Counts of what moved, `T`, by network tick
/// ([`NetworkClock::ticks`](super::NetworkClock::ticks), from 1), for the
/// last second.
#[derive(Reflect, Debug, Clone, Default)]
pub struct LastSecond<T> {
    /// By tick within the second.
    window: [T; TICKS],
    /// The last tick counted.
    last: u64,
}

impl<T: Copy + Default + AddAssign> LastSecond<T> {
    /// What moved on `tick`, to change: nothing yet, the first time it's
    /// asked for.
    pub fn on(&mut self, tick: u64) -> &mut T {
        // The ticks since the last one counted, when nothing moved.
        let skipped = self.last.max(tick.saturating_sub(TICKS as u64)) + 1;
        for missed in skipped..=tick {
            self.window[missed as usize % TICKS] = default();
        }
        self.last = tick;
        &mut self.window[tick as usize % TICKS]
    }

    /// All that moved in the last second, now that tick `now` has run.
    pub fn total(&self, now: u64) -> T {
        let first = (now + 1).saturating_sub(TICKS as u64).max(1);
        let mut total = T::default();
        for tick in first..=self.last {
            total += self.window[tick as usize % TICKS];
        }
        total
    }

    /// All that moved in the second up to the last tick counted.
    pub fn total_then(&self) -> T {
        self.total(self.last)
    }
}

/// What each network moved over the last second, `T`, under the limits it
/// has now: what it did under others says nothing of how it does.
#[derive(Resource, Debug)]
pub struct NetworksMoved<T: Send + Sync + 'static>(HashMap<NetworkId, (f32, LastSecond<T>)>);

impl<T: Send + Sync + 'static> Default for NetworksMoved<T> {
    fn default() -> Self {
        Self(default())
    }
}

impl<T: Copy + Default + AddAssign + Send + Sync + 'static> NetworksMoved<T> {
    /// What moved on network `id`, with these `limits`, on `tick`, to
    /// change.
    pub fn on(&mut self, id: NetworkId, limits: &Limits, tick: u64) -> &mut T {
        let (under, moved) = self.0.entry(id).or_default();
        if *under != limits.throughput {
            *under = limits.throughput;
            *moved = default();
        }
        moved.on(tick)
    }

    /// All that moved on network `id`, with these `limits`, in the last
    /// second, now that tick `now` has run.
    pub fn total(&self, id: NetworkId, limits: &Limits, now: u64) -> T {
        (self.0.get(&id))
            .filter(|(under, _)| *under == limits.throughput)
            .map_or_else(T::default, |(_, moved)| moved.total(now))
    }

    /// Forgets networks there aren't any more.
    pub fn retain(&mut self, networks: &Networks) {
        self.0.retain(|&id, _| networks.get(id).is_some());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ticks that weren't counted are ticks nothing moved.
    #[test]
    fn only_the_last_second_counts() {
        let mut moved = LastSecond::<u64>::default();
        assert_eq!((moved.total(0), moved.total_then()), (0, 0));
        for tick in 1..=50 {
            *moved.on(tick) += 2;
        }
        assert_eq!((moved.total(50), moved.total_then()), (40, 40));
        // Nothing for five ticks, some, and then nothing for good.
        assert_eq!(moved.total(55), 30);
        *moved.on(56) += 7;
        assert_eq!(moved.total(56), 14 * 2 + 7);
        assert_eq!(moved.total(75), 7);
        assert_eq!((moved.total(76), moved.total_then()), (0, 14 * 2 + 7));
        *moved.on(500) += 1;
        *moved.on(500) += 1;
        assert_eq!(moved.total(500), 2);
    }

    /// A network's count starts again when its limit changes, and reads as
    /// nothing until it moves something under the new one.
    #[test]
    fn a_new_limit_starts_a_new_count() {
        let limits = |throughput| Limits {
            throughput,
            ..default()
        };
        let (id, fast, slow) = (NetworkId(1), limits(8.0), limits(4.0));
        let mut moved = NetworksMoved::<u32>::default();
        for tick in 1..=20 {
            *moved.on(id, &fast, tick) = 1;
        }
        assert_eq!(moved.total(id, &fast, 20), 20);
        assert_eq!(moved.total(id, &slow, 20), 0);
        *moved.on(id, &slow, 21) = 1;
        assert_eq!(moved.total(id, &slow, 21), 1);
        assert_eq!(moved.total(NetworkId(2), &slow, 21), 0);
    }
}
