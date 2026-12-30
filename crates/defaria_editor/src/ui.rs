//! How the editor is drawn: the mods and their files on the left, the open
//! file's form (or its JSON5) in the middle, and what the loader says is
//! wrong at the bottom.

use std::collections::{BTreeMap, HashMap};

use bevy_egui::egui::{
    self, Align, Color32, ComboBox, Context, Id, Key, KeyboardShortcut, Layout, Modifiers, Panel,
    RichText, ScrollArea, TextEdit, Ui, UiBuilder,
};
use defaria_core::content::{DefKind, title_case};
use schemars::Schema;

use crate::{
    balance::{
        Balance,
        view::{self, UNSAVED},
    },
    check::Checker,
    editor::Editor,
    form::{self, ERROR},
    pixels::{self, PixelState},
    preview::{self, Previews},
    project::{FileKind, FileRef},
    refs::{RefIndex, RefKind, renamable},
    schema::Node,
    value::{Json, path_text},
    write,
};

/// Saves every file with unsaved changes.
const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
const REDO: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);

/// What the open file is shown as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Form,
    Json5,
}

/// What the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    /// The mods' files, and the open one's page.
    #[default]
    Files,
    /// Their numbers, side by side.
    Balance,
}

/// The UI's own state, beside the [`Editor`]'s.
#[derive(bevy::prelude::Resource, Default)]
pub struct EditorUi {
    pub view: View,
    pub balance: Balance,
    pub tab: Tab,
    /// Filters the file list.
    pub search: String,
    /// The loader's check of the mods as edited.
    pub checker: Checker,
    /// The file being added, whose name is being typed.
    pub adding: Option<Adding>,
    /// A file waiting for its deletion to be confirmed.
    pub deleting: Option<FileRef>,
    /// The rename window, when it's open: the file and its new name.
    pub renaming: Option<(FileRef, String, Option<String>)>,
    /// The references between files, as of an [`Editor::generation`].
    refs: Option<(u64, RefIndex)>,
    /// The pixel editor's tools and settings.
    pub pixels: PixelState,
    /// Textures drawn for previews.
    pub previews: Previews,
    /// The 3D preview of a block.
    pub preview: crate::preview3d::PreviewState,
    /// The file the 3D preview was set up for.
    preview_file: Option<FileRef>,
    /// Whether closing is waiting for unsaved changes to be dealt with.
    pub quitting: bool,
    /// Set once quitting is confirmed: the app should exit.
    pub quit: bool,
    schemas: HashMap<FileKind, Schema>,
}

/// A file being added: its kind's list shows a field for its name.
#[derive(Debug, Clone)]
pub struct Adding {
    /// The mod's folder.
    pub module: String,
    pub kind: RefKind,
    pub name: String,
    pub error: Option<String>,
    /// Whether the field has been given the keyboard, which it's given
    /// once, when it opens.
    pub focused: bool,
}

impl EditorUi {
    /// The references between files, built again if the files changed.
    pub fn refs(&mut self, editor: &Editor) -> &RefIndex {
        if self
            .refs
            .as_ref()
            .is_none_or(|(generation, _)| *generation != editor.generation)
        {
            self.refs = Some((
                editor.generation,
                RefIndex::build(&editor.project, &editor.docs),
            ));
        }
        &self.refs.as_ref().unwrap().1
    }

    fn schema(&mut self, kind: FileKind, file: &FileRef) -> Option<&Schema> {
        if let std::collections::hash_map::Entry::Vacant(entry) = self.schemas.entry(kind) {
            entry.insert(Editor::schema_of(file)?);
        }
        self.schemas.get(&kind)
    }
}

/// Narrower than this, the central area shows the 3D preview folded above
/// the form rather than beside it.
const FOLD_PREVIEW_BELOW: f32 = 800.0;

/// Draws the editor for a frame, at `now` seconds.
pub fn draw(ctx: &Context, editor: &mut Editor, ui_state: &mut EditorUi, now: f64) {
    if ctx.input(|input| input.pointer.any_click()) {
        ui_state.balance.clicked();
    }
    shortcuts(ctx, editor, ui_state);
    // What's typed in a cell is taken before anything leaves it behind.
    if (ui_state.view != View::Balance || ui_state.quitting) && !ui_state.balance.commit(editor) {
        ui_state.view = View::Balance;
        ui_state.quitting = false;
    }
    let errors = errors_by_file(editor, ui_state);
    let mut root = Ui::new(
        ctx.clone(),
        "editor".into(),
        UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.content_rect()),
    );
    Panel::top("menu").show(&mut root, |ui| menu_bar(ui, editor, ui_state));
    Panel::bottom("problems")
        .resizable(true)
        .default_size(140.0)
        .show(&mut root, |ui| problems(ui, editor, ui_state));
    if ui_state.view == View::Balance {
        egui::CentralPanel::default_margins()
            .show(&mut root, |ui| balance(ui, editor, ui_state, &errors));
    } else {
        Panel::left("files")
            .resizable(true)
            .default_size(260.0)
            .show(&mut root, |ui| file_list(ui, editor, ui_state, &errors));
        egui::CentralPanel::default_margins().show(&mut root, |ui| {
            open_file(ui, editor, ui_state, &errors, now)
        });
    }
    // The balance table takes what's typed as it's drawn, and what comes
    // before this in the same frame is to be saved too.
    save_shortcut(ctx, editor, ui_state);
    rename_window(ctx, editor, ui_state);
    delete_window(ctx, editor, ui_state);
    quit_window(ctx, editor, ui_state);
}

fn save_shortcut(ctx: &Context, editor: &mut Editor, ui_state: &mut EditorUi) {
    if ctx.input_mut(|input| input.consume_shortcut(&SAVE)) {
        save_all(editor, ui_state);
    }
}

fn shortcuts(ctx: &Context, editor: &mut Editor, ui_state: &mut EditorUi) {
    if ui_state.view != View::Balance {
        save_shortcut(ctx, editor, ui_state);
    } else if ui_state.balance.typing() || ui_state.balance.holds_keys() {
        // What's typed in a cell has a history of its own until it's taken.
        return;
    }
    if ctx.input_mut(|input| input.consume_shortcut(&REDO)) {
        redo(editor, ui_state);
    }
    if ctx.input_mut(|input| input.consume_shortcut(&UNDO)) {
        undo(editor, ui_state);
    }
}

fn save_all(editor: &mut Editor, ui_state: &mut EditorUi) {
    view::save(editor, &mut ui_state.balance);
}

/// Undoes the open file's last change, or the balance table's.
pub fn undo(editor: &mut Editor, ui_state: &mut EditorUi) -> bool {
    match ui_state.view {
        View::Files => editor.undo(),
        View::Balance => ui_state.balance.undo(editor),
    }
}

