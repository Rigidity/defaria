//! Drawing the balance table: its toolbar, its header and names held in
//! place as the rest scrolls, and its cells, which are typed in where they
//! are.

use std::collections::BTreeMap;

use bevy_egui::egui::{
    self, Align, Align2, Button, Color32, CursorIcon, Event, FocusDirection, FontId, Id, Key,
    Label, Layout, Popup, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit,
    Ui, UiBuilder,
    scroll_area::ScrollBarVisibility,
    style::ScrollAnimation,
    text::{CCursor, LayoutJob, TextFormat},
    text_edit::TextEditState,
    text_selection::CCursorRange,
    vec2,
};
use defaria_core::content::Content;

use super::{
    Active, Balance, Way,
    table::{Cell, Column, Group, Place, Row, RowKey, Shown, Value},
};
use crate::{editor::Editor, form::ERROR, project::FileRef, refs::RefIndex};

const ROW: f32 = 22.0;
const HEADER: f32 = 50.0;
const NAMES: f32 = 270.0;
const PAD: f32 = 7.0;
/// Room past the last row and column for the scroll bars, which are drawn
/// over them.
const BAR: f32 = 14.0;
/// What's changed and isn't saved.
pub const UNSAVED: Color32 = Color32::from_rgb(230, 190, 90);
/// What the game uses for a number left out.
const DEFAULT: Color32 = Color32::from_gray(135);
/// What the game works out.
const WORKED: Color32 = Color32::from_rgb(125, 175, 230);

/// What's drawn from, beside the view's own state.
pub struct Facts<'a> {
    /// What the loader's latest check made, and the generation it's of.
    pub content: Option<(u64, &'a Content)>,
    pub refs: &'a RefIndex,
    /// The loader's errors, by file.
    pub errors: &'a BTreeMap<FileRef, Vec<String>>,
}

/// Something done in the table, acted on once it's drawn.
enum Act {
    Begin(Place),
    Goto(Place),
    Open(FileRef),
    Sort(String),
    /// Typing in a cell ended: which way to go on, if any.
    Finish(Option<Way>),
    Cancel,
}

/// Draws the view. Returns a file to open the page of.
pub fn show(
    ui: &mut Ui,
    editor: &mut Editor,
    balance: &mut Balance,
    facts: &Facts,
) -> Option<FileRef> {
    // The search field may change what's shown, so the table comes after.
    balance.refresh(editor, facts.content, facts.refs);
    let current = facts.content.map(|(of, _)| of) == Some(editor.generation);
    toolbar(ui, editor, balance, current);
    let settled = changed_while_typing(ui, editor, balance);
    balance.refresh(editor, facts.content, facts.refs);
    if let Some(place) = &balance.reveal
        && !balance.order.rows.contains(&place.row)
        && balance.table.row(&place.row).is_some()
    {
        balance.filter("");
        balance.arrange();
    }
    ui.add_space(2.0);
    let act = grid(ui, editor, balance, facts, current);
    if !matches!(act, Some(Act::Finish(Some(_)))) {
        balance.held.clear();
    }
    if let Some(place) = settled {
        // Typing goes on in the cell. Not before it's drawn, or the click on
        // the button would take the keyboard from it.
        if let Some(active) = &mut balance.active {
            active.focus = true;
            balance.reveal = Some(active.place.clone());
        } else if balance.order.rows.contains(&place.row) && balance.begin(&place) {
            balance.reveal = Some(place);
        }
        return None;
    }
    match act? {
        Act::Begin(place) => {
            // What was typed in the last cell is dealt with first.
            if balance.commit(editor) {
                balance.refresh(editor, facts.content, facts.refs);
                balance.begin(&place);
            }
        }
        Act::Goto(place) => {
            if balance.commit(editor) {
                balance.say(
                    editor,
                    "Everything made of the material uses this number".into(),
                );
                balance.goto(place);
            }
        }
        Act::Open(file) => {
            if balance.commit(editor) {
                return Some(file);
            }
        }
        Act::Sort(column) => {
            if balance.commit(editor) {
                balance.sort_by(&column);
            }
        }
        Act::Finish(way) => {
            let from = balance.active.as_ref().map(|active| active.place.clone());
            if balance.commit(editor) {
                balance.refresh(editor, facts.content, facts.refs);
                // At the table's edge it stays where it is, unless its row
                // was only there while it was typed in.
                let next = from.and_then(|from| {
                    let here = balance.order.rows.contains(&from.row);
                    balance.next(&from, way?).or(here.then_some(from))
                });
                if let Some(next) = next {
                    balance.begin(&next);
                    balance.reveal = Some(next);
                }
            } else if way.is_some()
                && let Some(active) = &mut balance.active
            {
                // Back to it from Enter or Tab, to put it right. What was
                // typed after wasn't meant for it.
                active.focus = true;
                balance.held.clear();
            }
        }
        Act::Cancel => balance.leave(editor),
    }
    if balance.active.is_none() {
        balance.held.clear();
    } else if !balance.held.is_empty() {
        ui.ctx().request_repaint();
    }
    None
}

