//! When a machine that takes power looks as if it's working: lit while it
//! runs, dark while it waits for energy, and steady when it has only some
//! of what it needs, running on some ticks and waiting on others.
//!
//! [`Lit`] counts up on the ticks it runs and down on those it waits, up
//! to [`STEADY_TICKS`], and changes the machine's look only at either end.
//! So one with more than half the power it needs ends up lit, one with
//! less ends up dark, however little it gets, and neither blinks.
//!
//! The count is kept while the machine has nothing to do. So one with
//! good power lights on the first tick it runs, as does a new one, and
//! one that was short doesn't flash each time it's fed.

use bevy::prelude::*;

/// How many more ticks a machine runs than it waits before it's lit, or
/// waits than it runs before it's dark: half a second (longer for one that
/// uses less than a joule a tick, 20 W, and so pays on fewer of them).
pub const STEADY_TICKS: u8 = 10;

/// Whether a machine that takes power looks lit, beside its
/// [`MachineActive`](defaria_core::machine::MachineActive), which it
/// decides. Not saved: one that's just loaded counts as having good power
/// until it waits.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct Lit {
    /// Whether it has enough power to be lit while it has work.
    enough: bool,
    /// Thousandths of a network tick, up to half a second.
    level: i32,
}

impl Default for Lit {
    fn default() -> Self {
        Self {
            enough: true,
            level: Self::FULL,
        }
    }
}

impl Lit {
    const FULL: i32 = STEADY_TICKS as i32 * 1000;

    /// A network tick with something to do, which the machine ran on or
    /// waited through for energy. Returns whether it's lit now, given
    /// whether it `was`: one that's dark isn't lit by a tick it waits.
    pub fn tick(&mut self, ran: bool, was: bool) -> bool {
        self.work(u32::from(ran), 1, default(), was)
    }

    /// Count work actually done against work requested. Normalize by the
    /// rate so a power cut takes about half a second. Unevenly spaced
    /// payments can miss twice in a row even on more than half power,
    /// so two steps must never span the whole range.
    pub fn work(
        &mut self,
        done: u32,
        ticks: u32,
        speed: defaria_core::machine::MachineSpeed,
        was: bool,
    ) -> bool {
        let balance = f64::from(done) * 2.0 - f64::from(ticks);
        let per_step = (1000.0 / speed.factor()).min(f64::from((Self::FULL - 1) / 2));
        let change = (per_step * balance).round() as i32;
        self.level = (self.level + change).clamp(0, Self::FULL);
        match self.level {
            0 => self.enough = false,
            Self::FULL => self.enough = true,
            _ => {}
        }
        self.enough && (done > 0 || was)
    }

    /// Whether it has enough power to be lit while it has work, as when
    /// it's waiting for something else.
    pub fn enough(&self) -> bool {
        self.enough
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How it looks after each of `ticks` ticks, on those `runs` says it
    /// runs, starting dark.
    fn looks(lit: &mut Lit, ticks: u32, runs: impl Fn(u32) -> bool) -> Vec<bool> {
        let mut was = false;
        (0..ticks)
            .map(|tick| {
                was = lit.tick(runs(tick), was);
                was
            })
            .collect()
    }

    fn changes(looks: &[bool]) -> usize {
        looks.windows(2).filter(|two| two[0] != two[1]).count()
    }

    /// It lights on the first tick it runs, goes dark half a second after
    /// its power does, and is lit half a second after it's back.
    #[test]
    fn it_lights_at_once_and_goes_dark_when_power_stops() {
        let mut lit = Lit::default();
        assert!(!lit.tick(false, false), "waiting from the start");
        assert!(lit.tick(true, false));
        let looks = looks(&mut lit, 60, |tick| !(1..30).contains(&tick));
        let at =
            |lit: bool, from: usize| from + looks[from..].iter().position(|&l| l == lit).unwrap();
        assert_eq!(at(false, 0), 10);
        assert_eq!(at(true, 10), 39);
    }

    /// With some of the power it needs, it settles one way and stays so:
    /// lit with half of it or more, dark with less, down to a trickle.
    #[test]
    fn partial_power_settles() {
        for thousandths in [1, 5, 10, 30, 100, 300, 450, 500, 600, 900, 990] {
            let mut lit = Lit::default();
            // Runs on that share of ticks, evenly spread.
            let looks = looks(&mut lit, 10_000, |tick| {
                (tick + 1) * thousandths / 1000 > tick * thousandths / 1000
            });
            assert!(changes(&looks) <= 2, "{thousandths}: {}", changes(&looks));
            let settled = &looks[400..];
            assert_eq!(changes(settled), 0, "{thousandths}");
            assert_eq!(settled[0], thousandths >= 500, "{thousandths}");
        }
    }

    /// A 500 W recipe costs 25 J per step. At 0.19 speed, payments
    /// are five or six ticks apart and 48 W is just over half power.
    #[test]
    fn sparse_payments_stay_lit_on_more_than_half_power() {
        for (rate, watts) in [(0.1, 30), (0.19, 48)] {
            let speed = defaria_core::machine::MachineSpeed::of(rate).unwrap();
            let mut lit = Lit::default();
            let mut was = false;
            let mut stored = 0;
            let mut started = false;
            for tick in 0..1000 {
                stored += crate::network::per_tick(watts, tick);
                if speed.ticks(tick) == 0 {
                    continue;
                }
                let paid = stored >= 25;
                if paid {
                    stored -= 25;
                }
                started |= paid;
                was = lit.work(u32::from(paid), 1, speed, was);
                assert_eq!(was, started, "{rate} at tick {tick}");
            }
        }
    }

    /// Even power that comes and goes can't make it change more than once
    /// in half a second.
    #[test]
    fn it_never_changes_twice_in_half_a_second() {
        for (on, off) in [(10, 10), (15, 12), (3, 40), (1, 7), (11, 100), (200, 200)] {
            let mut lit = Lit::default();
            let looks = looks(&mut lit, 2000, |tick| tick % (on + off) < on);
            let at: Vec<usize> = (1..looks.len())
                .filter(|&i| looks[i] != looks[i - 1])
                .collect();
            for two in at.windows(2) {
                assert!(
                    two[1] - two[0] >= STEADY_TICKS as usize,
                    "{on} on, {off} off: {at:?}"
                );
            }
        }
    }

    /// Fed a little at a time, with nothing to do in between: one with
    /// good power lights at once each time, and one that's short stays
    /// dark throughout.
    #[test]
    fn it_remembers_its_power_while_idle() {
        for (every, flashes) in [(1, true), (4, false)] {
            let mut lit = Lit::default();
            looks(&mut lit, 100, |tick| tick % every == 0);
            for _ in 0..5 {
                let fed = looks(&mut lit, 40, |tick| tick % every == 0);
                assert!(fed.iter().all(|&lit| lit == flashes), "every {every}");
            }
        }
    }
}
