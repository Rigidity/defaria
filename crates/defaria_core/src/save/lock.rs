//! One game to a world at a time: two would each write over what the other
//! saved, and neither would know.

use std::{
    fs::{File, OpenOptions, TryLockError},
    io::ErrorKind,
    path::Path,
};

use bevy::prelude::*;

/// The file in a world's folder that's locked while the world is played.
pub const LOCK_FILE: &str = "world.lock";

/// A world being played, by this and nobody else, until it's dropped.
///
/// The system's own lock on [`LOCK_FILE`], which it lets go of when the
/// process ends, however it does: a crash never leaves a world locked. The
/// file says nothing by being there, and stays, since one that's deleted as
/// another game opens it could be locked twice.
#[derive(Debug)]
pub struct WorldLock(#[expect(dead_code, reason = "held open, for its lock")] File);

impl WorldLock {
    /// Locks the world in `folder`, which is made if it's not there (a new
    /// world's), or says why it can't be played. Where the volume can't
    /// lock files, as some network ones can't, it's played all the same.
    pub fn take(folder: &Path) -> Result<Self, String> {
        let path = folder.join(LOCK_FILE);
        let file = std::fs::create_dir_all(folder)
            .and_then(|()| {
                let mut options = OpenOptions::new();
                options.create(true).truncate(false).write(true).open(&path)
            })
            // One another user made (a server run as root) locks as well.
            .or_else(|error| match error.kind() {
                ErrorKind::PermissionDenied => File::open(&path).map_err(|_| error),
                _ => Err(error),
            })
            .map_err(|error| format!("can't write {}: {error}", path.display()))?;
        Self::locked(file.try_lock(), &path)?;
        Ok(Self(file))
    }

    /// Says so if the world in `folder` is being played. Makes no file, so a
    /// world can be deleted from a full disk.
    pub fn check_free(folder: &Path) -> Result<(), String> {
        let path = folder.join(LOCK_FILE);
        match File::open(&path) {
            // Shared, which a file open for reading takes on every volume:
            // an exclusive one needs writing on Linux's network ones.
            Ok(file) => Self::locked(file.try_lock_shared(), &path),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("can't read {}: {error}", path.display())),
        }
    }

    /// What trying to lock the file at `path` came to: an error if the world
    /// is being played.
    fn locked(tried: Result<(), TryLockError>, path: &Path) -> Result<(), String> {
        match tried {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err("it's being played already, by another game or a server".into());
            }
            Err(TryLockError::Error(error)) => warn!(
                "can't lock {}, so nothing stops another game from playing this world too: \
                 {error}",
                path.display()
            ),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::temp_folder;

    /// A world is locked while it's played, and not by the file that's left
    /// after.
    #[test]
    fn a_world_is_played_once_at_a_time() {
        let folder = temp_folder("world-lock").join("new");
        let lock = WorldLock::take(&folder).unwrap();
        let refused = WorldLock::take(&folder).unwrap_err();
        assert!(refused.contains("being played already"), "{refused}");
        assert!(WorldLock::check_free(&folder).is_err());
        drop(lock);
        assert!(folder.join(LOCK_FILE).exists());
        WorldLock::check_free(&folder).unwrap();
        WorldLock::take(&folder).unwrap();
    }

    /// Looking whether a world's being played makes no file.
    #[test]
    fn a_world_never_played_is_free() {
        let folder = temp_folder("world-lock-never");
        WorldLock::check_free(&folder).unwrap();
        assert!(!folder.join(LOCK_FILE).exists());
    }

    /// One whose file can't be written, as another user made it, is locked
    /// all the same.
    #[test]
    fn a_lock_file_that_cant_be_written_still_locks() {
        let folder = temp_folder("world-lock-read-only");
        let path = folder.join(LOCK_FILE);
        std::fs::write(&path, "").unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&path, permissions).unwrap();
        let _lock = WorldLock::take(&folder).unwrap();
        assert!(WorldLock::take(&folder).is_err());
    }

    /// One that can't be locked for another reason says so.
    #[test]
    fn a_lock_that_cant_be_made_says_why() {
        let folder = temp_folder("world-lock-blocked");
        std::fs::create_dir(folder.join(LOCK_FILE)).unwrap();
        let refused = WorldLock::take(&folder).unwrap_err();
        assert!(refused.contains(LOCK_FILE), "{refused}");
    }
}
