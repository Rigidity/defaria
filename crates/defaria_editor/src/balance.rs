//! The balance view: every material's, tool's, machine's, item's, block's
//! and recipe's numbers side by side, to compare and change. What's in it
//! is [`table`], how it's drawn [`view`]; this is its state, and changing a
//! cell.
//!
//! A cell is the same field its file's page shows. Changing one goes
//! through [`Editor::edit_value`] into the same open document, so checks,
//! saving, and files changed elsewhere work as they do there.

mod source;
pub mod table;
pub mod view;

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};

use bevy_egui::egui::{Event, Rect};
use defaria_core::content::{Content, title_case};

use crate::{
    editor::{EditError, Editor},
    project::FileRef,
    refs::RefIndex,
    value::{Json, Step, path_text},
    write,
};
use source::Sources;
use table::{Cell, Facts, Field, Group, Place, Row, RowKey, Shown, Table};

/// The balance view's state.
#[derive(Default)]
pub struct Balance {
    group: Group,
    /// What each group's rows are filtered by.
    filters: HashMap<Group, String>,
    /// The column each group is sorted by, and whether from the most down.
    sorts: HashMap<Group, (String, bool)>,
    sources: Sources,
    table: Table,
    /// What `table` was made of beside `sources`: the generation the check
    /// was of, and the group.
    made_of: Option<(Option<u64>, Group)>,
    order: Order,
    /// The cell being typed in.
    active: Option<Active>,
    /// What was typed for it, before the frame it's first drawn on.
    held: Vec<Event>,
    /// The last thing said that's only so until it's dealt with.
    said: Option<String>,
    /// A cell to scroll to, and to point out until the next click.
    reveal: Option<Place>,
    pointed_out: Option<Place>,
    undo: Vec<Edited>,
    redo: Vec<Edited>,
    /// How wide each column is, once it's been measured.
    widths: Vec<f32>,
    /// Where the cells were last drawn, for scripts to click.
    rects: HashMap<(RowKey, String), Rect>,
}

/// The rows shown, in order. An edit doesn't move the rows of a sorted
/// table, or the one being changed would leave from under the pointer: they
/// stay until they're sorted again.
#[derive(Default)]
struct Order {
    /// The view it's of: the group, its sort and the filter.
    of: Option<(Group, Option<(String, bool)>, String)>,
    rows: Vec<RowKey>,
    /// Whether sorting again would move any.
    stale: bool,
}

/// A cell being typed in.
#[derive(Debug, Clone)]
struct Active {
    place: Place,
    field: Field,
    /// What the row and column are called.
    label: String,
    /// What was at the field's guard when typing began.
    expected: Option<Json>,
    text: String,
    began: String,
    /// Whether the text field is still to be given the keyboard.
    focus: bool,
    /// Whether it had it when it was last drawn, and is to have it again
    /// after not being drawn.
    keyboard: bool,
    refocus: bool,
    /// Whether nothing else had it either, nor was a menu open.
    alone: bool,
    /// Why what's typed wasn't taken.
    error: Option<String>,
    /// Set once the file's number isn't what it was when typing began.
    changed: bool,
    /// Set while no row has the cell: what its file says now has it in
    /// other rows, or none.
    lost: bool,
}

/// A change made here, to undo: its file's text before and after.
#[derive(Debug, Clone)]
struct Edited {
    place: Place,
    label: String,
    field: Field,
    before: String,
    after: String,
}

impl Edited {
    /// Undoes it (`back`) or does it again. The file's own history does if
    /// it's the last thing there. Otherwise, only the number is changed, and
    /// only if it's still as this left it.
    fn step(&self, editor: &mut Editor, back: bool) -> bool {
        let file = &self.place.row.file;
        editor.rescan();
        let (from, to) = if back {
            if editor.step_back(file, &self.after, &self.before) {
                return true;
            }
            (&self.after, &self.before)
        } else {
            if editor.step_forward(file, &self.before, &self.after) {
                return true;
            }
            (&self.before, &self.after)
        };
        let (Ok(from), Ok(to)) = (Json::parse(from), Json::parse(to)) else {
            return false;
        };
        let guard = self.field.guard();
        let new = to.at(&self.field.path).cloned();
        (editor.edit_value(file, &self.field.path, new, guard, from.at(guard))).is_ok()
    }
}

