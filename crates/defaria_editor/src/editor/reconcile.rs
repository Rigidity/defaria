//! Reapply unsaved numbers to the latest JSON5, without treating either
//! editor's comments or whitespace as disposable.

use super::{Document, Editor, FileRef, Json, Step, fs, write};

#[derive(Debug, Clone)]
pub(crate) struct NumberConflict {
    pub path: Vec<Step>,
    pub disk: Option<Json>,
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

struct Merge {
    value: Json,
    source: String,
    conflicts: Vec<NumberConflict>,
}

/// At least one side must be exactly reproducible as numeric edits.
/// Prefer the latest disk layout, or keep local raw edits when only the
/// disk side can safely be replayed.
fn merge(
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
        let mut value = target.clone();
        let mut conflicts = vec![];
        for path in paths {
            if edits.at(&path) == target.at(&path) {
                continue;
            }
            if target.at(&path) != base.at(&path) {
                conflicts.push(NumberConflict {
                    disk: disk.at(&path).cloned(),
                    path: path.clone(),
                });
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
    fn reconcile(&mut self, text: &str) -> Option<()> {
        if self.has_draft() {
            return None;
        }
        let base = Json::parse(&self.disk_text).ok()?;
        let disk = Json::parse(text).ok()?;
        let apply =
            |source: &str, value: &Json| merge(&self.disk_text, &base, source, value, text, &disk);
        let mut merged = apply(&self.current.source, self.value.as_ref().ok()?)?;
        // A later write to another field doesn't settle a prior conflict.
        for old in &self.number_conflicts {
            let path = &old.path;
            if merged.value.at(path) != disk.at(path)
                && !merged.conflicts.iter().any(|c| c.path == *path)
            {
                merged.conflicts.push(NumberConflict {
                    path: path.clone(),
                    disk: disk.at(path).cloned(),
                });
            }
        }
        // Undo and redo on the file's page mustn't restore an older copy
        // of unrelated fields. Rebase the unsaved steps too.
        for history in [&mut self.undo, &mut self.redo] {
            for step in history.iter_mut().rev() {
                if step.source == self.disk_text {
                    step.source = text.to_owned();
                    break;
                }
                let Some(next) = Json::parse(&step.source)
                    .ok()
                    .and_then(|v| apply(&step.source, &v))
                else {
                    break;
                };
                step.source = next.source;
            }
        }
        self.number_conflicts = merged.conflicts;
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
        let Some(doc) = self.docs.get_mut(file).filter(|d| d.balance_edit) else {
            return false;
        };
        let Ok(text) = fs::read_to_string(self.project.path_of(file)) else {
            return false;
        };
        if text == doc.disk_text || doc.reconcile(&text).is_none() {
            return false;
        }
        self.conflicts.remove(file);
        if !doc.number_conflicts.is_empty() {
            self.conflicts.insert(file.clone(), Some(text.into_bytes()));
        }
        true
    }

    pub(crate) fn number_conflict(&self, file: &FileRef) -> Option<&NumberConflict> {
        let doc = self.docs.get(file)?;
        if self.conflicts.get(file)?.as_deref()? != doc.disk_text.as_bytes() {
            return None;
        }
        doc.number_conflicts.first()
    }

    /// Resolve just the number shown. Neither choice writes to disk.
    pub(crate) fn resolve_number(&mut self, file: &FileRef, mine: bool) -> Result<(), String> {
        let conflict = self
            .number_conflict(file)
            .ok_or("No number to resolve")?
            .clone();
        let doc = self.docs.get_mut(file).unwrap();
        if fs::read(self.project.path_of(file)).as_deref().ok() != Some(doc.disk_text.as_bytes()) {
            return Err(format!("{file} changed again. Review it before choosing."));
        }
        if !mine {
            // Restore the disk spelling too (e.g. 2.500), unless doing so
            // would replace local comments or layout.
            let disk = Json::parse(&doc.disk_text)?;
            let here = doc.value.as_ref().map_err(Clone::clone)?;
            let replayable =
                write::patch(&doc.disk_text, &disk, here, None).as_ref() == Ok(&doc.current.source);
            doc.edit(None, |value| {
                replace(value, &conflict.path, conflict.disk.as_ref())
                    .ok_or_else(|| "This field changed. Check it again.".into())
            })?;
            if replayable
                && let Ok(source) =
                    write::patch(&doc.disk_text, &disk, doc.value.as_ref().unwrap(), None)
            {
                doc.current.source = source;
            }
        }
        doc.number_conflicts.remove(0);
        if doc.number_conflicts.is_empty() {
            self.conflicts.remove(file);
        }
        self.generation += 1;
        self.status = Some(format!("Updated {file}"));
        Ok(())
    }
}
