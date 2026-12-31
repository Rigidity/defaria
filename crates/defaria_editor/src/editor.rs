//! The editor's state, apart from how it's drawn: the mods folder, the
//! files open in it, their undo histories, and saving. The UI and headless
//! scripts both work through these methods.

mod reconcile;
mod transaction;

use transaction::Transaction;

use std::{collections::BTreeMap, fs};

use bevy::prelude::Resource;
use defaria_core::{
    content::{DefKind, check_name, load::MANIFEST, manifest_schema},
    script::hook,
};
use schemars::Schema;

use crate::{
    image::ImageDoc,
    project::{FileKind, FileRef, Project},
    schema::Node,
    value::{Json, Step},
    write,
};

fn create_new(path: &std::path::Path, contents: impl Into<Vec<u8>>) -> Result<(), String> {
    let mut transaction = Transaction::default();
    transaction.stage(path.into(), path.into(), None, contents.into())?;
    transaction.commit()
}

/// Edits closer together than this, in seconds, undo as one (typing a
/// word, dragging a number).
pub const UNDO_GROUP: f64 = 0.75;

/// A definition file or manifest, open in the editor.
#[derive(Debug, Clone)]
pub struct Document {
    pub file: FileRef,
    /// The text on disk, as last read or saved.
    pub disk_text: String,
    /// What it holds, or why it doesn't read.
    pub value: Result<Json, String>,
    current: Snapshot,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last_edit: Option<f64>,
}

/// Undo can restore a Balance edit even after a file-page Revert.
#[derive(Debug, Clone, Copy, PartialEq)]
enum BalanceState {
    None,
    Edited,
    /// The previous document couldn't be replayed on the reloaded file.
    NeedsReview,
}

/// Keep the exact source at each step. An incomplete draft sits over the
/// last parsed version so undo can always get back to it.
#[derive(Debug, Clone, PartialEq)]
struct Snapshot {
    source: String,
    draft: Option<String>,
    // Drafts in history can only be patched once their syntax is valid.
    pending: Vec<PendingRename>,
    balance: BalanceState,
    // Identifies this edit even after its text has been rebased.
    balance_step: Option<u64>,
    // Undoing a conflict must not silently authorize redoing it later.
    number_conflicts: Vec<reconcile::NumberConflict>,
}

/// An incomplete draft may add or move references. Remember which names
/// resolved to the target, then find their paths when the draft parses.
#[derive(Debug, Clone, PartialEq)]
struct PendingRename {
    names: Vec<(crate::refs::RefKind, String)>,
    namespace: String,
    new_name: String,
}

impl PendingRename {
    fn apply(
        &self,
        file: &FileRef,
        schema: &Schema,
        value: &mut Json,
        history: bool,
    ) -> Result<(), String> {
        let found = crate::refs::uses_in(file, Node::root(schema.as_value()), value);
        for reference in found.iter().rev() {
            if !self
                .names
                .iter()
                .any(|(kind, name)| *kind == reference.kind && name == reference.name())
            {
                continue;
            }
            let next = reference.renamed(&self.new_name, &self.namespace);
            if reference.key {
                // In history the renamed key replaces a key already there.
                // Never remove a key the user just typed into a draft.
                if let Err(error) = value.rename(&reference.path, &next) {
                    if !history {
                        return Err(error);
                    }
                    let mut taken = reference.path.clone();
                    if let Some(Step::Key(last)) = taken.last_mut() {
                        *last = next.clone();
                    }
                    value.remove(&taken);
                    value.rename(&reference.path, &next)?;
                }
            } else {
                value.set(&reference.path, Json::String(next))?;
            }
        }
        Ok(())
    }
}

impl Document {
    fn read(file: FileRef, text: String) -> Document {
        Document {
            file,
            value: Json::parse(&text),
            current: Snapshot {
                source: text.clone(),
                draft: None,
                pending: vec![],
                balance: BalanceState::None,
                balance_step: None,
                number_conflicts: vec![],
            },
            disk_text: text,
            undo: Vec::new(),
            redo: Vec::new(),
            last_edit: None,
        }
    }

    pub fn dirty(&self) -> bool {
        self.current.draft.is_some() || self.current.source != self.disk_text
    }

    pub fn has_draft(&self) -> bool {
        self.current.draft.is_some()
    }

    fn has_balance_history(&self) -> bool {
        std::iter::once(&self.current)
            .chain(&self.undo)
            .chain(&self.redo)
            .any(|s| s.balance != BalanceState::None || s.balance_step.is_some())
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn record(&mut self, mut next: Snapshot, now: Option<f64>) {
        if next == self.current {
            return;
        }
        // A draft sits over the same source until it parses again.
        if next.draft.is_none() {
            next.balance_step = None;
        }
        let grouped = self
            .last_edit
            .zip(now)
            .is_some_and(|(last, now)| now - last < UNDO_GROUP);
        let previous = std::mem::replace(&mut self.current, next);
        if !grouped {
            self.undo.push(previous);
        }
        self.redo.clear();
        self.last_edit = now;
    }

    pub fn type_json(&mut self, text: String, now: f64) {
        match Json::parse(&text) {
            Ok(mut value) => {
                let mut text = text;
                if !self.current.pending.is_empty()
                    && let Some(schema) = Editor::schema_of(&self.file)
                {
                    let before = value.clone();
                    let renamed = self.current.pending.iter().try_for_each(|rename| {
                        rename.apply(&self.file, &schema, &mut value, false)
                    });
                    match renamed.and_then(|()| write::patch(&text, &before, &value, None)) {
                        Ok(patched) => text = patched,
                        Err(_) => {
                            self.current.draft = Some(text);
                            self.redo.clear();
                            return;
                        }
                    }
                }
                self.value = Ok(value);
                if self.has_draft() {
                    // Completing a draft is a single edit from the last good text.
                    self.current.draft = None;
                    self.current.pending.clear();
                    self.undo.pop();
                    self.redo.clear();
                }
                self.record(
                    Snapshot {
                        source: text,
                        draft: None,
                        pending: vec![],
                        balance: self.current.balance,
                        balance_step: self.current.balance_step,
                        number_conflicts: self.current.number_conflicts.clone(),
                    },
                    Some(now),
                );
            }
            Err(_) => {
                if self.has_draft() {
                    self.current.draft = Some(text);
                    self.redo.clear();
                } else {
                    self.record(
                        Snapshot {
                            source: self.current.source.clone(),
                            draft: Some(text),
                            pending: vec![],
                            balance: self.current.balance,
                            balance_step: self.current.balance_step,
                            number_conflicts: self.current.number_conflicts.clone(),
                        },
                        None,
                    );
                }
            }
        }
    }

    pub fn revert(&mut self) {
        self.value = Json::parse(&self.disk_text);
        self.record(
            Snapshot {
                source: self.disk_text.clone(),
                draft: None,
                pending: vec![],
                balance: BalanceState::None,
                balance_step: None,
                number_conflicts: vec![],
            },
            None,
        );
    }

    pub fn changed_from(
        &mut self,
        before: Json,
        now: Option<f64>,
        row: Option<&write::RowEdit>,
    ) -> Result<(), String> {
        let value = self.value.as_ref().map_err(Clone::clone)?;
        match write::patch(&self.current.source, &before, value, row) {
            Ok(source) => {
                self.record(
                    Snapshot {
                        source,
                        draft: None,
                        pending: vec![],
                        balance: self.current.balance,
                        balance_step: self.current.balance_step,
                        number_conflicts: self.current.number_conflicts.clone(),
                    },
                    now,
                );
                Ok(())
            }
            Err(error) => {
                self.value = Ok(before);
                Err(error)
            }
        }
    }

    fn edit(
        &mut self,
        row: Option<&write::RowEdit>,
        edit: impl FnOnce(&mut Json) -> Result<(), String>,
    ) -> Result<(), String> {
        if self.has_draft() {
            return Err(format!(
                "{} doesn't read: fix it or revert it first",
                self.file
            ));
        }
        let value = self.value.as_mut().map_err(|error| error.clone())?;
        let before = value.clone();
        if let Err(error) = edit(value) {
            *value = before;
            return Err(error);
        }
        self.changed_from(before, None, row)
    }

    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        let undone = std::mem::replace(&mut self.current, previous);
        if undone.balance_step.is_some() && self.current.balance == BalanceState::None {
            self.current.balance = BalanceState::Edited;
        }
        self.redo.push(undone);
        self.value = Json::parse(&self.current.source);
        self.refresh_conflicts();
        self.last_edit = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        let previous = std::mem::replace(&mut self.current, next);
        if (self.current.balance_step.is_some() || previous.balance == BalanceState::Edited)
            && self.current.balance == BalanceState::None
        {
            self.current.balance = BalanceState::Edited;
        }
        self.undo.push(previous);
        self.value = Json::parse(&self.current.source);
        self.refresh_conflicts();
        self.last_edit = None;
        true
    }

    pub fn text(&self) -> String {
        self.current
            .draft
            .as_ref()
            .unwrap_or(&self.current.source)
            .clone()
    }
}

/// A mod script open in the code editor.
#[derive(Debug, Clone)]
pub struct ScriptDoc {
    pub file: FileRef,
    pub text: String,
    /// The text on disk, as last read or saved.
    pub saved: String,
    undo: Vec<String>,
    redo: Vec<String>,
    last_edit: Option<f64>,
}

impl ScriptDoc {
    pub fn read(file: FileRef, text: String) -> ScriptDoc {
        ScriptDoc {
            file,
            saved: text.clone(),
            text,
            undo: Vec::new(),
            redo: Vec::new(),
            last_edit: None,
        }
    }

    pub fn dirty(&self) -> bool {
        self.text != self.saved
    }

    /// Records that its text changed from `before` at `now`, grouped with
    /// the last change if it's close enough ([`UNDO_GROUP`]).
    pub fn changed_from(&mut self, before: String, now: f64) {
        if self.last_edit.is_none_or(|last| now - last >= UNDO_GROUP) {
            self.undo.push(before);
        }
        self.redo.clear();
        self.last_edit = Some(now);
    }

    /// Sets its text, as one undo step of its own.
    pub fn set_text(&mut self, text: String) {
        if text != self.text {
            self.undo.push(std::mem::replace(&mut self.text, text));
            self.redo.clear();
            self.last_edit = None;
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        self.redo.push(std::mem::replace(&mut self.text, previous));
        self.last_edit = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(std::mem::replace(&mut self.text, next));
        self.last_edit = None;
        true
    }
}

/// What a new script starts as: an empty hook to fill in.
pub fn script_template(name: &str) -> String {
    // Two to a line.
    let main: String = (hook::MAIN.chunks(2))
        .map(|hooks| format!("--   {}\n", hooks.join(", ")))
        .collect();
    format!(
        "-- {name}: the hooks of the blocks, items and trees whose `script` names it.\n\
         -- Blocks have on_use, on_placed, on_broken, on_neighbour_changed,\n\
         -- on_random_tick, on_scheduled and on_watered; items on_use; trees on_fell, and\n\
         -- a tree's form on_shape. A mod's main script (`main` in\n\
         -- mod.json5) has the mod-wide hooks instead:\n\
         {main}\
         -- Machines can read m.ports and use m:set_port or m:reset_ports.\n\
         -- A machine with a drill can call m:drill() once in on_tick(m, dt).\n\
         -- See docs/scripting.md.\n\
         \n\
         -- A player used it: right click on it, or with it in hand.\n\
         function on_use(block, player)\n\
         end\n"
    )
}

/// Refuses a name the engine keeps for itself: `health` is a stat the
/// engine has, which `feeds` and the like name bare.
pub fn reserved(kind: DefKind, name: &str) -> Result<(), String> {
    if kind == DefKind::Stats && defaria_core::content::file_name(name) == "health" {
        return Err("`health` is the engine's own stat: give a mod's another name".into());
    }
    Ok(())
}

/// Why [`Editor::edit_value`] made no change.
#[derive(Debug, Clone, PartialEq)]
pub enum EditError {
    /// The value isn't what it was when the edit began.
    Changed,
    Refused(String),
}

/// The document step and the guarded values on either side of a cell edit.
#[derive(Debug, Clone)]
pub struct BalanceEdit {
    step: u64,
    before: Option<Json>,
    after: Option<Json>,
}

/// The editor.
#[derive(Resource)]
pub struct Editor {
    pub project: Project,
    pub docs: BTreeMap<FileRef, Document>,
    /// The images open in the pixel editor.
    pub images: BTreeMap<FileRef, ImageDoc>,
    /// The scripts open in the code editor.
    pub scripts: BTreeMap<FileRef, ScriptDoc>,
    /// The file shown.
    pub open: Option<FileRef>,
    /// Bumped by every change to what the files hold, saved or not, so the
    /// loader's check knows when it's out of date.
    pub generation: u64,
    /// The last thing that happened worth telling, such as a failed save.
    pub status: Option<String>,
    /// The outside version the editor warned about, or None for a deletion.
    pub conflicts: BTreeMap<FileRef, Option<Vec<u8>>>,
}

impl Editor {
    pub fn new(project: Project) -> Editor {
        Editor {
            project,
            docs: BTreeMap::new(),
            images: BTreeMap::new(),
            scripts: BTreeMap::new(),
            open: None,
            generation: 0,
            status: None,
            conflicts: BTreeMap::new(),
        }
    }

