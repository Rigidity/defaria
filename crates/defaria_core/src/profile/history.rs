//! The last frames, split, and the thread that splits them.

use std::{
    collections::VecDeque,
    sync::{
        LazyLock, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use super::{
    area::{Area, Lane},
    record::{Marks, Span, drain, now, open, sources},
    split::{AREAS, Whose, split},
};

/// How long frames are kept.
pub const KEPT: Duration = Duration::from_secs(60);
/// How often what's been recorded is split.
const EVERY: Duration = Duration::from_millis(50);
/// How long a server's frame may take and still be split: what its systems
/// did is kept till it ends.
const LONGEST_TICK: Duration = Duration::from_secs(20);

static HISTORY: LazyLock<Mutex<History>> = LazyLock::new(Mutex::default);
static SPLITTING: LazyLock<Mutex<Pending>> = LazyLock::new(Mutex::default);
/// Which recording it is, so the last one's thread stops.
static RECORDING: AtomicU64 = AtomicU64::new(0);

/// A frame, of the client's or the server's.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub number: u64,
    /// When it began, as [`History::now`] counts.
    pub at: u64,
    pub ms: f32,
    /// How long the GPU took to draw it, once it has said.
    pub gpu: Option<f32>,
    /// Milliseconds, for each of [`Area::ALL`].
    pub(super) areas: [f32; AREAS],
    /// The sources that took the most, by number.
    pub(super) most: Vec<(u32, f32)>,
}

impl Frame {
    /// One that began at `at` and spent these milliseconds on each area, for
    /// tests of what shows them.
    #[cfg(any(test, feature = "test-support"))]
    pub fn told(at: u64, gpu: Option<f32>, spent: &[(Area, f32)]) -> Self {
        let mut areas = [0.0; AREAS];
        for &(area, ms) in spent {
            areas[area as usize] += ms;
        }
        Self {
            number: 0,
            at,
            ms: areas.iter().sum(),
            gpu,
            areas,
            most: Vec::new(),
        }
    }

    /// The areas that took any of it, the most first, in milliseconds.
    pub fn areas(&self) -> Vec<(Area, f32)> {
        let mut areas: Vec<_> = (Area::ALL.into_iter().zip(self.areas))
            .filter(|(_, ms)| *ms > 0.0)
            .collect();
        areas.sort_by(|a, b| b.1.total_cmp(&a.1));
        areas
    }

    /// The systems that took the most of it, by name, in milliseconds.
    pub fn systems(&self) -> Vec<(String, f32)> {
        let sources = sources();
        (self.most.iter())
            .map(|&(source, ms)| (sources[source as usize].name.clone(), ms))
            .collect()
    }
}

/// What one source has taken since recording began, over every thread.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Total {
    pub runs: u64,
    pub nanos: u64,
    pub worst: u64,
}

#[derive(Debug, Clone, Default)]
pub struct History {
    /// The client's, oldest first.
    pub frames: VecDeque<Frame>,
    /// The server's, oldest first.
    pub ticks: VecDeque<Frame>,
    /// When recording began, as [`now`](super::now) counts.
    pub(super) began: u64,
    /// By source, since then.
    pub(super) totals: Vec<Total>,
    /// Since when it's been held (see [`hold`]), if it is; when it last
    /// went on; and how long it's been held in all, before that. The last
    /// is left out of when frames began.
    held_since: Option<u64>,
    resumed: u64,
    held: u64,
}

impl History {
    /// The time by its own clock, which its frames' `at` count by: it
    /// stands still while it's held.
    pub fn now(&self) -> u64 {
        self.held_since.unwrap_or_else(now) - self.held
    }

    fn hold(&mut self, on: bool, at: u64) {
        if on {
            self.held_since.get_or_insert(at);
        } else if let Some(since) = self.held_since.take() {
            self.held += at - since;
            self.resumed = at;
        }
    }