fn toolbar(ui: &mut Ui, editor: &mut Editor, balance: &mut Balance, current: bool) {
    ui.horizontal(|ui| {
        for group in Group::ALL {
            if ui
                .selectable_label(balance.group == group, group.label())
                .on_hover_text(group.help())
                .clicked()
            {
                balance.show(group, editor);
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let unsaved = editor.dirty_files().len();
            let text = match unsaved {
                0 => "All saved".to_string(),
                1 => "Save 1 file".to_string(),
                n => format!("Save {n} files"),
            };
            if ui
                .add_enabled(unsaved > 0, Button::new(text))
                .on_hover_text(
                    "Save every file with changes. A game running on these mods loads them again.",
                )
                .clicked()
            {
                save(editor, balance);
            }
        });
    });
    ui.horizontal(|ui| {
        ui.add(
            TextEdit::singleline(balance.filters.entry(balance.group).or_default())
                .id(Id::new("balance search"))
                .hint_text("Search names, files and tags")
                .desired_width(210.0),
        );
        if !balance.filtered().is_empty() && ui.small_button("✖").on_hover_text("Clear").clicked() {
            balance.filter("");
        }
        let (shown, all) = (balance.order.rows.len(), balance.table.rows.len());
        ui.label(RichText::new(if shown == all {
            format!("{all} rows")
        } else {
            format!("{shown} of {all} rows")
        })
        .weak());
        if balance.order.stale
            && ui
                .button("Sort again")
                .on_hover_text("Changes don't move rows until you sort again")
                .clicked()
        {
            balance.order.of = None;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new("— not set").weak())
                .on_hover_text("The file leaves it out, and it has none. That isn't 0.");
            ui.label(RichText::new("default").color(DEFAULT).italics())
                .on_hover_text("The file leaves it out, and the game uses this. Type a number to set it.");
            ui.label(RichText::new("worked out").color(WORKED))
                .on_hover_text("The game works it out from other numbers. Point at one to see how, and click it to go to the number it comes from.");
            ui.label(RichText::new("unsaved").color(UNSAVED))
                .on_hover_text("Not what's on disk: changed here and not saved yet, or on disk since");
            ui.strong("in the file")
                .on_hover_text("Written in the file. Click to change it; empty it to leave it out.");
            if !current {
                ui.label(RichText::new("working out…").weak());
                ui.spinner();
            }
        });
    });
}

/// Saves every file, with what's being typed. Not if that can't be taken:
/// what's saved is what's shown.
pub fn save(editor: &mut Editor, balance: &mut Balance) {
    if balance.commit(editor)
        && let Err(error) = editor.save_all()
    {
        editor.status = Some(error);
    }
}