pub fn redo(editor: &mut Editor, ui_state: &mut EditorUi) -> bool {
    match ui_state.view {
        View::Files => editor.redo(),
        View::Balance => ui_state.balance.redo(editor),
    }
}

/// The balance table, under what's to be settled about files that changed
/// on disk.
fn balance(
    ui: &mut Ui,
    editor: &mut Editor,
    ui_state: &mut EditorUi,
    errors: &BTreeMap<FileRef, Vec<String>>,
) {
    // No block is previewed here: its camera stops drawing.
    ui_state.preview.state = None;
    let conflicts: Vec<FileRef> = editor.conflicts.keys().cloned().collect();
    for file in conflicts {
        conflict_bar(ui, editor, &file, true);
        if editor.number_conflict(&file).is_some() {
            continue;
        }
        let differences = ui_state.balance.differences(&file);
        if !differences.is_empty() && editor.conflicts.contains_key(&file) {
            const SHOWN: usize = 5;
            let mut text = differences[..differences.len().min(SHOWN)].join("; ");
            if differences.len() > SHOWN {
                text += &format!("; and {} more", differences.len() - SHOWN);
            }
            ui.weak(text).on_hover_text(differences.join("\n"));
        }
    }
    ui_state.refs(editor);
    let refs = ui_state.refs.take();
    let facts = view::Facts {
        content: (ui_state.checker.result.as_ref()).map(|(of, content)| (*of, &**content)),
        refs: refs.as_ref().map(|(_, index)| index).unwrap(),
        errors,
    };
    let open = view::show(ui, editor, &mut ui_state.balance, &facts);
    ui_state.refs = refs;
    if let Some(file) = open {
        open_page(editor, ui_state, &file);
    }
}

/// Opens a file's page, from wherever it's named.
fn open_page(editor: &mut Editor, ui_state: &mut EditorUi, file: &FileRef) {
    ui_state.view = View::Files;
    report(editor, |editor| editor.open(file));
}

/// Runs `action`, putting its error in the status line.
fn report(editor: &mut Editor, action: impl FnOnce(&mut Editor) -> Result<(), String>) {
    if let Err(error) = action(editor) {
        editor.status = Some(error);
    }
}

/// The loader's errors, by the file each is about.
fn errors_by_file(editor: &Editor, ui_state: &EditorUi) -> BTreeMap<FileRef, Vec<String>> {
    let mut by_file: BTreeMap<FileRef, Vec<String>> = BTreeMap::new();
    for error in ui_state.checker.errors() {
        if let Some(file) = editor.project.file_of_error(error) {
            by_file.entry(file).or_default().push(error.clone());
        }
    }
    by_file
}

fn menu_bar(ui: &mut Ui, editor: &mut Editor, ui_state: &mut EditorUi) {
    egui::MenuBar::new().ui(ui, |ui| {
        ui.menu_button("File", |ui| {
            if ui
                .add_enabled(
                    editor.any_dirty(),
                    egui::Button::new("Save all").shortcut_text(ui.ctx().format_shortcut(&SAVE)),
                )
                .clicked()
            {
                save_all(editor, ui_state);
                ui.close();
            }
            if ui.button("Reload from disk").clicked() {
                editor.rescan();
                ui.close();
            }
        });
        ui.menu_button("Edit", |ui| {
            let (can_undo, can_redo) = match ui_state.view {
                View::Files => editor.can_undo_redo(),
                View::Balance => ui_state.balance.can_undo_redo(),
            };
            if ui
                .add_enabled(
                    can_undo,
                    egui::Button::new("Undo").shortcut_text(ui.ctx().format_shortcut(&UNDO)),
                )
                .clicked()
            {
                undo(editor, ui_state);
                ui.close();
            }
            if ui
                .add_enabled(
                    can_redo,
                    egui::Button::new("Redo").shortcut_text(ui.ctx().format_shortcut(&REDO)),
                )
                .clicked()
            {
                redo(editor, ui_state);
                ui.close();
            }
        });
        ui.separator();
        ui.selectable_value(&mut ui_state.view, View::Files, "Files")
            .on_hover_text("Each file on its own page");
        ui.selectable_value(&mut ui_state.view, View::Balance, "Balance")
            .on_hover_text("Materials, tools, machines, items, blocks and recipes side by side, to compare and tune");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(editor.project.root.display().to_string()).weak());
            if let Some(status) = &editor.status {
                ui.add(egui::Label::new(status.as_str()).truncate())
                    .on_hover_text(status);
            }
        });
    });
}

fn problems(ui: &mut Ui, editor: &mut Editor, ui_state: &mut EditorUi) {
    let current = ui_state.checker.is_current(editor.generation);
    let errors = ui_state.checker.errors().to_vec();
    ui.horizontal(|ui| {
        ui.strong("Problems");
        if !current {
            ui.spinner();
            ui.label(RichText::new("checking…").weak());
        } else if errors.is_empty() {
            ui.label(
                RichText::new("The mods load without errors")
                    .color(Color32::from_rgb(110, 190, 110)),
            );
        } else {
            ui.label(
                RichText::new(match errors.len() {
                    1 => "1 error".to_string(),
                    n => format!("{n} errors"),
                })
                .color(ERROR),
            );
        }
    });
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        let mut open = None;
        for file in editor.conflicts.keys() {
            if ui.link(format!("{file} changed on disk")).clicked() {
                open = Some(file.clone());
            }
        }
        if let Some(file) = open {
            ui_state.view = View::Files;
            editor.open = Some(file);
        }
        for error in &errors {
            let file = editor.project.file_of_error(error);
            let text = RichText::new(error).color(ERROR).monospace();
            match file {
                Some(file) => {
                    if ui
                        .link(text)
                        .on_hover_text(format!("Open {file}"))
                        .clicked()
                    {
                        open_page(editor, ui_state, &file);
                    }
                }
                None => {
                    ui.label(text);
                }
            }
        }
    });
}