/// A way to go from one cell to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Down,
    Up,
    Right,
    Left,
}

impl Balance {
    pub fn group(&self) -> Group {
        self.group
    }

    /// Shows a group, once the cell being typed in is dealt with.
    pub fn show(&mut self, group: Group, editor: &mut Editor) {
        if self.commit(editor) {
            self.group = group;
        }
    }

    /// Shows only the rows of this group with all of these words.
    pub fn filter(&mut self, words: &str) {
        self.filters.insert(self.group, words.into());
    }

    fn filtered(&self) -> &str {
        self.filters.get(&self.group).map_or("", String::as_str)
    }

    /// Sorts by a column: up, then down, then as the files are.
    pub fn sort_by(&mut self, column: &str) {
        match self.sorts.get(&self.group) {
            Some((by, false)) if by == column => self.sort(Some((column, true))),
            Some((by, true)) if by == column => self.sort(None),
            _ => self.sort(Some((column, false))),
        }
    }

    pub fn sort(&mut self, by: Option<(&str, bool)>) {
        match by {
            Some((column, down)) => self.sorts.insert(self.group, (column.into(), down)),
            None => self.sorts.remove(&self.group),
        };
        self.order.of = None;
    }

    /// Makes the table again if the files, or what the loader makes of
    /// them, changed. `content` comes with the generation it's of.
    fn refresh(&mut self, editor: &Editor, content: Option<(u64, &Content)>, refs: &RefIndex) {
        let of = content.map(|(generation, _)| generation);
        let made_of = Some((of, self.group));
        if self.sources.update(editor) || self.made_of != made_of {
            self.made_of = made_of;
            self.table = table::build(
                self.group,
                &Facts {
                    sources: &self.sources,
                    refs,
                    content: content.map(|(_, content)| content),
                    current: of == Some(editor.generation),
                },
            );
            self.widths.clear();
            self.check_active();
            self.arrange();
        } else if self.order.of.as_ref() != Some(&self.view()) {
            self.arrange();
        }
    }

    fn view(&self) -> (Group, Option<(String, bool)>, String) {
        let sort = self.sorts.get(&self.group).cloned();
        (self.group, sort, self.filtered().to_lowercase())
    }

    /// Puts the rows that match the filter in order, or keeps the order
    /// they're in if it's the same view of them.
    fn arrange(&mut self) {
        let view = self.view();
        let active = self.active.as_ref().map(|active| &active.place.row);
        let words: Vec<&str> = view.2.split_whitespace().collect();
        let mut rows: Vec<&Row> = (self.table.rows.iter())
            .filter(|row| matches(row, &words) || active == Some(&row.key))
            .collect();
        if let Some((by, down)) = &view.1 {
            let column = self.table.column(by);
            rows.sort_by(|a, b| compare(a, b, column, *down));
        }
        let mut wanted: Vec<RowKey> = rows.into_iter().map(|row| row.key.clone()).collect();
        self.order.stale = false;
        if self.order.of.as_ref() == Some(&view) {
            // Those already here keep their places; new ones go last.
            let mut left: HashSet<&RowKey> = wanted.iter().collect();
            let mut kept: Vec<RowKey> = (self.order.rows.iter())
                .filter(|key| left.remove(key))
                .cloned()
                .collect();
            kept.extend(wanted.iter().filter(|key| left.contains(key)).cloned());
            self.order.stale = kept != wanted;
            wanted = kept;
        }
        self.order.rows = wanted;
        self.order.of = Some(view);
    }

    /// What's in the file where the cell being typed in was, or `None` if
    /// the file's gone or doesn't read.
    fn now_at(&self, active: &Active) -> Option<Option<&Json>> {
        let source = self.sources.files.get(&active.place.row.file)?;
        Some(source.value.as_ref().ok()?.at(active.field.guard()))
    }

    /// Keeps the cell being typed in honest as its file changes under it.
    fn check_active(&mut self) {
        self.find_active();
        let Some(active) = &self.active else {
            return;
        };
        let same = self.now_at(active) == Some(active.expected.as_ref());
        let untouched = active.text == active.began;
        let place = active.place.clone();
        if !same && untouched {
            // Nothing typed to lose: it goes on from what's there now.
            self.active = None;
            self.begin(&place);
        } else if let Some(active) = &mut self.active {
            active.changed = !same;
        }
    }

