//! How the editor is drawn: the mods and their files on the left, the open
//! file's form (or its JSON5) in the middle, and what the loader says is
//! wrong at the bottom.

use std::collections::{BTreeMap, HashMap};

use bevy_egui::egui::{
    self, Align, Color32, ComboBox, Context, Id, Key, KeyboardShortcut, Layout, Modifiers, Panel,
    RichText, ScrollArea, TextEdit, Ui, UiBuilder,
};
use defaria_core::content::DefKind;
use schemars::Schema;

use crate::{
    check::Checker,
    editor::Editor,
    form::{self, ERROR},
    pixels::{self, PixelState},
    preview::{self, Previews},
    project::{FileKind, FileRef},
    refs::{RefIndex, RefKind, renamable},
    schema::Node,
    value::Json,
};

const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const SAVE_ALL: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);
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

/// The UI's own state, beside the [`Editor`]'s.
#[derive(bevy::prelude::Resource, Default)]
pub struct EditorUi {
    pub tab: Tab,
    /// Filters the file list.
    pub search: String,
    /// The loader's check of the mods as edited.
    pub checker: Checker,
    /// The JSON5 tab's text, for the file it's of, and the value it was
    /// written from (to notice the value changing elsewhere).
    raw: Option<(FileRef, Json, String)>,
    /// The new file window, when it's open.
    pub new_file: Option<NewFile>,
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

/// The new file window's fields.
#[derive(Debug, Clone, Default)]
pub struct NewFile {
    pub module: String,
    pub kind: Option<RefKind>,
    pub name: String,
    /// How many frames a new image has.
    pub frames: u32,
    pub error: Option<String>,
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
    shortcuts(ctx, editor);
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
    Panel::left("files")
        .resizable(true)
        .default_size(260.0)
        .show(&mut root, |ui| file_list(ui, editor, ui_state, &errors));
    egui::CentralPanel::default_margins().show(&mut root, |ui| {
        open_file(ui, editor, ui_state, &errors, now)
    });
    new_file_window(ctx, editor, ui_state);
    rename_window(ctx, editor, ui_state);
    delete_window(ctx, editor, ui_state);
    quit_window(ctx, editor, ui_state);
}

fn shortcuts(ctx: &Context, editor: &mut Editor) {
    // The longest shortcut first, or ⌘S would take ⌘⇧S.
    if ctx.input_mut(|input| input.consume_shortcut(&SAVE_ALL)) {
        report(editor, |editor| editor.save_all());
    }
    if ctx.input_mut(|input| input.consume_shortcut(&SAVE))
        && let Some(file) = editor.open.clone()
    {
        report(editor, |editor| editor.save(&file));
    }
    if ctx.input_mut(|input| input.consume_shortcut(&REDO)) {
        editor.redo();
    }
    if ctx.input_mut(|input| input.consume_shortcut(&UNDO)) {
        editor.undo();
    }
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
            if ui.button("New…").clicked() {
                ui_state.new_file = Some(NewFile {
                    module: editor
                        .open
                        .as_ref()
                        .map(|f| f.module.clone())
                        .unwrap_or_default(),
                    ..Default::default()
                });
                ui.close();
            }
            let open = editor.open.clone();
            if ui
                .add_enabled(
                    open.is_some(),
                    egui::Button::new("Save").shortcut_text(ui.ctx().format_shortcut(&SAVE)),
                )
                .clicked()
                && let Some(file) = open
            {
                report(editor, |editor| editor.save(&file));
                ui.close();
            }
            if ui
                .add_enabled(
                    editor.any_dirty(),
                    egui::Button::new("Save all")
                        .shortcut_text(ui.ctx().format_shortcut(&SAVE_ALL)),
                )
                .clicked()
            {
                report(editor, Editor::save_all);
                ui.close();
            }
            if ui.button("Reload from disk").clicked() {
                editor.rescan();
                ui.close();
            }
        });
        ui.menu_button("Edit", |ui| {
            let (undo, redo) = editor
                .open
                .as_ref()
                .and_then(|file| editor.docs.get(file))
                .map_or((false, false), |doc| (doc.can_undo(), doc.can_redo()));
            if ui
                .add_enabled(
                    undo,
                    egui::Button::new("Undo").shortcut_text(ui.ctx().format_shortcut(&UNDO)),
                )
                .clicked()
            {
                editor.undo();
                ui.close();
            }
            if ui
                .add_enabled(
                    redo,
                    egui::Button::new("Redo").shortcut_text(ui.ctx().format_shortcut(&REDO)),
                )
                .clicked()
            {
                editor.redo();
                ui.close();
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(editor.project.root.display().to_string()).weak());
            if let Some(status) = &editor.status {
                ui.label(status);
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
                        report(editor, |editor| editor.open(&file));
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
    ui.horizontal(|ui| {
        ui.add(
            TextEdit::singleline(&mut ui_state.search)
                .hint_text("Search files")
                .desired_width(ui.available_width() - 30.0),
        );
        if ui.button("+").on_hover_text("New file").clicked() {
            ui_state.new_file = Some(NewFile {
                module: editor
                    .open
                    .as_ref()
                    .map(|f| f.module.clone())
                    .unwrap_or_default(),
                ..Default::default()
            });
        }
    });
    let search = ui_state.search.to_lowercase();
    let mut open = None;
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
                            file.kind().is_form()
                                || matches!(file.kind(), FileKind::Image | FileKind::Script)
                        })
                        .filter(|file| {
                            search.is_empty() || file.path.to_lowercase().contains(&search)
                        })
                        .collect();
                    let mut groups: BTreeMap<FileKind, Vec<&FileRef>> = BTreeMap::new();
                    for file in &files {
                        groups.entry(file.kind()).or_default().push(file);
                    }
                    for (kind, files) in groups {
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
                        match kind {
                            FileKind::Manifest => item(ui, files[0], "mod.json5"),
                            FileKind::Def(def) => {
                                let has_errors = files.iter().any(|f| errors.contains_key(*f));
                                let mut heading = RichText::new(format!(
                                    "{} ({})",
                                    title_case(def.folder()),
                                    files.len()
                                ));
                                if has_errors {
                                    heading = heading.color(ERROR);
                                }
                                egui::CollapsingHeader::new(heading)
                                    .id_salt(("kind", &module.folder, def.folder()))
                                    .default_open(!search.is_empty())
                                    .show(ui, |ui| {
                                        for file in files {
                                            item(ui, file, file.name());
                                        }
                                    });
                            }
                            FileKind::Image | FileKind::Script => {
                                let (title, folder) = if kind == FileKind::Image {
                                    ("Images", "images")
                                } else {
                                    ("Scripts", "scripts")
                                };
                                let has_errors = files.iter().any(|f| errors.contains_key(*f));
                                let mut heading =
                                    RichText::new(format!("{title} ({})", files.len()));
                                if has_errors {
                                    heading = heading.color(ERROR);
                                }
                                egui::CollapsingHeader::new(heading)
                                    .id_salt(("kind", &module.folder, folder))
                                    .default_open(!search.is_empty())
                                    .show(ui, |ui| {
                                        for file in files {
                                            let name = RefKind::of_path(&file.path)
                                                .map_or(file.path.as_str(), |(_, name)| name);
                                            item(ui, file, name);
                                        }
                                    });
                            }
                            _ => {}
                        }
                    }
                });
        }
    });
    if let Some(file) = open {
        report(editor, |editor| editor.open(&file));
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
            ui.label(RichText::new("Pick a file on the left, or make one with +.").weak());
        });
        return;
    };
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
            _ => "manifest",
        };
        ui.label(RichText::new(kind).weak());
        if doc.dirty() {
            ui.label(RichText::new("• unsaved").color(Color32::from_rgb(230, 190, 90)));
        }
    });
    let mut action = None;
    ui.horizontal(|ui| {
        ui.selectable_value(&mut ui_state.tab, Tab::Form, "Form");
        ui.selectable_value(&mut ui_state.tab, Tab::Json5, "JSON5");
        ui.separator();
        if ui
            .add_enabled(doc.dirty(), egui::Button::new("Save"))
            .clicked()
        {
            action = Some("save");
        }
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
            ui_state.renaming = Some((file.clone(), file.name().to_string(), None));
        }
        if file.kind() != FileKind::Manifest && ui.button("Delete…").clicked() {
            ui_state.deleting = Some(file.clone());
        }
    });
    if doc.has_comments() {
        ui.label(
            RichText::new("Saving rewrites this file in one style, without its comments.")
                .weak()
                .small(),
        );
    }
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
    match ui_state.tab {
        Tab::Form => match &mut doc.value {
            Ok(_) if doc.draft.is_some() => {
                ui.label(RichText::new("The JSON5 typed in this file doesn't read.").color(ERROR));
                ui.label("Fix it in the JSON5 tab, or Revert.");
            }
            Ok(value) => {
                let before = value.clone();
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    let id = Id::new(("form", &file));
                    let refs = refs_index.as_ref().map(|(_, index)| form::Refs {
                        index,
                        module: &file.module,
                    });
                    let output = form::show(ui, id, Node::root(schema.as_value()), value, refs);
                    changed |= output.changed;
                    goto = goto.take().or(output.open);
                });
                if changed {
                    doc.changed_from(before, now);
                }
            }
            Err(error) => {
                ui.label(RichText::new(format!("This file doesn't read: {error}")).color(ERROR));
                ui.label("Fix it in the JSON5 tab.");
            }
        },
        Tab::Json5 => {
            let written = doc.value.as_ref().ok().cloned();
            let stale = match (&ui_state.raw, &written) {
                // Text that doesn't read is only shown while it's the
                // draft: a revert or undo that drops it shows the file.
                // A draft not shown (redo brought it back) is shown.
                (Some((raw_file, _, text)), _)
                    if raw_file == &file
                        && doc.draft.as_ref().is_some_and(|draft| draft != text) =>
                {
                    true
                }
                // With no draft, the text shown is the file's: a revert or
                // undo that drops a draft shows the file again.
                (Some((raw_file, _, text)), _)
                    if raw_file == &file
                        && doc.draft.is_none()
                        && match &doc.value {
                            // Any text that reads to the value is the file.
                            Ok(value) => Json::parse(text).ok().as_ref() != Some(value),
                            Err(_) => *text != doc.disk_text,
                        } =>
                {
                    true
                }
                (Some((raw_file, was, _)), Some(value)) => raw_file != &file || was != value,
                (Some((raw_file, _, _)), None) => raw_file != &file,
                (None, _) => true,
            };
            if stale {
                ui_state.raw = Some((
                    file.clone(),
                    written.clone().unwrap_or(Json::Null),
                    doc.text(),
                ));
            }
            let (_, was, text) = ui_state.raw.as_mut().unwrap();
            let parsed = Json::parse(text);
            if let Err(error) = &parsed {
                ui.label(RichText::new(error).color(ERROR));
            }
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let response = ui.add(
                    TextEdit::multiline(text)
                        .code_editor()
                        .desired_width(f32::INFINITY)
                        .desired_rows(30),
                );
                if !response.changed() {
                    return;
                }
                match Json::parse(text) {
                    Ok(value) => {
                        if doc.draft.take().is_some() {
                            changed = true;
                        }
                        if doc.value.as_ref().ok() != Some(&value) {
                            let before = doc.value.as_ref().ok().cloned();
                            doc.value = Ok(value.clone());
                            *was = value;
                            if let Some(before) = before {
                                doc.changed_from(before, now);
                            }
                            changed = true;
                        }
                    }
                    // Kept as a draft, so it isn't lost and the check
                    // shows where it goes wrong.
                    Err(_) => {
                        doc.set_draft(text.clone());
                        changed = true;
                    }
                }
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
    match action {
        Some("save") => report(editor, |editor| editor.save(&file)),
        Some("revert") => {
            if let Some(doc) = editor.docs.get_mut(&file) {
                doc.revert();
            }
            editor.generation += 1;
        }
        _ => {}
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
            ui.label(RichText::new("• unsaved").color(Color32::from_rgb(230, 190, 90)));
        }
    });
    let mut action = None;
    ui.horizontal(|ui| {
        if ui.add_enabled(dirty, egui::Button::new("Save")).clicked() {
            action = Some("save");
        }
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
            ui_state.renaming = Some((file.clone(), file.name().to_string(), None));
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
        Some("save") => report(editor, |editor| editor.save(file)),
        Some("revert") => {
            if let Some(script) = editor.scripts.get_mut(file) {
                let before = script.text.clone();
                script.text = script.saved.clone();
                script.changed_from(before, now);
            }
            editor.generation += 1;
        }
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
    let size = format!("16 × {}, {} frames", image.height, image.frames());
    ui.horizontal(|ui| {
        ui.heading(file.to_string());
        ui.label(RichText::new(format!("image, {size}")).weak());
        if dirty {
            ui.label(RichText::new("• unsaved").color(Color32::from_rgb(230, 190, 90)));
        }
    });
    let mut action = None;
    ui.horizontal(|ui| {
        if ui.add_enabled(dirty, egui::Button::new("Save")).clicked() {
            action = Some("save");
        }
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
            ui_state.renaming = Some((file.clone(), file.name().to_string(), None));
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
        Some("save") => report(editor, |editor| editor.save(file)),
        Some("revert") => {
            editor.images.remove(file);
            report(editor, |editor| editor.open(file));
            editor.image_changed();
        }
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
        let response = ui.add(TextEdit::singleline(name));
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
            ui.label(
                RichText::new(note)
                    .color(Color32::from_rgb(230, 190, 90))
                    .small(),
            );
        }
        ui.horizontal(|ui| {
            let enter = response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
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

fn new_file_window(ctx: &Context, editor: &mut Editor, ui_state: &mut EditorUi) {
    let Some(new) = &mut ui_state.new_file else {
        return;
    };
    let mut open = true;
    let mut created = false;
    egui::Window::new("New file")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            egui::Grid::new("new file").num_columns(2).show(ui, |ui| {
                ui.label("Mod");
                ComboBox::from_id_salt("new file mod")
                    .selected_text(new.module.clone())
                    .show_ui(ui, |ui| {
                        for module in &editor.project.mods {
                            ui.selectable_value(
                                &mut new.module,
                                module.folder.clone(),
                                &module.folder,
                            );
                        }
                    });
                ui.end_row();
                ui.label("Kind");
                ComboBox::from_id_salt("new file kind")
                    .selected_text(new.kind.map_or("", |kind| kind.singular()))
                    .show_ui(ui, |ui| {
                        for kind in DefKind::ALL
                            .map(RefKind::Def)
                            .into_iter()
                            .chain([RefKind::Image])
                        {
                            ui.selectable_value(&mut new.kind, Some(kind), kind.singular());
                        }
                    });
                ui.end_row();
                if new.kind == Some(RefKind::Image) {
                    ui.label("Frames");
                    ui.add(
                        egui::DragValue::new(&mut new.frames).range(1..=crate::image::MAX_FRAMES),
                    );
                    ui.end_row();
                }
                ui.label("Name");
                ui.add(TextEdit::singleline(&mut new.name).hint_text("stone"));
                ui.end_row();
            });
            if let Some(error) = &new.error {
                ui.label(RichText::new(error).color(ERROR));
            }
            let ready = !new.module.is_empty() && new.kind.is_some() && !new.name.is_empty();
            if ui
                .add_enabled(ready, egui::Button::new("Make it"))
                .clicked()
                && let Some(kind) = new.kind
            {
                let made = match kind {
                    RefKind::Def(kind) => editor.create(&new.module, kind, &new.name),
                    RefKind::Image => {
                        editor.create_image(&new.module, &new.name, new.frames.max(1))
                    }
                    RefKind::Script => editor.create_script(&new.module, &new.name),
                };
                match made {
                    Ok(_) => created = true,
                    Err(error) => new.error = Some(error),
                }
            }
        });
    if !open || created {
        ui_state.new_file = None;
        ui_state.tab = Tab::Form;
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
                    Err(error) => editor.status = Some(error),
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

/// `blocks` as `Blocks`.
fn title_case(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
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
        };
        frame(&mut editor, &mut ui_state);
        // What typing does: the text shown, kept as the draft.
        ui_state.raw.as_mut().unwrap().2 = "XYZZY".into();
        editor.docs.get_mut(&rock).unwrap().draft = Some("XYZZY".into());
        frame(&mut editor, &mut ui_state);
        assert!(editor.undo());
        frame(&mut editor, &mut ui_state);
        assert_eq!(ui_state.raw.as_ref().unwrap().2, "{ broken");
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
        };
        for drop_it in [
            (|editor: &mut Editor| assert!(editor.undo())) as fn(&mut Editor),
            |editor: &mut Editor| editor.current().unwrap().revert(),
        ] {
            frame(&mut editor, &mut ui_state);
            ui_state.raw.as_mut().unwrap().2 = "XYZZY".into();
            editor.current().unwrap().set_draft("XYZZY".into());
            frame(&mut editor, &mut ui_state);
            drop_it(&mut editor);
            frame(&mut editor, &mut ui_state);
            let shown = Json::parse(&ui_state.raw.as_ref().unwrap().2).unwrap();
            assert_eq!(Some(&shown), editor.docs[&rock].value.as_ref().ok());
        }
        // Redo brings the undone draft back into view.
        ui_state.raw.as_mut().unwrap().2 = "XYZZY".into();
        editor.current().unwrap().set_draft("XYZZY".into());
        frame(&mut editor, &mut ui_state);
        assert!(editor.undo());
        frame(&mut editor, &mut ui_state);
        assert!(editor.redo());
        frame(&mut editor, &mut ui_state);
        assert_eq!(ui_state.raw.as_ref().unwrap().2, "XYZZY");
        std::fs::remove_dir_all(root).unwrap();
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