fn file_list(
    ui: &mut Ui,
    editor: &mut Editor,
    ui_state: &mut EditorUi,
    errors: &BTreeMap<FileRef, Vec<String>>,
) {
    ui.add(
        TextEdit::singleline(&mut ui_state.search)
            .id(Id::new("search files"))
            .hint_text("Search files")
            .desired_width(f32::INFINITY),
    );
    let search = ui_state.search.to_lowercase();
    let mut open = None;
    let mut create = None;
    let mut cancel = false;
    let mut toggle = None;
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for module in &editor.project.mods {
            let title = match (&module.name, &module.id) {
                (Some(name), Some(id)) => format!("{name} ({id})"),
                _ => module.folder.clone(),
            };
            egui::CollapsingHeader::new(RichText::new(title).strong())
                .id_salt(("mod", &module.folder))
                .default_open(true)
                .show(ui, |ui| {
                    let files: Vec<FileRef> = module
                        .files
                        .iter()
                        .map(|path| FileRef::new(&module.folder, path))
                        .filter(|file| {
                            search.is_empty() || file.path.to_lowercase().contains(&search)
                        })
                        .collect();
                    let mut item = |ui: &mut Ui, file: &FileRef, label: &str| {
                        let selected = editor.open.as_ref() == Some(file);
                        let dirty = editor.is_dirty(file);
                        let mut text = RichText::new(if dirty {
                            format!("{label} •")
                        } else {
                            label.to_string()
                        });
                        if errors.contains_key(file) {
                            text = text.color(ERROR);
                        }
                        let response = ui.selectable_label(selected, text);
                        if response.clicked() {
                            open = Some(file.clone());
                        }
                        if let Some(errors) = errors.get(file) {
                            response.on_hover_text(errors.join("\n"));
                        }
                    };
                    if let Some(manifest) = files.iter().find(|f| f.kind() == FileKind::Manifest) {
                        item(ui, manifest, "mod.json5");
                    }
                    // Every kind, empty ones too, each with a + to add one.
                    let kinds = DefKind::ALL
                        .map(RefKind::Def)
                        .into_iter()
                        .chain([RefKind::Image, RefKind::Script]);
                    for kind in kinds {
                        let of_kind: Vec<&FileRef> = files
                            .iter()
                            .filter(|f| RefKind::of_path(&f.path).is_some_and(|(k, _)| k == kind))
                            .collect();
                        if !search.is_empty() && of_kind.is_empty() {
                            continue;
                        }
                        let folder = kind.folder();
                        let has_errors = of_kind.iter().any(|f| errors.contains_key(*f));
                        let mut heading =
                            RichText::new(format!("{} ({})", title_case(folder), of_kind.len()));
                        if has_errors {
                            heading = heading.color(ERROR);
                        } else if of_kind.is_empty() {
                            heading = heading.weak();
                        }
                        let id = ui.make_persistent_id(("kind", &module.folder, folder));
                        let adding_here = ui_state.adding.as_ref().is_some_and(|adding| {
                            adding.module == module.folder && adding.kind == kind
                        });
                        let mut state =
                            egui::collapsing_header::CollapsingState::load_with_default_open(
                                ui.ctx(),
                                id,
                                !search.is_empty(),
                            );
                        if adding_here {
                            state.set_open(true);
                        }
                        state
                            .show_header(ui, |ui| {
                                // The name folds and unfolds it too, not
                                // only the arrow.
                                if ui
                                    .add(egui::Label::new(heading).sense(egui::Sense::click()))
                                    .clicked()
                                {
                                    toggle = Some(id);
                                }
                                if ui
                                    .small_button("+")
                                    .on_hover_text(format!("Add a {}", kind.singular()))
                                    .clicked()
                                {
                                    ui_state.adding = Some(Adding {
                                        module: module.folder.clone(),
                                        kind,
                                        name: String::new(),
                                        error: None,
                                        focused: false,
                                    });
                                }
                            })
                            .body(|ui| {
                                if adding_here && let Some(adding) = &mut ui_state.adding {
                                    match new_name_field(ui, adding) {
                                        NameField::Typing => {}
                                        NameField::Make(made) => create = Some(made),
                                        NameField::Cancel => cancel = true,
                                    }
                                }
                                for file in of_kind {
                                    item(ui, file, file.location());
                                }
                            });
                    }
                });
        }
    });
    if let Some(id) = toggle
        && let Some(mut state) = egui::collapsing_header::CollapsingState::load(ui.ctx(), id)
    {
        state.toggle(ui);
        state.store(ui.ctx());
    }
    if cancel {
        ui_state.adding = None;
    }
    if let Some(adding) = create {
        let made = match adding.kind {
            RefKind::Def(kind) => editor.create(&adding.module, kind, &adding.name),
            RefKind::Image => editor.create_image(&adding.module, &adding.name, 1),
            RefKind::Script => editor.create_script(&adding.module, &adding.name),
        };
        match made {
            Ok(_) => {
                ui_state.adding = None;
                ui_state.tab = Tab::Form;
            }
            Err(error) => {
                // The name field takes the keyboard back, to fix the name.
                if let Some(open) = &mut ui_state.adding {
                    open.error = Some(error);
                    open.focused = false;
                }
            }
        }
    }
    if let Some(file) = open {
        report(editor, |editor| editor.open(&file));
    }
}

/// What to do about a file that changed on disk while it had changes that
/// aren't saved, if this one did, saying which it is if `named`. Returns
/// whether it was read again (or closed).
fn conflict_bar(ui: &mut Ui, editor: &mut Editor, file: &FileRef, named: bool) -> bool {
    let Some(disk) = editor.conflicts.get(file) else {
        return false;
    };
    if let Some(conflict) = editor.number_conflict(file) {
        let doc = &editor.docs[file];
        let here = doc
            .value
            .as_ref()
            .ok()
            .and_then(|value| value.at(&conflict.path));
        let label = |value: Option<&Json>| value.map_or_else(|| "not set".into(), write::inline);
        let path = path_text(&conflict.path);
        let mut choice = None;
        // A new version between press and release needs a new click.
        ui.push_id((file, &conflict.path, editor.generation), |ui| {
            ui.horizontal_wrapped(|ui| {
                if named {
                    ui.label(file.to_string());
                }
                ui.colored_label(
                    ERROR,
                    format!("Both changed {}", path.trim_start_matches('.')),
                );
                if ui.button(format!("Use mine ({})", label(here))).clicked() {
                    choice = Some(true);
                }
                if ui
                    .button(format!("Use disk ({})", label(conflict.disk.as_ref())))
                    .clicked()
                {
                    choice = Some(false);
                }
            });
        });
        if let Some(mine) = choice {
            report(editor, |editor| editor.resolve_number(file, mine));
        }
        return choice.is_some();
    }
    let deleted = disk.is_none();
    let mut reload = false;
    let mut keep = false;
    // A release after a rescan must not click a different action.
    ui.push_id((file, deleted), |ui| {
        ui.horizontal_wrapped(|ui| {
            let what = match (named, deleted) {
                (false, true) => "Deleted on disk".to_string(),
                (false, false) => "Changed on disk".to_string(),
                (true, true) => format!("{file} was deleted on disk, with changes here not saved"),
                (true, false) => format!("{file} changed on disk, with changes here not saved"),
            };
            ui.colored_label(ERROR, what);
            reload = ui
                .button(if deleted {
                    "Discard edits"
                } else {
                    "Reload from disk"
                })
                .on_hover_text("Discard your edits and use what's on disk")
                .clicked();
            keep = ui
                .button(if deleted {
                    "Keep and recreate"
                } else {
                    "Keep and save"
                })
                .on_hover_text("Replace the file on disk with your edits")
                .clicked();
        });
    });
    if reload {
        report(editor, |editor| {
            if deleted {
                editor.discard_deleted(file)
            } else {
                editor.reload(file)
            }
        });
    } else if keep {
        report(editor, |editor| editor.keep(file));
    }
    reload
}

