//! The mods folder being edited: its mods and their files, as on disk.

use std::{
    fmt, fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

use defaria_core::content::{DefKind, load::MANIFEST};

use crate::value::Json;

/// A file in a mod: the mod's folder name and its path in it
/// (`defaria`, `blocks/stone.json5`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileRef {
    pub module: String,
    pub path: String,
}

impl FileRef {
    pub fn new(module: &str, path: &str) -> Self {
        Self {
            module: module.into(),
            path: path.into(),
        }
    }

    /// Reads `defaria/blocks/stone.json5`.
    pub fn parse(text: &str) -> Option<Self> {
        let (module, path) = text.split_once('/')?;
        (!module.is_empty() && !path.is_empty()).then(|| Self::new(module, path))
    }

    /// The editable location within a kind, including any subfolders.
    pub fn location(&self) -> &str {
        self.path
            .split_once('/')
            .and_then(|(_, rest)| rest.rsplit_once('.'))
            .map_or(&self.path, |(path, _)| path)
    }

    pub fn kind(&self) -> FileKind {
        FileKind::of(&self.path)
    }

    /// Its name without its folder or extension (`stone`), if it's one
    /// references name, or else its path.
    pub fn name(&self) -> &str {
        crate::refs::RefKind::of_path(&self.path).map_or(&self.path, |(_, name)| name)
    }
}

impl fmt::Display for FileRef {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}/{}", self.module, self.path)
    }
}

/// What a file in a mod is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FileKind {
    Manifest,
    Def(DefKind),
    Image,
    Script,
    Other,
}

impl FileKind {
    pub fn of(path: &str) -> FileKind {
        if path == MANIFEST {
            FileKind::Manifest
        } else if let Some((kind, _)) = DefKind::of_path(path) {
            FileKind::Def(kind)
        } else if path.ends_with(".png") {
            FileKind::Image
        } else if path.ends_with(".luau") {
            FileKind::Script
        } else {
            FileKind::Other
        }
    }

    /// Whether the editor edits it as a form.
    pub fn is_form(self) -> bool {
        matches!(self, FileKind::Manifest | FileKind::Def(_))
    }
}

/// A mod folder.
#[derive(Debug, Clone, PartialEq)]
pub struct ModEntry {
    /// Its folder's name.
    pub folder: String,
    /// The id and name its manifest gives, if it reads.
    pub id: Option<String>,
    pub name: Option<String>,
    /// Every file in it, by path, sorted.
    pub files: Vec<String>,
    /// Each file's size and when it last changed, in the order of
    /// `files`: so a scan after a file changes elsewhere differs.
    pub stamps: Vec<(u64, Option<SystemTime>)>,
}

/// The mods folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Project {
    /// Where it is on disk.
    pub root: PathBuf,
    /// What errors name it by: the name the loader reads it under.
    pub label: String,
    pub mods: Vec<ModEntry>,
}

impl Project {
    /// Reads what's in the mods folder at `root`.
    pub fn scan(root: &Path) -> Project {
        let label = root
            .file_name()
            .map_or_else(|| "mods".into(), |name| name.to_string_lossy().into_owned());
        let mut mods = Vec::new();
        let mut folders: Vec<PathBuf> = fs::read_dir(root)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.join(MANIFEST).is_file())
            .collect();
        folders.sort();
        for folder in folders {
            let mut files = Vec::new();
            walk(&folder, "", &mut files);
            files.sort();
            let stamps = files.iter().map(|file| stamp(&folder.join(file))).collect();
            let manifest = fs::read_to_string(folder.join(MANIFEST))
                .ok()
                .and_then(|text| Json::parse(&text).ok());
            let field = |key| {
                manifest
                    .as_ref()
                    .and_then(|m| m.get(key))
                    .and_then(Json::as_str)
                    .map(str::to_string)
            };
            mods.push(ModEntry {
                folder: folder.file_name().unwrap().to_string_lossy().into_owned(),
                id: field("id"),
                name: field("name"),
                files,
                stamps,
            });
        }
        Project {
            root: root.to_path_buf(),
            label,
            mods,
        }
    }

    /// Where `file` is on disk.
    pub fn path_of(&self, file: &FileRef) -> PathBuf {
        self.root.join(&file.module).join(&file.path)
    }

    /// Notes `file`'s size and time as they are now, after the editor
    /// wrote it, so the next scan doesn't take it for a change made
    /// elsewhere.
    pub fn restamp(&mut self, file: &FileRef) {
        let path = self.path_of(file);
        let Some(entry) = self.mods.iter_mut().find(|m| m.folder == file.module) else {
            return;
        };
        if let Ok(i) = entry.files.binary_search(&file.path) {
            entry.stamps[i] = stamp(&path);
        }
    }

    pub fn module(&self, folder: &str) -> Option<&ModEntry> {
        self.mods.iter().find(|m| m.folder == folder)
    }

    /// Every file of every mod.
    pub fn files(&self) -> impl Iterator<Item = FileRef> + '_ {
        self.mods.iter().flat_map(|m| {
            m.files
                .iter()
                .map(move |path| FileRef::new(&m.folder, path))
        })
    }

    pub fn contains(&self, file: &FileRef) -> bool {
        self.module(&file.module)
            .is_some_and(|m| m.files.contains(&file.path))
    }

    /// The file an error from the loader is about, if it names one: errors
    /// start with the file's asset path (`mods/defaria/blocks/stone.json5:`).
    pub fn file_of_error(&self, error: &str) -> Option<FileRef> {
        let rest = error.strip_prefix(&self.label)?.strip_prefix('/')?;
        let (module, rest) = rest.split_once('/')?;
        let entry = self.module(module)?;
        entry
            .files
            .iter()
            .filter(|path| {
                rest.strip_prefix(path.as_str())
                    .is_some_and(|after| after.is_empty() || after.starts_with(':'))
            })
            .max_by_key(|path| path.len())
            .map(|path| FileRef::new(module, path))
            .or_else(|| {
                rest.starts_with(MANIFEST)
                    .then(|| FileRef::new(module, MANIFEST))
            })
    }
}

/// A file's size and when it last changed.
fn stamp(path: &Path) -> (u64, Option<SystemTime>) {
    let meta = fs::metadata(path).ok();
    (
        meta.as_ref().map_or(0, |meta| meta.len()),
        meta.and_then(|meta| meta.modified().ok()),
    )
}

fn walk(folder: &Path, prefix: &str, files: &mut Vec<String>) {
    for entry in fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let relative = format!("{prefix}{name}");
        if path.is_dir() {
            walk(&path, &format!("{relative}/"), files);
        } else {
            files.push(relative);
        }
    }
}

#[cfg(test)]
mod tests {
    use defaria_core::content::{TEST_MODS_DIR, assets_dir};

    use super::*;

    #[test]
    fn the_test_mods_are_scanned() {
        let project = Project::scan(&assets_dir().join(TEST_MODS_DIR));
        let base = project.module("fixture").expect("the fixture mod");
        assert_eq!(base.id.as_deref(), Some("fixture"));
        assert!(base.files.contains(&"blocks/stone.json5".to_string()));
        let stone = FileRef::parse("fixture/blocks/stone.json5").unwrap();
        assert!(project.contains(&stone));
        assert_eq!(stone.kind(), FileKind::Def(DefKind::Blocks));
        assert_eq!(stone.name(), "stone");
        assert_eq!(
            project.file_of_error("test-mods/fixture/blocks/stone.json5: no such model"),
            Some(stone)
        );
        assert_eq!(project.file_of_error("something else"), None);
        assert_eq!(FileKind::of("images/stone.png"), FileKind::Image);
    }
}
