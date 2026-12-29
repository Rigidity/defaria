//! Stage every file before touching live paths. A change is a creation,
//! a replacement, or a move (possibly with edits). Keep displaced files
//! until the entire batch checks out. This recovers from I/O errors, not
//! a crash or power loss in the middle of a multi-file rename.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

/// Private sibling directory. Nothing here has a mod file extension.
fn scratch(path: &Path) -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = path.with_file_name(format!(".defaria-{}-{id}", std::process::id()));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

fn verify(path: &Path, expected: &[u8]) -> io::Result<()> {
    if !path.symlink_metadata()?.is_file() || fs::read(path)? != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "file changed on disk",
        ));
    }
    Ok(())
}

struct Change {
    from: PathBuf,
    to: PathBuf,
    before: Option<Vec<u8>>,
    after: Vec<u8>,
    dir: PathBuf,
    backup: Option<PathBuf>,
    published: bool,
    recover: bool,
}

impl Drop for Change {
    fn drop(&mut self) {
        if !self.recover {
            for name in ["staged", "original", "withdrawn", "probe"] {
                let _ = fs::remove_file(self.dir.join(name));
            }
            let _ = fs::remove_dir(&self.dir);
        }
    }
}

#[derive(Default)]
pub(super) struct Transaction(Vec<Change>);

impl Transaction {
    pub(super) fn stage(
        &mut self,
        from: PathBuf,
        to: PathBuf,
        before: Option<Vec<u8>>,
        after: Vec<u8>,
    ) -> Result<(), String> {
        let dir = scratch(&from).map_err(|e| format!("{}: {e}", from.display()))?;
        let change = Change {
            from,
            to,
            before,
            after,
            dir,
            backup: None,
            published: false,
            recover: false,
        };
        change
            .prepare()
            .map_err(|e| format!("{}: {e}", change.to.display()))?;
        self.0.push(change);
        Ok(())
    }

    pub(super) fn commit(mut self) -> Result<(), String> {
        let result = self
            .0
            .iter_mut()
            .try_for_each(|change| {
                // Keep backups even if unwinding interrupts a commit.
                change.recover = true;
                change
                    .install()
                    .map_err(|e| format!("{}: {e}", change.to.display()))
            })
            .and_then(|()| {
                self.0.iter().try_for_each(|change| {
                    change
                        .check()
                        .map_err(|e| format!("{}: {e}", change.to.display()))
                })
            });
        if let Err(mut problem) = result {
            for change in self.0.iter_mut().rev() {
                if let Err(e) = change.rollback() {
                    problem.push_str(&format!(
                        ". Could not restore {} after writing {} ({e}). Recover files from {}",
                        change.from.display(),
                        change.to.display(),
                        change.dir.display()
                    ));
                } else {
                    change.recover = false;
                }
            }
            return Err(problem);
        }
        for change in &mut self.0 {
            change.recover = false;
        }
        Ok(())
    }
}

impl Change {
    fn exchange(&self) -> bool {
        #[cfg(test)]
        if PORTABLE.get() {
            return false;
        }
        cfg!(any(target_os = "macos", target_os = "linux"))
            && self.before.is_some()
            && self.from == self.to
    }

    fn staged(&self) -> PathBuf {
        // An exchange leaves the displaced file at the staged path.
        if self.exchange() {
            self.dir.join("original")
        } else {
            self.dir.join("staged")
        }
    }

    fn prepare(&self) -> io::Result<()> {
        if self.from != self.to {
            fs::create_dir_all(self.to.parent().unwrap())?;
        }
        let mut staged = fs::File::create_new(self.staged())?;
        if self.before.is_some() {
            let meta = self.from.symlink_metadata()?;
            if !meta.is_file() || meta.permissions().readonly() {
                return Err(io::Error::other("expected a writable regular file"));
            }
            staged.set_permissions(meta.permissions())?;
        }
        #[cfg(test)]
        {
            let (first, rest) = self.after.split_at(self.after.len() / 2);
            staged.write_all(first)?;
            inject("write", &self.to)?;
            staged.write_all(rest)?;
        }
        #[cfg(not(test))]
        staged.write_all(&self.after)?;
        staged.sync_all()
    }

