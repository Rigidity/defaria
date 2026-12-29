//! What the mods' definition files hold, as the balance table reads them:
//! the open ones as edited, the rest from disk.

use std::{collections::BTreeMap, fs, time::SystemTime};

use defaria_core::content::DefKind;

use crate::{
    editor::Editor,
    project::{FileKind, FileRef},
    value::Json,
};

/// The kinds of file the table has rows of.
const KINDS: [DefKind; 5] = [
    DefKind::Materials,
    DefKind::Items,
    DefKind::Blocks,
    DefKind::Recipes,
    DefKind::Players,
];

type Stamp = (u64, Option<SystemTime>);

/// One file's contents.
#[derive(Debug, Clone)]
pub struct Source {
    pub value: Result<Json, String>,
    /// What's on disk, for a file with changes that aren't saved: `None`
    /// in it if that's gone or doesn't read.
    pub unsaved_over: Option<Option<Json>>,
    /// Set for a file read from disk, to read it again only when it
    /// changes. One that's open is always taken from the editor.
    stamp: Option<Stamp>,
}

/// The files, as of an [`Editor::generation`] and which of them had unsaved
/// changes (saving one isn't a new generation: the game's no different).
#[derive(Debug, Default)]
pub struct Sources {
    read: Option<(u64, Vec<FileRef>)>,
    pub files: BTreeMap<FileRef, Source>,
}

impl Sources {
    /// Reads what changed since the last time. Returns whether anything
    /// may have changed.
    pub fn update(&mut self, editor: &Editor) -> bool {
        let now = Some((editor.generation, editor.dirty_files()));
        if self.read == now {
            return false;
        }
        self.read = now;
        let mut before = std::mem::take(&mut self.files);
        let on_disk = editor.project.mods.iter().flat_map(|module| {
            (module.files.iter().zip(&module.stamps))
                .map(|(path, stamp)| (FileRef::new(&module.folder, path), Some(*stamp)))
        });
        // One deleted elsewhere is still here while it has unsaved changes.
        let deleted = (editor.docs.iter())
            .filter(|(file, doc)| doc.dirty() && !editor.project.contains(file))
            .map(|(file, _)| (file.clone(), None));
        for (file, stamp) in on_disk.chain(deleted) {
            if !matches!(file.kind(), FileKind::Def(kind) if KINDS.contains(&kind)) {
                continue;
            }
            let read = || {
                fs::read_to_string(editor.project.path_of(&file)).map_err(|error| error.to_string())
            };
            let source = if let Some(doc) = editor.docs.get(&file) {
                Source {
                    value: match &doc.value {
                        Ok(_) if doc.has_draft() => {
                            Err("the JSON5 typed in its page doesn't read".into())
                        }
                        value => value.clone(),
                    },
                    unsaved_over: doc
                        .dirty()
                        .then(|| read().ok().and_then(|text| Json::parse(&text).ok())),
                    stamp: None,
                }
            } else if let Some(same) = before
                .remove(&file)
                .filter(|source| source.stamp.is_some() && source.stamp == stamp)
            {
                same
            } else {
                Source {
                    value: read().and_then(|text| Json::parse(&text)),
                    unsaved_over: None,
                    stamp,
                }
            };
            self.files.insert(file, source);
        }
        true
    }

    /// The files of one kind.
    pub fn of(&self, kind: DefKind) -> impl Iterator<Item = (&FileRef, &Source)> {
        self.files
            .iter()
            .filter(move |(file, _)| file.kind() == FileKind::Def(kind))
    }
}
