//! Noticing when a mods folder's files change, so the game can hot reload
//! its mods (`defaria::mod_reload`).
//!
//! [`ModWatcher`] looks at the folder's files every so often: the
//! definitions (`.json5`), images (`.png`), sounds (`.ogg`) and scripts
//! (`.luau`) that loading reads ([`super::load`]), with when each last
//! changed and its size. A changed definition, or a file added or
//! removed, takes loading the content again. A changed image or sound only
//! takes loading that file again, which it says ([`Changed::assets`]), and a
//! script reloads on its own (`script::reload`), but for those the content
//! itself keeps, which shape trees (`script::shape`).
//!
//! Bevy's own file watcher can't be left to it: on Linux it names a folder
//! that links lead to by only one of its paths, so a mod that's also linked
//! into another mods folder (the base game, in the trial mods) seemed never
//! to change.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// What loading the content reads.
const DEFINITION: &str = "json5";
/// What the asset server loads: images and sounds.
const ASSETS: [&str; 2] = ["png", "ogg"];
/// What scripts are, which reload on their own.
const SCRIPT: &str = crate::script::source::EXTENSION;

/// When a file last changed, and its size.
pub type Stamp = (Option<SystemTime>, u64);

/// The [`Stamp`] of the file at `path` now, or of what it links to. None if
/// it can't be read.
pub fn stamp(path: &Path) -> Option<Stamp> {
    let metadata = fs::metadata(path).ok()?;
    Some((metadata.modified().ok(), metadata.len()))
}

/// What a look at the files found to load again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changed {
    /// The content.
    pub content: bool,
    /// The images and sounds that changed, or are there now and weren't:
    /// one deleted and put back may still be in use as it was.
    pub assets: Vec<PathBuf>,
}

/// The files under a mods folder that loading reads, with when each last
/// changed and its size.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileStamps(BTreeMap<PathBuf, Stamp>);

impl FileStamps {
    /// The files under `dir` now. A folder that can't be read has none.
    pub fn scan(dir: &Path) -> Self {
        let mut stamps = Self::default();
        stamps.add(dir, &mut BTreeSet::new());
        stamps
    }

    /// Adds the files under `dir`, following links as loading does (a mod
    /// linked in from elsewhere), each folder once (`seen`), so a link
    /// back up doesn't go round for ever.
    fn add(&mut self, dir: &Path, seen: &mut BTreeSet<PathBuf>) {
        let Ok(real) = fs::canonicalize(dir) else {
            return;
        };
        if !seen.insert(real) {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            // Editors' and the system's own files (`.foo.swp`, `.DS_Store`).
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if path.is_dir() {
                self.add(&path, seen);
            } else if kind(&path).is_some()
                && let Some(stamp) = stamp(&path)
            {
                self.0.insert(path, stamp);
            }
        }
    }

    /// Whether going from these files to `newer` takes loading the content
    /// again, rather than only the files that changed. `baked` says which
    /// images, sounds and scripts the content is made from too.
    pub fn needs_reload(&self, newer: &Self, baked: impl Fn(&Path) -> bool) -> bool {
        let changed = |path: &PathBuf, stamp| newer.0.get(path) != Some(stamp);
        let added = newer.0.keys().any(|path| !self.0.contains_key(path));
        let removed_or_changed = self.0.iter().any(|(path, stamp)| match newer.0.get(path) {
            None => true,
            Some(_) => (kind(path) == Some(DEFINITION) || baked(path)) && changed(path, stamp),
        });
        added || removed_or_changed
    }

    /// The images and sounds of `newer` that these files don't have as they
    /// are.
    fn changed_assets(&self, newer: &Self) -> Vec<PathBuf> {
        (newer.0.iter())
            .filter(|(path, _)| kind(path).is_some_and(|kind| ASSETS.contains(&kind)))
            .filter(|(path, stamp)| self.0.get(*path) != Some(*stamp))
            .map(|(path, _)| path.clone())
            .collect()
    }
}