/// What the name field of a file being added asks for.
enum NameField {
    Typing,
    /// Enter: make it.
    Make(Adding),
    /// Escape, or clicking away before typing a name: don't.
    Cancel,
}

/// The name field of a file being added, at the top of its kind's list.
fn new_name_field(ui: &mut Ui, adding: &mut Adding) -> NameField {
    let response = ui.add(
        TextEdit::singleline(&mut adding.name)
            .id(Id::new((
                "new file name",
                &adding.module,
                adding.kind.folder(),
            )))
            .hint_text(format!("new {} name, then Enter", adding.kind.singular()))
            .desired_width(f32::INFINITY),
    );
    if !adding.focused {
        response.request_focus();
        adding.focused = true;
    }
    if let Some(error) = &adding.error {
        ui.label(RichText::new(error).color(ERROR).small());
    }
    let (enter, escape) = ui.input(|input| {
        (
            input.key_pressed(Key::Enter),
            input.key_pressed(Key::Escape),
        )
    });
    if !response.lost_focus() {
        NameField::Typing
    } else if escape || adding.name.is_empty() {
        NameField::Cancel
    } else if enter {
        NameField::Make(adding.clone())
    } else {
        // Clicked away with a name typed: it waits, to be clicked again.
        NameField::Typing
    }
}

fn open_file(
    ui: &mut Ui,
    editor: &mut Editor,
    ui_state: &mut EditorUi,
    errors: &BTreeMap<FileRef, Vec<String>>,
    now: f64,
) {
    // Only a block or an item has a 3D preview: with anything else open,
    // its camera stops drawing.
    let previewed = editor
        .open
        .as_ref()
        .is_some_and(|file| matches!(file.kind(), FileKind::Def(DefKind::Blocks | DefKind::Items)));
    if !previewed {
        ui_state.preview.state = None;
    }
    let Some(file) = editor.open.clone() else {
        ui.centered_and_justified(|ui| {
            ui.label(
                RichText::new("Pick a file on the left, or add one with the + beside its kind.")
                    .weak(),
            );
        });
        return;
    };
    if conflict_bar(ui, editor, &file, false) {
        return;
    }
    if file.kind() == FileKind::Image {
        return image_file(ui, editor, ui_state, &file, now);
    }
    if file.kind() == FileKind::Script {
        return script_file(ui, editor, ui_state, &file, errors, now);
    }
    // The form needs about 560 points beside a preview of 240 or more:
    // with less, the preview folds above the form, below the file's header.
    let folded = previewed && ui.available_width() < FOLD_PREVIEW_BELOW;
    if previewed && !folded {
        // Its width is kept in a range, so a long state's name can't
        // widen it over the form.
        egui::Panel::right("preview")
            .resizable(true)
            .default_size(330.0)
            .size_range(240.0..=480.0)
            .show(ui, |ui| {
                preview_panel(ui, editor, ui_state, &file, 400.0, now)
            });
        // What's beside it keeps to what's left.
        let left = ui.available_rect_before_wrap();
        ui.set_clip_rect(ui.clip_rect().intersect(left));
    }
    let Some(schema) = ui_state.schema(file.kind(), &file).cloned() else {
        ui.label(format!("{file} isn't a file the editor edits yet."));
        return;
    };
    let Some(doc) = editor.docs.get_mut(&file) else {
        return;
    };
    ui.horizontal(|ui| {
        ui.heading(file.to_string());
        let kind = match file.kind() {
            FileKind::Def(kind) => kind.singular(),
            FileKind::Manifest => "manifest",
            FileKind::Image => "image",
            FileKind::Script => "script",
            FileKind::Other => "file",
        };
        ui.label(RichText::new(kind).weak());
        if doc.dirty() {
            ui.label(RichText::new("• unsaved").color(UNSAVED));
        }
    });
    let mut action = None;
    ui.horizontal(|ui| {
        ui.selectable_value(&mut ui_state.tab, Tab::Form, "Form");
        ui.selectable_value(&mut ui_state.tab, Tab::Json5, "JSON5");
        ui.separator();
        if ui
            .add_enabled(doc.dirty(), egui::Button::new("Revert"))
            .on_hover_text("Throw away the changes and read the file again")
            .clicked()
        {
            action = Some("revert");
        }
        if renamable(&file)
            && ui
                .button("Rename…")
                .on_hover_text("Rename it, and every reference to it")
                .clicked()
        {
            ui_state.renaming = Some((file.clone(), file.location().to_string(), None));
        }
        if file.kind() != FileKind::Manifest && ui.button("Delete…").clicked() {
            ui_state.deleting = Some(file.clone());
        }
    });
    if let Some(errors) = errors.get(&file) {
        for error in errors {
            ui.label(RichText::new(error).color(ERROR));
        }
    }
    let mut goto = None;
    used_by(ui, &file, ui_state.refs(editor), &mut goto);
    if file.kind() == FileKind::Def(DefKind::Textures) {
        texture_previews(ui, editor, ui_state, &file, now);
    }
    if folded {
        // A share of the height, so the form stays in view below it; and
        // nothing drawn while it's folded.
        let largest = (ui.available_height() * 0.4).max(120.0);
        let shown = egui::CollapsingHeader::new("3D preview")
            .id_salt("preview fold")
            .show(ui, |ui| {
                preview_panel(ui, editor, ui_state, &file, largest, now)
            });
        if shown.body_returned.is_none() {
            ui_state.preview.state = None;
        }
    }
    let refs_index = ui_state.refs.take();
    let Some(doc) = editor.docs.get_mut(&file) else {
        ui_state.refs = refs_index;
        return;
    };
    ui.separator();
    let mut changed = false;
    let has_draft = doc.has_draft();
    match ui_state.tab {
        Tab::Form => match &mut doc.value {
            Ok(_) if has_draft => {
                ui.label(RichText::new("The JSON5 typed in this file doesn't read.").color(ERROR));
                ui.label("Fix it in the JSON5 tab, or Revert.");
            }
            Ok(value) => {
                let before = value.clone();
                let mut row = None;
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    let id = Id::new(("form", &file));
                    let refs = refs_index.as_ref().map(|(_, index)| form::Refs {
                        index,
                        module: &file.module,
                    });
                    let output = form::show(ui, id, Node::root(schema.as_value()), value, refs);
                    row = output.row;
                    changed |= output.changed;
                    goto = goto.take().or(output.open);
                });
                if changed && let Err(error) = doc.changed_from(before, Some(now), row.as_ref()) {
                    editor.status = Some(error);
                }
            }
            Err(error) => {
                ui.label(RichText::new(format!("This file doesn't read: {error}")).color(ERROR));
                ui.label("Fix it in the JSON5 tab.");
            }
        },
        Tab::Json5 => {
            let mut text = doc.text();
            let parsed = Json::parse(&text);
            if let Err(error) = &parsed {
                ui.label(RichText::new(error).color(ERROR));
            } else if has_draft {
                ui.colored_label(
                    ERROR,
                    "Can't apply a pending rename. Check for duplicate keys or Revert.",
                );
            }
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let response = ui.add(
                    TextEdit::multiline(&mut text)
                        .id(Id::new(("json5", &file)))
                        .code_editor()
                        .desired_width(f32::INFINITY)
                        .desired_rows(30),
                );
                if !response.changed() {
                    return;
                }
                doc.type_json(text, now);
                changed = true;
            });
        }
    }
    ui_state.refs = refs_index;
    if changed {
        editor.generation += 1;
    }
    if let Some(target) = goto {
        report(editor, |editor| editor.open(&target));
    }
    if action == Some("revert") {
        report(editor, |editor| editor.reload(&file));
    }
}