/// What to do about a cell whose number changed while it was typed in.
/// Returns the cell once that's chosen.
fn changed_while_typing(ui: &mut Ui, editor: &mut Editor, balance: &mut Balance) -> Option<Place> {
    let waiting = |active: &&Active| active.changed || active.lost;
    let active = balance.active.as_ref().filter(waiting)?;
    let place = active.place.clone();
    let now = balance.now_at(active);
    let typed = match active.text.trim() {
        "" => "leaving it out".to_string(),
        text => text.to_string(),
    };
    let entry = active.field.guard().len() < active.field.path.len();
    let there = match now {
        None => "Its file was deleted, or doesn't read.".to_string(),
        Some(None) => "It isn't in the file any more.".to_string(),
        Some(_) if active.lost => "It isn't in the table as it was.".to_string(),
        Some(Some(_)) if entry => "The entry it's in is different now.".to_string(),
        Some(Some(value)) => format!("The file says {} now.", crate::write::inline(value)),
    };
    // Over an entry that's something else now, or a file that's gone, what
    // was typed may mean nothing.
    let can_use = now.is_some() && !entry;
    let (label, error) = (active.label.clone(), active.error.clone());
    let mut mine = None;
    // A release after a rescan must not click a different button.
    ui.push_id((can_use, error.is_some()), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(ERROR, format!("{label} changed while you were typing."));
            ui.label(format!("{there} You typed {typed}."));
            if let Some(error) = &error {
                ui.colored_label(ERROR, error);
            }
            if can_use && ui.button("Use mine").clicked() {
                mine = Some(true);
            }
            if ui.button("Drop mine").clicked() {
                mine = Some(false);
            }
        });
    });
    balance.settle(mine?, editor);
    Some(place)
}