/// A file's kind, if it's one loading reads.
fn kind(path: &Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?;
    [DEFINITION, SCRIPT]
        .into_iter()
        .chain(ASSETS)
        .find(|kind| *kind == extension)
}

/// Watches a mods folder for changes that take loading its content, or some
/// of its files, again.
#[derive(Debug, Clone)]
pub struct ModWatcher {
    dir: PathBuf,
    /// The files as the last change that was acted on left them.
    applied: FileStamps,
    /// The files as the last look found them.
    seen: FileStamps,
}

impl ModWatcher {
    /// Watches `dir`, whose content as it is now is the content in use.
    pub fn new(dir: PathBuf) -> Self {
        let stamps = FileStamps::scan(&dir);
        Self {
            dir,
            applied: stamps.clone(),
            seen: stamps,
        }
    }

    /// Looks at the files again, and says what should load again: what
    /// changed, once they've stayed as they are since the last look. (An
    /// editor saving a file, or a mod being copied in, may take several
    /// writes; this waits for the last.) Once it has said so, the files as
    /// they are count as loaded. `baked` says which images, sounds and
    /// scripts, by path, the content is made from.
    pub fn poll(&mut self, baked: impl Fn(&Path) -> bool) -> Changed {
        let now = FileStamps::scan(&self.dir);
        let still = now == self.seen;
        self.seen = now;
        if !still || self.seen == self.applied {
            return Changed::default();
        }
        let changed = Changed {
            content: self.applied.needs_reload(&self.seen, baked),
            assets: self.applied.changed_assets(&self.seen),
        };
        self.applied = self.seen.clone();
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::temp_folder;

    /// Writes `text` to `path` under `dir`, making its folders, and moves
    /// its time on so the change shows whatever the file system's clock.
    fn write(dir: &Path, path: &str, text: &str) {
        let path = dir.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let before = fs::metadata(&path).and_then(|m| m.modified()).ok();
        fs::write(&path, text).unwrap();
        let file = fs::File::options().write(true).open(&path).unwrap();
        let later = before.unwrap_or(SystemTime::UNIX_EPOCH) + std::time::Duration::from_secs(10);
        file.set_modified(later.max(SystemTime::now())).unwrap();
    }

    /// The script the content keeps, as one that shapes trees.
    fn baked(path: &Path) -> bool {
        path.ends_with("scripts/tree.luau")
    }

    /// Polls until the watcher has had a look with nothing changing
    /// since, and returns whether it said to reload.
    fn settle(watcher: &mut ModWatcher) -> bool {
        watcher.poll(baked).content | watcher.poll(baked).content
    }

    fn mods() -> (PathBuf, ModWatcher) {
        let dir = temp_folder(&format!("mod-watcher-{}", rand_name()));
        write(&dir, "a/mod.json5", "{ id: 'a' }");
        write(&dir, "a/blocks/stone.json5", "{}");
        write(&dir, "a/images/stone.png", "");
        write(&dir, "a/scripts/door.luau", "");
        write(&dir, "a/scripts/tree.luau", "");
        write(&dir, "a/sounds/thud.ogg", "");
        let watcher = ModWatcher::new(dir.clone());
        (dir, watcher)
    }

    /// Tests run in parallel: each its own folder.
    fn rand_name() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        NEXT.fetch_add(1, Ordering::SeqCst)
    }

    #[test]
    fn nothing_changed_needs_nothing() {
        let (_, mut watcher) = mods();
        assert!(!settle(&mut watcher));
    }

    #[test]
    fn a_changed_definition_reloads_once() {
        let (dir, mut watcher) = mods();
        write(&dir, "a/blocks/stone.json5", "{ hardness: 2 }");
        assert!(settle(&mut watcher));
        assert!(!settle(&mut watcher));
    }