    /// The `count` slowest of `frames` that began after `since`, the
    /// slowest first.
    pub fn slowest(frames: &VecDeque<Frame>, since: u64, count: usize) -> Vec<&Frame> {
        let mut slowest: Vec<&Frame> = Vec::with_capacity(count + 1);
        for frame in frames.iter().rev().take_while(|frame| frame.at >= since) {
            let place = slowest.partition_point(|other| other.ms >= frame.ms);
            if place < count {
                slowest.insert(place, frame);
                slowest.truncate(count);
            }
        }
        slowest
    }
}

/// The frames so far. What's kept can't be added to while it's held.
pub fn history() -> MutexGuard<'static, History> {
    open(&HISTORY)
}

/// Forgets the last recording, and splits the next as it's made.
pub(super) fn start() {
    *open(&SPLITTING) = Pending::default();
    *history() = History {
        began: now(),
        ..History::default()
    };
    let recording = RECORDING.fetch_add(1, Ordering::Relaxed) + 1;
    let splitting = move || {
        loop {
            std::thread::sleep(EVERY);
            if RECORDING.load(Ordering::Relaxed) != recording {
                return;
            }
            catch_up();
        }
    };
    if let Err(error) = std::thread::Builder::new()
        .name("frame profiler".into())
        .spawn(splitting)
    {
        bevy::log::warn!("no thread for the frame profiler: {error}");
    }
}

/// Stops splitting.
pub(super) fn stop() {
    RECORDING.fetch_add(1, Ordering::Relaxed);
}

/// Holds the recording as it is, or goes on with it: no frame that any of
/// the time between falls in is kept, and those from before don't grow old.
pub fn hold(on: bool) {
    if history().held_since.is_some() == on {
        return;
    }
    // What has ended by now belongs with how it was.
    let mut pending = open(&SPLITTING);
    let (marks, spans) = drain();
    let found = pending.take(marks, spans);
    let mut history = history();
    found.add_to(&mut history);
    history.hold(on, now());
}

/// Splits every frame that has ended, now.
pub fn catch_up() {
    let mut pending = open(&SPLITTING);
    let (marks, spans) = drain();
    pending.take(marks, spans).add_to(&mut history());
}

/// What's recorded of frames that haven't ended.
#[derive(Default)]
struct Pending {
    spans: Vec<Span>,
    /// The frame going on: its number and when it began.
    frame: Option<(u64, u64)>,
    thread: u32,
    /// When the server's last frame ended, and how many there have been.
    ticked: u64,
    ticks: u64,
}

/// Frames split since the last time.
struct Found {
    frames: Vec<Frame>,
    ticks: Vec<Frame>,
    gpu: Vec<(u64, f32)>,
    totals: Vec<Total>,
}

impl Pending {
    fn take(&mut self, marks: Marks, new: Vec<Span>) -> Found {
        let sources = sources();
        let mut totals = vec![Total::default(); sources.len()];
        for span in &new {
            let total = &mut totals[span.source as usize];
            let took = span.end.saturating_sub(span.start);
            total.runs += 1;
            total.nanos += took;
            total.worst = total.worst.max(took);
        }
        self.spans.extend(new);

        let mut windows = Vec::with_capacity(marks.frames.len());
        for (number, at) in marks.frames {
            if let Some((last, from)) = self.frame.replace((number, at)) {
                windows.push((last, from, at));
            }
            self.thread = marks.thread;
        }
        let ticks: Vec<_> = (marks.ticks.into_iter())
            .map(|(from, to)| {
                self.ticks += 1;
                (self.ticks, from, to)
            })
            .collect();
        let split_all = |whose: Whose, windows: &[(u64, u64, u64)]| {
            (windows.iter().zip(within(windows, &self.spans)))
                .map(|(&(number, from, to), spans)| {
                    let split = split(whose, from, to, &spans, |n| &sources[n as usize]);
                    Frame {
                        number,
                        at: from,
                        ms: ((to - from) as f64 / 1e6) as f32 - split.slept,
                        gpu: None,
                        areas: split.areas,
                        most: split.most,
                    }
                })
                .collect::<Vec<_>>()
        };
        let whose = Whose::Client {
            thread: self.thread,
        };
        let frames = split_all(whose, &windows);
        let server = split_all(Whose::Server, &ticks);
        if let Some(&(.., to)) = ticks.last() {
            self.ticked = to;
        }
        // What overlaps the frame going on, or the server's, is wanted
        // still.
        let from = self.frame.map_or(0, |(_, at)| at);
        let forget = from.saturating_sub(LONGEST_TICK.as_nanos() as u64);
        self.spans.retain(|span| {
            let servers = sources[span.source as usize].lane == Lane::Server;
            // In the server's frame going on, the client's too: a thread
            // of the server's may have run it.
            let ticking = marks
                .ticking
                .is_some_and(|began| span.end > began.max(forget));
            span.end > from || ticking || (servers && span.end > self.ticked.max(forget))
        });
        Found {
            frames,
            ticks: server,
            gpu: marks.gpu,
            totals,
        }
    }
}