    /// Keeps the cell being typed in in a row of the table: a file's rows
    /// change with its materials and what the loader makes of it.
    fn find_active(&mut self) {
        let Some(active) = &self.active else {
            return;
        };
        let has = |row: &Row| {
            let column = self.table.column(&active.place.column);
            column.is_some_and(|column| {
                matches!(&row.cells[column], Cell::Number(value)
                    if value.field.as_ref() == Some(&active.field))
            })
        };
        let place = &active.place.row;
        let row = (self.table.row(place).filter(|row| has(row))).or_else(|| {
            (self.table.rows.iter()).find(|row| row.key.file == place.file && has(row))
        });
        let row = row.map(|row| row.key.clone());
        let typed = active.text.trim() != active.began;
        match (row, &mut self.active) {
            (Some(row), Some(active)) => {
                // Its field wasn't drawn while it was lost, or is another
                // row's now, so it lost the keyboard.
                active.refocus |= active.lost || active.place.row != row;
                active.lost = false;
                active.place.row = row;
            }
            (None, Some(active)) if typed => active.lost = true,
            _ => self.active = None,
        }
    }

    /// Starts typing in a cell. Returns whether it can be.
    fn begin(&mut self, place: &Place) -> bool {
        let Some(row) = self.table.row(&place.row) else {
            return false;
        };
        let Some(column) = self.table.column(&place.column) else {
            return false;
        };
        let Cell::Number(value) = &row.cells[column] else {
            return false;
        };
        let Some(field) = value.field.clone() else {
            return false;
        };
        let text = match &value.shown {
            Shown::Written(_, text) => text.clone(),
            _ => String::new(),
        };
        // A file's rows all have what's written in it.
        let shared = (self.table.rows.iter()).any(|other| {
            other.key.file == row.key.file
                && other.key != row.key
                && matches!(&other.cells[column], Cell::Number(value)
                    if value.field.as_ref() == Some(&field))
        });
        let name = if shared {
            title_case(row.key.file.name())
        } else {
            row.name.clone()
        };
        let mut active = Active {
            place: place.clone(),
            field,
            label: format!("{name}: {}", self.table.columns[column].title),
            expected: None,
            began: text.clone(),
            text,
            focus: true,
            keyboard: false,
            refocus: false,
            alone: false,
            error: None,
            changed: false,
            lost: false,
        };
        active.expected = self.now_at(&active).flatten().cloned();
        self.active = Some(active);
        self.pointed_out = None;
        true
    }

    /// Takes what's typed in the cell being typed in, if any. Returns
    /// whether that's dealt with: not when it isn't a number that fits, or
    /// its file has changed since, when it stays to be put right. It isn't
    /// given the keyboard, as what's typed after a click elsewhere isn't
    /// meant for it.
    pub fn commit(&mut self, editor: &mut Editor) -> bool {
        if !self.typing() {
            self.leave(editor);
            return true;
        }
        if let Some(active) = self.active.as_mut().filter(|active| active.lost) {
            active.keyboard = false;
            let said = format!("{} isn't in the table as it was", active.label);
            self.say(editor, said);
            return false;
        }
        let taken = self.take(editor);
        if let Some(active) = &self.active {
            self.reveal = Some(active.place.clone());
        }
        taken
    }

    /// Puts what's typed in the file.
    fn take(&mut self, editor: &mut Editor) -> bool {
        let Some(active) = &mut self.active else {
            return true;
        };
        let new = match active.field.read(&active.text) {
            Ok(new) => new,
            Err(error) => {
                let said = format!("{}: {error}", active.label);
                active.error = Some(error);
                self.say(editor, said);
                return false;
            }
        };
        let said = new.as_ref().map_or("left out".into(), write::inline);
        // Left out already.
        if new.is_none() && active.expected.is_none() {
            self.leave(editor);
            return true;
        }
        let edited = editor.edit_value(
            &active.place.row.file,
            &active.field.path,
            new,
            active.field.guard(),
            active.expected.as_ref(),
        );
        match edited {
            Ok((before, after)) => {
                editor.status = Some(format!("{} is now {said}, not saved yet", active.label));
                if before != after {
                    self.undo.push(Edited {
                        place: active.place.clone(),
                        label: active.label.clone(),
                        field: active.field.clone(),
                        before,
                        after,
                    });
                    self.redo.clear();
                }
                self.active = None;
                true
            }
            Err(EditError::Changed) => {
                active.changed = true;
                let said = format!("{} changed while you were typing", active.label);
                self.say(editor, said);
                false
            }
            Err(EditError::Refused(error)) => {
                active.error = Some(error.clone());
                self.say(editor, error);
                false
            }
        }
    }