fn grid(
    ui: &mut Ui,
    editor: &Editor,
    balance: &mut Balance,
    facts: &Facts,
    current: bool,
) -> Option<Act> {
    if balance.widths.len() != balance.table.columns.len() {
        balance.widths = widths(ui, balance);
    }
    let table = std::mem::take(&mut balance.table);
    let order = std::mem::take(&mut balance.order.rows);
    let widths = std::mem::take(&mut balance.widths);
    let by_key: std::collections::HashMap<&RowKey, &Row> =
        table.rows.iter().map(|row| (&row.key, row)).collect();
    let rows: Vec<&Row> = order
        .iter()
        .filter_map(|key| by_key.get(key).copied())
        .collect();
    let mut act = None;
    balance.rects.clear();
    // It would fade the header, which stays put.
    let scroll = &mut ui.style_mut().spacing.scroll;
    scroll.fade.strength = 0.0;
    // Seen wherever the pointer is, or nothing says there's more.
    scroll.dormant_handle_opacity = 0.35;
    ScrollArea::both()
        .id_salt(("balance", balance.group))
        .auto_shrink(false)
        .scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible)
        .show_viewport(ui, |ui, viewport| {
            let origin = ui.max_rect().min;
            let size = vec2(
                NAMES + widths.iter().sum::<f32>() + BAR,
                HEADER + ROW * rows.len() as f32 + BAR,
            );
            ui.allocate_rect(Rect::from_min_size(origin, size), Sense::hover());
            let view = Rect::from_min_size(origin + viewport.min.to_vec2(), viewport.size());
            let clip = ui.clip_rect().intersect(view);
            let lefts: Vec<f32> = widths
                .iter()
                .scan(origin.x + NAMES, |x, width| {
                    let left = *x;
                    *x += width;
                    Some(left)
                })
                .collect();
            let top = |row: usize| origin.y + HEADER + ROW * row as f32;
            let row_of = |key: &RowKey| rows.iter().position(|row| row.key == *key);
            if let Some(place) = balance.reveal.take()
                && let (Some(row), Some(column)) = (row_of(&place.row), table.column(&place.column))
            {
                // Clear of the header, names and scroll bars, which are over it.
                let cell = Rect::from_min_size(
                    Pos2::new(lefts[column], top(row)),
                    vec2(widths[column], ROW),
                );
                let clear =
                    Rect::from_min_max(cell.min - vec2(NAMES, HEADER), cell.max + vec2(BAR, BAR));
                ui.scroll_to_rect_animation(clear, None, ScrollAnimation::none());
            }
            let first = ((viewport.min.y / ROW) as usize).min(rows.len());
            let last = (((viewport.max.y - HEADER) / ROW).ceil().max(0.0) as usize).min(rows.len());
            // The one typed in is there though it's scrolled away, or it
            // would lose the keyboard, and what's typed.
            let active = (balance.active.as_ref()).and_then(|active| row_of(&active.place.row));
            let visible: Vec<usize> = (first..last)
                .chain(active.filter(|row| !(first..last).contains(row)))
                .collect();
            let pointer = ui.input(|input| input.pointer.hover_pos());
            let under = |row: usize| {
                pointer.is_some_and(|at| {
                    clip.contains(at) && (top(row)..top(row) + ROW).contains(&at.y)
                })
            };
            let fill = |ui: &Ui, row: usize| {
                let visuals = ui.visuals();
                if under(row) {
                    visuals.widgets.hovered.weak_bg_fill.gamma_multiply(0.6)
                } else if row % 2 == 1 {
                    visuals.faint_bg_color
                } else {
                    visuals.panel_fill
                }
            };

            // The cells, then what's held in place over them.
            let mut cells = ui.new_child(UiBuilder::new().max_rect(ui.max_rect()));
            cells.set_clip_rect(
                Rect::from_min_max(view.min + vec2(NAMES, HEADER), view.max).intersect(clip),
            );
            for &r in &visible {
                let row = rows[r];
                let line =
                    Rect::from_min_size(Pos2::new(view.left(), top(r)), vec2(view.width(), ROW));
                cells.painter().rect_filled(line, 0.0, fill(&cells, r));
                for (c, column) in table.columns.iter().enumerate() {
                    let rect =
                        Rect::from_min_size(Pos2::new(lefts[c], top(r)), vec2(widths[c], ROW));
                    let place = || Place {
                        group: balance.group,
                        row: row.key.clone(),
                        column: column.id.clone(),
                    };
                    let is_active = (balance.active.as_ref())
                        .is_some_and(|a| a.place.row == row.key && a.place.column == column.id);
                    if is_active {
                        act = act
                            .take()
                            .or(typing(&mut cells, balance, rect, &row.cells[c]));
                    } else if cells.clip_rect().intersects(rect) {
                        balance
                            .rects
                            .insert((row.key.clone(), column.id.clone()), rect);
                        let done =
                            cell(&mut cells, rect, row, column, &row.cells[c], current, place);
                        // A click elsewhere ends the typing on the same
                        // frame, and says where to go on.
                        if done.is_some() && matches!(act, None | Some(Act::Finish(None))) {
                            act = done;
                        }
                    }
                    let pointed_out = (balance.pointed_out.as_ref())
                        .is_some_and(|p| p.row == row.key && p.column == column.id);
                    if pointed_out {
                        let stroke = Stroke::new(1.5, cells.visuals().selection.stroke.color);
                        cells.painter().rect_stroke(
                            rect.shrink(1.0),
                            2.0,
                            stroke,
                            StrokeKind::Inside,
                        );
                    }
                }
            }

            let mut names = ui.new_child(UiBuilder::new().max_rect(ui.max_rect()));
            names.set_clip_rect(
                Rect::from_min_max(
                    view.min + vec2(0.0, HEADER),
                    Pos2::new(view.left() + NAMES, view.bottom()),
                )
                .intersect(clip),
            );
            for &r in &visible {
                let rect = Rect::from_min_size(Pos2::new(view.left(), top(r)), vec2(NAMES, ROW));
                names.painter().rect_filled(rect, 0.0, fill(&names, r));
                if names.clip_rect().intersects(rect)
                    && name(&mut names, rect, rows[r], editor, facts)
                {
                    act = Some(Act::Open(rows[r].key.file.clone()));
                }
            }

            let mut header = ui.new_child(UiBuilder::new().max_rect(ui.max_rect()));
            let sort = balance.sorts.get(&balance.group);
            let sorted = |id: &str| sort.filter(|(by, _)| by == id).map(|(_, down)| *down);
            let bar = Rect::from_min_size(view.min, vec2(view.width(), HEADER));
            header.set_clip_rect(bar.intersect(clip));
            header
                .painter()
                .rect_filled(bar, 0.0, header.visuals().extreme_bg_color);
            header.set_clip_rect(
                Rect::from_min_max(bar.min + vec2(NAMES, 0.0), bar.max).intersect(clip),
            );
            let numbers: Vec<bool> = (0..table.columns.len())
                .map(|c| {
                    let number = |row: &Row| matches!(row.cells[c], Cell::Number(_));
                    table.rows.iter().any(number)
                })
                .collect();
            for (c, column) in table.columns.iter().enumerate() {
                let rect =
                    Rect::from_min_size(Pos2::new(lefts[c], view.top()), vec2(widths[c], HEADER));
                if header.clip_rect().intersects(rect)
                    && heading(&mut header, rect, column, numbers[c], sorted(&column.id))
                {
                    act = Some(Act::Sort(column.id.clone()));
                }
            }
            header.set_clip_rect(bar.intersect(clip));
            let corner = Rect::from_min_size(view.min, vec2(NAMES, HEADER));
            let names_column = Column {
                id: "=name".into(),
                title: "Name".into(),
                unit: "",
                help: "What the game calls it, and its file. Click one to open its page.".into(),
            };
            if heading(&mut header, corner, &names_column, false, sorted("=name")) {
                act = Some(Act::Sort("=name".into()));
            }
            let line = header.visuals().widgets.noninteractive.bg_stroke;
            header.painter().hline(bar.x_range(), bar.bottom(), line);
            let edge = ui.painter().with_clip_rect(clip);
            edge.vline(view.left() + NAMES, view.y_range(), line);
        });
    balance.table = table;
    balance.order.rows = order;
    balance.widths = widths;
    if rows_empty(balance) {
        ui.put(
            Rect::from_center_size(ui.min_rect().center(), vec2(360.0, 40.0)),
            Label::new(RichText::new("Nothing here has all of those words").weak()),
        );
    }
    act
}

