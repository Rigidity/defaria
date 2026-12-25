//! One game to a world at a time: two would each write over what the other
//! saved, and neither would know.

use std::{
    fs::{File, OpenOptions, TryLockError},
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
            .map_err(|error| format!("can't write {}: {error}", path.display()))?;
        match file.try_lock() {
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
        Ok(Self(file))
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
        drop(lock);
        assert!(folder.join(LOCK_FILE).exists());
        WorldLock::take(&folder).unwrap();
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
