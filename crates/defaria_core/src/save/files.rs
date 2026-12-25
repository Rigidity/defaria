//! A world's files as its server writes them, but for its chunks' (the
//! server's `WorldStore`): written in the background, so no frame waits
//! for the disk, which takes milliseconds to say that a file is safe.

use std::{
    collections::BTreeMap,
    fmt, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use bevy::prelude::*;

use super::write_atomically;

/// The world's files waiting to be written: [`put`](Self::put) while the
/// game runs, and written by [`flush`](Self::flush), which the server runs
/// on another thread after a frame that put any, and before it stops. One
/// that can't be written waits for the next flush. A file put again before
/// it's written is written once, as it was put last.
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
    /// Some were put since a flush last began.
    new: bool,
    failure: Option<SaveFailure>,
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

    /// Has the file at `path` hold `text`, once it's written.
    pub fn put(&self, path: PathBuf, text: String) {
        {
            let mut waiting = self.waiting();
            waiting.files.insert(path, text.into_bytes().into());
            waiting.new = true;
        }
        if self.0.at_once {
            self.flush();
        }
    }

    /// Whether any were put since a flush last began, so another should.
    pub fn has_new(&self) -> bool {
        self.waiting().new
    }

    /// Whether any aren't written yet.
    pub fn is_waiting(&self) -> bool {
        !self.waiting().files.is_empty()
    }

    /// Writes the files waiting, each safely on the disk before it replaces
    /// the old one.
    pub fn flush(&self) {
        let _writing = (self.0.writing.lock()).unwrap_or_else(PoisonError::into_inner);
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
            let written =
                std::fs::create_dir_all(folder).and_then(|()| write_atomically(&path, &data));
            match written {
                Ok(()) => {
                    let files = &mut self.waiting().files;
                    // Unless it was put again meanwhile.
                    if (files.get(&path)).is_some_and(|now| Arc::ptr_eq(now, &data)) {
                        files.remove(&path);
                    }
                }
                Err(error) => SaveFailure::add(&mut failure, &path, &error),
            }
        }
        self.waiting().failure = failure;
        debug!("wrote {count} files in {:?}", start.elapsed());
    }

    /// What the last flush couldn't write, if there was anything.
    pub fn failure(&self) -> Option<SaveFailure> {
        self.waiting().failure.clone()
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
        assert!(!files.has_new() && !files.is_waiting());
        files.put(a.clone(), "old".into());
        files.clone().put(a.clone(), "new".into());
        files.put(b.clone(), "b".into());
        assert!(files.has_new() && files.is_waiting());
        assert_eq!(read(&a), None);
        files.flush();
        assert!(!files.has_new() && !files.is_waiting());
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
        assert!(files.is_waiting() && !files.has_new());
        std::fs::remove_dir(&blocked).unwrap();
        files.flush();
        assert_eq!(read(&a), Some("new".into()));
        assert_eq!(files.failure(), None);
        assert!(!files.is_waiting());
    }
}