/// A block's 3D preview, with which of its states and how they're laid
/// out; or an item's icon, and its block's preview if it places one.
/// `largest` is the most the preview's image may take, across and down.
fn preview_panel(
    ui: &mut Ui,
    editor: &Editor,
    ui_state: &mut EditorUi,
    file: &FileRef,
    largest: f32,
    now: f64,
) {
    use crate::preview3d::Layout;
    use defaria_core::content::{BlockState, StateName};

    let (Some(content), Some(id)) = (
        ui_state.checker.content().cloned(),
        ui_state.refs(editor).id_of(file),
    ) else {
        ui.spinner();
        return;
    };
    let fresh = ui_state.preview_file.as_ref() != Some(file);
    ui_state.preview_file = Some(file.clone());
    // The states it can show: a block's, or the block an item places.
    let (states, icon): (Vec<BlockState>, Option<u32>) = match file.kind() {
        FileKind::Def(DefKind::Blocks) => match content.block(&id) {
            Some(block) => (
                (block.first_state..block.first_state + block.state_count)
                    .map(BlockState)
                    .collect(),
                None,
            ),
            None => (Vec::new(), None),
        },
        _ => match content
            .default_item(&id)
            .and_then(|item| content.item_state(item))
        {
            Some(info) => (info.block.into_iter().collect(), info.texture),
            None => (Vec::new(), None),
        },
    };
    let current = ui_state
        .preview
        .state
        .filter(|state| states.contains(state));
    if fresh || current.is_none() {
        ui_state.preview.state = states.first().copied();
        if file.kind() == FileKind::Def(DefKind::Blocks)
            && let Some(block) = content.block(&id)
        {
            ui_state.preview.state = Some(block.default_state());
        }
    }
    if let Some(texture) = icon.and_then(|i| content.textures.get(i as usize)) {
        ui.label("Icon");
        let frames = ui_state.previews.frames(editor, texture);
        let frame = preview::frame_at(texture, frames.len(), now);
        ui_state
            .previews
            .tile(ui, "item icon", &frames[frame], 64.0, 1);
    }
    let Some(state) = ui_state.preview.state else {
        if icon.is_none() {
            ui.label(RichText::new("Nothing to preview: the loader didn't make it.").weak());
        }
        return;
    };
    let name = |state: BlockState| {
        let info = content.state(state);
        if info.values.is_empty() {
            "default".to_string()
        } else {
            StateName::new("", info.values.iter().cloned())
                .to_string()
                .trim_start_matches('[')
                .trim_end_matches(']')
                .to_string()
        }
    };
    // The panel can be narrow: the pickers wrap, and a long state's name
    // (a wire's every side) is cut short to fit.
    let room = ui.available_width();
    ui.horizontal_wrapped(|ui| {
        if states.len() > 1 {
            let width = room.min(180.0);
            let fits = ((width - 30.0) / 7.0).max(4.0) as usize;
            let mut shown = name(state);
            if shown.chars().count() > fits {
                shown = shown.chars().take(fits - 1).collect::<String>() + "…";
            }
            ComboBox::from_id_salt("preview state")
                .selected_text(shown)
                .width(width)
                .show_ui(ui, |ui| {
                    for option in &states {
                        ui.selectable_value(
                            &mut ui_state.preview.state,
                            Some(*option),
                            name(*option),
                        );
                    }
                });
        }
        ComboBox::from_id_salt("preview layout")
            .selected_text(ui_state.preview.layout.label())
            .show_ui(ui, |ui| {
                for layout in Layout::ALL {
                    ui.selectable_value(&mut ui_state.preview.layout, layout, layout.label());
                }
            });
    });
    let Some(texture) = ui_state.preview.texture else {
        return;
    };
    let size = ui.available_width().min(largest);
    let response = ui.add(
        egui::Image::new((texture, egui::vec2(size, size))).sense(egui::Sense::click_and_drag()),
    );
    let response = response.on_hover_text("Drag to turn it, scroll to come closer");
    if response.dragged() {
        let delta = response.drag_delta();
        ui_state.preview.yaw -= delta.x * 0.01;
        ui_state.preview.pitch = (ui_state.preview.pitch + delta.y * 0.01).clamp(-1.5, 1.5);
    }
    if response.hovered() {
        let scroll = ui.input(|input| input.smooth_scroll_delta.y);
        ui_state.preview.distance = (ui_state.preview.distance - scroll * 0.01).clamp(1.5, 12.0);
    }
}

/// A texture file's textures, as the game draws them: one for each set of
/// materials its inputs are given.
fn texture_previews(
    ui: &mut Ui,
    editor: &Editor,
    ui_state: &mut EditorUi,
    file: &FileRef,
    now: f64,
) {
    let (Some(content), Some(id)) = (
        ui_state.checker.content().cloned(),
        ui_state.refs(editor).id_of(file),
    ) else {
        return;
    };
    let textures = preview::textures_of(&content, &id);
    if textures.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for texture in textures {
            let frames = ui_state.previews.frames(editor, texture);
            let frame = preview::frame_at(texture, frames.len(), now);
            ui_state
                .previews
                .tile(
                    ui,
                    &format!("texture {}", texture.id),
                    &frames[frame],
                    48.0,
                    1,
                )
                .on_hover_text(&texture.id);
            if frames.len() > 1 {
                ui.ctx().request_repaint();
            }
        }
    });
}