    /// The schema `file` is written in, if it's a form.
    pub fn schema_of(file: &FileRef) -> Option<Schema> {
        match file.kind() {
            FileKind::Manifest => Some(manifest_schema()),
            FileKind::Def(kind) => Some(kind.schema()),
            _ => None,
        }
    }

    /// Shows `file`, reading it if it isn't open yet.
    pub fn open(&mut self, file: &FileRef) -> Result<(), String> {
        self.read(file)?;
        self.open = Some(file.clone());
        Ok(())
    }

    /// Reads `file` to edit, if it hasn't been yet, without showing it.
    fn read(&mut self, file: &FileRef) -> Result<(), String> {
        if !self.project.contains(file) && !self.is_dirty(file) {
            return Err(format!("no file {file}"));
        }
        if file.kind().is_form() && !self.docs.contains_key(file) {
            let text = fs::read_to_string(self.project.path_of(file))
                .map_err(|error| format!("{file}: {error}"))?;
            self.docs
                .insert(file.clone(), Document::read(file.clone(), text));
        }
        if file.kind() == FileKind::Script && !self.scripts.contains_key(file) {
            let text = fs::read_to_string(self.project.path_of(file))
                .map_err(|error| format!("{file}: {error}"))?;
            self.scripts
                .insert(file.clone(), ScriptDoc::read(file.clone(), text));
        }
        if file.kind() == FileKind::Image && !self.images.contains_key(file) {
            let bytes =
                fs::read(self.project.path_of(file)).map_err(|error| format!("{file}: {error}"))?;
            self.images
                .insert(file.clone(), ImageDoc::read(file.clone(), bytes)?);
        }
        Ok(())
    }

    /// Sets (or removes) one value of `file`, shown or not, as an undo step
    /// of its own, if what it's an edit of is still there: `expected`, at
    /// `guard`. The folder is read again first, so an edit is never made
    /// over a change that hasn't been seen. Returns the undo step, if any.
    pub fn edit_value(
        &mut self,
        file: &FileRef,
        path: &[Step],
        new: Option<Json>,
        guard: &[Step],
        expected: Option<&Json>,
    ) -> Result<Option<BalanceEdit>, EditError> {
        self.rescan();
        self.read(file).map_err(EditError::Refused)?;
        let doc = self
            .docs
            .get_mut(file)
            .ok_or_else(|| EditError::Refused(format!("{file} isn't a form")))?;
        if let Ok(value) = &doc.value
            && value.at(guard) != expected
        {
            return Err(EditError::Changed);
        }
        let before = doc.text();
        // Typing the disk number has the same effect as choosing it.
        let choice = doc.current.number_conflicts.iter().position(|c| {
            c.path == path
                && crate::balance::table::same_number(file, path, new.as_ref(), c.disk.as_ref())
        });
        if let Some(index) = choice.filter(|_| doc.dirty()) {
            self.resolve_number_at(file, index, false)
                .map_err(EditError::Refused)?;
        } else {
            doc.edit(None, |json| match new {
                Some(new) => json.set(path, new),
                None => json
                    .remove(path)
                    .map(drop)
                    .ok_or_else(|| format!("nothing at {}", crate::value::path_text(path))),
            })
            .map_err(EditError::Refused)?;
            self.generation += 1;
        }
        let doc = self.docs.get_mut(file).unwrap();
        if doc.current.source == before {
            return Ok(None);
        }
        if doc.current.balance == BalanceState::None {
            doc.current.balance = BalanceState::Edited;
        }
        doc.current.balance_step = Some(self.generation);
        Ok(Some(BalanceEdit {
            step: self.generation,
            before: expected.cloned(),
            after: doc.value.as_ref().ok().and_then(|v| v.at(guard)).cloned(),
        }))
    }

    /// Prefer the file's own step, which also restores spelling and pending
    /// choices. A rescan can have changed both snapshots' unrelated fields.
    pub fn step_balance(
        &mut self,
        file: &FileRef,
        path: &[Step],
        guard: &[Step],
        edit: &mut BalanceEdit,
        back: bool,
    ) -> bool {
        self.rescan();
        let Some(doc) = self.docs.get_mut(file) else {
            return false;
        };
        let (from, to, step) = if back {
            (&edit.after, &edit.before, Some(&doc.current))
        } else {
            (&edit.before, &edit.after, doc.redo.last())
        };
        if doc.has_draft()
            || !doc
                .value
                .as_ref()
                .is_ok_and(|v| v.at(guard) == from.as_ref())
        {
            return false;
        }
        if step.is_some_and(|s| s.balance_step == Some(edit.step))
            && (if back { doc.undo() } else { doc.redo() })
        {
            // Undo may have restored a new disk value. Redo must guard
            // that version, not the one from before the rescan.
            if back {
                edit.before = doc.value.as_ref().ok().and_then(|v| v.at(guard)).cloned();
            }
            self.sync_history_conflicts(file);
            self.generation += 1;
            return true;
        }
        // An intervening file-page edit can leave the cell unchanged.
        // Only replay it if the original step and its predecessor survived
        // reconciliation, with the same values and no choice to restore.
        let Some(pair) = doc
            .undo
            .windows(2)
            .rev()
            .find(|pair| pair[1].balance_step == Some(edit.step))
        else {
            return false;
        };
        let matches = |snapshot: &Snapshot, expected: &Option<Json>| {
            snapshot.balance != BalanceState::NeedsReview
                && snapshot.draft.is_none()
                && !snapshot.number_conflicts.iter().any(|c| c.path == path)
                && Json::parse(&snapshot.source).is_ok_and(|v| v.at(guard) == expected.as_ref())
        };
        if doc.current.number_conflicts.iter().any(|c| c.path == path)
            || !matches(&pair[0], &edit.before)
            || !matches(&pair[1], &edit.after)
        {
            return false;
        }
        let new = to
            .as_ref()
            .and_then(|v| v.at(&path[guard.len()..]))
            .cloned();
        self.edit_value(file, path, new, guard, from.as_ref())
            .is_ok()
    }

    /// The open image.
    pub fn current_image(&mut self) -> Option<&mut ImageDoc> {
        self.images.get_mut(self.open.as_ref()?)
    }

    /// Records a change made to the open image (whose undo step the
    /// change took itself), so the check and previews see it.
    pub fn image_changed(&mut self) {
        self.generation += 1;
    }

    /// The open script.
    pub fn current_script(&mut self) -> Option<&mut ScriptDoc> {
        self.scripts.get_mut(self.open.as_ref()?)
    }

    /// The open file's document.
    pub fn current(&mut self) -> Option<&mut Document> {
        self.docs.get_mut(self.open.as_ref()?)
    }

    /// Edits the open file as one undo step.
    fn edit(
        &mut self,
        row: Option<&write::RowEdit>,
        edit: impl FnOnce(&mut Json) -> Result<(), String>,
    ) -> Result<(), String> {
        let doc = self.current().ok_or("no file is open")?;
        doc.edit(row, edit)?;
        self.generation += 1;
        Ok(())
    }

    /// Sets the value at `path` in the open file.
    pub fn set(&mut self, path: &[Step], value: Json) -> Result<(), String> {
        self.edit(None, |json| json.set(path, value))
    }

    /// Removes the value at `path` in the open file.
    pub fn remove(&mut self, path: &[Step]) -> Result<(), String> {
        let row = match path.split_last() {
            Some((Step::Index(from), list)) => Some(write::RowEdit {
                list: list.to_vec(),
                from: *from,
                to: None,
            }),
            _ => None,
        };
        self.edit(row.as_ref(), |json| {
            json.remove(path)
                .map(drop)
                .ok_or_else(|| format!("nothing at {}", crate::value::path_text(path)))
        })
    }

    /// Whether the open file, of whatever kind, can undo and redo.
    pub fn can_undo_redo(&self) -> (bool, bool) {
        let Some(file) = &self.open else {
            return (false, false);
        };
        if let Some(doc) = self.docs.get(file) {
            (doc.can_undo(), doc.can_redo())
        } else if let Some(image) = self.images.get(file) {
            (image.can_undo(), image.can_redo())
        } else if let Some(script) = self.scripts.get(file) {
            (script.can_undo(), script.can_redo())
        } else {
            (false, false)
        }
    }

    pub fn undo(&mut self) -> bool {
        let undone = self.current().is_some_and(Document::undo)
            || self.current_image().is_some_and(ImageDoc::undo)
            || self.current_script().is_some_and(ScriptDoc::undo);
        if undone && let Some(file) = self.open.clone() {
            self.sync_history_conflicts(&file);
        }
        self.generation += undone as u64;
        undone
    }

    pub fn redo(&mut self) -> bool {
        let redone = self.current().is_some_and(Document::redo)
            || self.current_image().is_some_and(ImageDoc::redo)
            || self.current_script().is_some_and(ScriptDoc::redo);
        if redone && let Some(file) = self.open.clone() {
            self.sync_history_conflicts(&file);
        }
        self.generation += redone as u64;
        redone
    }

    /// Undo and redo can restore a pending choice or remove it before
    /// the next scan. Keep any warning about a newer version on disk.
    fn sync_history_conflicts(&mut self, file: &FileRef) {
        let Some(doc) = self.docs.get(file) else {
            return;
        };
        if !doc.dirty() {
            self.conflicts.remove(file);
        } else if !doc.current.number_conflicts.is_empty()
            || doc.current.balance == BalanceState::NeedsReview
        {
            self.conflicts
                .entry(file.clone())
                .or_insert_with(|| Some(doc.disk_text.as_bytes().to_vec()));
        } else if self.conflicts.get(file).and_then(Option::as_deref)
            == Some(doc.disk_text.as_bytes())
        {
            self.conflicts.remove(file);
        }
    }

    /// Compare the actual bytes, even when a write didn't change the size
    /// or timestamp. None on disk means a file deleted elsewhere.
    fn check_disk(&mut self, file: &FileRef, keep: bool) -> Result<Option<Vec<u8>>, String> {
        let baseline = if let Some(doc) = self.docs.get(file) {
            doc.disk_text.as_bytes()
        } else if let Some(script) = self.scripts.get(file) {
            script.saved.as_bytes()
        } else if let Some(image) = self.images.get(file) {
            &image.disk
        } else {
            return Ok(None);
        };
        let disk = match fs::read(self.project.path_of(file)) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(format!("{file}: {error}")),
        };
        let needs_review = self
            .docs
            .get(file)
            .is_some_and(|doc| doc.current.balance == BalanceState::NeedsReview);
        if disk.as_deref() == Some(baseline) && !needs_review {
            if let Some(doc) = self.docs.get_mut(file) {
                doc.current
                    .number_conflicts
                    .retain(|c| !doc.value.as_ref().is_ok_and(|v| c.agreed(file, v)));
                if !doc.current.number_conflicts.is_empty() {
                    self.conflicts.insert(file.clone(), disk);
                    return Err(format!("{file} has numbers to resolve before saving."));
                }
            }
            self.conflicts.remove(file);
            if keep {
                return Err(format!(
                    "{file} was restored. Save normally to write your changes."
                ));
            }
            return Ok(disk);
        }
        // A passive scan must not silently authorize replacing a
        // subsequent version under the same warning.
        if keep {
            if self.conflicts.get(file) == Some(&disk) {
                return Ok(disk);
            }
            self.conflicts.insert(file.clone(), disk);
            return Err(format!(
                "{file} changed again. Review it before keeping your edits."
            ));
        }
        // Creation or deletion changes both the warning and the controls.
        if self.conflicts.get(file).is_none_or(|old| {
            old.is_some() != disk.is_some() || (!needs_review && old.as_deref() == Some(baseline))
        }) {
            self.conflicts.insert(file.clone(), disk);
        }
        Err(format!(
            "{file} changed on disk. Reload it or keep your edits."
        ))
    }

    /// Keep the local version, replacing only the disk version the
    /// conflict was raised for.
    pub fn keep(&mut self, file: &FileRef) -> Result<(), String> {
        self.save_checked(file, true)
    }