    /// The numbers and other values of an unsaved file that aren't what's on
    /// disk now, as `hardness: 3 here, 2 on disk`.
    pub fn differences(&self, file: &FileRef) -> Vec<String> {
        let mut found = Vec::new();
        if let Some(source) = self.sources.files.get(file)
            && let (Ok(here), Some(Some(disk))) = (&source.value, &source.unsaved_over)
        {
            differ(Some(here), Some(disk), &mut Vec::new(), &mut found);
        }
        found
    }

    /// Settles a cell whose number changed while it was typed in: with
    /// what's typed, over what's there now, or without.
    fn settle(&mut self, mine: bool, editor: &mut Editor) {
        if mine && let Some(now) = self.active.as_ref().and_then(|active| self.now_at(active)) {
            let now = now.cloned();
            if let Some(active) = &mut self.active {
                active.expected = now;
                active.changed = false;
            }
            self.take(editor);
        } else {
            self.leave(editor);
        }
    }

    /// Leaves the cell being typed in as it was.
    fn leave(&mut self, editor: &mut Editor) {
        self.active = None;
        if self.said.is_some() && editor.status == self.said {
            editor.status = None;
        }
        self.said = None;
    }

    /// Says something that's only so until the cell being typed in is dealt
    /// with. Other messages, such as why saving failed, stay after that.
    fn say(&mut self, editor: &mut Editor, message: String) {
        editor.status = Some(message.clone());
        self.said = Some(message);
    }

    /// Whether a cell has something typed in it that isn't taken yet.
    pub fn typing(&self) -> bool {
        (self.active.as_ref()).is_some_and(|active| active.text.trim() != active.began)
    }

    /// Whether something typed is still to be given to the cell it's for.
    pub fn holds_keys(&self) -> bool {
        !self.held.is_empty()
    }

    /// Undoes the last change made here, whichever file it was to: only the
    /// cell, if its file has changed since. Returns whether it did.
    pub fn undo(&mut self, editor: &mut Editor) -> bool {
        self.step(editor, true)
    }

    pub fn redo(&mut self, editor: &mut Editor) -> bool {
        self.step(editor, false)
    }

    fn step(&mut self, editor: &mut Editor, back: bool) -> bool {
        if self.typing() {
            self.say(
                editor,
                "Press Enter or Escape in the cell you're typing in first".into(),
            );
            return false;
        }
        self.active = None;
        let from = if back { &mut self.undo } else { &mut self.redo };
        let Some(edited) = from.pop() else {
            editor.status = Some(if back {
                "Nothing to undo here. A file's own page has its history.".into()
            } else {
                "Nothing to redo here".into()
            });
            return false;
        };
        let did = if back { "undone" } else { "redone" };
        self.goto(edited.place.clone());
        if !edited.step(editor, back) {
            editor.status = Some(format!(
                "{} changed since, so that isn't {did}",
                edited.label
            ));
            return false;
        }
        editor.status = Some(format!("{}: {did}", edited.label));
        let to = if back { &mut self.redo } else { &mut self.undo };
        to.push(edited);
        true
    }

    /// Whether there may be changes made here to undo and redo.
    pub fn can_undo_redo(&self) -> (bool, bool) {
        let free = !self.typing();
        (free && !self.undo.is_empty(), free && !self.redo.is_empty())
    }

    /// Shows a cell, wherever it is, and points it out.
    pub fn goto(&mut self, place: Place) {
        self.group = place.group;
        self.pointed_out = Some(place.clone());
        self.reveal = Some(place);
    }

    /// Stops pointing out a cell gone to, once the mouse is used. Before
    /// anything drawn acts on the click, as that may point out another.
    pub fn clicked(&mut self) {
        self.pointed_out = None;
    }

