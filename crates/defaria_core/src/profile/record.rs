//! Noting when things ran.

use std::{
    cell::OnceCell,
    collections::HashMap,
    sync::{
        Arc, LazyLock, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Instant,
};

use super::area::{Area, Kind, Lane, place};

static ON: AtomicBool = AtomicBool::new(false);
static START: LazyLock<Instant> = LazyLock::new(Instant::now);
static SOURCES: LazyLock<Mutex<Sources>> = LazyLock::new(Mutex::default);
static THREADS: Mutex<Vec<Arc<ThreadSpans>>> = Mutex::new(Vec::new());
static MARKS: Mutex<Marks> = Mutex::new(Marks::new());
static FRAME: AtomicU64 = AtomicU64::new(0);

/// A lock's contents, whatever became of a thread that held it: these are
/// only lists of numbers.
pub(super) fn open<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether anything's recorded.
#[inline]
pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Starts or stops recording. Starting it forgets the last recording.
pub fn set_on(on: bool) {
    if on == is_on() {
        return;
    }
    if on {
        drain();
        super::history::start();
    } else {
        super::history::stop();
    }
    ON.store(on, Ordering::Relaxed);
}

/// Forgets what's recorded, and goes on recording.
pub fn restart() {
    set_on(false);
    set_on(true);
}

/// Nanoseconds since the process first asked.
pub fn now() -> u64 {
    START.elapsed().as_nanos() as u64
}

/// Something that's timed: a system, its commands or a kind of task.
#[derive(Debug, Clone)]
pub(super) struct Source {
    pub name: String,
    pub lane: Lane,
    pub area: Area,
    pub kind: Kind,
}

/// Every source, by its number, which stays its own while the process
/// runs: a planet's app built again has the same.
#[derive(Default)]
struct Sources {
    all: Vec<Arc<Source>>,
    numbers: HashMap<(String, Lane), u32>,
}

/// The number of the source called `name`, placed by `path`.
pub(super) fn source(name: String, path: &str, lane: Lane) -> u32 {
    register(name, lane, || place(path, lane))
}

fn register(name: String, lane: Lane, place: impl FnOnce() -> (Area, Kind)) -> u32 {
    let mut sources = open(&SOURCES);
    if let Some(&number) = sources.numbers.get(&(name.clone(), lane)) {
        return number;
    }
    let (area, kind) = place();
    let number = sources.all.len() as u32;
    sources.numbers.insert((name.clone(), lane), number);
    sources.all.push(Arc::new(Source {
        name,
        lane,
        area,
        kind,
    }));
    number
}

/// Everything that's timed, for tests that something is.
#[cfg(any(test, feature = "test-support"))]
pub fn timed() -> Vec<(String, Lane)> {
    (sources().iter())
        .map(|source| (source.name.clone(), source.lane))
        .collect()
}

pub(super) fn sources() -> Vec<Arc<Source>> {
    open(&SOURCES).all.clone()
}

/// When a source ran, in [`now`]'s nanoseconds, and on which thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Span {
    pub start: u64,
    pub end: u64,
    pub source: u32,
    pub thread: u32,
}

/// A thread's own spans, so that adding one never waits for another
/// thread but to have them collected.
struct ThreadSpans {
    thread: u32,
    spans: Mutex<Vec<Span>>,
}

thread_local! {
    static OWN: OnceCell<Arc<ThreadSpans>> = const { OnceCell::new() };
}

fn with_own<T>(run: impl FnOnce(&ThreadSpans) -> T) -> T {
    OWN.with(|own| {
        run(own.get_or_init(|| {
            let mut threads = open(&THREADS);
            let own = Arc::new(ThreadSpans {
                thread: threads.len() as u32,
                spans: Mutex::default(),
            });
            threads.push(own.clone());
            own
        }))
    })
}

pub(super) fn add(source: u32, start: u64) {
    let end = now();
    with_own(|own| {
        open(&own.spans).push(Span {
            start,
            end,
            source,
            thread: own.thread,
        });
    });
}

/// Times what runs until it's dropped, on a thread no frame waits for, as
/// `name`, which is of `area`.
pub fn task(name: &'static str, area: Area) -> Option<TaskTime> {
    timed_task(name, Lane::Task, area)
}

/// As [`task`], but for one that a system of the client's waits for: it
/// holds the frame up as the system does.
pub fn part(name: &'static str, area: Area) -> Option<TaskTime> {
    timed_task(name, Lane::Game, area)
}

fn timed_task(name: &'static str, lane: Lane, area: Area) -> Option<TaskTime> {
    is_on().then(|| TaskTime {
        name,
        lane,
        area,
        start: now(),
    })
}

#[must_use]
pub struct TaskTime {
    name: &'static str,
    lane: Lane,
    area: Area,
    start: u64,
}

impl Drop for TaskTime {
    fn drop(&mut self) {
        let number = register(self.name.to_owned(), self.lane, || (self.area, Kind::Work));
        add(number, self.start);
    }
}

/// When frames began and the server's ran, and how long the GPU took.
#[derive(Debug, Default)]
pub(super) struct Marks {
    /// Each frame's number and when it began.
    pub frames: Vec<(u64, u64)>,
    /// The thread the frames begin on.
    pub thread: u32,
    pub ticks: Vec<(u64, u64)>,
    /// When the server's frame going on began.
    pub ticking: Option<u64>,
    /// Milliseconds, by the frame's number.
    pub gpu: Vec<(u64, f32)>,
}

impl Marks {
    const fn new() -> Self {
        Self {
            frames: Vec::new(),
            thread: 0,
            ticks: Vec::new(),
            ticking: None,
            gpu: Vec::new(),
        }
    }
}

/// A frame of the client's begins, on this thread, and the last one ends.
pub fn mark_frame() {
    if !is_on() {
        return;
    }
    let number = FRAME.fetch_add(1, Ordering::Relaxed) + 1;
    let thread = with_own(|own| own.thread);
    let mut marks = open(&MARKS);
    marks.thread = thread;
    marks.frames.push((number, now()));
}

/// The number of the frame that last began.
pub fn frame_number() -> u64 {
    FRAME.load(Ordering::Relaxed)
}

/// The GPU spent `ms` drawing frame `number`.
pub fn gpu_time(number: u64, ms: f32) {
    if is_on() {
        open(&MARKS).gpu.push((number, ms));
    }
}

/// A frame of the server's, from when it's made to when it's dropped.
#[must_use]
pub struct Tick(Option<u64>);

impl Tick {
    pub fn begin() -> Self {
        let start = is_on().then(now);
        if start.is_some() {
            open(&MARKS).ticking = start;
        }
        Self(start)
    }
}

impl Drop for Tick {
    fn drop(&mut self) {
        if let Some(start) = self.0 {
            let mut marks = open(&MARKS);
            marks.ticking = None;
            marks.ticks.push((start, now()));
        }
    }
}

/// Takes what's been recorded since the last time: the marks first, so
/// every span that ended before the last of them is there.
pub(super) fn drain() -> (Marks, Vec<Span>) {
    let marks = {
        let mut marks = open(&MARKS);
        let ticking = marks.ticking;
        std::mem::replace(
            &mut *marks,
            Marks {
                ticking,
                ..Marks::new()
            },
        )
    };
    let threads = open(&THREADS).clone();
    let mut spans = Vec::new();
    for thread in threads {
        // Swapped for one as big, so the thread seldom has to grow it.
        let mut own = open(&thread.spans);
        let room = Vec::with_capacity(own.len());
        let taken = std::mem::replace(&mut *own, room);
        drop(own);
        spans.extend(taken);
    }
    (marks, spans)
}