    /// Only the explicit discard button can close a deleted file.
    /// Ordinary Revert needs a file to read, and preserves undo.
    pub fn discard_deleted(&mut self, file: &FileRef) -> Result<(), String> {
        if self.conflicts.get(file) != Some(&None)
            || self
                .project
                .path_of(file)
                .try_exists()
                .map_err(|e| e.to_string())?
        {
            return Err(format!("{file} is back on disk. Reload it instead."));
        }
        self.close(file);
        self.generation += 1;
        self.status = Some(format!("Discarded edits to {file}"));
        Ok(())
    }

    /// Discard local edits only after successfully reading the new file.
    pub fn reload(&mut self, file: &FileRef) -> Result<(), String> {
        let path = self.project.path_of(file);
        if let Some(image) = self.images.get_mut(file) {
            let bytes = fs::read(path).map_err(|e| format!("{file}: {e}"))?;
            *image = ImageDoc::read(file.clone(), bytes)?;
        } else {
            let text = fs::read_to_string(path).map_err(|e| format!("{file}: {e}"))?;
            if let Some(doc) = self.docs.get_mut(file) {
                // A file edited solely on its own page still uses whole-file
                // reload and undo. Balance can have steps on either stack.
                if doc.disk_text != text
                    && doc.has_balance_history()
                    && doc.reconcile(&text).is_none()
                {
                    // Undo can still recover the exact text, but only an
                    // explicit whole-file decision can overwrite this version.
                    for step in doc.undo.iter_mut().chain([&mut doc.current]) {
                        step.balance = BalanceState::NeedsReview;
                        step.number_conflicts.clear();
                    }
                }
                doc.disk_text = text;
                doc.revert();
            } else if let Some(script) = self.scripts.get_mut(file) {
                script.saved = text.clone();
                script.set_text(text);
            }
        }
        self.conflicts.remove(file);
        self.generation += 1;
        self.status = Some(format!("Reloaded {file}"));
        Ok(())
    }

    /// Saves `file`, if it's open and changed.
    pub fn save(&mut self, file: &FileRef) -> Result<(), String> {
        self.save_checked(file, false)
    }

    fn save_checked(&mut self, file: &FileRef, keep: bool) -> Result<(), String> {
        if !self.is_dirty(file) {
            return Ok(());
        }
        if !keep && self.reconcile_numbers(file) {
            self.generation += 1;
            if !self.is_dirty(file) {
                return Ok(());
            }
        }
        let bytes = self.encoded(file)?;
        let path = self.project.path_of(file);
        let before = self.check_disk(file, keep)?;
        let recreate = before.is_none();
        if recreate && let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(|error| format!("{file}: {error}"))?;
        }
        let mut transaction = Transaction::default();
        transaction.stage(path.clone(), path, before, bytes.clone())?;
        if let Err(problem) = transaction.commit() {
            // A late change must raise the same warning as an early one.
            let _ = self.check_disk(file, keep);
            return Err(problem);
        }
        self.mark_saved(file, bytes);
        if recreate {
            self.rescan();
        } else {
            self.project.restamp(file);
        }
        self.status = Some(format!("Saved {file}"));
        Ok(())
    }

    fn encoded(&self, file: &FileRef) -> Result<Vec<u8>, String> {
        Ok(if let Some(script) = self.scripts.get(file) {
            script.text.as_bytes().to_vec()
        } else if let Some(image) = self.images.get(file) {
            image.png()
        } else {
            let doc = &self.docs[file];
            if doc.value.is_err() || doc.has_draft() {
                return Err(format!("{file} doesn't read, so it can't be saved"));
            }
            doc.current.source.as_bytes().to_vec()
        })
    }

    fn mark_saved(&mut self, file: &FileRef, bytes: Vec<u8>) {
        if let Some(script) = self.scripts.get_mut(file) {
            script.saved.clone_from(&script.text);
        } else if let Some(image) = self.images.get_mut(file) {
            image.mark_saved(bytes);
        } else if let Some(doc) = self.docs.get_mut(file) {
            doc.last_edit = None;
            doc.disk_text.clone_from(&doc.current.source);
            doc.current.balance = BalanceState::None;
            doc.current.number_conflicts.clear();
        }
        self.conflicts.remove(file);
    }

    /// Saves every changed file.
    pub fn save_all(&mut self) -> Result<(), String> {
        let dirty: Vec<FileRef> = self.dirty_files();
        // Every file that can be saved is, though another can't be.
        let mut problems = Vec::new();
        for file in &dirty {
            if let Err(problem) = self.save(file) {
                problems.push(problem);
            }
        }
        let saved = dirty.len() - problems.len();
        if !problems.is_empty() {
            return Err(format!(
                "Saved {saved} of {} files: {}",
                dirty.len(),
                problems.join("; ")
            ));
        }
        if saved > 1 {
            self.status = Some(format!("Saved {saved} files"));
        }
        Ok(())
    }

    /// Whether any file has changes that aren't saved.
    pub fn any_dirty(&self) -> bool {
        !self.dirty_files().is_empty()
    }

    /// Every file with changes that aren't saved.
    pub fn dirty_files(&self) -> Vec<FileRef> {
        let docs = self
            .docs
            .values()
            .filter(|doc| doc.dirty())
            .map(|doc| &doc.file);
        let images = self
            .images
            .values()
            .filter(|image| image.dirty())
            .map(|image| &image.file);
        let scripts = self
            .scripts
            .values()
            .filter(|script| script.dirty())
            .map(|script| &script.file);
        docs.chain(images).chain(scripts).cloned().collect()
    }

    /// Whether `file` has changes that aren't saved.
    pub fn is_dirty(&self, file: &FileRef) -> bool {
        self.docs.get(file).is_some_and(Document::dirty)
            || self.images.get(file).is_some_and(ImageDoc::dirty)
            || self.scripts.get(file).is_some_and(ScriptDoc::dirty)
    }

    /// A folder change is allowed, a second file defining the same id isn't.
    fn check_destination(&self, to: &FileRef, from: Option<&FileRef>) -> Result<(), String> {
        if self.project.path_of(to).exists() || self.is_dirty(to) {
            return Err(format!("{to} is already there"));
        }
        if let Some(other) = self.project.files().find(|other| {
            Some(other) != from
                && other.module == to.module
                && other.kind() == to.kind()
                && other.name() == to.name()
        }) {
            return Err(format!("{} is already defined by {other}", to.name()));
        }
        Ok(())
    }

    /// Makes a new script, `name` in mod `module`'s `scripts/`, from a
    /// template, saves it and opens it.
    pub fn create_script(&mut self, module: &str, name: &str) -> Result<FileRef, String> {
        check_name(name)?;
        if self.project.module(module).is_none() {
            return Err(format!("no mod {module}"));
        }
        let file = FileRef::new(module, &format!("scripts/{name}.luau"));
        self.rescan();
        self.check_destination(&file, None)?;
        let path = self.project.path_of(&file);
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        }
        let short = name
            .rsplit('/')
            .next()
            .unwrap_or(name)
            .replace(['-', '.'], "_");
        create_new(&path, script_template(&short))?;
        self.rescan();
        self.open(&file)?;
        self.generation += 1;
        self.status = Some(format!("Made {file}"));
        Ok(file)
    }

    /// Makes a new clear image, `name` in mod `module`'s `images/`, of
    /// `frames` frames, saves it and opens it.
    pub fn create_image(
        &mut self,
        module: &str,
        name: &str,
        frames: u32,
    ) -> Result<FileRef, String> {
        check_name(name)?;
        if self.project.module(module).is_none() {
            return Err(format!("no mod {module}"));
        }
        let file = FileRef::new(module, &format!("images/{name}.png"));
        self.rescan();
        self.check_destination(&file, None)?;
        let path = self.project.path_of(&file);
        let mut image = ImageDoc::blank(file.clone(), frames);
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        }
        let bytes = image.png();
        create_new(&path, bytes.clone())?;
        image.mark_saved(bytes);
        self.images.insert(file.clone(), image);
        self.rescan();
        self.open(&file)?;
        self.generation += 1;
        self.status = Some(format!("Made {file}"));
        Ok(file)
    }

    /// Makes a new definition, `name` of `kind` in mod `module`, from its
    /// checked starter, saves it and opens it.
    pub fn create(&mut self, module: &str, kind: DefKind, name: &str) -> Result<FileRef, String> {
        check_name(name)?;
        reserved(kind, name)?;
        if self.project.module(module).is_none() {
            return Err(format!("no mod {module}"));
        }
        let file = FileRef::new(module, &format!("{}/{name}.json5", kind.folder()));
        self.rescan();
        self.check_destination(&file, None)?;
        let path = self.project.path_of(&file);
        let text = crate::template::starter(&self.project, &file, kind)?;
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        }
        create_new(&path, text)?;
        self.rescan();
        self.open(&file)?;
        self.generation += 1;
        self.status = Some(if kind == DefKind::Recipes {
            format!("Made {file}. Clear hidden or teach the recipe to make it available.")
        } else {
            format!("Made {file}")
        });
        Ok(file)
    }

    /// Deletes `file` from disk, and closes it.
    pub fn delete(&mut self, file: &FileRef) -> Result<(), String> {
        if file.path == MANIFEST {
            return Err("a mod's manifest can't be deleted here".into());
        }
        self.check_disk(file, false)?;
        fs::remove_file(self.project.path_of(file)).map_err(|error| format!("{file}: {error}"))?;
        self.close(file);
        self.rescan();
        self.generation += 1;
        self.status = Some(format!("Deleted {file}"));
        Ok(())
    }

    fn close(&mut self, file: &FileRef) {
        self.conflicts.remove(file);
        self.docs.remove(file);
        self.images.remove(file);
        self.scripts.remove(file);
        if self.open.as_ref() == Some(file) {
            self.open = None;
        }
    }

    /// Renames `file` to `new_name` (its name in its kind's folder:
    /// `marble` for `blocks/marble.json5`), rewriting every reference to it
    /// in every file, and saving them. Files with unsaved changes it touches
    /// are saved too. Returns the renamed file.
    pub fn rename(&mut self, file: &FileRef, new_name: &str) -> Result<FileRef, String> {
        self.rescan();
        let mut sources = BTreeMap::new();
        let index =
            crate::refs::RefIndex::build_with_sources(&self.project, &self.docs, |file, text| {
                sources.insert(file.clone(), text);
            });
        self.rename_indexed(file, new_name, &index, &sources)
    }

    fn rename_indexed(
        &mut self,
        file: &FileRef,
        new_name: &str,
        index: &crate::refs::RefIndex,
        sources: &BTreeMap<FileRef, String>,
    ) -> Result<FileRef, String> {
        use crate::refs::{RefIndex, RefKind};

        check_name(new_name)?;
        let (kind, _) =
            RefKind::of_path(&file.path).ok_or_else(|| format!("{file} can't be renamed"))?;
        if let RefKind::Def(def) = kind {
            reserved(def, new_name)?;
        }
        let renamed = FileRef::new(&file.module, &kind.path_of(new_name));
        self.check_destination(&renamed, Some(file))?;
        let destination = new_name;
        let new_name = renamed.name();
        let moving = new_name == file.name();
        let namespace = index
            .namespaces
            .get(&file.module)
            .cloned()
            .unwrap_or_else(|| file.module.clone());
        let uses = if moving {
            Vec::new()
        } else {
            index.uses.get(file).cloned().unwrap_or_default()
        };
        // A conflict may refer to this file only in the outside version.
        if !self.conflicts.is_empty() {
            let disk = RefIndex::build(&self.project, &BTreeMap::new());
            for reference in disk.uses.get(file).into_iter().flatten() {
                if self.conflicts.contains_key(&reference.file) {
                    self.check_disk(&reference.file, false)?;
                }
            }
        }
        // Each file it rewrites must be one that can be saved: refused
        // before anything changes, not halfway.
        let affected: std::collections::BTreeSet<_> =
            uses.iter().map(|u| &u.file).chain([file]).collect();
        for &touched in &affected {
            self.check_disk(touched, false)?;
            if let Some(doc) = self.docs.get(touched)
                && (doc.has_draft() || doc.value.is_err())
            {
                return Err(format!(
                    "{touched} doesn't read: fix it or revert it before renaming"
                ));
            }
        }
        // Other mods' patches of it move with it: each to its new name,
        // which mustn't be taken.
        let patch_moves: Vec<(FileRef, FileRef)> = uses
            .iter()
            .filter(|u| u.patch)
            .filter_map(|u| {
                let (target, kind, _) = crate::refs::patch_of(&u.file.path)?;
                let to = format!("patches/{target}/{}/{destination}.json5", kind.folder());
                Some((u.file.clone(), FileRef::new(&u.file.module, &to)))
            })
            .collect();
        for (_, to) in &patch_moves {
            if self.project.path_of(to).exists()
                || self.is_dirty(to)
                || self.project.files().any(|other| {
                    other.module == to.module
                        && crate::refs::patch_of(&other.path) == crate::refs::patch_of(&to.path)
                })
            {
                return Err(format!("{to} is already there: rename that patch first"));
            }
        }
        let mut docs = self.docs.clone();
        let mut originals = BTreeMap::new();
        for reference in uses.iter().filter(|u| !u.patch) {
            if !docs.contains_key(&reference.file) {
                let text = sources[&reference.file].clone();
                docs.insert(
                    reference.file.clone(),
                    Document::read(reference.file.clone(), text),
                );
            }
            let doc = docs.get_mut(&reference.file).unwrap();
            let text = reference.renamed(new_name, &namespace);
            let value = doc.value.as_mut().map_err(|error| error.clone())?;
            originals
                .entry(reference.file.clone())
                .or_insert_with(|| value.clone());
            if reference.key {
                value.rename(&reference.path, &text).map_err(|error| {
                    format!(
                        "{}: can't rename `{}`: {error}",
                        reference.file, reference.text
                    )
                })?;
            } else {
                value.set(&reference.path, Json::String(text))?;
            }
        }
        let named = originals.keys().filter(|t| *t != file).count();
        for (path, before) in originals {
            let doc = docs.get_mut(&path).unwrap();
            let value = doc.value.as_ref().map_err(Clone::clone)?;
            doc.current.source = write::patch(&doc.current.source, &before, value, None)?;
        }
        // Every open file's history is renamed too, so undo or redo never
        // brings the old name back, though the file names it no more.
        for (doc_file, doc) in docs.iter_mut() {
            if moving || (doc.undo.is_empty() && doc.redo.is_empty()) {
                continue;
            }
            // Each file read as its own mod's (or a patch as the patched
            // mod's): two mods' files at one path name different things.
            let Some((schema, resolve_in)) = index.reading(doc_file) else {
                continue;
            };
            // Bare and qualified ids can resolve differently. A block
            // also provides an item unless that name is already taken.
            let mut names = Vec::new();
            let mut kinds = vec![kind];
            if kind == RefKind::Def(DefKind::Blocks) {
                kinds.push(RefKind::Def(DefKind::Items));
            }
            for candidate in kinds {
                for name in [
                    file.name().to_owned(),
                    format!("{namespace}:{}", file.name()),
                ] {
                    if index.resolve(candidate, &name, &resolve_in)
                        == crate::refs::Resolved::Found(file.clone())
                    {
                        names.push((candidate, name));
                    }
                }
            }
            let rename = PendingRename {
                names,
                namespace: namespace.clone(),
                new_name: new_name.into(),
            };
            if doc.has_draft() {
                doc.current.pending.push(rename.clone());
            }
            for step in doc.undo.iter_mut().chain(doc.redo.iter_mut()) {
                if step.draft.is_some() {
                    step.pending.push(rename.clone());
                }
                let Ok(mut snapshot) = Json::parse(&step.source) else {
                    continue;
                };
                let before = snapshot.clone();
                rename.apply(doc_file, &schema, &mut snapshot, true)?;
                if snapshot != before {
                    step.source = write::patch(&step.source, &before, &snapshot, None)
                        .map_err(|error|format!("Can't update the undo history of {doc_file}. Save your edits and reopen the editor before renaming. {error}"))?;
                }
            }
        }
        // Keep edits and rewritten history private until *all* files
        // have been installed. A moved file can itself contain references.
        let mut transaction = Transaction::default();
        let mut saved = Vec::new();
        for &from in &affected {
            let to = if from == file {
                &renamed
            } else {
                patch_moves
                    .iter()
                    .find(|(old, _)| old == from)
                    .map_or(from, |(_, new)| new)
            };
            let path = self.project.path_of(from);
            let before = if let Some(bytes) = self.check_disk(from, false)? {
                bytes
            } else if let Some(text) = sources.get(from) {
                text.as_bytes().to_vec()
            } else {
                // An unopened image or script isn't read for references.
                fs::read(&path).map_err(|e| format!("{from}: {e}"))?
            };
            let after = if let Some(doc) = docs.get(from) {
                doc.current.source.as_bytes().to_vec()
            } else if self.is_dirty(from) {
                self.encoded(from)?
            } else {
                before.clone()
            };
            if after != before {
                saved.push((from, after.clone()));
            }
            transaction.stage(path, self.project.path_of(to), Some(before), after)?;
        }
        if let Err(problem) = transaction.commit() {
            for from in affected {
                let _ = self.check_disk(from, false);
            }
            // A rescan can close the rename dialog if the source is
            // missing. Keep any recovery paths available in the status.
            self.status = Some(problem.clone());
            return Err(problem);
        }

        self.docs = docs;
        for (from, bytes) in saved {
            self.mark_saved(from, bytes);
        }
        for (from, to) in patch_moves
            .iter()
            .map(|(a, b)| (a, b))
            .chain([(file, &renamed)])
        {
            if let Some(mut doc) = self.docs.remove(from) {
                doc.file = to.clone();
                self.docs.insert(to.clone(), doc);
            }
            if self.open.as_ref() == Some(from) {
                self.open = Some(to.clone());
            }
        }
        if let Some(mut image) = self.images.remove(file) {
            image.file = renamed.clone();
            self.images.insert(renamed.clone(), image);
        }
        if let Some(mut script) = self.scripts.remove(file) {
            script.file = renamed.clone();
            self.scripts.insert(renamed.clone(), script);
        }
        self.rescan();
        self.generation += 1;
        let files = |n: usize| {
            if n == 1 {
                "1 file".to_string()
            } else {
                format!("{n} files")
            }
        };
        self.status = Some(match patch_moves.len() {
            0 => format!(
                "Renamed {file} to {renamed}, and {} that name it",
                files(named)
            ),
            patches => format!(
                "Renamed {file} to {renamed}, {} that name it, and {} of it",
                files(named),
                if patches == 1 {
                    "1 patch".to_string()
                } else {
                    format!("{patches} patches")
                }
            ),
        });
        Ok(renamed)
    }

    /// Reads the mods folder's files again, and reloads the open files
    /// that changed on disk and have no changes of their own. Returns
    /// whether anything changed.
    pub fn rescan(&mut self) -> bool {
        let project = Project::scan(&self.project.root);
        let mut changed = project != self.project;
        self.project = project;
        let dirty = self.dirty_files();
        self.conflicts.retain(|file, _| dirty.contains(file));
        for file in dirty {
            changed |= self.reconcile_numbers(&file);
            let _ = self.check_disk(&file, false);
        }
        let project = &self.project;
        self.docs
            .retain(|file, doc| project.contains(file) || doc.dirty());
        for doc in self.docs.values_mut() {
            if doc.dirty() {
                continue;
            }
            // The file page may have matched the disk version exactly.
            // Only this snapshot is clean. Undo may restore a choice.
            doc.current.number_conflicts.clear();
            if doc.current.balance == BalanceState::NeedsReview {
                doc.current.balance = BalanceState::None;
            }
            let Ok(text) = fs::read_to_string(project.path_of(&doc.file)) else {
                continue;
            };
            if text != doc.disk_text {
                if !doc.has_balance_history() {
                    // Keep file-page undo, including any reverted JSON5 draft.
                    let undo = std::mem::take(&mut doc.undo);
                    *doc = Document::read(doc.file.clone(), text);
                    doc.undo = undo;
                } else if doc.reconcile(&text).is_none() {
                    // Don't restore stale Balance values over a newer file.
                    *doc = Document::read(doc.file.clone(), text);
                }
                changed = true;
            }
        }
        self.images
            .retain(|file, image| project.contains(file) || image.dirty());
        for image in self.images.values_mut() {
            if image.dirty() {
                continue;
            }
            let Ok(bytes) = fs::read(project.path_of(&image.file)) else {
                continue;
            };
            // Saved elsewhere, such as in Aseprite.
            if bytes != image.disk
                && let Ok(read) = ImageDoc::read(image.file.clone(), bytes)
            {
                *image = read;
                changed = true;
            }
        }
        self.scripts
            .retain(|file, script| project.contains(file) || script.dirty());
        for script in self.scripts.values_mut() {
            if script.dirty() {
                continue;
            }
            if let Ok(text) = fs::read_to_string(project.path_of(&script.file))
                && text != script.saved
            {
                script.text = text.clone();
                script.saved = text;
                changed = true;
            }
        }
        if self.open.as_ref().is_some_and(|file| {
            !self.project.contains(file)
                && !self.docs.contains_key(file)
                && !self.images.contains_key(file)
                && !self.scripts.contains_key(file)
        }) {
            self.open = None;
        }
        self.generation += changed as u64;
        changed
    }

    /// The text of every open file with changes that aren't saved, which
    /// the loader's check reads in place of what's on disk.
    pub fn unsaved(&self) -> Vec<(FileRef, String)> {
        let docs = self
            .docs
            .values()
            .filter(|doc| doc.dirty())
            .map(|doc| (doc.file.clone(), doc.text()));
        let scripts = self
            .scripts
            .values()
            .filter(|script| script.dirty())
            .map(|script| (script.file.clone(), script.text.clone()));
        docs.chain(scripts).collect()
    }
}