    /// The next cell that way that can be changed.
    fn next(&self, from: &Place, way: Way) -> Option<Place> {
        let row = self.order.rows.iter().position(|key| *key == from.row)?;
        let column = self.table.column(&from.column)?;
        let open = |row: usize, column: usize| {
            let key = self.order.rows.get(row)?;
            let cell = self.table.row(key)?.cells.get(column)?;
            matches!(cell, Cell::Number(value) if value.field.is_some()).then(|| Place {
                group: self.group,
                row: key.clone(),
                column: self.table.columns[column].id.clone(),
            })
        };
        match way {
            Way::Down => (row + 1..self.order.rows.len()).find_map(|row| open(row, column)),
            Way::Up => (0..row).rev().find_map(|row| open(row, column)),
            Way::Right => (column + 1..self.table.columns.len()).find_map(|c| open(row, c)),
            Way::Left => (0..column).rev().find_map(|c| open(row, c)),
        }
    }

    /// Where a cell was last drawn, for scripts.
    pub fn rect(&self, row: &RowKey, column: &str) -> Option<Rect> {
        self.rects.get(&(row.clone(), column.to_string())).copied()
    }

    /// What a cell says, for scripts.
    pub fn text(&self, row: &RowKey, column: &str) -> Option<String> {
        Some(self.table.cell(row, column)?.text())
    }

    /// The rows shown, in order, for scripts.
    pub fn rows(&self) -> &[RowKey] {
        &self.order.rows
    }
}

/// Adds each value that isn't the same in both to `found`.
fn differ(here: Option<&Json>, disk: Option<&Json>, path: &mut Vec<Step>, found: &mut Vec<String>) {
    if here == disk {
        return;
    }
    if let (Some(Json::Object(ours)), Some(Json::Object(theirs))) = (here, disk) {
        let added = theirs
            .iter()
            .filter(|(key, _)| ours.iter().all(|(k, _)| k != key));
        for (key, _) in ours.iter().chain(added) {
            path.push(Step::Key(key.clone()));
            differ(
                here.and_then(|v| v.get(key)),
                disk.and_then(|v| v.get(key)),
                path,
                found,
            );
            path.pop();
        }
        return;
    }
    let said = |value: Option<&Json>| match value {
        Some(Json::Object(_) | Json::Array(_)) => "something else".to_string(),
        Some(value) => write::inline(value),
        None => "not set".into(),
    };
    let path = path_text(path);
    let path = path.trim_start_matches('.');
    found.push(match (here, disk) {
        (Some(Json::Array(_)), Some(Json::Array(_))) => format!("{path} differs"),
        _ => format!("{path}: {} here, {} on disk", said(here), said(disk)),
    });
}

/// Whether a row has every one of these words, in its name, its file or
/// its text cells.
fn matches(row: &Row, words: &[&str]) -> bool {
    // Every file's extension is the same, so it finds nothing.
    let file = row.key.file.to_string();
    let file = file.trim_end_matches(".json5");
    let mut text = format!("{}\n{file}\n{}", row.name, row.key.state);
    for cell in &row.cells {
        if let Cell::Text(cell) = cell {
            text.push('\n');
            text.push_str(cell);
        }
    }
    let text = text.to_lowercase();
    words.iter().all(|word| {
        let name = word.strip_suffix(".json5").filter(|name| !name.is_empty());
        text.contains(name.unwrap_or(word))
    })
}

/// Orders two rows by a column, or by name (`None`). Ones with nothing
/// there go last both ways.
fn compare(a: &Row, b: &Row, column: Option<usize>, down: bool) -> Ordering {
    let way = |order: Ordering| if down { order.reverse() } else { order };
    let lower = |text: &str| text.to_lowercase();
    let by_name = lower(&a.name).cmp(&lower(&b.name));
    let Some(column) = column else {
        return way(by_name).then_with(|| a.key.cmp(&b.key));
    };
    let (a_cell, b_cell) = (&a.cells[column], &b.cells[column]);
    let order = match (a_cell.number(down), b_cell.number(down)) {
        (Some(a), Some(b)) => way(a.total_cmp(&b)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => {
            let (a, b) = (lower(&a_cell.text()), lower(&b_cell.text()));
            match (a.is_empty(), b.is_empty()) {
                (false, false) => way(a.cmp(&b)),
                (a, b) => a.cmp(&b),
            }
        }
    };
    order.then(by_name).then_with(|| a.key.cmp(&b.key))
}

#[cfg(test)]
mod tests;