/// The spans overlapping each window (its number, start and end), which
/// are in order and don't overlap each other.
fn within(windows: &[(u64, u64, u64)], spans: &[Span]) -> Vec<Vec<Span>> {
    let mut each = vec![Vec::new(); windows.len()];
    for span in spans {
        let first = windows.partition_point(|&(_, _, to)| to <= span.start);
        for (window, spans) in windows[first..].iter().zip(&mut each[first..]) {
            if window.1 >= span.end {
                break;
            }
            spans.push(*span);
        }
    }
    each
}

impl Found {
    fn add_to(self, history: &mut History) {
        let holding = history.held_since.is_some();
        for (kept, new) in [
            (&mut history.frames, self.frames),
            (&mut history.ticks, self.ticks),
        ] {
            // One going on as it was held, or let go, is part of both.
            let new = (new.into_iter())
                .filter(|frame| !holding && frame.at >= history.resumed)
                .map(|frame| Frame {
                    at: frame.at - history.held,
                    ..frame
                });
            kept.extend(new);
        }
        for (number, ms) in self.gpu {
            // One of the last few: they're in order, one apart.
            let frames = &mut history.frames;
            let place = frames.partition_point(|frame| frame.number < number);
            if let Some(frame) = frames.get_mut(place)
                && frame.number == number
            {
                frame.gpu = Some(ms);
            }
        }
        if holding {
            return;
        }
        if history.totals.len() < self.totals.len() {
            history.totals.resize(self.totals.len(), Total::default());
        }
        for (all, new) in history.totals.iter_mut().zip(self.totals) {
            all.runs += new.runs;
            all.nanos += new.nanos;
            all.worst = all.worst.max(new.worst);
        }
        // The server's go too once there's none any more.
        let ends = [&history.frames, &history.ticks];
        let last = (ends.iter().filter_map(|frames| frames.back()))
            .map(|frame| frame.at)
            .max()
            .unwrap_or(0);
        let from = last.saturating_sub(KEPT.as_nanos() as u64);
        for frames in [&mut history.frames, &mut history.ticks] {
            while frames.front().is_some_and(|frame| frame.at < from) {
                frames.pop_front();
            }
        }
    }
}

#[cfg(test)]
pub(super) fn frame(number: u64, at: u64, ms: f32) -> Frame {
    Frame {
        number,
        ..Frame::told(at, None, &[(Area::Unknown, ms)])
    }
}

#[cfg(test)]
mod tests {
    use super::super::record::source;
    use super::*;

    const MS: u64 = 1_000_000;