/// A script open in the code editor, with its header and the errors
/// loading it gave.
fn script_file(
    ui: &mut Ui,
    editor: &mut Editor,
    ui_state: &mut EditorUi,
    file: &FileRef,
    errors: &BTreeMap<FileRef, Vec<String>>,
    now: f64,
) {
    let Some(script) = editor.scripts.get(file) else {
        return;
    };
    let dirty = script.dirty();
    ui.horizontal(|ui| {
        ui.heading(file.to_string());
        ui.label(RichText::new("script").weak());
        if dirty {
            ui.label(RichText::new("• unsaved").color(UNSAVED));
        }
    });
    let mut action = None;
    ui.horizontal(|ui| {
        if ui.add_enabled(dirty, egui::Button::new("Revert")).clicked() {
            action = Some("revert");
        }
        if ui
            .button("Open externally")
            .on_hover_text("Open it in the system's editor for Luau (with luau-lsp, say); saving there shows here")
            .clicked()
        {
            action = Some("external");
        }
        if ui.button("Rename…").on_hover_text("Rename it, and every reference to it").clicked() {
            ui_state.renaming = Some((file.clone(), file.location().to_string(), None));
        }
        if ui.button("Delete…").clicked() {
            ui_state.deleting = Some(file.clone());
        }
    });
    let mut goto = None;
    used_by(ui, file, ui_state.refs(editor), &mut goto);
    let asset_path = Previews::asset_path(editor, file);
    let failing =
        crate::code::error_lines(errors.get(file).map_or(&[][..], Vec::as_slice), &asset_path);
    if let Some(file_errors) = errors.get(file) {
        for error in file_errors {
            ui.label(RichText::new(error).color(ERROR));
        }
    }
    ui.separator();
    if let Some(script) = editor.scripts.get_mut(file)
        && crate::code::show(ui, script, &failing, now)
    {
        editor.generation += 1;
    }
    match action {
        Some("revert") => report(editor, |editor| editor.reload(file)),
        Some("external") => open_externally(&editor.project.path_of(file)),
        _ => {}
    }
    if let Some(target) = goto {
        report(editor, |editor| editor.open(&target));
    }
}

/// An image open in the pixel editor, with its header.
fn image_file(ui: &mut Ui, editor: &mut Editor, ui_state: &mut EditorUi, file: &FileRef, now: f64) {
    let Some(image) = editor.images.get(file) else {
        return;
    };
    let dirty = image.dirty();
    let frames = match image.frames() {
        1 => "1 frame".to_string(),
        n => format!("{n} frames"),
    };
    let size = format!("16 × {}, {frames}", image.height);
    ui.horizontal(|ui| {
        ui.heading(file.to_string());
        ui.label(RichText::new(format!("image, {size}")).weak());
        if dirty {
            ui.label(RichText::new("• unsaved").color(UNSAVED));
        }
    });
    let mut action = None;
    ui.horizontal(|ui| {
        if ui.add_enabled(dirty, egui::Button::new("Revert")).clicked() {
            action = Some("revert");
        }
        if ui
            .button("Open in Aseprite")
            .on_hover_text(
                "Open it in Aseprite, or the system's image editor; saving there shows here",
            )
            .clicked()
        {
            action = Some("external");
        }
        if ui
            .button("Rename…")
            .on_hover_text("Rename it, and every reference to it")
            .clicked()
        {
            ui_state.renaming = Some((file.clone(), file.location().to_string(), None));
        }
        if ui.button("Delete…").clicked() {
            ui_state.deleting = Some(file.clone());
        }
    });
    let mut goto = None;
    used_by(ui, file, ui_state.refs(editor), &mut goto);
    ui.separator();
    let content = ui_state.checker.content().cloned();
    let refs = ui_state.refs.take();
    let index = refs.as_ref().map(|(_, index)| index);
    let empty = RefIndex::default();
    let opened = pixels::show(
        ui,
        editor,
        file,
        &mut ui_state.pixels,
        &mut ui_state.previews,
        content.as_deref(),
        index.unwrap_or(&empty),
        now,
    );
    ui_state.refs = refs;
    match action {
        Some("revert") => report(editor, |editor| editor.reload(file)),
        Some("external") => open_externally(&editor.project.path_of(file)),
        _ => {}
    }
    if let Some(target) = goto.or(opened) {
        report(editor, |editor| editor.open(&target));
    }
}

/// Opens a file in Aseprite if it's installed, or else in the system's
/// own editor for it. The editor picks up what's saved there when it next
/// reads the folder.
pub fn open_externally(path: &std::path::Path) {
    use std::process::Command;
    let result = if cfg!(target_os = "macos") {
        let aseprite = std::path::Path::new("/Applications/Aseprite.app").exists()
            && path.extension().is_some_and(|e| e == "png");
        if aseprite {
            Command::new("open")
                .arg("-a")
                .arg("Aseprite")
                .arg(path)
                .spawn()
        } else {
            Command::new("open").arg(path).spawn()
        }
    } else if cfg!(target_os = "windows") {
        Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(path)
            .spawn()
    } else {
        Command::new("xdg-open").arg(path).spawn()
    };
    if let Err(error) = result {
        bevy::log::warn!("can't open {}: {error}", path.display());
    }
}

/// The files that name `file`, each a link to the place in it.
fn used_by(ui: &mut Ui, file: &FileRef, index: &RefIndex, goto: &mut Option<FileRef>) {
    let uses = index.uses.get(file).map_or(&[][..], Vec::as_slice);
    let mut files: Vec<&FileRef> = uses.iter().map(|u| &u.file).collect();
    files.dedup();
    let title = match files.len() {
        0 => "Nothing names it".to_string(),
        1 => "Used by 1 file".to_string(),
        n => format!("Used by {n} files"),
    };
    egui::CollapsingHeader::new(RichText::new(title).small())
        .id_salt(("used by", file))
        .enabled(!uses.is_empty())
        .show(ui, |ui| {
            for reference in uses {
                let text = format!(
                    "{}  {}",
                    reference.file,
                    crate::value::path_text(&reference.path)
                );
                if ui.link(RichText::new(text).monospace().small()).clicked() {
                    *goto = Some(reference.file.clone());
                }
            }
        });
}

fn rename_window(ctx: &Context, editor: &mut Editor, ui_state: &mut EditorUi) {
    let Some((file, name, error)) = &mut ui_state.renaming else {
        return;
    };
    // Gone (deleted, or renamed elsewhere): nothing to rename.
    let mut done = !editor.project.contains(file);
    let modal = egui::Modal::new(Id::new("rename")).show(ctx, |ui| {
        ui.label(format!("Rename {file}, and every reference to it, to:"));
        let response = ui.add(TextEdit::singleline(name).id(Id::new("rename name")));
        response.request_focus();
        if let Some(error) = error {
            ui.label(RichText::new(error.as_str()).color(ERROR));
        }
        ui.label(
            RichText::new("This saves every file it changes, and can't be undone.")
                .weak()
                .small(),
        );
        // Names the reference index can't follow yet.
        let unfollowed = match file.kind() {
            FileKind::Def(DefKind::Materials) => Some(
                "A material named in a property's values or default, or in a \
                 `properties` or `when`, isn't renamed: check Problems after.",
            ),
            FileKind::Def(DefKind::Models) => Some(
                "A model named by a pattern (`stairs_{shape}_{half}`) isn't \
                 renamed: check Problems after.",
            ),
            _ => None,
        };
        if matches!(file.kind(), FileKind::Def(_)) {
            ui.label(
                RichText::new("An id written in a script (`\"mod:name\"`) isn't renamed.")
                    .weak()
                    .small(),
            );
        }
        if let Some(note) = unfollowed {
            ui.label(RichText::new(note).color(UNSAVED).small());
        }
        ui.horizontal(|ui| {
            // Enter renames: the window is modal, so it's meant for this.
            let enter = ui.input(|input| input.key_pressed(Key::Enter));
            if ui.button("Rename").clicked() || enter {
                match editor.rename(file, name) {
                    Ok(_) => done = true,
                    Err(problem) => *error = Some(problem),
                }
            }
            if ui.button("Cancel").clicked() {
                done = true;
            }
        });
    });
    if done || modal.should_close() {
        ui_state.renaming = None;
    }
}

