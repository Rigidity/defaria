//! Dividing a frame's time among what ran in it.

use super::{
    area::{Area, Kind, Lane},
    record::{Source, Span},
};

pub(super) const AREAS: usize = Area::ALL.len();

/// Where a frame's time went.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Split {
    /// Milliseconds for each of [`Area::ALL`], which add up to the frame's.
    pub areas: [f32; AREAS],
    /// The sources that took the most, by number, in milliseconds.
    pub most: Vec<(u32, f32)>,
    /// Slept through on purpose, in milliseconds: not in `areas`.
    pub slept: f32,
}

/// Whose frame it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Whose {
    /// The client's, on this thread.
    Client {
        thread: u32,
    },
    Server,
}

/// How many sources of a frame are kept.
const MOST: usize = 8;

/// What holds up `whose` frame first is lowest; None does only inside
/// something that does.
fn rank(whose: Whose, source: &Source, thread: u32) -> Option<u8> {
    match (whose, source.lane, source.kind) {
        (Whose::Client { .. }, Lane::Game | Lane::Extract, _) => Some(0),
        // The game's own thread waits for the last frame to be drawn only
        // once its systems are done.
        (Whose::Client { .. }, Lane::Render, Kind::Work) => Some(1),
        (Whose::Client { .. }, Lane::Render, Kind::Runs) => Some(2),
        (Whose::Client { .. }, Lane::Render, Kind::Waits | Kind::Sleeps) => Some(3),
        // Other apps' work that landed on the game's own thread while it
        // waited: it can't go on till that's done.
        (Whose::Client { thread: own }, Lane::Server | Lane::Task, _) => {
            (thread == own).then_some(4)
        }
        (Whose::Server, Lane::Server, _) => Some(0),
        (Whose::Server, ..) => None,
    }
}