    #[test]
    fn the_slowest_come_first_and_old_ones_dont_count() {
        let frames: VecDeque<_> = [(1, 90.0), (2, 5.0), (3, 30.0), (4, 5.0), (5, 60.0)]
            .map(|(n, ms)| frame(n, n * 100, ms))
            .into();
        let slowest = |since, count| -> Vec<u64> {
            (History::slowest(&frames, since, count).iter())
                .map(|frame| frame.number)
                .collect()
        };
        assert_eq!(slowest(0, 3), [1, 5, 3]);
        assert_eq!(slowest(200, 3), [5, 3, 4]);
        assert_eq!(slowest(600, 3), [0; 0]);
    }

    /// Frames are split once the next begins, from what comes in pieces,
    /// and a server's frame longer than the client's gets all it ran.
    #[test]
    fn frames_are_split_as_they_end() {
        let path = "defaria_client::meshing::test";
        let meshing = source("history-test".into(), path, Lane::Game);
        let path = "defaria_server::fluid::test";
        let fluids = source("history-test".into(), path, Lane::Server);
        let span = |start: u64, end: u64, source, thread| Span {
            start: start * MS,
            end: end * MS,
            source,
            thread,
        };
        let mut pending = Pending::default();
        let mut history = History::default();
        let mut take = |marks: Marks, spans| {
            pending.take(marks, spans).add_to(&mut history);
            (history.frames.clone(), history.ticks.clone())
        };
        let frames = |frames: &[(u64, u64)]| Marks {
            frames: frames.iter().map(|&(n, at)| (n, at * MS)).collect(),
            ..Marks::default()
        };
        // The first frame goes on past the first piece.
        let (ended, _) = take(frames(&[(1, 10)]), vec![span(10, 12, meshing, 0)]);
        assert!(ended.is_empty());
        let (ended, _) = take(
            Marks {
                gpu: vec![(1, 1.5)],
                ..frames(&[(2, 20), (3, 30)])
            },
            vec![span(15, 24, meshing, 0), span(11, 22, fluids, 1)],
        );
        let split: Vec<_> = (ended.iter())
            .map(|frame| (frame.number, frame.ms, frame.gpu, frame.areas()))
            .collect();
        assert_eq!(
            split,
            [
                (
                    1,
                    10.0,
                    Some(1.5),
                    vec![(Area::Meshing, 7.0), (Area::Unknown, 3.0)]
                ),
                (
                    2,
                    10.0,
                    None,
                    vec![(Area::Unknown, 6.0), (Area::Meshing, 4.0)]
                ),
            ]
        );
        // The server's, over more than one of them.
        let (ended, ticks) = take(
            Marks {
                ticks: vec![(11 * MS, 41 * MS)],
                gpu: vec![(2, 2.5)],
                ..frames(&[(4, 40), (5, 50)])
            },
            vec![span(30, 41, fluids, 2)],
        );
        assert_eq!(ended[1].gpu, Some(2.5), "known only later");
        assert_eq!(ticks.len(), 1);
        assert_eq!(
            ticks[0].areas(),
            [(Area::Fluids, 22.0), (Area::Unknown, 8.0)]
        );
    }

