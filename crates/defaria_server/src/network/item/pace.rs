//! How many items a second a line sends, for showing: steady for one that
//! sends some now and then, as machines make them, where counting the last
//! second would jump between a few and none.

use defaria_core::network::TICKS_PER_SECOND;

const SECOND: u64 = TICKS_PER_SECOND as u64;
/// How many [`Second`]s are kept.
const MOST: usize = 8;
/// How many it takes to know a line's ways, so that a longer pause than
/// it's had says it stopped, rather than how slow it is.
const KNOWN: usize = 3;
/// The longest a line may pause, in ticks, and still count as one that
/// sends slowly: a minute.
const LONGEST: u64 = 60 * SECOND;

/// What a line sent lately.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pace {
    /// A second of it at a time, the latest last.
    seconds: Vec<Second>,
    /// How long it paused when it last seemed to have stopped, in ticks.
    stopped: Option<u64>,
}

/// What was sent in the second from an item on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Second {
    start: u64,
    count: u32,
    /// How many ticks after the one before it started, if there was one.
    after: Option<u64>,
}

impl Pace {
    /// Counts `count` items sent on `tick`.
    pub(super) fn send(&mut self, count: u32, tick: u64) {
        let mut after = None;
        if let Some(last) = self.seconds.last_mut() {
            let since = tick - last.start;
            if since < SECOND {
                last.count += count;
                return;
            }
            // It had stopped, and what it did then says nothing of now,
            // unless it did as long before: it's how machines that make
            // several at once go on.
            let known = self.seconds.len() >= KNOWN;
            let again = self.stopped.is_some_and(|before| alike(before, since));
            if since > LONGEST || known && since > self.patience() && !again {
                self.seconds.clear();
                self.stopped = Some(since);
            } else {
                after = Some(since);
            }
        }
        if self.seconds.len() == MOST {
            self.seconds.remove(0);
        }
        self.seconds.push(Second {
            start: tick,
            count,
            after,
        });
    }

    /// How many items a second it sends, now that tick `now` has run and
    /// `count` were sent in the last second: what it sent from the end of
    /// one of its pauses to the end of another, over that time. It's `count`
    /// when it's only started, or has stopped.
    pub fn rate(&self, count: u32, now: u64) -> f32 {
        let [first, .., last] = &self.seconds[..] else {
            return count as f32;
        };
        if now.saturating_sub(last.start) > self.patience() {
            return count as f32;
        }
        // Only its longer pauses, so the whole of each batch is counted
        // however many seconds it takes.
        let longest = self.longest_pause();
        let mut ends = (self.seconds.iter()).filter(|at| at.after.is_none_or(|p| 2 * p > longest));
        let (from, to) = match (ends.next(), ends.next_back()) {
            (Some(from), Some(to)) => (from.start, to.start),
            _ => (first.start, last.start),
        };
        let sent = (self.seconds.iter())
            .filter(|at| (from..to).contains(&at.start))
            .map(|at| u64::from(at.count));
        (sent.sum::<u64>() * SECOND) as f32 / (to - from) as f32
    }

    /// How long after its last [`Second`] started it's taken to have
    /// stopped: some longer than it's paused before.
    fn patience(&self) -> u64 {
        self.longest_pause() * 3 / 2 + SECOND / 2
    }

    fn longest_pause(&self) -> u64 {
        (self.seconds.iter())
            .skip(1)
            .filter_map(|at| at.after)
            .max()
            .unwrap_or(0)
    }

    /// Of two lines now one: what either did alone says nothing of both.
    pub(super) fn merge(&mut self, other: Self) {
        if self.seconds.is_empty() {
            *self = other;
        } else if !other.seconds.is_empty() {
            *self = Self::default();
        }
    }
}