fn delete_window(ctx: &Context, editor: &mut Editor, ui_state: &mut EditorUi) {
    let Some(file) = ui_state.deleting.clone() else {
        return;
    };
    let mut done = false;
    let modal = egui::Modal::new(Id::new("delete")).show(ctx, |ui| {
        ui.label(format!("Delete {file} from disk?"));
        ui.horizontal(|ui| {
            if ui.button(RichText::new("Delete").color(ERROR)).clicked() {
                report(editor, |editor| editor.delete(&file));
                done = true;
            }
            if ui.button("Cancel").clicked() {
                done = true;
            }
        });
    });
    // Escape, or a click outside, cancels.
    if done || modal.should_close() {
        ui_state.deleting = None;
    }
}

fn quit_window(ctx: &Context, editor: &mut Editor, ui_state: &mut EditorUi) {
    if !ui_state.quitting {
        return;
    }
    if !editor.any_dirty() {
        ui_state.quit = true;
        return;
    }
    let modal = egui::Modal::new(Id::new("quit")).show(ctx, |ui| {
        let dirty: Vec<String> = editor
            .dirty_files()
            .iter()
            .map(FileRef::to_string)
            .collect();
        ui.label("These files have changes that aren't saved:");
        for file in &dirty {
            ui.label(RichText::new(file).monospace());
        }
        ui.horizontal(|ui| {
            if ui.button("Save all and close").clicked() {
                match editor.save_all() {
                    Ok(()) => ui_state.quit = true,
                    Err(error) => {
                        ui_state.quitting = false;
                        editor.status = Some(error);
                    }
                }
            }
            if ui
                .button(RichText::new("Close without saving").color(ERROR))
                .clicked()
            {
                ui_state.quit = true;
            }
            if ui.button("Cancel").clicked() {
                ui_state.quitting = false;
            }
        });
    });
    if modal.should_close() {
        ui_state.quitting = false;
    }
}

#[cfg(test)]
mod tests {
    use defaria_core::content::mods_dir;

    use super::*;
    use crate::project::Project;

    /// The whole editor draws with each of the base game's files open, in
    /// both tabs, without changing any of them.
    #[test]
    fn every_file_draws_in_both_tabs() {
        let ctx = Context::default();
        let mut editor = Editor::new(Project::scan(&mods_dir()));
        let mut ui_state = EditorUi::default();
        let files: Vec<FileRef> = editor
            .project
            .files()
            .filter(|f| f.kind() != FileKind::Other)
            .collect();
        assert!(files.len() > 20);
        for file in files {
            editor.open(&file).unwrap();
            for tab in [Tab::Form, Tab::Json5] {
                ui_state.tab = tab;
                for _ in 0..2 {
                    let mut output = ctx.run_ui(Default::default(), |ui| {
                        draw(ui.ctx(), &mut editor, &mut ui_state, 0.0);
                    });
                    output.textures_delta.clear();
                }
            }
            assert!(!editor.any_dirty(), "{file}");
        }
        assert_eq!(editor.generation, 0);
    }