    #[test]
    fn it_waits_for_the_files_to_stay_put() {
        let (dir, mut watcher) = mods();
        write(&dir, "a/blocks/stone.json5", "{ hardness: 2 }");
        assert!(
            !watcher.poll(baked).content,
            "it changed since the last look"
        );
        assert!(watcher.poll(baked).content, "and has stayed as it is since");
    }

    #[test]
    fn changed_images_and_sounds_load_again_alone() {
        let (dir, mut watcher) = mods();
        write(&dir, "a/images/stone.png", "new");
        write(&dir, "a/scripts/door.luau", "return {}");
        write(&dir, "a/sounds/thud.ogg", "OggS");
        assert_eq!(watcher.poll(baked), Changed::default(), "just changed");
        let changed = watcher.poll(baked);
        assert!(!changed.content);
        // Not the script, which reloads on its own.
        let files = ["a/images/stone.png", "a/sounds/thud.ogg"];
        assert_eq!(changed.assets, files.map(|file| dir.join(file)));
        assert_eq!(watcher.poll(baked), Changed::default(), "once");
    }

    /// An image changed with a definition loads again as well, or the
    /// content would come back with the old one.
    #[test]
    fn an_image_changed_with_a_definition_loads_again_too() {
        let (dir, mut watcher) = mods();
        write(&dir, "a/images/stone.png", "new");
        write(&dir, "a/blocks/stone.json5", "{ hardness: 2 }");
        watcher.poll(baked);
        let changed = watcher.poll(baked);
        assert!(changed.content);
        assert_eq!(changed.assets, [dir.join("a/images/stone.png")]);
    }

    /// An image put back after it was deleted loads again: the content in
    /// use may be the one from before it went.
    #[test]
    fn an_image_put_back_loads_again() {
        let (dir, mut watcher) = mods();
        let image = dir.join("a/images/stone.png");
        fs::remove_file(&image).unwrap();
        watcher.poll(baked);
        let gone = watcher.poll(baked);
        assert!(gone.content && gone.assets.is_empty(), "{gone:?}");
        write(&dir, "a/images/stone.png", "new");
        watcher.poll(baked);
        assert_eq!(watcher.poll(baked).assets, [image]);
    }

    #[test]
    fn a_changed_script_the_content_keeps_reloads() {
        let (dir, mut watcher) = mods();
        write(&dir, "a/scripts/tree.luau", "return {}");
        assert!(settle(&mut watcher));
    }

    #[test]
    fn added_and_removed_files_reload() {
        let (dir, mut watcher) = mods();
        write(&dir, "a/images/dirt.png", "");
        assert!(settle(&mut watcher));
        write(&dir, "a/sounds/crash.ogg", "");
        assert!(settle(&mut watcher));
        fs::remove_file(dir.join("a/scripts/door.luau")).unwrap();
        assert!(settle(&mut watcher));
        write(&dir, "b/mod.json5", "{ id: 'b' }");
        assert!(settle(&mut watcher));
    }

    /// A mod linked in from elsewhere loads, so it's watched too; a link
    /// back up the folders doesn't go round for ever.
    #[cfg(unix)]
    #[test]
    fn linked_folders_are_followed() {
        let (dir, _) = mods();
        let elsewhere = temp_folder(&format!("mod-watcher-linked-{}", rand_name()));
        write(&elsewhere, "mod.json5", "{ id: 'b' }");
        std::os::unix::fs::symlink(&elsewhere, dir.join("b")).unwrap();
        std::os::unix::fs::symlink(&dir, dir.join("a/loop")).unwrap();
        let mut watcher = ModWatcher::new(dir.clone());
        write(&elsewhere, "mod.json5", "{ id: 'b', name: 'B' }");
        assert!(settle(&mut watcher));
    }

    #[test]
    fn other_files_are_ignored() {
        let (dir, mut watcher) = mods();
        write(&dir, "a/README.md", "notes");
        write(&dir, "a/blocks/.stone.json5.swp", "");
        assert!(!settle(&mut watcher));
    }
}