/// Whether two pauses are about as long.
fn alike(a: u64, b: u64) -> bool {
    a.max(b) <= a.min(b) * 3 / 2 + SECOND / 2
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use super::*;

    /// The rate after each of `ticks` of a line that sends as many items on
    /// each tick as `sends` says.
    fn rates(sends: impl Fn(u64) -> u32, ticks: Range<u64>) -> Vec<f32> {
        let mut pace = Pace::default();
        let mut rates = Vec::new();
        for tick in 1..ticks.end {
            if sends(tick) > 0 {
                pace.send(sends(tick), tick);
            }
            let second = tick.saturating_sub(SECOND - 1).max(1)..=tick;
            let rate = pace.rate(second.map(&sends).sum(), tick);
            if ticks.contains(&tick) {
                rates.push(rate);
            }
        }
        rates
    }

    /// That it's within `off` of `rate` on all of `ticks`.
    #[track_caller]
    fn is_about(sends: impl Fn(u64) -> u32, ticks: Range<u64>, rate: f32, off: f32) {
        let rates = rates(sends, ticks.clone());
        let wrong = (ticks.zip(rates)).find(|&(_, r)| (r - rate).abs() > off);
        assert_eq!(wrong, None, "on a tick, instead of {rate}");
    }

    #[track_caller]
    fn is(sends: impl Fn(u64) -> u32, ticks: Range<u64>, rate: f32) {
        is_about(sends, ticks, rate, 1e-4);
    }

    /// One on each tick that's `at` one of these in every `period`.
    fn every(period: u64, at: &'static [u64]) -> impl Fn(u64) -> u32 {
        move |tick| at.contains(&(tick % period)).into()
    }

    #[test]
    fn a_line_that_never_pauses_sends_what_it_does() {
        is(every(5, &[0]), 25..2000, 4.0);
        is(every(16, &[0]), 50..2000, 1.25);
        is(|_| 3, 21..2000, 60.0);
    }

    /// One a machine makes every 4 seconds, and batches: of 5 that take a
    /// second to send, and of 1 and 2 in turn.
    #[test]
    fn a_line_that_pauses_has_a_steady_rate() {
        is(every(80, &[0]), 160..2000, 0.25);
        is(every(120, &[5, 10, 15, 20, 25]), 245..2000, 5.0 / 6.0);
        let uneven = |tick| match tick % 80 {
            0 => 1,
            40 => 2,
            _ => 0,
        };
        is_about(uneven, 200..2000, 0.75, 0.1);
    }

    /// Machines out of step on one line, that make one every 12 seconds.
    #[test]
    fn several_machines_out_of_step_have_a_steady_rate() {
        is(every(240, &[10, 40]), 490..3000, 2.0 / 12.0);
        is_about(every(240, &[10, 40, 150]), 490..3000, 3.0 / 12.0, 0.05);
    }

    /// Ones whose batches take several seconds, with a longer pause between
    /// them than any within them: two crushers in step, furnaces started
    /// one after another, and 16 at a time.
    #[test]
    fn a_line_that_sends_for_a_while_and_pauses_has_a_steady_rate() {
        is(
            every(120, &[5, 10, 15, 20, 25, 30, 35, 40, 45, 50]),
            245..3000,
            10.0 / 6.0,
        );
        is(every(240, &[10, 50, 100]), 490..3000, 3.0 / 12.0);
        let many =
            |tick: u64| u32::from(tick.is_multiple_of(5) && (5..=80).contains(&(tick % 240)));
        is(many, 485..3000, 16.0 / 12.0);
    }

    /// One that's stopped says so soon, whatever it did before: a few
    /// seconds after one that never paused, longer after one that did.
    #[test]
    fn a_line_that_stops_has_no_rate() {
        let quick = |tick: u64| u32::from(tick.is_multiple_of(5) && tick <= 400);
        is(quick, 25..400, 4.0);
        is(quick, 460..2000, 0.0);
        let slow = |tick: u64| u32::from(tick.is_multiple_of(80) && tick <= 400);
        is(slow, 160..531, 0.25);
        is(slow, 531..2000, 0.0);
    }

    /// What was sent before it stopped doesn't count once it sends again: a
    /// crate loaded by hand twice.
    #[test]
    fn a_line_that_starts_again_starts_afresh() {
        let twice = |tick: u64| {
            u32::from(tick.is_multiple_of(5) && (tick <= 320 || (725..=770).contains(&tick)))
        };
        is(twice, 380..725, 0.0);
        is(twice, 740..771, 4.0);
        is(twice, 830..2000, 0.0);
        // And more slowly.
        let slower = |tick: u64| match tick {
            ..=1000 => tick.is_multiple_of(5).into(),
            _ => u32::from(tick > 1040 && tick.is_multiple_of(20)),
        };
        is(slower, 1080..2000, 1.0);
    }

    #[test]
    fn a_line_that_speeds_up_catches_up() {
        let faster = |tick: u64| u32::from(tick.is_multiple_of(if tick < 240 { 80 } else { 5 }));
        is(faster, 400..2000, 4.0);
    }

    /// One a minute or less is none, but for the second it goes in.
    #[test]
    fn a_line_that_hardly_sends_has_no_rate() {
        let rates = rates(every(1300, &[1]), 1301..5000);
        assert!(rates.iter().all(|&rate| rate == 0.0 || rate == 1.0));
    }

    #[test]
    fn two_lines_that_join_start_afresh() {
        let sent = |ticks: &[u64]| {
            let mut pace = Pace::default();
            for &tick in ticks {
                pace.send(1, tick);
            }
            pace
        };
        let mut pace = sent(&[80, 160]);
        // One that's sent nothing, as a tube just placed, changes nothing.
        pace.merge(Pace::default());
        assert_eq!(pace.rate(0, 200), 0.25);
        let mut placed = Pace::default();
        placed.merge(pace.clone());
        assert_eq!(placed, pace);
        pace.merge(sent(&[100, 120]));
        assert_eq!(pace.rate(2, 200), 2.0);
    }
}
