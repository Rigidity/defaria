//! Reapply unsaved numbers to the latest JSON5, without treating either
//! editor's comments or whitespace as disposable.

use super::{BalanceState, Document, Editor, FileRef, Json, Step, fs, write};
use crate::balance::table::same_number;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NumberConflict {
    pub path: Vec<Step>,
    pub disk: Option<Json>,
    /// An indexed number belongs to this entry, excluding the number.
    entry: Option<Json>,
}

impl NumberConflict {
    fn new(path: &[Step], disk: &Json) -> Self {
        Self {
            path: path.to_vec(),
            disk: disk.at(path).cloned(),
            entry: Self::entry(path, disk),
        }
    }

    fn entry(path: &[Step], value: &Json) -> Option<Json> {
        let index = path
            .iter()
            .position(|step| matches!(step, Step::Index(_)))?;
        if index + 1 == path.len() {
            // A positional number is the entire element.
            return None;
        }
        let mut entry = value.at(&path[..=index])?.clone();
        entry.remove(&path[index + 1..]);
        Some(entry)
    }

    pub(super) fn still_at(&self, value: &Json) -> bool {
        self.entry == Self::entry(&self.path, value)
    }

    pub(super) fn agreed(&self, file: &FileRef, value: &Json) -> bool {
        self.still_at(value)
            && same_number(file, &self.path, value.at(&self.path), self.disk.as_ref())
    }
}

/// Collect numeric leaf edits, including optional keys and new maps of
/// stats. A list entry must still be the same entry on the other side.
fn changes(
    base: Option<&Json>,
    edited: Option<&Json>,
    other: Option<&Json>,
    path: &mut Vec<Step>,
    out: &mut Vec<Vec<Step>>,
) -> Option<()> {
    if base == edited {
        return Some(());
    }
    match (base, edited, other) {
        (
            None | Some(Json::Number(_)),
            None | Some(Json::Number(_)),
            None | Some(Json::Number(_)),
        ) => {
            out.push(path.clone());
        }
        (
            Some(Json::Object(_)) | None,
            Some(Json::Object(fields)),
            Some(Json::Object(_)) | None,
        ) => {
            if base.is_some() && other.is_none() || base.is_none() && fields.is_empty() {
                return None;
            }
            let old = match base {
                Some(Json::Object(fields)) => fields.as_slice(),
                _ => &[],
            };
            let removed = old
                .iter()
                .filter(|(key, _)| edited.and_then(|v| v.get(key)).is_none());
            for (key, _) in fields.iter().chain(removed) {
                path.push(Step::Key(key.clone()));
                changes(
                    base.and_then(|v| v.get(key)),
                    edited.and_then(|v| v.get(key)),
                    other.and_then(|v| v.get(key)),
                    path,
                    out,
                )?;
                path.pop();
            }
        }
        (Some(Json::Array(before)), Some(Json::Array(after)), Some(Json::Array(theirs)))
            if before.len() == after.len() && before.len() == theirs.len() =>
        {
            for (index, (old, new)) in before.iter().zip(after).enumerate() {
                if old == new {
                    continue;
                }
                // Never apply a count to another recipe ingredient. Only
                // the edited number itself may also differ in this entry.
                path.push(Step::Index(index));
                let start = out.len();
                changes(Some(old), Some(new), Some(&theirs[index]), path, out)?;
                let mut check = theirs[index].clone();
                for leaf in &out[start..] {
                    let suffix = &leaf[path.len()..];
                    if check.at(suffix) != new.at(suffix) {
                        replace(&mut check, suffix, new.at(suffix))?;
                    }
                }
                if check != *new {
                    return None;
                }
                path.pop();
            }
        }
        _ => return None,
    }
    Some(())
}

fn replace(json: &mut Json, path: &[Step], value: Option<&Json>) -> Option<()> {
    match value {
        Some(value) => json.set(path, value.clone()).ok()?,
        None => {
            json.remove(path)?;
        }
    }
    Some(())
}