    /// Once a draft is gone (undone or reverted), the JSON5 tab shows the
    /// file again, though the file on disk doesn't read.
    #[test]
    fn the_json5_tab_shows_the_file_once_a_draft_is_gone() {
        let root =
            std::env::temp_dir().join(format!("defaria-editor-ui-draft-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let module = root.join("demo");
        std::fs::create_dir_all(module.join("materials")).unwrap();
        std::fs::write(module.join("mod.json5"), r#"{ id: "demo", name: "Demo" }"#).unwrap();
        std::fs::write(module.join("materials/rock.json5"), "{ broken").unwrap();
        let ctx = Context::default();
        let mut editor = Editor::new(Project::scan(&root));
        let mut ui_state = EditorUi {
            tab: Tab::Json5,
            ..EditorUi::default()
        };
        let rock = FileRef::new("demo", "materials/rock.json5");
        editor.open(&rock).unwrap();
        let frame = |editor: &mut Editor, ui_state: &mut EditorUi| {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                draw(ui.ctx(), editor, ui_state, 0.0);
            });
            output.textures_delta.clear();
            let expected = editor.docs[&rock].text();
            assert!(
                output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Text(text) if text.galley.text() == expected
                )),
                "JSON5 tab did not display {expected}"
            );
        };
        frame(&mut editor, &mut ui_state);
        // What typing does: the text shown, kept as the draft.
        editor.current().unwrap().type_json("XYZZY".into(), 0.0);
        frame(&mut editor, &mut ui_state);
        assert!(editor.undo());
        frame(&mut editor, &mut ui_state);
        assert_eq!(editor.docs[&rock].text(), "{ broken");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Once a draft of a file that reads is undone or reverted, the JSON5
    /// tab shows the file again.
    #[test]
    fn the_json5_tab_shows_a_file_that_reads_once_its_draft_is_gone() {
        let root = std::env::temp_dir().join(format!(
            "defaria-editor-ui-draft-reads-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let module = root.join("demo");
        std::fs::create_dir_all(module.join("materials")).unwrap();
        std::fs::write(module.join("mod.json5"), r#"{ id: "demo", name: "Demo" }"#).unwrap();
        std::fs::write(
            module.join("materials/rock.json5"),
            r##"{ name: "Rock", palette: ["#000"], hardness: 1, weight: 2 }"##,
        )
        .unwrap();
        let ctx = Context::default();
        let mut editor = Editor::new(Project::scan(&root));
        let mut ui_state = EditorUi {
            tab: Tab::Json5,
            ..EditorUi::default()
        };
        let rock = FileRef::new("demo", "materials/rock.json5");
        editor.open(&rock).unwrap();
        let frame = |editor: &mut Editor, ui_state: &mut EditorUi| {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                draw(ui.ctx(), editor, ui_state, 0.0);
            });
            output.textures_delta.clear();
            let expected = editor.docs[&rock].text();
            assert!(
                output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Text(text) if text.galley.text() == expected
                )),
                "JSON5 tab did not display {expected}"
            );
        };
        for drop_it in [
            (|editor: &mut Editor| assert!(editor.undo())) as fn(&mut Editor),
            |editor: &mut Editor| editor.current().unwrap().revert(),
        ] {
            frame(&mut editor, &mut ui_state);
            editor.current().unwrap().type_json("XYZZY".into(), 0.0);
            frame(&mut editor, &mut ui_state);
            drop_it(&mut editor);
            frame(&mut editor, &mut ui_state);
            let shown = Json::parse(&editor.docs[&rock].text()).unwrap();
            assert_eq!(Some(&shown), editor.docs[&rock].value.as_ref().ok());
        }
        // Redo brings the undone draft back into view.
        editor.current().unwrap().type_json("XYZZY".into(), 0.0);
        frame(&mut editor, &mut ui_state);
        assert!(editor.undo());
        frame(&mut editor, &mut ui_state);
        assert!(editor.redo());
        frame(&mut editor, &mut ui_state);
        assert_eq!(editor.docs[&rock].text(), "XYZZY");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn releasing_a_conflict_button_after_the_file_returns_cannot_overwrite_it() {
        let root = std::env::temp_dir().join(format!("defaria-reappeared-{}", std::process::id()));
        let folder = root.join("demo");
        std::fs::create_dir_all(folder.join("materials")).unwrap();
        std::fs::write(folder.join("mod.json5"), "{id:'demo',name:'Demo'}").unwrap();
        let file = FileRef::new("demo", "materials/rock.json5");
        let path = folder.join(&file.path);
        std::fs::write(&path, "{name:'Old'}").unwrap();
        let mut editor = Editor::new(Project::scan(&root));
        editor.open(&file).unwrap();
        editor
            .current()
            .unwrap()
            .type_json("{name:'Mine'}".into(), 0.0);
        std::fs::remove_file(&path).unwrap();
        editor.rescan();
        let ctx = Context::default();
        let mut state = EditorUi::default();
        let mut frame = |editor: &mut Editor, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| draw(ui.ctx(), editor, &mut state, 1.0));
            output.textures_delta.clear();
            output.shapes
        };
        frame(&mut editor, vec![]);
        let pos = frame(&mut editor, vec![])
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Keep and recreate" => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()).center())
                }
                _ => None,
            })
            .unwrap();
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(&mut editor, vec![egui::Event::PointerMoved(pos)]);
        frame(&mut editor, vec![button(true)]);
        std::fs::write(&path, "{name:'Back'}").unwrap();
        editor.rescan();
        frame(&mut editor, vec![button(false)]);
        assert!(editor.is_dirty(&file));
        assert_eq!(std::fs::read_to_string(path).unwrap(), "{name:'Back'}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn moving_identical_rows_in_the_form_moves_their_distinct_comments() {
        let ctx = Context::default();
        let mut editor = Editor::new(Project::scan(&mods_dir()));
        let mut ui_state = EditorUi::default();
        let file = FileRef::new("defaria", "materials/sailwood.json5");
        editor.open(&file).unwrap();
        let before = "{palette:['#333333' /* one */, '#333333' /* two */]}";
        editor.current().unwrap().type_json(before.into(), 0.0);
        let mut frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut output =
                ctx.run_ui(input, |ui| draw(ui.ctx(), &mut editor, &mut ui_state, 1.0));
            output.textures_delta.clear();
            output.shapes
        };
        frame(vec![]);
        let arrow = frame(vec![])
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "⏷" => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()).center())
                }
                _ => None,
            })
            .unwrap();
        frame(vec![egui::Event::PointerMoved(arrow)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos: arrow,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }]);
        }
        let doc = editor.current().unwrap();
        assert_eq!(
            doc.text(),
            "{palette:['#333333' /* two */, '#333333' /* one */]}"
        );
        assert!(doc.dirty() && doc.undo());
        assert_eq!(doc.text(), before);
    }

    /// Escape closes the delete window, and deletes nothing.
    #[test]
    fn escape_cancels_deleting() {
        let ctx = Context::default();
        let mut editor = Editor::new(Project::scan(&mods_dir()));
        let mut ui_state = EditorUi::default();
        let stone = FileRef::new("defaria", "blocks/stone.json5");
        ui_state.deleting = Some(stone.clone());
        for escape in [false, true, false] {
            let mut input = egui::RawInput::default();
            if escape {
                input.events.push(egui::Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                });
            }
            let mut output =
                ctx.run_ui(input, |ui| draw(ui.ctx(), &mut editor, &mut ui_state, 0.0));
            output.textures_delta.clear();
        }
        assert_eq!(ui_state.deleting, None);
        assert!(editor.project.contains(&stone));
    }

    /// In a narrow window the preview folds above the form, and draws
    /// nothing while folded; in a wide one it's beside the form.
    #[test]
    fn the_preview_folds_in_a_narrow_window() {
        let mut editor = Editor::new(Project::scan(&mods_dir()));
        let mut ui_state = EditorUi::default();
        editor
            .open(&FileRef::new("defaria", "blocks/stone.json5"))
            .unwrap();
        // The content the preview shows comes from the loader's check.
        ui_state.checker.result = Some((
            0,
            std::sync::Arc::new(crate::check::load(&editor.project, &[])),
        ));
        let screen = |width: f32| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 800.0),
            )),
            ..Default::default()
        };
        // Wide: beside the form.
        let ctx = Context::default();
        let frame = |input: egui::RawInput, editor: &mut Editor, ui_state: &mut EditorUi| {
            let mut output = ctx.run_ui(input, |ui| draw(ui.ctx(), editor, ui_state, 0.0));
            output.textures_delta.clear();
            output.shapes
        };
        for _ in 0..3 {
            frame(screen(1600.0), &mut editor, &mut ui_state);
        }
        assert!(ui_state.preview.state.is_some());
        // Narrow: folded, drawing nothing, until its header is clicked.
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = frame(screen(800.0), &mut editor, &mut ui_state);
        }
        assert!(ui_state.preview.state.is_none());
        let header = shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == "3D preview" => {
                    Some(text.galley.rect.translate(text.pos.to_vec2()).center())
                }
                _ => None,
            })
            .expect("the fold's header");
        let events = [
            vec![egui::Event::PointerMoved(header)],
            vec![egui::Event::PointerButton {
                pos: header,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            }],
            vec![egui::Event::PointerButton {
                pos: header,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
            vec![],
            vec![],
        ];
        for events in events {
            frame(
                egui::RawInput {
                    events,
                    ..screen(800.0)
                },
                &mut editor,
                &mut ui_state,
            );
        }
        assert!(ui_state.preview.state.is_some());
    }
}