fn rows_empty(balance: &Balance) -> bool {
    balance.order.rows.is_empty() && !balance.table.rows.is_empty()
}

fn text_font() -> FontId {
    FontId::proportional(13.0)
}

/// Room for each column's widest cell, and for its title on two lines.
fn widths(ui: &Ui, balance: &Balance) -> Vec<f32> {
    let measure = |text: &str| {
        ui.painter()
            .layout_no_wrap(text.to_string(), text_font(), Color32::WHITE)
            .size()
            .x
    };
    (balance.table.columns.iter().enumerate())
        .map(|(c, column)| {
            let widest = (balance.table.rows.iter())
                .map(|row| measure(&row.cells[c].text()))
                .fold(0.0, f32::max)
                .min(260.0);
            let words: Vec<&str> = column.title.split(' ').collect();
            // The best place to break the title.
            let title = (1..=words.len())
                .map(|at| measure(&words[..at].join(" ")).max(measure(&words[at..].join(" "))))
                .fold(f32::INFINITY, f32::min);
            // And its sort's arrow.
            widest.max(title + 14.0).max(44.0) + 2.0 * PAD
        })
        .collect()
}

/// A column's heading, over its numbers' right side (`right`) or its text's
/// left. Returns whether it was clicked.
fn heading(ui: &mut Ui, rect: Rect, column: &Column, right: bool, down: Option<bool>) -> bool {
    let id = Id::new(("balance heading", &column.id));
    let response = ui.interact(rect, id, Sense::click());
    let visuals = ui.visuals();
    let color = if response.hovered() || down.is_some() {
        visuals.strong_text_color()
    } else {
        visuals.text_color()
    };
    let arrow = match down {
        Some(true) => " ⏷",
        Some(false) => " ⏶",
        None => "",
    };
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
    let mut title = LayoutJob::simple(
        format!("{}{arrow}", column.title),
        text_font(),
        color,
        rect.width() - 2.0 * PAD,
    );
    let (at, unit) = if right {
        title.halign = Align::RIGHT;
        (rect.right() - PAD, Align2::RIGHT_BOTTOM)
    } else {
        (rect.left() + PAD, Align2::LEFT_BOTTOM)
    };
    let title = painter.layout_job(title);
    painter.galley(Pos2::new(at, rect.top() + 3.0), title, color);
    painter.text(
        Pos2::new(at, rect.bottom() - 2.0),
        unit,
        column.unit,
        FontId::proportional(11.0),
        visuals.text_color(),
    );
    let response = response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_ui(|ui| {
            ui.set_max_width(320.0);
            ui.strong(&column.title);
            if !column.help.is_empty() {
                ui.label(&column.help);
            }
            ui.label(RichText::new("Click to sort").weak());
        });
    response.clicked()
}