#[cfg(test)]
mod tests {
    mod recovery;
    use std::path::PathBuf;

    use super::*;
    use crate::value::parse_path;

    /// A copy of a small mod in a folder of its own.
    fn scratch(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("defaria-editor-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let module = root.join("mods").join("demo");
        fs::create_dir_all(module.join("materials")).unwrap();
        fs::write(module.join(MANIFEST), r#"{ id: "demo", name: "Demo" }"#).unwrap();
        fs::write(
            module.join("materials/rock.json5"),
            "// Grey.\n{ name: \"Rock\", palette: [\"#000\"], hardness: 1, weight: 2 }\n",
        )
        .unwrap();
        root.join("mods")
    }

    #[test]
    fn edits_undo_redo_and_save() {
        let root = scratch("edits");
        let mut editor = Editor::new(Project::scan(&root));
        let rock = FileRef::new("demo", "materials/rock.json5");
        editor.open(&rock).unwrap();
        editor
            .set(&parse_path("name"), Json::String("Stone".into()))
            .unwrap();
        editor
            .set(&parse_path("hardness"), Json::parse("2.5").unwrap())
            .unwrap();
        assert!(editor.any_dirty());
        assert!(editor.undo());
        assert_eq!(
            editor
                .current()
                .unwrap()
                .value
                .as_ref()
                .unwrap()
                .get("hardness"),
            Some(&Json::parse("1").unwrap())
        );
        assert!(editor.redo());
        editor.save(&rock).unwrap();
        assert!(!editor.any_dirty());
        let text = fs::read_to_string(root.join("demo/materials/rock.json5")).unwrap();
        assert_eq!(
            text,
            "// Grey.\n{ name: \"Stone\", palette: [\"#000\"], hardness: 2.5, weight: 2 }\n"
        );
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_form_edit_changes_only_one_value_in_every_base_file() {
        fn leaf(value: &Json, path: &mut Vec<Step>) -> bool {
            match value {
                Json::Object(fields) => fields.iter().any(|(name, child)| {
                    path.push(Step::Key(name.clone()));
                    if leaf(child, path) {
                        return true;
                    }
                    path.pop();
                    false
                }),
                Json::Array(items) => items.iter().enumerate().any(|(i, child)| {
                    path.push(Step::Index(i));
                    if leaf(child, path) {
                        return true;
                    }
                    path.pop();
                    false
                }),
                _ => true,
            }
        }
        let root = std::env::temp_dir().join(format!("defaria-base-edits-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        crate::headless::copy_folder(&defaria_core::content::assets_dir().join("mods"), &root)
            .unwrap();
        let mut editor = Editor::new(Project::scan(&root));
        let files: Vec<_> = editor
            .project
            .files()
            .filter(|f| f.path.ends_with(".json5"))
            .collect();
        assert!(files.len() > 300);
        for file in files {
            editor.open(&file).unwrap();
            let original = fs::read_to_string(editor.project.path_of(&file)).unwrap();
            let doc = &editor.docs[&file];
            assert_eq!(doc.text(), original, "{file}");
            let mut path = vec![];
            let mut expected = doc.value.clone().unwrap();
            assert!(leaf(&expected, &mut path), "{file}");
            let old = expected.at(&path).unwrap().clone();
            let replacement = Json::String("__edited_value__".into());
            expected.set(&path, replacement.clone()).unwrap();
            editor.set(&path, replacement).unwrap();
            editor.save(&file).unwrap();
            let saved = fs::read_to_string(editor.project.path_of(&file)).unwrap();
            assert_eq!(Json::parse(&saved).unwrap(), expected, "{file}");
            let (left, right) = saved.split_once(r#""__edited_value__""#).unwrap();
            let removed = original
                .strip_prefix(left)
                .and_then(|rest| rest.strip_suffix(right))
                .unwrap_or_else(|| panic!("changed surrounding text in {file}"));
            assert_eq!(Json::parse(removed).unwrap(), old, "{file}");
            assert_eq!(removed, removed.trim());
            assert!(
                !removed.starts_with('/') && !removed.ends_with('/'),
                "{file}"
            );
            assert!(editor.undo());
            assert_eq!(editor.docs[&file].text(), original);
            assert!(editor.redo());
            assert_eq!(editor.docs[&file].text(), saved);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn raw_comments_survive_form_edits_and_saves() {
        let root = scratch("comments");
        let mut editor = Editor::new(Project::scan(&root));
        let rock = FileRef::new("demo", "materials/rock.json5");
        editor.open(&rock).unwrap();
        let original = editor.docs[&rock].text();
        let commented = original.replace("// Grey.", "/* Grey. */");
        editor.current().unwrap().type_json(commented.clone(), 0.0);
        assert!(editor.any_dirty());
        editor.save(&rock).unwrap();
        editor
            .set(&parse_path("name"), Json::String("Slate".into()))
            .unwrap();
        editor.save(&rock).unwrap();
        let saved = fs::read_to_string(editor.project.path_of(&rock)).unwrap();
        assert_eq!(saved, commented.replace("Rock", "Slate"));
        assert!(editor.undo());
        assert_eq!(editor.docs[&rock].text(), commented);
        assert!(editor.undo());
        assert_eq!(editor.docs[&rock].text(), original);
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn edits_close_together_undo_as_one() {
        let mut doc = Document::read(FileRef::new("m", "kits/k.json5"), "{ a: 1 }".into());
        for (n, time) in [(2, 0.0), (3, 0.2), (4, 0.4), (5, 2.0)] {
            let value = doc.value.as_mut().unwrap();
            let before = value.clone();
            value
                .set(&parse_path("a"), Json::parse(&n.to_string()).unwrap())
                .unwrap();
            doc.changed_from(before, Some(time), None).unwrap();
        }
        assert!(doc.undo());
        assert_eq!(
            doc.value.as_ref().unwrap(),
            &Json::parse("{ a: 4 }").unwrap()
        );
        assert!(doc.undo());
        assert_eq!(
            doc.value.as_ref().unwrap(),
            &Json::parse("{ a: 1 }").unwrap()
        );
        assert!(!doc.undo());
    }

    #[test]
    fn files_are_made_and_deleted() {
        let root = scratch("create");
        let mut editor = Editor::new(Project::scan(&root));
        assert!(editor.create("demo", DefKind::Stats, "Bad Name").is_err());
        let file = editor.create("demo", DefKind::Stats, "thing").unwrap();
        assert_eq!(file, FileRef::new("demo", "stats/thing.json5"));
        assert!(editor.project.contains(&file));
        assert!(editor.create("demo", DefKind::Stats, "thing").is_err());
        editor.delete(&file).unwrap();
        assert!(!editor.project.contains(&file));
        assert_eq!(editor.open, None);
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn every_new_file_loads_in_the_base_game() {
        let root = std::env::temp_dir().join(format!("defaria-starters-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        crate::headless::copy_folder(&defaria_core::content::assets_dir().join("mods"), &root)
            .unwrap();
        let mut editor = Editor::new(Project::scan(&root));
        let module = editor.project.mods[0].folder.clone();
        for kind in DefKind::ALL {
            let file = editor
                .create(&module, kind, "example")
                .unwrap_or_else(|e| panic!("{kind:?}: {e}"));
            assert_eq!(editor.open.as_ref(), Some(&file));
            if kind == DefKind::Recipes {
                assert!(editor.status.as_deref().unwrap().contains("Clear hidden"));
                assert_eq!(
                    editor.docs[&file].value.as_ref().unwrap().get("hidden"),
                    Some(&Json::Bool(true))
                );
            }
            assert!(!editor.any_dirty());
            let errors = crate::check::check(&editor.project, &[]);
            assert!(errors.is_empty(), "{kind:?}: {errors:#?}");
            editor.delete(&file).unwrap();
        }
        editor.create_image(&module, "example", 1).unwrap();
        editor.create_script(&module, "example").unwrap();
        assert!(crate::check::check(&editor.project, &[]).is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn check_the_actual_starter_even_when_another_mod_is_broken() {
        let root = scratch("bad-starter");
        for (name, extra) in [
            ("server_only", "side:'server'"),
            ("skipped", "dependencies:['missing']"),
        ] {
            let dir = root.join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join(MANIFEST),
                format!("{{id:'{name}',name:'Other',{extra}}}"),
            )
            .unwrap();
            let mut editor = Editor::new(Project::scan(&root));
            assert!(editor.create(name, DefKind::Stats, "example").is_err());
            assert!(!dir.join("stats/example.json5").exists());
        }
        let mut editor = Editor::new(Project::scan(&root));
        editor.create("demo", DefKind::Stats, "example").unwrap();
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_patch_that_would_break_the_starter_stops_creation() {
        let root = scratch("patched-starter");
        let patcher = root.join("patcher");
        fs::create_dir_all(patcher.join("patches/demo/stats")).unwrap();
        fs::write(
            patcher.join(MANIFEST),
            "{id:'patcher',name:'Patcher',dependencies:['demo']}",
        )
        .unwrap();
        fs::write(patcher.join("patches/demo/stats/example.json5"), "{max:0}").unwrap();
        let mut editor = Editor::new(Project::scan(&root));
        let error = editor
            .create("demo", DefKind::Stats, "example")
            .unwrap_err();
        assert!(error.contains("max"), "{error}");
        assert!(!root.join("demo/stats/example.json5").exists());
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn starters_only_use_their_own_mod_and_declared_dependencies() {
        let root = scratch("starter-refs");
        let other = root.join("another");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join(MANIFEST), "{id:'another',name:'Another'}").unwrap();
        let mut editor = Editor::new(Project::scan(&root));
        editor.create_image("another", "outside", 1).unwrap();
        fs::copy(
            other.join("images/outside.png"),
            other.join("images/Export.png"),
        )
        .unwrap();
        editor
            .create("another", DefKind::Textures, "stone")
            .unwrap();
        editor.create("another", DefKind::Models, "cube").unwrap();
        editor.create("another", DefKind::Blocks, "stone").unwrap();
        assert!(editor.create("demo", DefKind::Features, "example").is_err());
        assert!(editor.create("demo", DefKind::Textures, "example").is_err());
        fs::write(
            root.join("demo").join(MANIFEST),
            "{id:'demo',name:'Demo',dependencies:['another']}",
        )
        .unwrap();
        editor.rescan();
        let file = editor
            .create("demo", DefKind::Textures, "borrowed")
            .unwrap();
        assert!(editor.docs[&file].text().contains("another:outside"));
        let feature = editor.create("demo", DefKind::Features, "example").unwrap();
        assert!(editor.docs[&feature].text().contains("another:stone"));
        editor.create_image("demo", "mine", 1).unwrap();
        let file = editor.create("demo", DefKind::Textures, "own").unwrap();
        assert!(editor.docs[&file].text().contains("mine"));
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_model_patch_can_change_a_fallback_without_affecting_the_block() {
        let root = scratch("patched-model");
        fs::remove_file(root.join("demo/materials/rock.json5")).unwrap();
        let mut editor = Editor::new(Project::scan(&root));
        editor.create_image("demo", "surface", 1).unwrap();
        editor.create("demo", DefKind::Textures, "surface").unwrap();
        let models = root.join("demo/models");
        fs::create_dir_all(&models).unwrap();
        fs::copy(
            defaria_core::content::assets_dir()
                .join(defaria_core::content::TEST_MODS_DIR)
                .join("fixture/models/cube.json5"),
            models.join("cube.json5"),
        )
        .unwrap();
        let patcher = root.join("patcher");
        fs::create_dir_all(patcher.join("patches/demo/models")).unwrap();
        fs::write(
            patcher.join(MANIFEST),
            "{id:'patcher',name:'Patcher',dependencies:['demo']}",
        )
        .unwrap();
        fs::write(
            patcher.join("patches/demo/models/cube.json5"),
            "{slots:{up:'all'}}",
        )
        .unwrap();
        editor.rescan();
        editor.create("demo", DefKind::Blocks, "example").unwrap();
        editor.create("demo", DefKind::Shapes, "slab").unwrap();
        let errors = crate::check::check(&editor.project, &[]);
        assert!(errors.is_empty(), "{errors:#?}");
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_recipe_does_not_depend_on_another_mod_patching_in_an_item() {
        let root = scratch("patched-item");
        let mut editor = Editor::new(Project::scan(&root));
        editor.create_image("demo", "surface", 1).unwrap();
        editor.create("demo", DefKind::Textures, "surface").unwrap();
        editor.create("demo", DefKind::Models, "cube").unwrap();
        let block = editor.create("demo", DefKind::Blocks, "stone").unwrap();
        editor.set(&parse_path("item"), Json::Bool(false)).unwrap();
        editor.save(&block).unwrap();
        let patcher = root.join("patcher");
        fs::create_dir_all(patcher.join("patches/demo/blocks")).unwrap();
        fs::write(
            patcher.join(MANIFEST),
            "{id:'patcher',name:'Patcher',dependencies:['demo']}",
        )
        .unwrap();
        fs::write(
            patcher.join("patches/demo/blocks/stone.json5"),
            "{item:true}",
        )
        .unwrap();
        editor.rescan();
        assert!(
            crate::check::load(&editor.project, &[])
                .items
                .iter()
                .any(|i| i.id == "demo:stone")
        );
        assert!(editor.create("demo", DefKind::Recipes, "example").is_err());
        editor.create("demo", DefKind::Items, "real").unwrap();
        let file = editor.create("demo", DefKind::Recipes, "example").unwrap();
        assert!(editor.docs[&file].text().contains("real"));
        editor.open(&block).unwrap();
        editor.set(&parse_path("item"), Json::Bool(true)).unwrap();
        editor.save(&block).unwrap();
        fs::write(
            patcher.join("patches/demo/blocks/stone.json5"),
            "{item:false}",
        )
        .unwrap();
        let file = editor.create("demo", DefKind::Recipes, "second").unwrap();
        assert!(editor.docs[&file].text().contains("real"));
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_reaction_needs_an_unused_pair_of_fluids() {
        let root = test_mods("reaction-template");
        // Start with just the two fluids that already react.
        let oil = root.join("fixture/blocks/oil.json5");
        let third = fs::read(&oil).unwrap();
        fs::remove_file(&oil).unwrap();
        let mut editor = Editor::new(Project::scan(&root));
        let error = editor
            .create("fixture", DefKind::Reactions, "example")
            .unwrap_err();
        assert!(error.contains("two fluids"), "{error}");
        assert!(!root.join("fixture/reactions/example.json5").exists());

        // A dependent mod takes the first available pair. One remains.
        fs::write(oil, third).unwrap();
        let extra = root.join("extra");
        fs::create_dir_all(extra.join("reactions")).unwrap();
        fs::write(
            extra.join(MANIFEST),
            "{id:'extra',name:'Extra',dependencies:['fixture']}",
        )
        .unwrap();
        fs::write(
            extra.join("reactions/first.json5"),
            "{fluid:'fixture:oil',with:'fixture:lava',makes:'fixture:stone',at_least:1,uses:1}",
        )
        .unwrap();
        editor.rescan();
        let file = editor
            .create("fixture", DefKind::Reactions, "example")
            .unwrap();
        assert!(editor.docs[&file].text().contains("water"));
        let errors = crate::check::check(&editor.project, &[]);
        assert!(errors.is_empty(), "{errors:#?}");
        fs::remove_dir_all(root).unwrap();
    }

    /// A copy of the test mods, for tests that rename and save.
    fn test_mods(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("defaria-editor-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mods = defaria_core::content::assets_dir().join(defaria_core::content::TEST_MODS_DIR);
        crate::headless::copy_folder(&mods, &root).unwrap();
        root
    }

    /// Renaming a definition renames its file and every reference to it,
    /// and the mods still load.
    #[test]
    fn renaming_follows_references() {
        let root = test_mods("rename");
        let mut editor = Editor::new(Project::scan(&root));
        let cube = FileRef::new("fixture", "models/cube.json5");
        editor.open(&cube).unwrap();
        let original = fs::read_to_string(root.join("fixture/blocks/cobblestone.json5")).unwrap();
        let renamed = editor.rename(&cube, "block").unwrap();
        assert_eq!(renamed, FileRef::new("fixture", "models/block.json5"));
        assert!(!root.join("fixture/models/cube.json5").exists());
        assert_eq!(editor.open, Some(renamed));
        let stone = fs::read_to_string(root.join("fixture/blocks/cobblestone.json5")).unwrap();
        assert_eq!(
            stone,
            original.replace("model: \"cube\"", "model: \"block\"")
        );
        assert!(stone.contains("model: \"block\""), "{stone}");
        let errors = crate::check::check(&editor.project, &[]);
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            editor
                .rename(&FileRef::new("fixture", "models/block.json5"), "cross")
                .is_err()
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// Renaming a block renames it in the ids of the blocks shapes make of
    /// it (`slab(stone)`), and renaming a shape does too.
    #[test]
    fn renaming_follows_shaped_blocks() {
        let root = test_mods("rename-shaped");
        let mut editor = Editor::new(Project::scan(&root));
        // The kit's history names stone in an item field (a block's item),
        // in a value it no longer has.
        let kit_file = FileRef::new("fixture", "kits/kit.json5");
        editor.open(&kit_file).unwrap();
        editor
            .set(&parse_path(".hotbar[5].item"), Json::String("stone".into()))
            .unwrap();
        editor
            .set(&parse_path(".hotbar[5].item"), Json::String("log".into()))
            .unwrap();
        editor.save(&kit_file).unwrap();
        let stone = FileRef::new("fixture", "blocks/stone.json5");
        editor.rename(&stone, "rock").unwrap();
        editor.open(&kit_file).unwrap();
        // The kit named stone twice: neither rewrite is a step to undo,
        // only the two sets before.
        assert!(editor.undo() && editor.undo() && !editor.undo());
        editor.redo();
        editor.redo();
        while editor.undo() {
            let value = editor.docs[&kit_file].value.clone().unwrap();
            let text = crate::write::to_json5(&value);
            assert!(
                !text.contains("\"stone\"") && !text.contains("(stone)"),
                "{text}"
            );
        }
        let slab = FileRef::new("fixture", "shapes/slab.json5");
        editor.rename(&slab, "half").unwrap();
        let kit = fs::read_to_string(root.join("fixture/kits/kit.json5")).unwrap();
        assert!(kit.contains("item: \"half(rock)\""), "{kit}");
        let errors = crate::check::check(&editor.project, &[]);
        assert!(errors.is_empty(), "{errors:#?}");
        fs::remove_dir_all(root).unwrap();
    }

    /// A rename that would rewrite a file with a draft is refused before
    /// anything moves.
    #[test]
    fn renaming_waits_for_drafts() {
        let root = test_mods("rename-draft");
        let mut editor = Editor::new(Project::scan(&root));
        let cobblestone = FileRef::new("fixture", "blocks/cobblestone.json5");
        editor.open(&cobblestone).unwrap();
        editor
            .docs
            .get_mut(&cobblestone)
            .unwrap()
            .type_json("{".into(), 0.0);
        let cube = FileRef::new("fixture", "models/cube.json5");
        assert!(editor.rename(&cube, "block").is_err());
        assert!(root.join("fixture/models/cube.json5").is_file());
        assert!(!root.join("fixture/models/block.json5").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn completing_a_redone_draft_respects_renames_and_new_edits() {
        let root = test_mods("rename-redo");
        let mut editor = Editor::new(Project::scan(&root));
        let rock = FileRef::new("fixture", "blocks/cobblestone.json5");
        editor.open(&rock).unwrap();
        let doc = editor.current().unwrap();
        let original = "{model:'cube', /* keep */ name:'New'";
        doc.type_json(original.into(), 0.0);
        assert!(doc.undo());
        editor
            .rename(&FileRef::new("fixture", "models/cube.json5"), "block")
            .unwrap();
        let doc = editor.current().unwrap();
        assert!(doc.redo());
        let mut duplicate = doc.clone();
        duplicate.type_json("{name:'A', name:'B', model:'cube'}".into(), 1.0);
        assert!(duplicate.has_draft());
        duplicate.type_json("{name:'B', model:'cube'}".into(), 2.0);
        assert_eq!(duplicate.text(), r#"{name:'B', model:"block"}"#);
        let mut alternate = doc.clone();
        doc.type_json(doc.text() + "}", 1.0);
        assert_eq!(doc.text(), r#"{model:"block", /* keep */ name:'New'}"#);
        alternate.type_json(alternate.text().replace("cube", "other") + "}", 1.0);
        assert_eq!(alternate.text(), original.replace("cube", "other") + "}");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_renamed_reference_can_move_while_the_draft_is_incomplete() {
        let root = test_mods("rename-moved-draft");
        let mut editor = Editor::new(Project::scan(&root));
        let texture = FileRef::new("fixture", "textures/axe.json5");
        editor.open(&texture).unwrap();
        let doc = editor.current().unwrap();
        doc.type_json(
            "{layers:[{image:'axe_head'},{image:'axe_handle'}]".into(),
            0.0,
        );
        assert!(doc.undo());
        editor
            .rename(
                &FileRef::new("fixture", "images/items/axe_handle.png"),
                "items/grip",
            )
            .unwrap();
        let doc = editor.current().unwrap();
        assert!(doc.redo());
        doc.type_json(doc.text() + "}", 1.0);
        assert_eq!(
            doc.text(),
            r#"{layers:[{image:'axe_head'},{image:"grip"}]}"#
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_failed_layout_edit_rolls_back_without_moving_files() {
        let root = test_mods("rename-duplicate");
        let mut editor = Editor::new(Project::scan(&root));
        let rock = FileRef::new("fixture", "blocks/cobblestone.json5");
        let cube = FileRef::new("fixture", "models/cube.json5");
        let original = "{name:'A', /* keep */ name:'B',model:'cube'}";
        fs::write(editor.project.path_of(&rock), original).unwrap();
        editor.open(&rock).unwrap();
        let before = editor.docs[&rock].value.clone();
        assert!(
            editor
                .set(&parse_path("name"), Json::String("C".into()))
                .is_err()
        );
        assert!(editor.rename(&cube, "block").is_err());
        assert!(editor.project.path_of(&cube).is_file());
        assert_eq!(
            fs::read_to_string(editor.project.path_of(&rock)).unwrap(),
            original
        );
        let doc = &editor.docs[&rock];
        assert!(!doc.dirty() && !doc.can_undo());
        assert_eq!(doc.value, before);
        assert_eq!(doc.text(), original);
        editor
            .current()
            .unwrap()
            .type_json("{name:'B',model:'cube'}".into(), 1.0);
        editor.save(&rock).unwrap();
        let error = editor.rename(&cube, "block").unwrap_err();
        assert!(
            error.contains("undo history") && error.contains("reopen"),
            "{error}"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn fixing_a_draft_key_collision_keeps_the_rename_pending() {
        let root = test_mods("rename-draft-key");
        let mut editor = Editor::new(Project::scan(&root));
        let ration = FileRef::new("fixture", "items/ration.json5");
        editor.open(&ration).unwrap();
        let doc = editor.current().unwrap();
        let both = "{food:{feeds:{hunger:1, /* new */ appetite:2}}}";
        doc.type_json(both[..both.len() - 1].into(), 0.0);
        assert!(doc.undo());
        editor
            .rename(&FileRef::new("fixture", "stats/hunger.json5"), "appetite")
            .unwrap();
        assert!(editor.redo());
        editor.current().unwrap().type_json(both.into(), 1.0);
        assert_eq!(editor.docs[&ration].text(), both);
        assert!(editor.save(&ration).is_err());
        let doc = editor.current().unwrap();
        doc.type_json(both.replace("appetite:2", ""), 2.0);
        assert_eq!(doc.text(), "{food:{feeds:{appetite:1, /* new */ }}}");
        fs::remove_dir_all(root).unwrap();
    }

    /// Renaming a stat renames it where a food feeds it, which names it
    /// by a key, not a value.
    #[test]
    fn renaming_a_stat_renames_what_feeds_it() {
        let root = test_mods("rename-stat");
        let mut editor = Editor::new(Project::scan(&root));
        let hunger = FileRef::new("fixture", "stats/hunger.json5");
        let index = crate::refs::RefIndex::build(&editor.project, &editor.docs);
        assert!(
            index.uses[&hunger]
                .iter()
                .any(|u| u.file == FileRef::new("fixture", "items/ration.json5") && u.key),
            "{:#?}",
            index.uses.get(&hunger)
        );
        // Not to the engine's own stat, and not onto a key the food has;
        // nor is a new stat made with its name.
        assert!(editor.rename(&hunger, "health").is_err());
        assert!(editor.create("fixture", DefKind::Stats, "health").is_err());
        let ration_file = FileRef::new("fixture", "items/ration.json5");
        editor.open(&ration_file).unwrap();
        editor
            .set(&parse_path(".food.feeds.thirst"), Json::parse("5").unwrap())
            .unwrap();
        editor.save(&ration_file).unwrap();
        assert!(editor.rename(&hunger, "thirst").is_err());
        assert!(root.join("fixture/stats/hunger.json5").is_file());
        assert!(!root.join("fixture/stats/thirst.json5").exists());
        editor.undo();
        editor.save(&ration_file).unwrap();
        // A file whose history names it, though it no longer does: its
        // undo comes back renamed too.
        let tuft = FileRef::new("fixture", "items/tuft.json5");
        editor.open(&tuft).unwrap();
        editor
            .set(
                &parse_path(".food"),
                Json::parse("{ feeds: { hunger: 2 } }").unwrap(),
            )
            .unwrap();
        editor.remove(&parse_path(".food")).unwrap();
        editor.save(&tuft).unwrap();
        editor.rename(&hunger, "appetite").unwrap();
        editor.open(&tuft).unwrap();
        assert!(editor.undo());
        let fed = editor.docs[&tuft]
            .value
            .as_ref()
            .unwrap()
            .at(&parse_path(".food.feeds.appetite"));
        assert!(fed.is_some(), "{:?}", editor.docs[&tuft].value);
        // The ration's own history (the rename's rewrite, and before it)
        // names appetite as well.
        editor.open(&ration_file).unwrap();
        while editor.undo() {
            let value = editor.docs[&ration_file].value.clone().unwrap();
            assert!(
                value.at(&parse_path(".food.feeds.hunger")).is_none(),
                "{value:?}"
            );
        }
        let ration = fs::read_to_string(root.join("fixture/items/ration.json5")).unwrap();
        assert!(ration.contains("appetite: 30"), "{ration}");
        let errors = crate::check::check(&editor.project, &[]);
        assert!(errors.is_empty(), "{errors:#?}");
        fs::remove_dir_all(root).unwrap();
    }

    /// Another mod's patch of a definition moves with it when it's
    /// renamed, and references in patches are followed (bare ids the
    /// patched mod's).
    #[test]
    fn renaming_follows_other_mods_patches() {
        let root = test_mods("rename-patched");
        let patcher = root.join("patcher");
        fs::create_dir_all(patcher.join("patches/fixture/blocks")).unwrap();
        fs::write(
            patcher.join("mod.json5"),
            r#"{ id: "patcher", name: "Patcher", dependencies: ["fixture"] }"#,
        )
        .unwrap();
        fs::write(
            patcher.join("patches/fixture/blocks/stone.json5"),
            r#"{ model: "cube", hardness: 9 }"#,
        )
        .unwrap();
        let mut editor = Editor::new(Project::scan(&root));
        assert!(crate::check::check(&editor.project, &[]).is_empty());
        editor
            .rename(&FileRef::new("fixture", "blocks/stone.json5"), "rock")
            .unwrap();
        assert!(!patcher.join("patches/fixture/blocks/stone.json5").exists());
        assert!(patcher.join("patches/fixture/blocks/rock.json5").is_file());
        editor
            .rename(&FileRef::new("fixture", "models/cube.json5"), "block")
            .unwrap();
        let patch = fs::read_to_string(patcher.join("patches/fixture/blocks/rock.json5")).unwrap();
        assert!(patch.contains("model: \"block\""), "{patch}");
        // Its history, kept by the editor, doesn't name cube either.
        let patch_file = FileRef::new("patcher", "patches/fixture/blocks/rock.json5");
        let history = &editor.docs[&patch_file];
        assert!(!history.can_undo(), "the rewrite isn't a step of its own");
        let errors = crate::check::check(&editor.project, &[]);
        assert!(errors.is_empty(), "{errors:#?}");
        fs::remove_dir_all(root).unwrap();
    }

    /// Another mod's file at the same path names its own mod's things:
    /// renaming one mod's block leaves the other's history as it was.
    #[test]
    fn renaming_leaves_other_mods_names_alone() {
        let root = test_mods("rename-other-mod");
        let zzz = root.join("zzz");
        fs::create_dir_all(zzz.join("blocks")).unwrap();
        fs::create_dir_all(zzz.join("kits")).unwrap();
        fs::write(zzz.join("mod.json5"), r#"{ id: "zzz", name: "Zzz" }"#).unwrap();
        fs::write(
            zzz.join("blocks/stone.json5"),
            r#"{ model: "fixture:cube", textures: { all: { texture: "fixture:stone" } } }"#,
        )
        .unwrap();
        fs::write(
            zzz.join("kits/kit.json5"),
            r#"{ hotbar: [{ item: "stone", count: 1 }] }"#,
        )
        .unwrap();
        let mut editor = Editor::new(Project::scan(&root));
        editor
            .open(&FileRef::new("fixture", "kits/kit.json5"))
            .unwrap();
        let theirs = FileRef::new("zzz", "kits/kit.json5");
        editor.open(&theirs).unwrap();
        editor
            .set(&parse_path(".hotbar[0].count"), Json::parse("2").unwrap())
            .unwrap();
        editor.save(&theirs).unwrap();
        editor
            .rename(&FileRef::new("fixture", "blocks/stone.json5"), "rock")
            .unwrap();
        editor.open(&theirs).unwrap();
        assert!(editor.undo());
        let item = editor.docs[&theirs]
            .value
            .as_ref()
            .unwrap()
            .at(&parse_path(".hotbar[0].item"));
        assert_eq!(item, Some(&Json::String("stone".into())));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn folders_organize_files_without_changing_ids() {
        let root = test_mods("move-same-id");
        let mut editor = Editor::new(Project::scan(&root));
        let cube = FileRef::new("fixture", "models/cube.json5");
        let path = root.join("fixture/blocks/cobblestone.json5");
        let before = fs::read(&path).unwrap();
        let moved = editor.rename(&cube, "nested/cube").unwrap();
        assert_eq!(moved.name(), "cube");
        assert_eq!(fs::read(path).unwrap(), before);
        assert!(
            editor
                .create("fixture", DefKind::Models, "other/cube")
                .is_err()
        );
        assert!(editor.rename(&moved, "nested/cross").is_err());
        assert!(crate::check::check(&editor.project, &[]).is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    /// Renaming into a folder that isn't there yet makes it; a rename
    /// that can't move the file changes nothing else.
    #[test]
    fn renaming_into_a_folder() {
        let root = test_mods("rename-folder");
        let mut editor = Editor::new(Project::scan(&root));
        let cube = FileRef::new("fixture", "models/cube.json5");
        editor.rename(&cube, "sub/block").unwrap();
        assert!(root.join("fixture/models/sub/block.json5").is_file());
        let errors = crate::check::check(&editor.project, &[]);
        assert!(errors.is_empty(), "{errors:#?}");
        let before = fs::read_to_string(root.join("fixture/blocks/cobblestone.json5")).unwrap();
        // A file where the folder would go.
        fs::write(root.join("fixture/models/blocked"), "").unwrap();
        let block = FileRef::new("fixture", "models/sub/block.json5");
        assert!(editor.rename(&block, "blocked/block").is_err());
        let after = fs::read_to_string(root.join("fixture/blocks/cobblestone.json5")).unwrap();
        assert_eq!(before, after);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn images_are_made_painted_saved_and_undone() {
        use crate::image::Ink;

        let root = scratch("image");
        let mut editor = Editor::new(Project::scan(&root));
        let file = editor.create_image("demo", "ore", 2).unwrap();
        assert_eq!(editor.open, Some(file.clone()));
        let image = editor.current_image().unwrap();
        image.checkpoint();
        image.paint(3, 20, Ink::Level(5));
        editor.image_changed();
        assert!(editor.is_dirty(&file));
        editor.save(&file).unwrap();
        assert!(!editor.any_dirty());
        let saved = ImageDoc::read(
            file.clone(),
            fs::read(root.join("demo/images/ore.png")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            (saved.frames(), saved.get(3, 20)),
            (2, Ink::Level(5).rgba())
        );
        assert!(editor.undo());
        assert_eq!(
            editor.current_image().unwrap().get(3, 20),
            Ink::Clear.rgba()
        );
        assert!(editor.is_dirty(&file));
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    /// An image saved elsewhere (Aseprite) reloads, unless it has
    /// changes of its own, which a deleted file keeps too; the editor's
    /// own save of it isn't a change made elsewhere.
    #[test]
    fn images_changed_on_disk_reload_unless_edited() {
        use crate::image::{ImageDoc, Ink};

        let root = scratch("image-reload");
        let mut editor = Editor::new(Project::scan(&root));
        let file = editor.create_image("demo", "ore", 1).unwrap();
        assert!(!editor.rescan());
        // Painted elsewhere.
        let mut elsewhere = ImageDoc::blank(file.clone(), 1);
        elsewhere.paint(1, 1, Ink::Level(5));
        fs::write(editor.project.path_of(&file), elsewhere.png()).unwrap();
        assert!(editor.rescan());
        assert_eq!(editor.images[&file].get(1, 1), Ink::Level(5).rgba());
        // Painted here, then again elsewhere: what's here stays.
        let image = editor.current_image().unwrap();
        image.checkpoint();
        image.paint(2, 2, Ink::Level(1));
        elsewhere.paint(3, 3, Ink::Level(2));
        fs::write(editor.project.path_of(&file), elsewhere.png()).unwrap();
        editor.rescan();
        assert_eq!(editor.images[&file].get(2, 2), Ink::Level(1).rgba());
        assert!(editor.images[&file].dirty());
        assert!(editor.conflicts.contains_key(&file));
        fs::write(editor.project.path_of(&file), b"invalid").unwrap();
        assert!(editor.reload(&file).is_err());
        assert!(editor.conflicts.contains_key(&file));
        assert_eq!(editor.images[&file].get(2, 2), Ink::Level(1).rgba());
        fs::write(editor.project.path_of(&file), elsewhere.png()).unwrap();
        editor.reload(&file).unwrap();
        assert!(!editor.is_dirty(&file));
        assert_eq!(editor.images[&file].get(3, 3), Ink::Level(2).rgba());
        editor.current_image().unwrap().paint(2, 2, Ink::Level(1));
        elsewhere.paint(4, 3, Ink::Level(3));
        fs::write(editor.project.path_of(&file), elsewhere.png()).unwrap();
        assert!(editor.save(&file).is_err());
        assert!(editor.conflicts.contains_key(&file));
        editor.keep(&file).unwrap();
        assert!(!editor.rescan());
        // Deleted elsewhere with changes: they stay.
        let image = editor.current_image().unwrap();
        image.checkpoint();
        image.paint(4, 4, Ink::Level(1));
        fs::remove_file(editor.project.path_of(&file)).unwrap();
        editor.rescan();
        assert!(editor.images[&file].dirty());
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn scripts_are_made_edited_saved_and_undone() {
        let root = scratch("script");
        let mut editor = Editor::new(Project::scan(&root));
        let file = editor.create_script("demo", "lamp").unwrap();
        assert_eq!(file, FileRef::new("demo", "scripts/lamp.luau"));
        let script = editor.current_script().unwrap();
        assert!(
            script.text.contains("function on_use(block, player)")
                && hook::MAIN.iter().all(|hook| script.text.contains(hook)),
            "{}",
            script.text
        );
        let before = script.text.clone();
        script.text.push_str("-- more\n");
        script.changed_from(before, 0.0);
        assert!(editor.any_dirty());
        assert_eq!(editor.unsaved().len(), 1);
        editor.save(&file).unwrap();
        assert!(
            fs::read_to_string(root.join("demo/scripts/lamp.luau"))
                .unwrap()
                .ends_with("-- more\n")
        );
        assert!(editor.undo());
        assert!(editor.is_dirty(&file));
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    /// A script changed elsewhere reloads unless it has changes of its
    /// own; the editor's own save of it isn't a change made elsewhere.
    #[test]
    fn scripts_changed_on_disk_reload_unless_edited() {
        let root = scratch("script-reload");
        let mut editor = Editor::new(Project::scan(&root));
        let file = editor.create_script("demo", "timer").unwrap();
        assert!(!editor.rescan());
        fs::write(editor.project.path_of(&file), "-- from elsewhere\n").unwrap();
        assert!(editor.rescan());
        assert_eq!(editor.scripts[&file].text, "-- from elsewhere\n");
        editor
            .current_script()
            .unwrap()
            .set_text("-- mine\n".into());
        fs::write(editor.project.path_of(&file), "-- again\n").unwrap();
        editor.rescan();
        assert_eq!(editor.scripts[&file].text, "-- mine\n");
        assert!(editor.conflicts.contains_key(&file));
        editor.reload(&file).unwrap();
        assert_eq!(editor.scripts[&file].text, "-- again\n");
        assert!(!editor.is_dirty(&file));
        assert!(editor.undo());
        fs::write(editor.project.path_of(&file), "-- third\n").unwrap();
        assert!(editor.save(&file).is_err());
        assert!(editor.conflicts.contains_key(&file));
        editor.keep(&file).unwrap();
        assert!(!editor.rescan());
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn files_changed_on_disk_reload_unless_edited() {
        let root = scratch("reload");
        let mut editor = Editor::new(Project::scan(&root));
        let rock = FileRef::new("demo", "materials/rock.json5");
        editor.open(&rock).unwrap();
        let path = root.join("demo/materials/rock.json5");
        fs::write(
            &path,
            "{ name: \"Changed\", palette: [], hardness: 1, weight: 2 }",
        )
        .unwrap();
        assert!(editor.rescan());
        let name = |editor: &mut Editor| {
            editor
                .current()
                .unwrap()
                .value
                .as_ref()
                .unwrap()
                .get("name")
                .cloned()
        };
        assert_eq!(name(&mut editor), Some(Json::String("Changed".into())));
        editor
            .set(&parse_path("name"), Json::String("Mine".into()))
            .unwrap();
        fs::write(
            &path,
            "{ name: \"Again\", palette: [], hardness: 1, weight: 2 }",
        )
        .unwrap();
        editor.rescan();
        assert_eq!(name(&mut editor), Some(Json::String("Mine".into())));
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    /// A file that isn't open changing on disk is a change too, so the
    /// check runs again.
    #[test]
    fn files_not_open_changing_on_disk_are_noticed() {
        let root = scratch("closed");
        let mut editor = Editor::new(Project::scan(&root));
        assert!(!editor.rescan());
        let generation = editor.generation;
        fs::write(root.join("demo/materials/rock.json5"), "{ modle: 1 }").unwrap();
        assert!(editor.rescan());
        assert!(editor.generation > generation);
        // The same size, only later.
        let path = root.join("demo/materials/rock.json5");
        fs::write(&path, "{ modle: 2 }").unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert!(editor.rescan());
        // The editor's own save isn't a change made elsewhere.
        let rock = FileRef::new("demo", "materials/rock.json5");
        editor.open(&rock).unwrap();
        editor
            .set(&parse_path("modle"), Json::parse("3").unwrap())
            .unwrap();
        editor.save(&rock).unwrap();
        assert!(!editor.rescan());
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    /// JSON5 typed that doesn't read is kept as a draft: unsaved, checked
    /// in place of the file, not saved, and gone on undo.
    #[test]
    fn a_draft_that_doesnt_read_is_kept_until_fixed() {
        let root = scratch("draft");
        let mut editor = Editor::new(Project::scan(&root));
        let rock = FileRef::new("demo", "materials/rock.json5");
        editor.open(&rock).unwrap();
        editor
            .set(&parse_path("name"), Json::String("Stone".into()))
            .unwrap();
        let doc = editor.docs.get_mut(&rock).unwrap();
        doc.type_json("{ name: ".into(), 0.0);
        assert!(doc.dirty());
        assert_eq!(
            editor.unsaved(),
            vec![(rock.clone(), "{ name: ".to_string())]
        );
        assert!(editor.save(&rock).is_err());
        let doc = &editor.docs[&rock];
        assert!(doc.can_undo() && !doc.can_redo());
        assert!(editor.set(&parse_path("name"), Json::Null).is_err());
        // Undo throws away the draft alone, then undoes the edit before it.
        assert!(editor.undo());
        let doc = &editor.docs[&rock];
        assert_eq!(doc.current.draft, None);
        assert_eq!(
            doc.value.as_ref().unwrap().get("name"),
            Some(&Json::String("Stone".into()))
        );
        assert!(editor.undo());
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    /// Saving everything saves every file that can be, though one with a
    /// draft can't be.
    #[test]
    fn saving_all_saves_past_a_draft() {
        let root = scratch("save-all");
        fs::write(
            root.join("demo/materials/sand.json5"),
            "{ name: \"Sand\", palette: [\"#000\"], hardness: 1, weight: 2 }",
        )
        .unwrap();
        let mut editor = Editor::new(Project::scan(&root));
        let rock = FileRef::new("demo", "materials/rock.json5");
        let sand = FileRef::new("demo", "materials/sand.json5");
        editor.open(&rock).unwrap();
        editor
            .docs
            .get_mut(&rock)
            .unwrap()
            .type_json("{".into(), 0.0);
        editor.open(&sand).unwrap();
        editor
            .set(&parse_path("hardness"), Json::parse("9").unwrap())
            .unwrap();
        assert!(editor.save_all().is_err());
        let saved = fs::read_to_string(root.join("demo/materials/sand.json5")).unwrap();
        assert!(saved.contains("hardness: 9"), "{saved}");
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    /// Redo brings back a draft undo threw away; Revert is a step undo
    /// takes back.
    #[test]
    fn redo_brings_back_a_draft_and_undo_a_revert() {
        let root = scratch("redo-draft");
        let mut editor = Editor::new(Project::scan(&root));
        let rock = FileRef::new("demo", "materials/rock.json5");
        editor.open(&rock).unwrap();
        editor
            .set(&parse_path("name"), Json::String("Stone".into()))
            .unwrap();
        editor
            .docs
            .get_mut(&rock)
            .unwrap()
            .type_json("{ name:".into(), 0.0);
        assert!(editor.undo());
        assert!(editor.docs[&rock].can_redo());
        assert!(editor.redo());
        assert_eq!(editor.docs[&rock].current.draft.as_deref(), Some("{ name:"));
        let doc = editor.docs.get_mut(&rock).unwrap();
        doc.revert();
        assert_eq!(doc.current.draft, None);
        assert!(!doc.dirty());
        assert!(doc.undo());
        assert_eq!(doc.text(), "{ name:");
        assert_eq!(
            doc.value.as_ref().unwrap().get("name"),
            Some(&Json::String("Stone".into()))
        );
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn saving_checks_before_the_next_scan_and_keep_only_resolves_one_version() {
        let root = scratch("conflict");
        let mut editor = Editor::new(Project::scan(&root));
        let rock = FileRef::new("demo", "materials/rock.json5");
        editor.open(&rock).unwrap();
        editor
            .set(&parse_path("name"), Json::String("Mine".into()))
            .unwrap();
        let other = editor.create_script("demo", "timer").unwrap();
        editor
            .current_script()
            .unwrap()
            .set_text("-- changed".into());
        let path = editor.project.path_of(&rock);
        fs::write(&path, "// Changed outside\n{}").unwrap();
        assert!(editor.save_all().is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "// Changed outside\n{}");
        assert!(!editor.is_dirty(&other));
        assert!(editor.conflicts.contains_key(&rock));
        fs::write(&path, "// Changed again\n{}").unwrap();
        editor.rescan();
        assert!(editor.save(&rock).is_err());
        assert!(editor.keep(&rock).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "// Changed again\n{}");
        editor.keep(&rock).unwrap();
        assert!(!editor.any_dirty());
        assert!(editor.conflicts.is_empty());
        assert_eq!(fs::read_to_string(path).unwrap(), editor.docs[&rock].text());
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn keep_and_recreate_does_not_replace_a_restored_original() {
        let root = scratch("restore-original");
        let mut editor = Editor::new(Project::scan(&root));
        let file = FileRef::new("demo", "materials/rock.json5");
        let path = editor.project.path_of(&file);
        editor.open(&file).unwrap();
        let original = fs::read(&path).unwrap();
        editor
            .set(&parse_path("name"), Json::String("Changed".into()))
            .unwrap();
        fs::remove_file(&path).unwrap();
        editor.rescan();
        fs::write(&path, &original).unwrap();
        assert!(editor.keep(&file).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(editor.is_dirty(&file));
        assert!(!editor.conflicts.contains_key(&file));
        editor.save(&file).unwrap();
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn recreating_restores_missing_folders_and_moving_never_clobbers() {
        let root = scratch("recreate-folder");
        let mut editor = Editor::new(Project::scan(&root));
        let script = editor.create_script("demo", "sub/timer").unwrap();
        editor.current_script().unwrap().set_text("-- mine".into());
        let path = editor.project.path_of(&script);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
        editor.rescan();
        editor.keep(&script).unwrap();
        let other = path.with_file_name("new.luau");
        fs::write(&other, "-- outside").unwrap();
        assert!(editor.rename(&script, "sub/new").is_err());
        assert_eq!(fs::read_to_string(other).unwrap(), "-- outside");
        assert_eq!(fs::read_to_string(path).unwrap(), "-- mine");
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_reference_changed_after_indexing_stops_the_move() {
        let root = test_mods("rename-after-index");
        let mut editor = Editor::new(Project::scan(&root));
        let cube = FileRef::new("fixture", "models/cube.json5");
        let rock = FileRef::new("fixture", "blocks/cobblestone.json5");
        let mut sources = BTreeMap::new();
        let index = crate::refs::RefIndex::build_with_sources(
            &editor.project,
            &editor.docs,
            |file, text| {
                sources.insert(file.clone(), text);
            },
        );
        let path = editor.project.path_of(&rock);
        fs::write(&path, "{model:'cross'}").unwrap();
        assert!(
            editor
                .rename_indexed(&cube, "other", &index, &sources)
                .is_err()
        );
        assert_eq!(fs::read_to_string(path).unwrap(), "{model:'cross'}");
        assert!(editor.project.path_of(&cube).exists());
        assert!(!root.join("fixture/models/other.json5").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rename_refuses_changes_since_indexing_and_protects_the_source() {
        let root = scratch("rename-stale");
        let mut editor = Editor::new(Project::scan(&root));
        let rock = FileRef::new("demo", "materials/rock.json5");
        let mut sources = BTreeMap::new();
        let index = crate::refs::RefIndex::build_with_sources(
            &editor.project,
            &editor.docs,
            |file, text| {
                sources.insert(file.clone(), text);
            },
        );
        let path = editor.project.path_of(&rock);
        editor.open(&rock).unwrap();
        editor
            .set(&parse_path("name"), Json::String("Mine".into()))
            .unwrap();
        fs::write(&path, "{name:'New'}").unwrap();
        assert!(
            editor
                .rename_indexed(&rock, "other", &index, &sources)
                .is_err()
        );
        assert!(editor.delete(&rock).is_err());
        assert!(editor.rename(&rock, "other").is_err());
        assert!(editor.is_dirty(&rock));
        assert_eq!(fs::read_to_string(path).unwrap(), "{name:'New'}");
        assert!(!root.join("demo/materials/other.json5").exists());
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn revert_does_not_discard_a_deleted_files_draft() {
        let root = scratch("revert-deleted");
        let mut editor = Editor::new(Project::scan(&root));
        let rock = FileRef::new("demo", "materials/rock.json5");
        editor.open(&rock).unwrap();
        editor.current().unwrap().type_json("{ oops".into(), 0.0);
        fs::write(editor.project.path_of(&rock), "{}").unwrap();
        editor.rescan();
        assert!(editor.conflicts[&rock].is_some());
        fs::remove_file(editor.project.path_of(&rock)).unwrap();
        editor.rescan();
        assert!(editor.conflicts[&rock].is_none());
        assert!(editor.reload(&rock).is_err());
        assert_eq!(editor.docs[&rock].text(), "{ oops");
        let path = editor.project.path_of(&rock);
        fs::write(&path, "{name:'Back'}").unwrap();
        assert!(editor.discard_deleted(&rock).is_err());
        assert!(editor.keep(&rock).is_err());
        assert_eq!(editor.docs[&rock].text(), "{ oops");
        editor.rescan();
        assert!(editor.conflicts[&rock].is_some());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{name:'Back'}");
        fs::remove_file(path).unwrap();
        editor.rescan();
        editor.open(&rock).unwrap();
        editor.discard_deleted(&rock).unwrap();
        assert!(editor.open.is_none() && !editor.any_dirty());
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn automatic_reload_preserves_a_reverted_file_page_draft() {
        let root = scratch("draft-rescan");
        let mut editor = Editor::new(Project::scan(&root));
        let rock = FileRef::new("demo", "materials/rock.json5");
        editor.open(&rock).unwrap();
        editor.current().unwrap().type_json("{ oops".into(), 1.0);
        editor.reload(&rock).unwrap();
        let path = editor.project.path_of(&rock);
        let changed = fs::read_to_string(&path)
            .unwrap()
            .replace("weight: 2", "weight: 9");
        fs::write(&path, &changed).unwrap();
        editor.rescan();
        assert_eq!(editor.docs[&rock].text(), changed);
        assert!(editor.undo());
        assert_eq!(editor.docs[&rock].text(), "{ oops");
        assert!(editor.save(&rock).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), changed);
        assert!(editor.redo());
        assert_eq!(editor.docs[&rock].text(), changed);
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn reload_and_revert_restore_a_draft_on_undo_even_over_broken_json() {
        let root = scratch("draft-revert");
        let mut editor = Editor::new(Project::scan(&root));
        let rock = FileRef::new("demo", "materials/rock.json5");
        editor.open(&rock).unwrap();
        let path = editor.project.path_of(&rock);
        editor.current().unwrap().type_json("{ oops".into(), 1.0);
        fs::write(path, "{ broken").unwrap();
        editor.rescan();
        assert!(editor.conflicts.contains_key(&rock));
        editor.reload(&rock).unwrap();
        assert_eq!(editor.docs[&rock].text(), "{ broken");
        assert!(!editor.any_dirty());
        assert!(editor.undo());
        assert_eq!(editor.docs[&rock].text(), "{ oops");
        assert!(editor.redo());
        assert!(!editor.any_dirty());
        assert!(editor.undo());
        editor.current().unwrap().revert();
        assert!(editor.undo());
        assert_eq!(editor.docs[&rock].text(), "{ oops");
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_conflicting_reference_stops_a_rename_before_any_file_moves() {
        let root = test_mods("rename-conflict");
        let mut editor = Editor::new(Project::scan(&root));
        let rock = FileRef::new("fixture", "blocks/cobblestone.json5");
        let cube = FileRef::new("fixture", "models/cube.json5");
        editor.open(&rock).unwrap();
        editor
            .set(&parse_path("name"), Json::String("Mine".into()))
            .unwrap();
        let path = editor.project.path_of(&rock);
        fs::write(&path, "{model:'cube'}").unwrap();
        assert!(editor.rename(&cube, "block").is_err());
        assert!(editor.project.path_of(&cube).is_file());
        assert!(!root.join("fixture/models/block.json5").exists());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{model:'cube'}");
        editor
            .set(&parse_path("model"), Json::String("cross".into()))
            .unwrap();
        assert!(editor.rename(&cube, "block").is_err());
        assert!(editor.project.path_of(&cube).is_file());
        editor
            .set(&parse_path("model"), Json::String("cube".into()))
            .unwrap();
        fs::remove_file(&path).unwrap();
        assert!(editor.rename(&cube, "block").is_err());
        assert!(editor.project.path_of(&cube).is_file());
        assert!(editor.conflicts.contains_key(&rock));
        fs::remove_dir_all(root).unwrap();
    }

    /// A file deleted on disk while it has changes stays open, with them.
    #[test]
    fn a_file_deleted_elsewhere_keeps_its_changes() {
        let root = scratch("deleted");
        let mut editor = Editor::new(Project::scan(&root));
        let rock = FileRef::new("demo", "materials/rock.json5");
        editor.open(&rock).unwrap();
        editor
            .set(&parse_path("name"), Json::String("Stone".into()))
            .unwrap();
        fs::remove_file(root.join("demo/materials/rock.json5")).unwrap();
        assert!(editor.rescan());
        assert!(editor.docs[&rock].dirty());
        assert_eq!(editor.open, Some(rock.clone()));
        assert!(editor.save(&rock).is_err());
        assert!(editor.conflicts.contains_key(&rock));
        assert!(editor.create("demo", DefKind::Materials, "rock").is_err());
        editor.keep(&rock).unwrap();
        assert!(editor.project.contains(&rock));
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    /// Typing close together in a script undoes as one step, as a form's
    /// edits do.
    #[test]
    fn script_edits_close_together_undo_as_one() {
        let mut script = ScriptDoc::read(FileRef::new("m", "scripts/s.luau"), String::new());
        for (text, time) in [("a", 0.0), ("ab", 0.2), ("abc", 0.4), ("abcd", 2.0)] {
            let before = std::mem::replace(&mut script.text, text.into());
            script.changed_from(before, time);
        }
        assert!(script.undo());
        assert_eq!(script.text, "abc");
        assert!(script.undo());
        assert_eq!(script.text, "");
        assert!(!script.undo());
    }
}