fn numeric_edits(
    base_text: &str,
    base: &Json,
    text: &str,
    edits: &Json,
    target: &Json,
) -> Option<Vec<Vec<Step>>> {
    let mut paths = vec![];
    changes(
        Some(base),
        Some(edits),
        Some(target),
        &mut vec![],
        &mut paths,
    )?;
    // Require the exact source, including key order and comments.
    let mut replayed = base.clone();
    for path in &paths {
        replace(&mut replayed, path, edits.at(path))?;
    }
    if write::patch(base_text, base, &replayed, None).ok()? != text {
        return None;
    }
    Some(paths)
}

struct Merge {
    value: Json,
    source: String,
    conflicts: Vec<NumberConflict>,
}

/// At least one side must be exactly reproducible as numeric edits.
/// Prefer the latest disk layout, or keep local raw edits when only the
/// disk side can safely be replayed.
fn merge(
    file: &FileRef,
    base_text: &str,
    base: &Json,
    local_text: &str,
    local: &Json,
    disk_text: &str,
    disk: &Json,
) -> Option<Merge> {
    let replay = |mine: bool| {
        let (edits, text, target, source) = if mine {
            (local, local_text, disk, disk_text)
        } else {
            (disk, disk_text, local, local_text)
        };
        let paths = numeric_edits(base_text, base, text, edits, target)?;
        let mut value = target.clone();
        let mut conflicts = vec![];
        for path in paths {
            // Where only one side changed, keep even a spelling change.
            if target.at(&path) != base.at(&path)
                && (same_number(file, &path, edits.at(&path), target.at(&path))
                    || same_number(file, &path, edits.at(&path), base.at(&path)))
            {
                continue;
            }
            if !same_number(file, &path, target.at(&path), base.at(&path)) {
                conflicts.push(NumberConflict::new(&path, disk));
                if !mine {
                    continue;
                }
            }
            replace(&mut value, &path, edits.at(&path))?;
        }
        let source = write::patch(source, target, &value, None).ok()?;
        Some(Merge {
            value,
            source,
            conflicts,
        })
    };
    replay(true).or_else(|| replay(false))
}

impl Document {
    /// A snapshot may be older than the last save. Its unresolved paths
    /// still need a choice against the current disk version.
    pub(super) fn refresh_conflicts(&mut self) {
        if self.current.number_conflicts.is_empty() {
            return;
        }
        if let (Ok(disk), Ok(here)) = (Json::parse(&self.disk_text), &self.value) {
            if self
                .current
                .number_conflicts
                .iter()
                .any(|c| !c.still_at(&disk))
            {
                self.current.balance = BalanceState::NeedsReview;
                self.current.number_conflicts.clear();
                return;
            }
            self.current.number_conflicts.retain_mut(|c| {
                c.disk = disk.at(&c.path).cloned();
                !c.agreed(&self.file, here)
            });
        }
    }

    pub(super) fn reconcile(&mut self, text: &str) -> Option<()> {
        if self.has_draft() || self.current.balance == BalanceState::NeedsReview {
            return None;
        }
        let base = Json::parse(&self.disk_text).ok()?;
        let disk = Json::parse(text).ok()?;
        let apply = |source: &str, value: &Json| {
            merge(
                &self.file,
                &self.disk_text,
                &base,
                source,
                value,
                text,
                &disk,
            )
        };
        let mut merged = apply(&self.current.source, self.value.as_ref().ok()?)?;
        // A later write to another field doesn't settle a prior conflict.
        for old in &self.current.number_conflicts {
            let path = &old.path;
            if !old.still_at(&merged.value) || !old.still_at(&disk) {
                return None;
            }
            let next = NumberConflict::new(path, &disk);
            if !next.agreed(&self.file, &merged.value)
                && !merged.conflicts.iter().any(|c| c.path == *path)
            {
                merged.conflicts.push(next);
            }
        }
        if merged.conflicts.iter().any(|c| !c.still_at(&merged.value)) {
            return None;
        }
        // Even a step beyond one equal to the baseline is reachable.
        // Stop history at the first step that could restore stale data.
        for history in [&mut self.undo, &mut self.redo] {
            for i in (0..history.len()).rev() {
                let step = &mut history[i];
                if step.source == self.disk_text && step.draft.is_none() {
                    step.source = text.to_owned();
                    continue;
                }
                let next = Json::parse(&step.source)
                    .ok()
                    .and_then(|v| apply(&step.source, &v))
                    .filter(|next| step.draft.is_none() && next.conflicts.is_empty());
                let Some(next) = next else {
                    history.drain(..=i);
                    break;
                };
                step.source = next.source;
            }
        }
        self.current.number_conflicts = merged.conflicts;
        self.disk_text = text.into();
        self.current.source = merged.source;
        self.value = Ok(merged.value);
        self.last_edit = None;
        Some(())
    }
}

