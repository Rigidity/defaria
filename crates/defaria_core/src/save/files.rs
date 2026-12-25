//! A world's files as its server writes them, but for its chunks' (the
//! server's `WorldStore`): written in the background, so no frame waits
//! for the disk, which takes milliseconds to say that a file is safe.

use std::{
    collections::BTreeMap,
    fmt, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use bevy::{prelude::*, tasks::IoTaskPool};
use serde::Serialize;

use super::write_atomically;

/// The world's files waiting to be written: [`put`](Self::put) while the
/// game runs, and written on another thread after a frame that put any
/// ([`flush_in_background`](Self::flush_in_background)), and before the
/// server stops ([`flush`](Self::flush)). One that can't be written waits for
/// the next flush. A file put again before it's written is written once, as
/// it was put last.
///
/// Clones share the same files. A world's planets do (their servers write
/// the same players' files), so what was put last is what's there in the
/// end, whichever planet's server put it.
#[derive(Resource, Clone, Debug, Default)]
pub struct WorldFiles(Arc<Shared>);

#[derive(Debug, Default)]
struct Shared {
    waiting: Mutex<Waiting>,
    /// Held by the flush under way: one at a time, so an older copy of a
    /// file never lands on a newer one.
    writing: Mutex<()>,
    /// Write each file as it's put.
    at_once: bool,
}

#[derive(Debug, Default)]
struct Waiting {
    files: BTreeMap<PathBuf, Arc<[u8]>>,
    /// Those no flush writes yet ([`WorldFiles::hold`]), whose older copies
    /// may still be in `files`.
    held: BTreeMap<PathBuf, Held>,
    /// Some were put since a flush last took them all.
    new: bool,
    /// A flush on another thread hasn't finished, or begun.
    in_background: bool,
    failure: Option<SaveFailure>,
}

#[derive(Debug)]
struct Held {
    data: Arc<[u8]>,
    /// How many times it's held, and is to be released.
    times: usize,
}

impl WorldFiles {
    /// Files written as they're put, for tests that read them back.
    #[cfg(any(test, feature = "test-support"))]
    pub fn at_once() -> Self {
        Self(Arc::new(Shared {
            at_once: true,
            ..default()
        }))
    }

    fn waiting(&self) -> MutexGuard<'_, Waiting> {
        self.0
            .waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Has the file at `path` hold `text`, once it's written, which is once
    /// it's released if it's [held](Self::hold).
    pub fn put(&self, path: PathBuf, text: String) {
        let data = text.into_bytes().into();
        {
            let mut waiting = self.waiting();
            if let Some(held) = waiting.held.get_mut(&path) {
                held.data = data;
                return;
            }
            waiting.files.insert(path, data);
            waiting.new = true;
        }
        if self.0.at_once {
            self.flush();
        }
    }

    /// Has the file at `path` hold `text`, as [`put`](Self::put) does, but
    /// neither this nor what's put after is written until it's
    /// [`release`](Self::release)d, as many times as it was held.
    pub fn hold(&self, path: PathBuf, text: String) {
        let data = text.into_bytes().into();
        let mut waiting = self.waiting();
        let times = waiting.held.get(&path).map_or(0, |held| held.times) + 1;
        waiting.held.insert(path, Held { data, times });
    }

    /// Lets go of the file at `path`, [held](Self::hold) before: it's
    /// written as it was put last, unless it's still held by another.
    pub fn release(&self, path: &Path) {
        {
            let mut waiting = self.waiting();
            let Some(held) = waiting.held.get_mut(path) else {
                return;
            };
            held.times -= 1;
            if held.times > 0 {
                return;
            }
            let Some((path, held)) = waiting.held.remove_entry(path) else {
                return;
            };
            waiting.files.insert(path, held.data);
            waiting.new = true;
        }
        if self.0.at_once {
            self.flush();
        }
    }

    /// [`put`](Self::put)s `value` as JSON5, under a comment saying what
    /// the file is, `about`.
    pub fn put_json5(&self, path: PathBuf, about: &str, value: &impl Serialize) {
        if let Some(text) = json5(&path, about, value) {
            self.put(path, text);
        }
    }

    /// [`hold`](Self::hold)s `value` as [`put_json5`](Self::put_json5) puts
    /// it. Whether it's held: if not, there's nothing to release.
    pub fn hold_json5(&self, path: PathBuf, about: &str, value: &impl Serialize) -> bool {
        let text = json5(&path, about, value);
        let held = text.is_some();
        if let Some(text) = text {
            self.hold(path, text);
        }
        held
    }

    /// What the file at `path` holds, as it was put last if it isn't written
    /// yet. What may have been put this run is read so: it can wait a long
    /// while on a disk that's full.
    pub fn read(&self, path: &Path) -> io::Result<String> {
        let data = {
            let waiting = self.waiting();
            let held = waiting.held.get(path).map(|held| &held.data);
            held.or_else(|| waiting.files.get(path)).cloned()
        };
        match data {
            Some(data) => String::from_utf8(data.to_vec()).map_err(io::Error::other),
            None => std::fs::read_to_string(path),
        }
    }

    /// Whether any put are still to be written, but for those that couldn't
    /// be, which wait for more to be put, and those held.
    pub fn is_writing(&self) -> bool {
        let waiting = self.waiting();
        waiting.new || waiting.in_background
    }

    /// Whether any in `folder` aren't written yet.
    pub fn is_waiting_in(&self, folder: &Path) -> bool {
        let waiting = self.waiting();
        (waiting.files.keys().chain(waiting.held.keys())).any(|path| path.starts_with(folder))
    }

    /// Has another thread [`flush`](Self::flush), if any were put since the
    /// last flush, and none is on its way already.
    pub fn flush_in_background(&self) {
        {
            let mut waiting = self.waiting();
            if !waiting.new || waiting.in_background {
                return;
            }
            waiting.in_background = true;
        }
        let files = self.clone();
        let flush = async move {
            files.flush();
            files.waiting().in_background = false;
        };
        // Whatever becomes of the app that asked: other planets' go on.
        IoTaskPool::get().spawn(flush).detach();
    }

    /// Writes the files waiting, but those held, each safely on the disk
    /// before it replaces the old one, and those put meanwhile.
    pub fn flush(&self) {
        self.flush_with(|_| {});
    }

    /// [`Self::flush`], calling `written` with each file just written.
    fn flush_with(&self, mut written: impl FnMut(&Path)) {
        let _writing = (self.0.writing.lock()).unwrap_or_else(PoisonError::into_inner);
        loop {
            let files = {
                let mut waiting = self.waiting();
                waiting.new = false;
                waiting.files.clone()
            };
            let start = std::time::Instant::now();
            let count = files.len();
            let mut failure = None;
            for (path, data) in files {
                let folder = path.parent().unwrap_or(Path::new(""));
                let result =
                    std::fs::create_dir_all(folder).and_then(|()| write_atomically(&path, &data));
                if let Err(error) = result {
                    SaveFailure::add(&mut failure, &path, &error);
                    continue;
                }
                written(&path);
                let files = &mut self.waiting().files;
                // Unless it was put again meanwhile.
                if (files.get(&path)).is_some_and(|now| Arc::ptr_eq(now, &data)) {
                    files.remove(&path);
                }
            }
            debug!("wrote {count} files in {:?}", start.elapsed());
            let mut waiting = self.waiting();
            waiting.failure = failure;
            if !waiting.new {
                return;
            }
        }
    }

    /// What the last flush couldn't write, if there was anything.
    pub fn failure(&self) -> Option<SaveFailure> {
        self.waiting().failure.clone()
    }
}

/// `value` as JSON5, to go in `path`, under a comment saying what the file
/// is, `about`; `None`, which is logged, if it can't be.
fn json5(path: &Path, about: &str, value: &impl Serialize) -> Option<String> {
    match json5::to_string(value) {
        Ok(text) => Some(format!("// {about}\n{text}\n")),
        Err(error) => {
            error!("can't write {}: {error}", path.display());
            None
        }
    }
}

/// Files that couldn't be written, to tell players of: how it's shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveFailure {
    /// The first one's name.
    pub file: String,
    /// Why it couldn't be.
    pub error: String,
    /// How many others couldn't be.
    pub more: usize,
}