/// Divides the frame from `from` to `to` among `spans`: each moment goes to
/// those running then that held it up first ([`rank`]), in equal parts. Of a
/// thread's nested ones it goes to the innermost, which holds the frame up
/// as much as any it's in: a system that waits for its tasks runs whatever
/// else is queued for its thread, the other side's systems among it.
pub(super) fn split<'a>(
    whose: Whose,
    from: u64,
    to: u64,
    spans: impl IntoIterator<Item = &'a Span>,
    source: impl Fn(u32) -> &'a Source,
) -> Split {
    let within: Vec<&Span> = (spans.into_iter())
        .filter(|span| span.start < to && span.end > from && span.start < span.end)
        .collect();
    // After it's handed over, the game's thread has only the window's events
    // to see to before the next frame: the drawing that starts then is the
    // next one's to wait for.
    let handed_over = (within.iter())
        .filter(|span| whose != Whose::Server && source(span.source).lane == Lane::Extract)
        .map(|span| span.end)
        .max()
        .unwrap_or(u64::MAX);

    struct Ran {
        start: u64,
        end: u64,
        source: u32,
        thread: u32,
        rank: Option<u8>,
    }
    let ran: Vec<Ran> = (within.into_iter())
        .filter_map(|span| {
            let from_what = source(span.source);
            if from_what.lane == Lane::Render && span.start >= handed_over {
                return None;
            }
            Some(Ran {
                start: span.start.max(from),
                end: span.end.min(to),
                source: span.source,
                thread: span.thread,
                rank: rank(whose, from_what, span.thread),
            })
        })
        .collect();

    // Ends before starts, and of those starting together, the outermost
    // (which ends last) first.
    let mut turns: Vec<(u64, bool, u64, usize)> = Vec::with_capacity(ran.len() * 2 + 1);
    for (index, span) in ran.iter().enumerate() {
        turns.push((span.start, true, u64::MAX - span.end, index));
        turns.push((span.end, false, 0, index));
    }
    turns.sort_unstable();

    let mut areas = [0.0f64; AREAS];
    let mut slept = 0.0f64;
    let mut each: Vec<(u32, f64)> = Vec::new();
    // Each thread's running spans, innermost last.
    let mut running: Vec<(u32, Vec<usize>)> = Vec::new();
    let mut give = |running: &[(u32, Vec<usize>)], start: u64, end: u64| {
        if start >= end {
            return;
        }
        // Each thread's innermost, all it's in, and its rank.
        let innermost = || {
            (running.iter()).filter_map(|(_, spans)| {
                let rank = spans.iter().filter_map(|&span| ran[span].rank).min()?;
                Some((&ran[*spans.last()?], spans, rank))
            })
        };
        let Some(first) = innermost().map(|(.., rank)| rank).min() else {
            let window = end.saturating_sub(handed_over.max(start));
            areas[Area::Window as usize] += window as f64;
            areas[Area::Unknown as usize] += (end - start - window) as f64;
            return;
        };
        let sharing = innermost().filter(|&(.., rank)| rank == first).count();
        let part = (end - start) as f64 / sharing as f64;
        for (span, stack, _) in innermost().filter(|&(.., rank)| rank == first) {
            let of = source(span.source);
            if of.kind == Kind::Sleeps {
                slept += part;
                continue;
            }
            let area = match (whose, of.lane) {
                (Whose::Client { .. }, Lane::Server) => {
                    // Stepped by the client itself, or only on its thread.
                    let stepped =
                        (stack.iter()).any(|&outer| source(ran[outer].source).area == Area::Server);
                    if stepped {
                        Area::Server
                    } else {
                        Area::Borrowed
                    }
                }
                (Whose::Server, Lane::Game | Lane::Extract | Lane::Render) => Area::Lent,
                _ => of.area,
            };
            areas[area as usize] += part;
            match each.iter_mut().find(|(source, _)| *source == span.source) {
                Some((_, time)) => *time += part,
                None => each.push((span.source, part)),
            }
        }
    };
    let mut at = from;
    for (time, starts, _, index) in turns {
        give(&running, at, time);
        at = at.max(time);
        let thread = ran[index].thread;
        let place = (running.iter().position(|(t, _)| *t == thread)).unwrap_or_else(|| {
            running.push((thread, Vec::new()));
            running.len() - 1
        });
        let spans = &mut running[place].1;
        if starts {
            spans.push(index);
        } else {
            spans.retain(|&other| other != index);
        }
    }
    give(&running, at, to);

    let ms = |nanos: f64| (nanos / 1e6) as f32;
    each.sort_by(|a, b| b.1.total_cmp(&a.1));
    each.truncate(MOST);
    Split {
        areas: areas.map(ms),
        most: (each.into_iter())
            .map(|(source, time)| (source, ms(time)))
            .collect(),
        slept: ms(slept),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;
    const CLIENT: Whose = Whose::Client { thread: 0 };

    /// What each test's spans are of, by number.
    fn sources() -> Vec<Source> {
        [
            (Lane::Game, Area::Meshing, Kind::Work),
            (Lane::Game, Area::Interface, Kind::Work),
            (Lane::Render, Area::Drawing, Kind::Work),
            (Lane::Render, Area::Screen, Kind::Waits),
            (Lane::Extract, Area::Drawing, Kind::Work),
            (Lane::Server, Area::Fluids, Kind::Work),
            (Lane::Game, Area::Tools, Kind::Sleeps),
            (Lane::Task, Area::Meshing, Kind::Work),
            (Lane::Game, Area::Server, Kind::Work),
            (Lane::Render, Area::Engine, Kind::Runs),
        ]
        .into_iter()
        .map(|(lane, area, kind)| Source {
            name: String::new(),
            lane,
            area,
            kind,
        })
        .collect()
    }

    /// Splits a frame of `length` ms among spans of (start, end, source,
    /// thread), in ms, into the areas that got any.
    fn areas(whose: Whose, length: u64, spans: &[(u64, u64, u32, u32)]) -> Vec<(Area, f32)> {
        let sources = sources();
        let spans: Vec<Span> = (spans.iter())
            .map(|&(start, end, source, thread)| Span {
                start: (10 + start) * MS,
                end: (10 + end) * MS,
                source,
                thread,
            })
            .collect();
        let split = split(whose, 10 * MS, (10 + length) * MS, &spans, |n| {
            &sources[n as usize]
        });
        let total: f32 = split.areas.iter().sum::<f32>() + split.slept;
        assert!((total - length as f32).abs() < 1e-3, "{split:?}");
        (Area::ALL.into_iter().zip(split.areas))
            .filter(|(_, ms)| *ms > 0.0)
            .collect()
    }

    /// Time with nothing running is said not to be accounted for.
    #[test]
    fn gaps_are_unknown() {
        assert_eq!(areas(CLIENT, 10, &[]), [(Area::Unknown, 10.0)]);
        assert_eq!(
            areas(CLIENT, 10, &[(2, 5, 0, 0)]),
            [(Area::Meshing, 3.0), (Area::Unknown, 7.0)]
        );
    }

    /// Systems running at once share the moment, on whichever thread; what
    /// one runs inside another is its own.
    #[test]
    fn systems_at_once_share_and_nested_ones_count_innermost() {
        assert_eq!(
            areas(CLIENT, 10, &[(0, 10, 0, 1), (4, 10, 1, 2)]),
            [(Area::Meshing, 7.0), (Area::Interface, 3.0)]
        );
        assert_eq!(
            areas(CLIENT, 10, &[(0, 10, 0, 1), (4, 10, 1, 1)]),
            [(Area::Meshing, 4.0), (Area::Interface, 6.0)]
        );
    }

    /// What a system runs or waits for on its own thread holds the frame up
    /// as the system does, whatever's drawn beside it.
    #[test]
    fn whats_in_a_system_counts_as_it_does() {
        let drawing = (0, 10, 2, 1);
        assert_eq!(
            areas(CLIENT, 10, &[(0, 10, 0, 0), (1, 10, 7, 0), drawing]),
            [(Area::Meshing, 10.0)]
        );
        assert_eq!(
            areas(CLIENT, 10, &[(0, 10, 0, 0), (1, 10, 5, 0), drawing]),
            [(Area::Meshing, 1.0), (Area::Borrowed, 9.0)]
        );
        // The server stepped in the client's frame.
        assert_eq!(
            areas(CLIENT, 10, &[(0, 10, 8, 0), (1, 10, 5, 0), drawing]),
            [(Area::Server, 10.0)]
        );
        // Each side's threads run the other's work while they wait.
        assert_eq!(
            areas(CLIENT, 10, &[(0, 10, 0, 1), (1, 10, 5, 1)]),
            [(Area::Meshing, 1.0), (Area::Borrowed, 9.0)]
        );
        assert_eq!(
            areas(Whose::Server, 10, &[(0, 10, 5, 1), (1, 10, 0, 1)]),
            [(Area::Fluids, 1.0), (Area::Lent, 9.0)]
        );
        // What only runs others counts when none of them does.
        assert_eq!(
            areas(CLIENT, 10, &[(0, 10, 9, 1), (2, 5, 2, 2)]),
            [(Area::Drawing, 3.0), (Area::Engine, 7.0)]
        );
        // A task on its own there holds it up too, but not one elsewhere.
        assert_eq!(
            areas(CLIENT, 10, &[(0, 4, 7, 0), (4, 10, 7, 1)]),
            [(Area::Meshing, 4.0), (Area::Unknown, 6.0)]
        );
    }

    /// Drawing counts only once the game's own systems are done, and
    /// waiting for the screen only when nothing's being drawn.
    #[test]
    fn drawing_counts_when_the_game_waits_for_it() {
        assert_eq!(
            areas(
                CLIENT,
                10,
                &[(0, 4, 0, 0), (0, 6, 2, 1), (0, 9, 3, 2), (9, 10, 4, 0)]
            ),
            [
                (Area::Meshing, 4.0),
                (Area::Drawing, 3.0),
                (Area::Screen, 3.0)
            ]
        );
    }

    /// Once a frame's handed over, the drawing that begins is the next
    /// frame's, and the rest of this one is the window's.
    #[test]
    fn after_handing_over_is_the_windows() {
        assert_eq!(
            areas(CLIENT, 10, &[(0, 4, 0, 0), (4, 5, 4, 0), (5, 10, 2, 1)]),
            [
                (Area::Meshing, 4.0),
                (Area::Drawing, 1.0),
                (Area::Window, 5.0)
            ]
        );
    }

    /// The server's work holds up the client's frame only on its thread,
    /// and only when nothing of the client's runs. The server's own frame
    /// counts only what's the server's.
    #[test]
    fn the_servers_work_counts_apart() {
        let spans = [(0, 4, 0, 0), (0, 10, 5, 1)];
        assert_eq!(
            areas(CLIENT, 10, &spans),
            [(Area::Meshing, 4.0), (Area::Unknown, 6.0)]
        );
        assert_eq!(areas(Whose::Server, 10, &spans), [(Area::Fluids, 10.0)]);
        assert_eq!(
            areas(CLIENT, 10, &[(0, 4, 0, 1), (2, 10, 5, 0)]),
            [(Area::Meshing, 4.0), (Area::Borrowed, 6.0)]
        );
    }

    /// Spans are cut to the frame, and a headless run's sleep isn't in it.
    #[test]
    fn spans_are_cut_to_the_frame_and_sleep_left_out() {
        assert_eq!(
            areas(CLIENT, 4, &[(0, 9, 0, 0), (0, 2, 6, 0)]),
            [(Area::Meshing, 2.0)]
        );
    }
}