impl Editor {
    /// Run both on scans and before encoding a save. The final byte
    /// comparison before writing is still required.
    pub(super) fn reconcile_numbers(&mut self, file: &FileRef) -> bool {
        let Some(doc) = self
            .docs
            .get_mut(file)
            .filter(|d| d.current.balance == BalanceState::Edited)
        else {
            return false;
        };
        let Ok(text) = fs::read_to_string(self.project.path_of(file)) else {
            return false;
        };
        if text == doc.disk_text || doc.reconcile(&text).is_none() {
            return false;
        }
        self.conflicts.remove(file);
        if !doc.current.number_conflicts.is_empty() {
            self.conflicts.insert(file.clone(), Some(text.into_bytes()));
        }
        true
    }

    pub(crate) fn number_conflict(&self, file: &FileRef) -> Option<&NumberConflict> {
        let doc = self.docs.get(file)?;
        if self.conflicts.get(file)?.as_deref()? != doc.disk_text.as_bytes() {
            return None;
        }
        doc.current.number_conflicts.first()
    }

    /// Resolve just the number shown. Neither choice writes to disk.
    pub(crate) fn resolve_number(&mut self, file: &FileRef, mine: bool) -> Result<(), String> {
        self.resolve_number_at(file, 0, mine)
    }

    pub(super) fn resolve_number_at(
        &mut self,
        file: &FileRef,
        index: usize,
        mine: bool,
    ) -> Result<(), String> {
        let doc = self.docs.get_mut(file).ok_or("File is closed")?;
        if !doc.dirty() {
            return Err("The file already matches disk.".into());
        }
        let conflict = doc
            .current
            .number_conflicts
            .get(index)
            .ok_or("No number to resolve")?
            .clone();
        if fs::read(self.project.path_of(file)).as_deref().ok() != Some(doc.disk_text.as_bytes()) {
            return Err(format!("{file} changed again. Review it before choosing."));
        }
        let here = doc.value.as_ref().map_err(Clone::clone)?;
        if doc.has_draft() || !conflict.still_at(here) {
            return Err(
                "The entry changed. Undo the change on the file page before choosing.".into(),
            );
        }
        if !mine {
            // Restore the disk spelling too (e.g. 2.500), unless doing so
            // would replace local comments or layout.
            let disk = Json::parse(&doc.disk_text)?;
            let replay = numeric_edits(&doc.disk_text, &disk, &doc.current.source, here, &disk);
            let path = &conflict.path;
            doc.edit(None, |value| {
                let changed =
                    || "This field changed. Check it on the file page before choosing.".to_string();
                if let Some(paths) = &replay {
                    let mut result = disk.clone();
                    for other in paths.iter().filter(|other| *other != path) {
                        replace(&mut result, other, value.at(other)).ok_or_else(changed)?;
                    }
                    *value = result;
                } else {
                    if !matches!(value.at(path), None | Some(Json::Number(_))) {
                        return Err(changed());
                    }
                    replace(value, path, conflict.disk.as_ref()).ok_or_else(changed)?;
                }
                Ok(())
            })?;
            if replay.is_some()
                && let Ok(value) = &doc.value
                && let Ok(source) = write::patch(&doc.disk_text, &disk, value, None)
            {
                doc.current.source = source;
            }
        }
        doc.current.number_conflicts.remove(index);
        if doc.current.number_conflicts.is_empty() {
            self.conflicts.remove(file);
        }
        self.generation += 1;
        self.status = Some(format!("Updated {file}"));
        Ok(())
    }
}