    fn install(&mut self) -> io::Result<()> {
        let staged = self.staged();
        #[cfg(test)]
        inject("install", &self.to)?;
        if let Some(before) = &self.before {
            verify(&self.from, before)?;
            // Writable parent directories alone allow an exchange, even
            // if the editor couldn't have written this file in place.
            fs::File::options().write(true).open(&self.from)?;
            if self.from == self.to {
                #[cfg(test)]
                inject("replace", &self.to)?;
                // Atomic exchange keeps even an edit that raced the check.
                #[cfg(any(target_os = "macos", target_os = "linux"))]
                if self.exchange() {
                    use rustix::fs::{CWD, RenameFlags, renameat_with};
                    renameat_with(CWD, &staged, CWD, &self.from, RenameFlags::EXCHANGE)?;
                    self.backup = Some(staged);
                    self.published = true;
                    return Ok(());
                }
                // No portable exchange. Check hard links work before
                // moving the original out of the way.
                fs::hard_link(&staged, self.dir.join("probe"))?;
                fs::remove_file(self.dir.join("probe"))?;
                self.back_up()?;
                #[cfg(test)]
                inject("publish", &self.to)?;
            }
        }
        // Never overwrite a new name, even if it appeared during commit.
        fs::hard_link(staged, &self.to)?;
        self.published = true;
        if self.from != self.to {
            self.back_up()?;
        }
        Ok(())
    }

    fn back_up(&mut self) -> io::Result<()> {
        #[cfg(test)]
        inject("move", &self.from)?;
        let original = self.dir.join("original");
        fs::rename(&self.from, &original)?;
        self.backup = Some(original);
        Ok(())
    }

    fn check(&self) -> io::Result<()> {
        if let Some(backup) = &self.backup {
            verify(backup, self.before.as_ref().unwrap())?;
        }
        if self.from != self.to && self.from.try_exists()? {
            return Err(io::Error::other("source reappeared during rename"));
        }
        verify(&self.to, &self.after)
    }

    fn rollback(&self) -> io::Result<()> {
        let removed = if self.published {
            self.withdraw()
        } else {
            Ok(())
        };
        // Restore a move even if the destination changed. For a
        // replacement, respect an outside edit or deletion instead.
        if let Some(backup) = &self.backup
            && (self.from != self.to || removed.is_ok())
        {
            fs::hard_link(backup, &self.from)?;
        }
        removed
    }

    fn withdraw(&self) -> io::Result<()> {
        // Inspect the file we actually removed as well. If someone changed
        // it in the meantime, put their version back without clobbering
        // any further edits.
        verify(&self.to, &self.after)?;
        let withdrawn = self.dir.join("withdrawn");
        fs::rename(&self.to, &withdrawn)?;
        if let Err(problem) = verify(&withdrawn, &self.after) {
            fs::hard_link(withdrawn, &self.to)?;
            return Err(problem);
        }
        Ok(())
    }
}

// A single, thread-local interruption on a real filesystem operation.
// Tests can either return an I/O error or let another writer get there first.
#[cfg(test)]
type Interruption = (&'static str, PathBuf, Box<dyn FnOnce() -> io::Result<()>>);

#[cfg(test)]
thread_local! {
    pub(super) static PORTABLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static INTERRUPT: std::cell::RefCell<Option<Interruption>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(super) fn interrupt(
    at: &'static str,
    path: PathBuf,
    action: impl FnOnce() -> io::Result<()> + 'static,
) {
    INTERRUPT.set(Some((at, path, Box::new(action))));
}

#[cfg(test)]
fn inject(at: &str, path: &Path) -> io::Result<()> {
    INTERRUPT.with_borrow_mut(|slot| {
        if slot
            .as_ref()
            .is_some_and(|(event, file, _)| *event == at && file == path)
        {
            let (_, _, action) = slot.take().unwrap();
            action()?;
        }
        Ok(())
    })
}