impl SaveFailure {
    /// Logs that `path` couldn't be written, and adds it to `failure`.
    pub fn add(failure: &mut Option<Self>, path: &Path, error: &io::Error) {
        error!("can't write {}: {error}", path.display());
        match failure {
            Some(failure) => failure.more += 1,
            None => {
                let name = path.file_name().unwrap_or_default();
                *failure = Some(Self {
                    file: name.to_string_lossy().into_owned(),
                    error: error.to_string(),
                    more: 0,
                });
            }
        }
    }
}

impl fmt::Display for SaveFailure {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}: {}", self.file, self.error)?;
        match self.more {
            0 => Ok(()),
            more => write!(f, "; and {more} more"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::temp_folder;

    fn read(path: &Path) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    /// Files wait for a flush, which writes each as it was put last, by any
    /// clone.
    #[test]
    fn files_are_written_as_they_were_put_last() {
        let folder = temp_folder("world-files");
        let (a, b) = (folder.join("players/a"), folder.join("b"));
        let files = WorldFiles::default();
        assert!(!files.is_writing());
        files.put(a.clone(), "old".into());
        files.clone().put(a.clone(), "new".into());
        files.put(b.clone(), "b".into());
        assert!(files.is_writing());
        assert!(files.is_waiting_in(&folder.join("players")));
        assert_eq!(read(&a), None);
        assert_eq!(files.read(&a).unwrap(), "new");
        files.flush();
        assert_eq!(files.read(&a).unwrap(), "new");
        assert!(!files.is_writing() && !files.is_waiting_in(&folder));
        assert_eq!(files.failure(), None);
        assert_eq!((read(&a), read(&b)), (Some("new".into()), Some("b".into())));
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2, "no `.tmp`s");
    }

    /// A file that can't be written leaves the old one, is said, and is
    /// tried again; the others are written.
    #[test]
    fn a_file_that_cant_be_written_waits() {
        let folder = temp_folder("world-files-fail");
        let (a, b) = (folder.join("a"), folder.join("b"));
        std::fs::write(&a, "old").unwrap();
        // A folder where it's written first.
        let blocked = folder.join("a.tmp");
        std::fs::create_dir(&blocked).unwrap();
        let files = WorldFiles::default();
        files.put(a.clone(), "new".into());
        files.put(b.clone(), "b".into());
        files.flush();
        assert_eq!((read(&a), read(&b)), (Some("old".into()), Some("b".into())));
        let failure = files.failure().unwrap();
        assert_eq!((failure.file.as_str(), failure.more), ("a", 0));
        assert!(files.is_waiting_in(&folder) && !files.is_writing());
        std::fs::remove_dir(&blocked).unwrap();
        files.flush();
        assert_eq!(read(&a), Some("new".into()));
        assert_eq!(files.failure(), None);
        assert!(!files.is_waiting_in(&folder));
    }

    /// A held file is read as it is now, but the disk has it as it was
    /// before until it's released as often as it was held, whatever's put
    /// meanwhile. What was put before it was held is still written.
    #[test]
    fn a_held_file_waits_to_be_released() {
        let folder = temp_folder("world-files-held");
        let a = folder.join("a");
        let files = WorldFiles::default();
        files.put(a.clone(), "before".into());
        files.hold(a.clone(), "held".into());
        files.flush();
        assert_eq!(read(&a), Some("before".into()));
        assert_eq!(files.read(&a).unwrap(), "held");
        assert!(!files.is_writing() && files.is_waiting_in(&folder));
        files.hold(a.clone(), "held again".into());
        files.put(a.clone(), "put".into());
        files.release(&a);
        assert!(!files.is_writing());
        files.flush();
        assert_eq!(read(&a), Some("before".into()));
        assert_eq!(files.read(&a).unwrap(), "put");
        files.release(&a);
        assert!(files.is_writing());
        files.flush();
        assert_eq!(read(&a), Some("put".into()));
        assert!(!files.is_writing() && !files.is_waiting_in(&folder));
        files.release(&a);
        assert!(!files.is_writing());
    }

    /// A file put again as it's written is written again, by the same
    /// flush.
    #[test]
    fn a_file_put_while_its_written_is_written_again() {
        let folder = temp_folder("world-files-again");
        let a = folder.join("a");
        let files = WorldFiles::default();
        files.put(a.clone(), "old".into());
        let mut writes = Vec::new();
        files.flush_with(|path| {
            writes.push(read(path).unwrap());
            if writes.len() == 1 {
                files.put(a.clone(), "new".into());
            }
        });
        assert_eq!(writes, ["old", "new"]);
        assert_eq!(read(&a), Some("new".into()));
        assert!(!files.is_writing() && !files.is_waiting_in(&folder));
    }

    /// A flush waits for one under way, which may have an older copy of a
    /// file still to write.
    #[test]
    fn an_older_copy_never_lands_on_a_newer_one() {
        let folder = temp_folder("world-files-two");
        let (a, b) = (folder.join("a"), folder.join("b"));
        let files = WorldFiles::default();
        files.put(a.clone(), "a".into());
        files.put(b.clone(), "old".into());
        let mut other = None;
        files.flush_with(|path| {
            if path == a {
                files.put(b.clone(), "new".into());
                let files = files.clone();
                other = Some(std::thread::spawn(move || files.flush()));
                // Long enough for it to be done, if it didn't wait.
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });
        other.unwrap().join().unwrap();
        assert_eq!(read(&b), Some("new".into()));
    }

    /// Another thread writes what's put, as it was last, however often it's
    /// asked to.
    #[test]
    fn files_are_written_in_the_background() {
        IoTaskPool::get_or_init(Default::default);
        let folder = temp_folder("world-files-background");
        let files = WorldFiles::default();
        for n in 0..50 {
            files.put(folder.join("a"), n.to_string());
            files.flush_in_background();
        }
        let start = std::time::Instant::now();
        while files.is_writing() {
            // As the frames after do.
            files.flush_in_background();
            assert!(start.elapsed().as_secs() < 60, "never written");
            std::thread::yield_now();
        }
        assert_eq!(read(&folder.join("a")), Some("49".into()));
        assert!(!files.is_waiting_in(&folder));
    }
}