/// A row's name and file. Returns whether it was clicked.
fn name(ui: &mut Ui, rect: Rect, row: &Row, editor: &Editor, facts: &Facts) -> bool {
    let id = Id::new(("balance name", &row.key));
    let response = ui.interact(rect, id, Sense::click());
    let file = &row.key.file;
    let errors = facts.errors.get(file);
    let conflict = editor.conflicts.contains_key(file);
    let wrong = row.problem.is_some() || errors.is_some() || conflict;
    let visuals = ui.visuals();
    let color = match (wrong, row.unsaved) {
        (true, _) => ERROR,
        (false, true) => UNSAVED,
        _ if response.hovered() => visuals.strong_text_color(),
        _ => visuals.text_color(),
    };
    let mut job = LayoutJob::default();
    let plain = |color, size| TextFormat::simple(FontId::proportional(size), color);
    job.append(&row.name, 0.0, plain(color, 13.0));
    for (mark, there) in [
        (" •", row.unsaved),
        (" ⚠", wrong),
        (" patched", !row.patches.is_empty()),
    ] {
        if there {
            job.append(mark, 0.0, plain(color, 13.0));
        }
    }
    job.append(&row.detail, 8.0, plain(visuals.weak_text_color(), 11.0));
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 2.0 * PAD);
    let galley = ui.painter().layout_job(job);
    let at = Pos2::new(rect.left() + PAD, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, color);
    let response = response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_ui(|ui| {
            ui.set_max_width(420.0);
            ui.strong(&row.name);
            ui.label(file.to_string());
            if !row.key.state.is_empty() {
                ui.label(RichText::new(row.key.state.replace(',', ", ")).weak());
            }
            for error in row.problem.iter().chain(errors.into_iter().flatten()) {
                ui.colored_label(ERROR, error);
            }
            if editor.number_conflict(file).is_some() {
                ui.colored_label(ERROR, "Choose which number to keep above the table.");
            } else if conflict {
                ui.colored_label(ERROR, "Changed on disk. Reload it or keep your edits.");
            }
            for patch in &row.patches {
                ui.label(format!("Patched by {patch}"));
            }
            ui.label(RichText::new("Click to open its page").weak());
        });
    response.clicked()
}

/// A cell that isn't being typed in.
fn cell(
    ui: &mut Ui,
    rect: Rect,
    row: &Row,
    column: &Column,
    cell: &Cell,
    current: bool,
    place: impl Fn() -> Place,
) -> Option<Act> {
    let id = Id::new(("balance cell", &row.key, &column.id));
    let value = match cell {
        Cell::Blank(why) => {
            ui.interact(rect, id, Sense::hover()).on_hover_text(why);
            return None;
        }
        Cell::Text(text) => {
            let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
            painter.text(
                rect.left_center() + vec2(PAD, 0.0),
                Align2::LEFT_CENTER,
                text,
                text_font(),
                ui.visuals().text_color(),
            );
            ui.interact(rect, id, Sense::hover()).on_hover_text(text);
            return None;
        }
        Cell::Number(value) => value,
    };
    let goes = value.field.is_none() && value.from.is_some();
    let sense = if value.field.is_some() || goes {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, id, sense);
    let visuals = ui.visuals();
    let mut color = match value.shown {
        _ if value.saved.is_some() => UNSAVED,
        Shown::Written(..) => visuals.strong_text_color(),
        Shown::Default(_) => DEFAULT,
        Shown::Missing => visuals.weak_text_color(),
        Shown::Worked(..) => WORKED,
    };
    // Until the loader catches up, what it worked out may be out of date.
    if !current && matches!(value.shown, Shown::Worked(..) | Shown::Default(Some(_))) {
        color = color.gamma_multiply(0.75);
    }
    if response.hovered() && value.field.is_some() {
        let stroke = visuals.widgets.hovered.bg_stroke;
        ui.painter()
            .rect_stroke(rect.shrink(1.5), 2.0, stroke, StrokeKind::Inside);
    }
    let format = TextFormat {
        italics: matches!(value.shown, Shown::Default(_)),
        ..TextFormat::simple(text_font(), color)
    };
    let mut job = LayoutJob::single_section(cell.text(), format);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 2.0 * PAD);
    let galley = ui.painter().layout_job(job);
    let at = rect.right_center() - vec2(PAD + galley.size().x, galley.size().y / 2.0);
    ui.painter().galley(at, galley, color);
    let cursor = if value.field.is_some() {
        CursorIcon::Text
    } else if goes {
        CursorIcon::PointingHand
    } else {
        CursorIcon::Default
    };
    let clicked = response
        .on_hover_cursor(cursor)
        .on_hover_ui(|ui| about(ui, row, column, cell, value))
        .clicked();
    if !clicked {
        None
    } else if value.field.is_some() {
        Some(Act::Begin(place()))
    } else {
        value.from.clone().map(Act::Goto)
    }
}