    /// While it's held no frame is added, not even one it was held or let go
    /// in, and the clock stands still: the frames from before aren't older,
    /// however long it was.
    #[test]
    fn a_held_recording_stays_as_it_was() {
        const MINUTE: u64 = 60_000;
        let mut history = History::default();
        let add = |history: &mut History, ends: &[(u64, u64)]| {
            let frames = |frames: &[(u64, u64)]| {
                (frames.iter())
                    .map(|&(n, at)| frame(n, at * MS, 5.0))
                    .collect()
            };
            let found = Found {
                frames: frames(ends),
                ticks: frames(ends),
                gpu: vec![(1, 2.0)],
                totals: vec![Total {
                    runs: 1,
                    ..Total::default()
                }],
            };
            found.add_to(history);
        };
        let kept = |frames: &VecDeque<Frame>| -> Vec<(u64, u64)> {
            (frames.iter())
                .map(|frame| (frame.number, frame.at / MS))
                .collect()
        };
        add(&mut history, &[(1, 10), (2, 20)]);
        history.hold(true, 32 * MS);
        history.hold(true, 40 * MS);
        assert_eq!(history.now(), 32 * MS);
        // It went on as it was held.
        add(&mut history, &[(3, 30), (4, 40)]);
        assert_eq!(kept(&history.frames), [(1, 10), (2, 20)]);
        assert_eq!(kept(&history.ticks), [(1, 10), (2, 20)]);
        assert_eq!(history.frames[0].gpu, Some(2.0), "known only later");
        assert_eq!(history.totals[0].runs, 1);

        let end = 32 + 5 * MINUTE;
        history.hold(false, end * MS);
        add(&mut history, &[(5, end - 2), (6, end + 8)]);
        assert_eq!(kept(&history.frames), [(1, 10), (2, 20), (6, 40)]);
        assert_eq!(kept(&history.ticks), [(1, 10), (2, 20), (6, 40)]);
        assert_eq!(history.totals[0].runs, 2);
        // Held again, it counts both.
        history.hold(true, (end + 20) * MS);
        history.hold(false, (end + 30) * MS);
        add(&mut history, &[(7, end + 31)]);
        assert_eq!(history.frames.back().unwrap().at, 53 * MS);
    }

    /// What a server did is kept for its frame to end, but not for ever: it
    /// may never.
    #[test]
    fn a_server_that_never_ends_its_frame_is_forgotten() {
        let path = "defaria_server::fluid::test";
        let fluids = source("history-test".into(), path, Lane::Server);
        let mut pending = Pending::default();
        let begins = |n, at| Marks {
            frames: vec![(n, at * MS)],
            ..Marks::default()
        };
        let ran = Span {
            start: 0,
            end: 5 * MS,
            source: fluids,
            thread: 1,
        };
        pending.take(begins(1, 10_000), vec![ran]);
        assert_eq!(pending.spans.len(), 1);
        pending.take(begins(2, 21_000), Vec::new());
        assert!(pending.spans.is_empty());
    }

    /// What a thread of the server's ran for the client is kept till the
    /// server's frame ends, however many of the client's that takes.
    #[test]
    fn a_long_tick_keeps_what_it_did_for_the_game() {
        let of = |path: &str, lane| source("history-test".into(), path, lane);
        let fluids = of("defaria_server::fluid::test", Lane::Server);
        let meshing = of("defaria_client::meshing::test", Lane::Game);
        let span = |start: u64, end: u64, source| Span {
            start: start * MS,
            end: end * MS,
            source,
            thread: 1,
        };
        let mut pending = Pending::default();
        let going = Marks {
            frames: vec![(1, 0), (2, 90 * MS)],
            ticking: Some(MS),
            ..Marks::default()
        };
        pending.take(going, vec![span(20, 60, meshing)]);
        let ended = Marks {
            frames: vec![(3, 210 * MS)],
            ticks: vec![(MS, 201 * MS)],
            ..Marks::default()
        };
        let found = pending.take(ended, vec![span(1, 201, fluids)]);
        assert_eq!(
            found.ticks[0].areas(),
            [(Area::Fluids, 160.0), (Area::Lent, 40.0)]
        );
    }

    #[test]
    fn a_minute_is_kept() {
        let second = 1000 * MS;
        let mut history = History::default();
        let found = Found {
            frames: (0..200).map(|n| frame(n, n * second, 5.0)).collect(),
            ticks: (0..150).map(|n| frame(n, n * second, 1.0)).collect(),
            gpu: Vec::new(),
            totals: Vec::new(),
        };
        found.add_to(&mut history);
        assert_eq!(history.frames.front().unwrap().number, 139);
        assert_eq!(history.frames.back().unwrap().number, 199);
        // The server's stopped, and go as the client's go on.
        assert_eq!(history.ticks.front().unwrap().number, 139);
    }
}