/// What a number is, and where it's from.
fn about(ui: &mut Ui, row: &Row, column: &Column, cell: &Cell, value: &Value) {
    ui.set_max_width(360.0);
    ui.strong(format!("{}: {}", row.name, column.title));
    let what = match value.shown {
        Shown::Written(..) => "In the file",
        Shown::Default(_) if value.from.is_some() => "Left out of the file",
        Shown::Default(None) => {
            "Left out of the file, and the loader hasn't said what the game uses"
        }
        Shown::Default(_) => "Left out of the file, so the game uses this",
        Shown::Missing => "Not set, which isn't the same as 0",
        Shown::Worked(..) => "Worked out by the game",
    };
    ui.label(match column.unit {
        "×" => format!("× {}", cell.text()),
        unit => format!("{} {unit}", cell.text()),
    });
    ui.label(RichText::new(what).weak());
    if !value.note.is_empty() {
        ui.label(&value.note);
    }
    if let Some(saved) = &value.saved {
        ui.colored_label(UNSAVED, format!("Not saved yet. On disk: {saved}"));
    }
    let hint = match (&value.field, &value.from) {
        (Some(field), _) if field.optional && matches!(value.shown, Shown::Written(..)) => {
            "Click to change it, or empty it to leave it out"
        }
        (Some(_), _) => "Click to change it",
        (None, Some(_)) => {
            "Click to go to the number it comes from, which everything made of the material uses"
        }
        (None, None) => "Click its name to open its page",
    };
    ui.label(RichText::new(hint).weak());
}

/// The key that ends typing in a cell, if this presses one, and whether
/// it's with Shift.
fn ending(event: &Event) -> Option<(Key, bool)> {
    match event {
        Event::Key {
            key: key @ (Key::Enter | Key::Tab | Key::Escape),
            pressed: true,
            modifiers,
            ..
        } => Some((*key, modifiers.shift)),
        _ => None,
    }
}

/// Takes out what's typed after the key that goes on to another cell.
fn typed_after(events: &mut Vec<Event>) -> Vec<Event> {
    let goes_on = |event| matches!(ending(event), Some((Key::Enter | Key::Tab, _)));
    let Some(end) = events.iter().position(goes_on) else {
        return Vec::new();
    };
    let (typed, rest) = (events.split_off(end + 1).into_iter()).partition(|event| {
        matches!(
            event,
            Event::Key { .. }
                | Event::Text(_)
                | Event::Paste(_)
                | Event::Copy
                | Event::Cut
                | Event::Ime(_)
        )
    });
    events.extend::<Vec<_>>(rest);
    typed
}

/// The cell being typed in.
fn typing(ui: &mut Ui, balance: &mut Balance, rect: Rect, cell: &Cell) -> Option<Act> {
    let id = Id::new("balance typing");
    let held = std::mem::take(&mut balance.held);
    let active = balance.active.as_mut()?;
    if active.focus {
        active.focus = false;
        // All of it selected, so typing replaces it.
        let all = CCursorRange::two(CCursor::new(0), CCursor::new(active.text.chars().count()));
        let mut state = TextEditState::default();
        state.cursor.set_char_range(Some(all));
        state.store(ui.ctx(), id);
        ui.memory_mut(|memory| memory.request_focus(id));
    } else if active.refocus && active.keyboard && ui.memory(|memory| memory.focused().is_none()) {
        ui.memory_mut(|memory| memory.request_focus(id));
    } else if active.keyboard
        && ui.memory(|memory| memory.focused().is_none())
        && ui
            .input(|input| input.events.iter().find_map(ending))
            .is_some_and(|(key, _)| key != Key::Escape)
    {
        // egui took it for an Escape pressed after Tab or Enter in the same
        // frame, which is for the next cell.
        ui.memory_mut(|memory| memory.request_focus(id));
    }
    active.refocus = false;
    let had_keyboard = ui.memory(|memory| memory.has_focus(id));
    if had_keyboard {
        // Tab goes where the table says, not where egui does.
        ui.memory_mut(|memory| memory.move_focus(FocusDirection::None));
        // Several keys can come in one frame, if the last was slow. Those
        // after Tab or Enter are for the next cell, a frame later.
        balance.held = ui.input_mut(|input| {
            input.events.splice(0..0, held);
            typed_after(&mut input.events)
        });
    }
    let wrong = active.error.is_some() || active.changed;
    let hint = match cell {
        Cell::Number(value) if matches!(value.shown, Shown::Default(_)) => cell.text(),
        _ => String::new(),
    };
    let response = ui.put(
        rect.shrink(1.0),
        TextEdit::singleline(&mut active.text)
            .id(id)
            .font(text_font())
            .hint_text(hint)
            .horizontal_align(Align::RIGHT)
            .vertical_align(Align::Center)
            .margin(vec2(PAD - 1.0, 0.0))
            .text_color_opt(wrong.then_some(ERROR))
            .desired_width(rect.width()),
    );
    let stroke = if wrong {
        Stroke::new(1.5, ERROR)
    } else {
        Stroke::new(1.5, ui.visuals().selection.stroke.color)
    };
    ui.painter()
        .rect_stroke(rect.shrink(0.5), 2.0, stroke, StrokeKind::Inside);
    // Not `response.has_focus()`, which is false while the window isn't the
    // one in use: files change then too, and it's typed in again after.
    let has_keyboard = ui.memory(|memory| memory.has_focus(id));
    active.keyboard = has_keyboard;
    if response.changed() {
        active.error = None;
    }
    if let Some(error) = &active.error {
        egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), id.with("error"), rect).show(
            |ui| {
                ui.colored_label(ERROR, error);
                ui.label(RichText::new("Escape leaves it as it was").weak());
            },
        );
    }
    let ended = ui.input(|input| input.events.iter().find_map(ending));
    // What Escape would be for is known only from the frame before: by now
    // it has closed a menu, or left the search field.
    let ctx = ui.ctx();
    let alone = ctx.memory(|memory| memory.focused().is_none()) && !Popup::is_any_open(ctx);
    let alone_before = std::mem::replace(&mut active.alone, alone);
    // It gives the keyboard up on Enter, and to a click elsewhere.
    let lost = had_keyboard || response.lost_focus();
    match ended {
        Some((Key::Tab, back)) if has_keyboard => {
            Some(Act::Finish(Some(if back { Way::Left } else { Way::Right })))
        }
        // egui takes the keyboard away for Escape, but not for a held one,
        // and there's leaving it though a click took the keyboard.
        Some((Key::Escape, _)) => (has_keyboard || lost || alone_before).then_some(Act::Cancel),
        _ if has_keyboard || !lost => None,
        Some((Key::Enter, back)) => Some(Act::Finish(Some(if back { Way::Up } else { Way::Down }))),
        _ => Some(Act::Finish(None)),
    }
}
