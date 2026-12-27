//! A file's form: its value shown as fields, built from its schema, and
//! edited in place.
//!
//! Each field's widget follows its [`Shape`]: checkboxes, numbers, text
//! (with a swatch for colors), lists to pick from, and fields, lists and
//! maps that fold open. Fields the schema doesn't know are shown in red, to
//! fix or remove. What a field means (its doc comment in `schema.rs`) is
//! its label's hover text.

use bevy_egui::egui::{
    self, Color32, ComboBox, DragValue, Id, RichText, TextEdit, Ui,
    collapsing_header::CollapsingState,
};

use crate::{
    project::FileRef,
    refs::{RefIndex, RefKind, Resolved},
    schema::{Node, Shape},
    value::{Json, Number, Step, path_text},
    write,
};

/// How wide a field's label is, so fields line up.
const LABEL_WIDTH: f32 = 150.0;
/// How wide text fields are.
const TEXT_WIDTH: f32 = 260.0;
/// The color of what's wrong.
pub const ERROR: Color32 = Color32::from_rgb(230, 90, 80);

/// What references in the form are resolved against.
#[derive(Clone, Copy)]
pub struct Refs<'a> {
    pub index: &'a RefIndex,
    /// The folder of the mod the file is in, whose own ids it names
    /// without their mod.
    pub module: &'a str,
}

/// What happened in a form this frame.
#[derive(Default)]
pub struct Output {
    /// Whether the value changed.
    pub changed: bool,
    pub row: Option<write::RowEdit>,
    /// A file a reference's button asked to open.
    pub open: Option<FileRef>,
}

/// Shows `value` as a form for `schema`, changing it as it's edited.
pub fn show(ui: &mut Ui, id: Id, schema: Node, value: &mut Json, refs: Option<Refs>) -> Output {
    show_with(ui, id, schema, value, refs, false)
}

/// [`show`], with every fold open at first if `open` (for tests).
fn show_with(
    ui: &mut Ui,
    id: Id,
    schema: Node,
    value: &mut Json,
    refs: Option<Refs>,
    open: bool,
) -> Output {
    let mut form = Form {
        id,
        changed: false,
        row: None,
        open,
        refs,
        reference: None,
        goto: None,
    };
    let mut path = Vec::new();
    match schema.shape() {
        // A file is an object: its fields at the top level, not folded.
        Shape::Struct { .. } => form.fields(ui, schema, value, &mut path),
        Shape::Variants(forms) => {
            let picked = form.variant_picker(ui, schema, &forms, value, &path);
            form.fields(ui, forms[picked], value, &mut path);
        }
        _ => form.value(ui, schema, value, &mut path),
    }
    Output {
        changed: form.changed,
        row: form.row,
        open: form.goto,
    }
}

struct Form<'a> {
    id: Id,
    changed: bool,
    row: Option<write::RowEdit>,
    /// Whether folds start open, however deep.
    open: bool,
    refs: Option<Refs<'a>>,
    /// What the strings being drawn name, if the field (or the list or
    /// map they're in) says.
    reference: Option<RefKind>,
    goto: Option<FileRef>,
}

/// What a field's row does after it's drawn.
enum RowAction {
    None,
    Remove,
    MoveUp,
    MoveDown,
}

impl Form<'_> {
    /// The id of the field at `path`: the same however the page above it
    /// changes, so a text field keeps the keyboard while typing makes an
    /// error appear above the form (as typing a `{` does).
    fn id_of(&self, path: &[Step]) -> Id {
        self.id.with(path_text(path))
    }

    /// An object's fields: those it has, in its order, then a menu to add
    /// the others.
    fn fields(&mut self, ui: &mut Ui, schema: Node, value: &mut Json, path: &mut Vec<Step>) {
        let Shape::Struct {
            properties,
            required,
        } = schema.shape()
        else {
            return self.value(ui, schema, value, path);
        };
        let schema = schema.resolve();
        if !matches!(value, Json::Object(_)) {
            self.wrong_type(ui, schema, value, "an object");
            return;
        }
        let Json::Object(members) = value else {
            unreachable!()
        };
        let mut remove = None;
        for (key, member) in members.iter_mut() {
            path.push(Step::Key(key.clone()));
            let field = properties.get(key).map(|field| Node {
                root: schema.root,
                value: field,
            });
            let is_required = required.contains(&key.as_str());
            // As the reference index does: a field names what its own mark
            // says, not what the object's field does, but for a matcher
            // nested in a matcher.
            let outer = self.reference;
            if field.is_none_or(|field| !field.is_def("MatcherDef")) {
                self.reference = None;
            }
            let action = match field {
                Some(field) => self.row(ui, key, is_required, field, member, path, !is_required),
                None => self.unknown_row(ui, key, member, path),
            };
            self.reference = outer;
            if matches!(action, RowAction::Remove) {
                remove = Some(key.clone());
            }
            path.pop();
        }
        if let Some(key) = remove {
            members.retain(|(k, _)| *k != key);
            self.changed = true;
        }
        let mut missing: Vec<(&String, Node, bool)> = properties
            .iter()
            .filter(|(name, _)| !members.iter().any(|(k, v)| k == *name && *v != Json::Null))
            .map(|(name, field)| {
                let field = Node {
                    root: schema.root,
                    value: field,
                };
                (name, field, required.contains(&name.as_str()))
            })
            .collect();
        if missing.is_empty() {
            return;
        }
        missing.sort_by_key(|(name, _, required)| (!required, name.as_str()));
        ui.menu_button("+ Add field", |ui| {
            for (name, field, is_required) in missing {
                let text = if is_required {
                    RichText::new(format!("{name} (required)")).strong()
                } else {
                    RichText::new(name)
                };
                let mut button = ui.button(text);
                if let Some(description) = field.description() {
                    button = button.on_hover_text(description);
                }
                if button.clicked() {
                    members.retain(|(k, _)| k != name);
                    members.push((name.clone(), field.new_value()));
                    self.changed = true;
                    ui.close();
                }
            }
        });
    }

    /// One field: its label, and its value beside it or folded under it.
    fn row(
        &mut self,
        ui: &mut Ui,
        label: &str,
        strong: bool,
        schema: Node,
        value: &mut Json,
        path: &mut Vec<Step>,
        removable: bool,
    ) -> RowAction {
        self.row_with(ui, label, strong, schema, value, path, removable, false)
    }

    fn row_with(
        &mut self,
        ui: &mut Ui,
        label: &str,
        strong: bool,
        schema: Node,
        value: &mut Json,
        path: &mut Vec<Step>,
        removable: bool,
        movable: bool,
    ) -> RowAction {
        let mut action = RowAction::None;
        let label_text = if strong {
            RichText::new(label).strong()
        } else {
            RichText::new(label)
        };
        let description = schema.description();
        let buttons = |ui: &mut Ui, action: &mut RowAction| {
            if movable {
                if ui.small_button("⏶").on_hover_text("Move up").clicked() {
                    *action = RowAction::MoveUp;
                }
                if ui.small_button("⏷").on_hover_text("Move down").clicked() {
                    *action = RowAction::MoveDown;
                }
            }
            if removable && ui.small_button("🗙").on_hover_text("Remove").clicked() {
                *action = RowAction::Remove;
            }
        };
        if self.is_inline(schema, value) {
            ui.horizontal(|ui| {
                let response = field_label(ui, egui::Label::new(label_text).truncate());
                if let Some(description) = description {
                    response.on_hover_text(description);
                }
                self.value(ui, schema, value, path);
                buttons(ui, &mut action);
            });
            return action;
        }
        let id = self.id_of(path);
        let state =
            CollapsingState::load_with_default_open(ui.ctx(), id, self.open || path.len() <= 1);
        let open = state.is_open();
        state
            .show_header(ui, |ui| {
                let response = ui.label(label_text);
                if let Some(description) = description {
                    response.on_hover_text(description);
                }
                if let Shape::Variants(forms) = schema.shape() {
                    self.variant_picker(ui, schema, &forms, value, path);
                }
                if !open {
                    ui.label(RichText::new(summary(value)).weak());
                }
                buttons(ui, &mut action);
            })
            .body(|ui| match schema.shape() {
                Shape::Variants(forms) => {
                    let picked = Node::pick(&forms, value);
                    self.marked(schema, |form| form.value(ui, forms[picked], value, path));
                }
                _ => self.value(ui, schema, value, path),
            });
        action
    }

    /// A field the schema doesn't have: an error to fix by removing it.
    fn unknown_row(
        &mut self,
        ui: &mut Ui,
        key: &str,
        value: &mut Json,
        path: &[Step],
    ) -> RowAction {
        let mut action = RowAction::None;
        ui.horizontal(|ui| {
            field_label(
                ui,
                egui::Label::new(RichText::new(key).color(ERROR)).truncate(),
            )
            .on_hover_text("Not a field here: the game won't load this file with it.");
            self.any(ui, value, path);
            if ui.small_button("🗙").on_hover_text("Remove").clicked() {
                action = RowAction::Remove;
            }
        });
        action
    }

    /// Whether the field's value fits beside its label.
    fn is_inline(&self, schema: Node, value: &Json) -> bool {
        match schema.shape() {
            Shape::Struct { .. } | Shape::Map(_) | Shape::List { .. } => false,
            Shape::Variants(forms) => {
                let picked = Node::pick(&forms, value);
                self.is_inline(forms[picked], value)
            }
            _ => true,
        }
    }

    /// A combo box to pick which of `forms` the value is written in;
    /// picking another replaces the value with a new one of that form.
    /// Returns the form it's in.
    fn variant_picker(
        &mut self,
        ui: &mut Ui,
        schema: Node,
        forms: &[Node],
        value: &mut Json,
        path: &[Step],
    ) -> usize {
        let picked = Node::pick(forms, value);
        let mut choice = picked;
        // A form that's itself a choice of forms has a picker at the same
        // path: the forms it offers tell the two apart.
        let offered: Vec<String> = forms.iter().map(|form| form.label()).collect();
        ComboBox::from_id_salt(self.id_of(path).with(("form", offered)))
            .selected_text(forms[picked].label())
            .show_ui(ui, |ui| {
                for (i, form) in forms.iter().enumerate() {
                    let mut response = ui.selectable_value(&mut choice, i, form.label());
                    if let Some(description) = form.description() {
                        response = response.on_hover_text(description);
                    }
                    let _ = response;
                }
            })
            .response
            .on_hover_text(schema.description().unwrap_or("Which form it's written in"));
        if choice != picked {
            *value = forms[choice].switch_to(value);
            self.changed = true;
        }
        choice
    }

    /// The value's own widget.
    fn value(&mut self, ui: &mut Ui, schema: Node, value: &mut Json, path: &mut Vec<Step>) {
        self.marked(schema, |form| form.value_of(ui, schema, value, path));
    }

    /// Runs `draw` with what `schema`'s mark says its strings name, if it
    /// has one (a form picked under it draws with its field's mark).
    fn marked(&mut self, schema: Node, draw: impl FnOnce(&mut Self)) {
        let outer = self.reference;
        if let Some(kind) = schema.x_ref().and_then(RefKind::parse) {
            self.reference = Some(kind);
        }
        draw(self);
        self.reference = outer;
    }

    fn value_of(&mut self, ui: &mut Ui, schema: Node, value: &mut Json, path: &mut Vec<Step>) {
        let shape = schema.shape();
        if *value == Json::Null && !matches!(shape, Shape::Any) && schema.nullable() {
            // `null` where the schema allows it: none, which a button
            // replaces with a value.
            ui.weak("none");
            if ui
                .small_button("Set")
                .on_hover_text("Give it a value")
                .clicked()
            {
                *value = schema.new_value();
                self.changed = true;
            }
            return;
        }
        match shape {
            Shape::Any => self.any(ui, value, path),
            Shape::Bool => match value {
                Json::Bool(b) => self.changed |= ui.checkbox(b, "").changed(),
                _ => self.wrong_type(ui, schema, value, "yes or no"),
            },
            Shape::Integer { min, max } => self.number(ui, schema, value, min, max, true),
            Shape::Number { min, max } => self.number(ui, schema, value, min, max, false),
            Shape::String => match value {
                Json::String(text) => match (self.reference, self.refs) {
                    (Some(kind), Some(refs)) => self.reference(ui, kind, refs, text, path),
                    _ => self.text(ui, text, path),
                },
                _ => self.wrong_type(ui, schema, value, "text"),
            },
            Shape::Choice(choices) => self.choice(ui, schema, value, &choices, path),
            Shape::Const(expected) => {
                let expected = Json::from_serde(expected);
                if *value == expected {
                    ui.label(write::inline(value));
                } else {
                    self.wrong_type(ui, schema, value, &write::inline(&expected));
                }
            }
            Shape::Struct { .. } => {
                ui.vertical(|ui| self.fields(ui, schema, value, path));
            }
            Shape::Map(values) => self.map(ui, schema, values, value, path),
            Shape::List { items, min, max } => self.list(ui, schema, items, min, max, value, path),
            Shape::Variants(forms) => {
                let picked = self.variant_picker(ui, schema, &forms, value, path);
                if self.is_inline(forms[picked], value) {
                    self.value(ui, forms[picked], value, path);
                } else {
                    ui.vertical(|ui| self.value(ui, forms[picked], value, path));
                }
            }
        }
    }

    fn text(&mut self, ui: &mut Ui, text: &mut String, path: &[Step]) {
        if let Some(mut rgb) = parse_color(text)
            && egui::color_picker::color_edit_button_srgb(ui, &mut rgb).changed()
        {
            *text = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
            self.changed = true;
        }
        self.changed |= ui
            .add(
                TextEdit::singleline(text)
                    .id(self.id_of(path).with("text"))
                    .desired_width(TEXT_WIDTH),
            )
            .changed();
    }

    /// A reference: its text, red if it names nothing, a list to pick
    /// what it names from, and a button to open that.
    fn reference(
        &mut self,
        ui: &mut Ui,
        kind: RefKind,
        refs: Refs,
        text: &mut String,
        path: &[Step],
    ) {
        let resolved = refs.index.resolve(kind, text, refs.module);
        let mut edit = TextEdit::singleline(text)
            .id(self.id_of(path).with("text"))
            .desired_width(TEXT_WIDTH - 52.0);
        if matches!(resolved, Resolved::Missing(_)) {
            edit = edit.text_color(ERROR);
        }
        let response = ui.add(edit);
        self.changed |= response.changed();
        match &resolved {
            Resolved::Missing(id) => {
                response.on_hover_text(format!("There's no {} `{id}`", kind.singular()));
            }
            Resolved::Found(file) => {
                response.on_hover_text(format!("{} {file}", kind.singular()));
            }
            Resolved::Other => {}
        }
        let id = self.id_of(path).with("pick");
        let mut picked = None;
        let filter_id = id.with("filter");
        let a = article(kind.singular());
        // Clicks inside (in the search box) keep it open; picking closes it.
        let popup = ComboBox::from_id_salt(id)
            .selected_text("")
            .width(16.0)
            .height(320.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show_ui(ui, |ui| {
                ui.set_min_width(220.0);
                let (mut filter, focused) = ui
                    .data_mut(|data| data.get_temp::<(String, bool)>(filter_id))
                    .unwrap_or_default();
                let response = ui.add(
                    TextEdit::singleline(&mut filter)
                        .desired_width(200.0)
                        .hint_text(format!("Find {a} {}", kind.singular())),
                );
                // Typing goes to the search as soon as the list opens.
                if !focused {
                    response.request_focus();
                }
                let lower = filter.to_lowercase();
                for choice in refs.index.choices(kind, refs.module) {
                    if !lower.is_empty() && !choice.to_lowercase().contains(&lower) {
                        continue;
                    }
                    if ui.selectable_label(*text == choice, &choice).clicked() {
                        picked = Some(choice);
                        ui.close();
                    }
                }
                ui.data_mut(|data| data.insert_temp(filter_id, (filter, true)));
            });
        if popup.inner.is_none() {
            // Closed: the next opening starts afresh.
            ui.data_mut(|data| data.remove::<(String, bool)>(filter_id));
        }
        popup
            .response
            .on_hover_text(format!("Pick {a} {}", kind.singular()));
        if let Some(choice) = picked
            && *text != choice
        {
            *text = choice;
            self.changed = true;
        }
        let target = match resolved {
            Resolved::Found(file) => Some(file),
            _ => None,
        };
        if ui
            .add_enabled(target.is_some(), egui::Button::new("⮩").small())
            .on_hover_text(format!("Open the {}", kind.singular()))
            .clicked()
        {
            self.goto = target;
        }
    }

    fn number(
        &mut self,
        ui: &mut Ui,
        schema: Node,
        value: &mut Json,
        min: Option<f64>,
        max: Option<f64>,
        integer: bool,
    ) {
        let Json::Number(number) = value else {
            return self.wrong_type(ui, schema, value, "a number");
        };
        let mut n = number.as_f64();
        let mut drag = DragValue::new(&mut n)
            .range(min.unwrap_or(f64::NEG_INFINITY)..=max.unwrap_or(f64::INFINITY))
            // A value out of range is the loader's to report, not to
            // change by showing it.
            .clamp_existing_to_range(false);
        drag = if integer {
            drag.speed(0.1).fixed_decimals(0)
        } else {
            drag.speed(0.01).max_decimals(6)
        };
        if ui.add(drag).changed() {
            *number = if integer {
                Number::Int(n.round() as i64)
            } else {
                Number::Float(n)
            };
            self.changed = true;
        }
    }

    fn choice(
        &mut self,
        ui: &mut Ui,
        schema: Node,
        value: &mut Json,
        choices: &[(String, Option<&str>)],
        path: &[Step],
    ) {
        let current = value.as_str().map(str::to_string);
        let known = current
            .as_ref()
            .is_some_and(|current| choices.iter().any(|(c, _)| c == current));
        let shown = match &current {
            Some(text) if known => RichText::new(text),
            Some(text) => RichText::new(text).color(ERROR),
            None => RichText::new(write::inline(value)).color(ERROR),
        };
        let mut picked = None;
        ComboBox::from_id_salt(self.id_of(path).with("choice"))
            .selected_text(shown)
            .show_ui(ui, |ui| {
                for (choice, description) in choices {
                    let selected = current.as_deref() == Some(choice.as_str());
                    let mut response = ui.selectable_label(selected, choice);
                    if let Some(description) = description {
                        response = response.on_hover_text(*description);
                    }
                    if response.clicked() {
                        picked = Some(choice.clone());
                    }
                }
            })
            .response
            .on_hover_text(schema.description().unwrap_or_default());
        if let Some(choice) = picked
            && current.as_deref() != Some(choice.as_str())
        {
            *value = Json::String(choice);
            self.changed = true;
        }
    }

    /// Any value, as JSON5 text, taken when what's typed reads.
    fn any(&mut self, ui: &mut Ui, value: &mut Json, path: &[Step]) {
        let id = self.id_of(path).with("any");
        let written = write::inline(value);
        let mut text = ui
            .data_mut(|data| data.get_temp::<(String, String)>(id))
            .filter(|(was, _)| *was == written)
            .map_or_else(|| written.clone(), |(_, text)| text);
        let reads = Json::parse(&text);
        let mut edit = TextEdit::singleline(&mut text)
            .id(id.with("text"))
            .desired_width(TEXT_WIDTH)
            .code_editor();
        if reads.is_err() {
            edit = edit.text_color(ERROR);
        }
        let response = ui.add(edit);
        if response.changed()
            && let Ok(new) = Json::parse(&text)
            && new != *value
        {
            *value = new;
            self.changed = true;
        }
        let written = write::inline(value);
        ui.data_mut(|data| data.insert_temp(id, (written, text)));
    }

    fn list(
        &mut self,
        ui: &mut Ui,
        schema: Node,
        items: Node,
        min: Option<usize>,
        max: Option<usize>,
        value: &mut Json,
        path: &mut Vec<Step>,
    ) {
        let Json::Array(list) = value else {
            return self.wrong_type(ui, schema, value, "a list");
        };
        // A short list of plain values (a color, a light) edits on a line.
        let fixed = min.is_some() && min == max;
        if fixed && list.iter().all(|item| self.is_inline(items, item)) {
            ui.horizontal(|ui| {
                for (i, item) in list.iter_mut().enumerate() {
                    path.push(Step::Index(i));
                    self.value(ui, items, item, path);
                    path.pop();
                }
            });
            return;
        }
        let mut action = (0, RowAction::None);
        ui.vertical(|ui| {
            for (i, item) in list.iter_mut().enumerate() {
                path.push(Step::Index(i));
                let removable = min.is_none_or(|min| i >= min) || !fixed;
                match self.row_with(
                    ui,
                    &i.to_string(),
                    false,
                    items,
                    item,
                    path,
                    removable,
                    true,
                ) {
                    RowAction::None => {}
                    other => action = (i, other),
                }
                path.pop();
            }
            if max.is_none_or(|max| list.len() < max) && ui.small_button("+ Add").clicked() {
                list.push(items.new_value());
                self.changed = true;
            }
        });
        let (i, action) = action;
        let to = match action {
            RowAction::Remove => None,
            RowAction::MoveUp if i > 0 => Some(i - 1),
            RowAction::MoveDown if i + 1 < list.len() => Some(i + 1),
            _ => return,
        };
        if let Some(to) = to {
            list.swap(i, to);
        } else {
            list.remove(i);
        }
        self.row = Some(write::RowEdit {
            list: path.clone(),
            from: i,
            to,
        });
        self.changed = true;
    }

    fn map(
        &mut self,
        ui: &mut Ui,
        schema: Node,
        values: Node,
        value: &mut Json,
        path: &mut Vec<Step>,
    ) {
        let Json::Object(members) = value else {
            return self.wrong_type(ui, schema, value, "an object");
        };
        let mut remove = None;
        let mut rename = None;
        let keys: Vec<String> = members.iter().map(|(k, _)| k.clone()).collect();
        let map_id = self.id_of(path);
        ui.vertical(|ui| {
            for (i, (key, member)) in members.iter_mut().enumerate() {
                path.push(Step::Key(key.clone()));
                let id = map_id.with(("key", i));
                if self.is_inline(values, member) {
                    ui.horizontal(|ui| {
                        if let Some(new) = key_field(ui, id, key, &keys) {
                            rename = Some((key.clone(), new));
                        }
                        self.value(ui, values, member, path);
                        if ui.small_button("🗙").on_hover_text("Remove").clicked() {
                            remove = Some(key.clone());
                        }
                    });
                } else {
                    let state = CollapsingState::load_with_default_open(
                        ui.ctx(),
                        self.id_of(path),
                        self.open,
                    );
                    let open = state.is_open();
                    state
                        .show_header(ui, |ui| {
                            if let Some(new) = key_field(ui, id, key, &keys) {
                                rename = Some((key.clone(), new));
                            }
                            if let Shape::Variants(forms) = values.shape() {
                                self.variant_picker(ui, values, &forms, member, path);
                            }
                            if !open {
                                ui.label(RichText::new(summary(member)).weak());
                            }
                            if ui.small_button("🗙").on_hover_text("Remove").clicked() {
                                remove = Some(key.clone());
                            }
                        })
                        .body(|ui| match values.shape() {
                            Shape::Variants(forms) => {
                                let picked = Node::pick(&forms, member);
                                self.marked(values, |form| {
                                    form.value(ui, forms[picked], member, path)
                                });
                            }
                            _ => self.value(ui, values, member, path),
                        });
                }
                path.pop();
            }
            if ui.small_button("+ Add").clicked() {
                let name = (1..)
                    .map(|n| {
                        if n == 1 {
                            "new".to_string()
                        } else {
                            format!("new{n}")
                        }
                    })
                    .find(|name| !members.iter().any(|(k, _)| k == name))
                    .unwrap();
                members.push((name, values.new_value()));
                self.changed = true;
            }
        });
        if let Some(key) = remove {
            members.retain(|(k, _)| *k != key);
            self.changed = true;
        }
        if let Some((old, new)) = rename
            && !members.iter().any(|(k, _)| *k == new)
            && let Some(member) = members.iter_mut().find(|(k, _)| *k == old)
        {
            // The entry stays as open as it was under its old name.
            let mut id_at = |key: &str| {
                path.push(Step::Key(key.to_string()));
                let id = self.id_of(path);
                path.pop();
                id
            };
            let (old_id, new_id) = (id_at(&old), id_at(&new));
            if let Some(state) = CollapsingState::load(ui.ctx(), old_id) {
                CollapsingState::load_with_default_open(ui.ctx(), new_id, state.is_open())
                    .store(ui.ctx());
            }
            member.0 = new;
            self.changed = true;
        }
    }

    /// A value that isn't what the schema asks: shown in red, with a
    /// button to replace it.
    fn wrong_type(&mut self, ui: &mut Ui, schema: Node, value: &mut Json, expected: &str) {
        ui.label(RichText::new(write::inline(value)).color(ERROR))
            .on_hover_text(format!("Should be {expected}"));
        if ui
            .small_button("Reset")
            .on_hover_text(format!("Replace with {expected}"))
            .clicked()
        {
            *value = schema.new_value();
            self.changed = true;
        }
    }
}

/// "a" or "an", before `word`.
fn article(word: &str) -> &'static str {
    match word.chars().next() {
        Some('a' | 'e' | 'i' | 'o' | 'u') => "an",
        _ => "a",
    }
}

/// A field's label, left-aligned in a column of its own width.
fn field_label(ui: &mut Ui, label: egui::Label) -> egui::Response {
    let size = egui::vec2(LABEL_WIDTH, ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(
        size,
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_size(size);
            ui.add(label)
        },
    )
    .inner
}

/// A map's key, renamed as it's typed, as a value is: the entry takes each
/// name typed that it can. An empty name, or one another entry has, is
/// shown in red until it's one it can take, or the field lets go of the
/// keyboard. `id` stays the same through renames (it's the entry's
/// place), so the field keeps the keyboard.
fn key_field(ui: &mut Ui, id: Id, key: &str, taken: &[String]) -> Option<String> {
    // Text that can't be the key yet, from the frame before: only while
    // the field is drawn every frame, so nothing stale comes back.
    let pass = ui.ctx().cumulative_pass_nr();
    let held = ui
        .data_mut(|data| data.get_temp::<(String, u64)>(id))
        .filter(|(_, at)| at + 1 >= pass);
    let mut text = held
        .as_ref()
        .map_or_else(|| key.to_string(), |(text, _)| text.clone());
    let fits = |text: &str| text == key || (!text.is_empty() && !taken.iter().any(|k| k == text));
    let mut edit = TextEdit::singleline(&mut text).id(id.with("text"));
    if held.is_some() {
        edit = edit
            .text_color(ERROR)
            .background_color(ERROR.gamma_multiply(0.25))
            .hint_text(RichText::new("a name").color(ERROR));
    }
    let response = ui.add_sized([LABEL_WIDTH, ui.spacing().interact_size.y], edit);
    // Held text is taken only once it's typed to fit, not when something
    // else (an undo) frees its name.
    let typed = held.is_none() || response.changed();
    if (typed && fits(&text)) || response.lost_focus() {
        ui.data_mut(|data| data.remove::<(String, u64)>(id));
        return (typed && fits(&text) && text != key).then_some(text);
    }
    ui.data_mut(|data| data.insert_temp(id, (text, pass)));
    None
}

/// A folded value's contents on one line, cut short.
pub fn summary(value: &Json) -> String {
    let text = write::inline(value);
    const MAX: usize = 60;
    match text.char_indices().nth(MAX) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

/// `#rgb` or `#rrggbb` as bytes.
pub fn parse_color(text: &str) -> Option<[u8; 3]> {
    let hex = text.strip_prefix('#')?;
    let digit = |i: usize| u8::from_str_radix(hex.get(i..i + 1)?, 16).ok();
    match hex.len() {
        3 => Some([digit(0)? * 17, digit(1)? * 17, digit(2)? * 17]),
        6 => {
            let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
            Some([byte(0)?, byte(2)?, byte(4)?])
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use defaria_core::content::{DefKind, assets_dir};

    use crate::value::parse_path;

    use super::*;

    #[test]
    fn colors_read_both_ways() {
        assert_eq!(parse_color("#8a7650"), Some([0x8a, 0x76, 0x50]));
        assert_eq!(parse_color("#fff"), Some([255, 255, 255]));
        assert_eq!(parse_color("stone"), None);
        assert_eq!(parse_color("#12345"), None);
    }

    /// Draws `value`'s form for a few frames, clicking the first button
    /// whose text is `button`, and says whether the form changed it.
    fn click(kind: DefKind, value: &mut Json, button: &str) -> bool {
        click_then(kind, value, button, &[])
    }

    /// [`click`], then each of `then` on a frame of its own (typing into
    /// what was clicked).
    fn click_then(kind: DefKind, value: &mut Json, button: &str, then: &[egui::Event]) -> bool {
        click_in(&egui::Context::default(), kind, value, button, then)
    }

    fn click_in(
        ctx: &egui::Context,
        kind: DefKind,
        value: &mut Json,
        button: &str,
        then: &[egui::Event],
    ) -> bool {
        let schema = kind.schema();
        let mut changed = false;
        let mut target = None;
        for frame in 0..6 + then.len() {
            // As the editor's window says when it renders headless: not
            // focused, which egui reports focus differently under.
            let mut input = egui::RawInput {
                focused: false,
                ..Default::default()
            };
            if let Some(pos) = target {
                match frame {
                    2 => input.events.push(egui::Event::PointerMoved(pos)),
                    3 | 4 => input.events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: frame == 3,
                        modifiers: Default::default(),
                    }),
                    0 | 1 => {}
                    _ => input.events.extend(then.get(frame - 5).cloned()),
                }
            }
            let mut output = ctx.run_ui(input, |ui| {
                let schema = Node::root(schema.as_value());
                changed |= show(ui, Id::new("form"), schema, value, None).changed;
            });
            output.textures_delta.clear();
            if target.is_none() {
                target = find_text(&output.shapes, button);
                assert!(target.is_some(), "no `{button}` button");
            }
        }
        changed
    }

    /// [`click`] on each of `buttons` in turn, in one form, so that one
    /// can open a menu the next is in.
    fn click_each(kind: DefKind, value: &mut Json, buttons: &[&str]) -> bool {
        let ctx = egui::Context::default();
        let mut changed = false;
        for button in buttons {
            changed |= click_in(&ctx, kind, value, button, &[]);
        }
        changed
    }

    /// Whether egui warned of two widgets with one id (which then don't
    /// work): it paints "First use of widget ID" over them.
    fn clashes(shapes: &[egui::epaint::ClippedShape]) -> bool {
        fn any(shape: &egui::Shape) -> bool {
            match shape {
                egui::Shape::Text(text) => text.galley.text().contains("widget ID"),
                egui::Shape::Vec(shapes) => shapes.iter().any(any),
                _ => false,
            }
        }
        shapes.iter().any(|clipped| any(&clipped.shape))
    }

    /// A choice of forms whose form is a choice of its own (a `when`
    /// value, a matcher) has two pickers that each work.
    #[test]
    fn nested_choices_of_forms_have_their_own_ids() {
        let ctx = egui::Context::default();
        let schema = DefKind::Blocks.schema();
        let mut value = Json::parse(
            r#"{ model: "cube", variants: [{ when: { axis: "x" }, rotate: [0, 0, 90] }] }"#,
        )
        .unwrap();
        for _ in 0..2 {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                let schema = Node::root(schema.as_value());
                show_with(ui, Id::new("form"), schema, &mut value, None, true);
            });
            output.textures_delta.clear();
            assert!(!clashes(&output.shapes));
        }
    }

    /// Whether the first text shape reading `text` is drawn red.
    fn red(shapes: &[egui::epaint::ClippedShape], text: &str) -> Option<bool> {
        fn find(shape: &egui::Shape, text: &str) -> Option<bool> {
            match shape {
                egui::Shape::Text(shape) if shape.galley.text() == text => Some(
                    shape.override_text_color == Some(ERROR)
                        || shape.fallback_color == ERROR
                        || shape
                            .galley
                            .job
                            .sections
                            .iter()
                            .any(|s| s.format.color == ERROR),
                ),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, text)),
                _ => None,
            }
        }
        shapes.iter().find_map(|clipped| find(&clipped.shape, text))
    }

    /// References are marked in a matcher's lists, not in its `when`:
    /// the form follows the same marks as the reference index.
    #[test]
    fn references_are_marked_where_the_index_follows_them() {
        let project =
            crate::project::Project::scan(&assets_dir().join(defaria_core::content::TEST_MODS_DIR));
        let index = crate::refs::RefIndex::build(&project, &Default::default());
        let schema = DefKind::Blocks.schema();
        let mut value = Json::parse(
            r#"{
                model: "cube",
                support: ["stone", "nothing_here"],
                parts: [{
                    model: "cube",
                    next: { up: { block: "stone", when: { variant: "mossy" } }, down: { not: "nothing_either" } },
                }],
            }"#,
        )
        .unwrap();
        let ctx = egui::Context::default();
        let mut shapes = Vec::new();
        for _ in 0..2 {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                let schema = Node::root(schema.as_value());
                let refs = Refs {
                    index: &index,
                    module: "fixture",
                };
                show_with(ui, Id::new("form"), schema, &mut value, Some(refs), true);
            });
            output.textures_delta.clear();
            shapes = output.shapes;
        }
        assert_eq!(red(&shapes, "nothing_here"), Some(true));
        assert_eq!(red(&shapes, "mossy"), Some(false));
        // A matcher nested in a matcher names what the outer one does.
        assert_eq!(red(&shapes, "nothing_either"), Some(true));
    }

    /// The middle of the first text shape reading `text`.
    fn find_text(shapes: &[egui::epaint::ClippedShape], text: &str) -> Option<egui::Pos2> {
        fn find(shape: &egui::Shape, text: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(shape) if shape.galley.text() == text => {
                    Some(shape.galley.rect.translate(shape.pos.to_vec2()).center())
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, text)),
                _ => None,
            }
        }
        shapes.iter().find_map(|clipped| find(&clipped.shape, text))
    }

    fn coal() -> Json {
        Json::parse(
            r##"{ name: "Coal", palette: ["#000000", "#ffffff"], hardness: 1, weight: 1 }"##,
        )
        .unwrap()
    }

    #[test]
    fn support_form_choices_keep_text_and_distinguish_rules() {
        let mut value = Json::parse("{support:'stone'}").unwrap();
        assert!(click_each(DefKind::Blocks, &mut value, &["text", "list"]));
        assert_eq!(value, Json::parse("{support:['stone']}").unwrap());
        assert!(click_each(
            DefKind::Blocks,
            &mut value,
            &["which blocks", "a support rule"]
        ));
        assert_eq!(value, Json::parse("{support:{solid:true}}").unwrap());
    }

    #[test]
    fn buttons_add_to_and_reorder_a_list() {
        let mut value = coal();
        assert!(click(DefKind::Materials, &mut value, "+ Add"));
        assert_eq!(
            value.at(&parse_path(".palette")).map(|p| match p {
                Json::Array(list) => list.len(),
                _ => 0,
            }),
            Some(3)
        );
        let mut value = coal();
        assert!(click(DefKind::Materials, &mut value, "⏷"));
        assert_eq!(
            value.at(&parse_path(".palette[0]")),
            Some(&Json::String("#ffffff".into()))
        );
    }

    /// A `null` the schema allows is none, not an error, and Set gives it
    /// a value of the right type.
    #[test]
    fn an_allowed_null_is_set_from_its_button() {
        let mut value = Json::parse(r#"{ parts: [], slots: { all: null } }"#).unwrap();
        assert!(click(DefKind::Models, &mut value, "Set"));
        assert_eq!(
            value.at(&parse_path(".slots.all")),
            Some(&Json::String(String::new()))
        );
    }

    /// A number out of its range is shown as it is, not clamped into it
    /// (which would change the file by opening it).
    #[test]
    fn numbers_out_of_range_are_left_alone() {
        let mut value =
            Json::parse(r##"{ model: "cube", light: [300, 14, 12], hardness: -2, weight: 1 }"##)
                .unwrap();
        let original = value.clone();
        let ctx = egui::Context::default();
        let schema = DefKind::Blocks.schema();
        for _ in 0..3 {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                let schema = Node::root(schema.as_value());
                assert!(!show_with(ui, Id::new("form"), schema, &mut value, None, true).changed);
            });
            output.textures_delta.clear();
        }
        assert_eq!(value, original);
    }

    fn palettes() -> Json {
        Json::parse(
            r##"{ name: "Oak", palette: ["#000000"], palettes: { leaves: ["#000000"], bark: ["#111111"] }, hardness: 1, weight: 1 }"##,
        )
        .unwrap()
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }
    }

    /// A map's key renames its entry as it's typed, with no Enter: what's
    /// shown is what's in the file, to save.
    #[test]
    fn a_key_typed_renames_its_entry() {
        let mut value = palettes();
        let typed = [
            key(egui::Key::End),
            egui::Event::Text("x".into()),
            egui::Event::Text("y".into()),
        ];
        assert!(click_then(DefKind::Materials, &mut value, "leaves", &typed));
        assert!(
            value.at(&parse_path(".palettes.leavesxy")).is_some(),
            "{value:?}"
        );
        assert!(value.at(&parse_path(".palettes.leaves")).is_none());
    }

    /// A key another entry has, or none, isn't taken: the entry keeps the
    /// last name typed that it could.
    #[test]
    fn a_key_taken_or_empty_is_not() {
        let mut value = palettes();
        let mut typed = vec![key(egui::Key::End)];
        typed.extend(std::iter::repeat_n(key(egui::Key::Backspace), 4));
        typed.push(egui::Event::Text("leaves".into()));
        click_then(DefKind::Materials, &mut value, "bark", &typed);
        let Some(Json::Object(palettes)) = value.at(&parse_path(".palettes")) else {
            panic!("{value:?}");
        };
        let keys: Vec<&str> = palettes.iter().map(|(k, _)| k.as_str()).collect();
        // Erased to `b` (empty never), then `leaves` is taken.
        assert_eq!(keys, ["leaves", "b"]);
        assert_eq!(
            value.at(&parse_path(".palettes.leaves[0]")),
            Some(&Json::String("#000000".into()))
        );
    }

    /// Set gives an optional field whose default is `null` a value.
    #[test]
    fn set_gives_an_optional_field_a_value() {
        for field in ["category", "action"] {
            let mut value = Json::parse(&format!("{{ texture: \"t\", {field}: null }}")).unwrap();
            assert!(click(DefKind::Items, &mut value, "Set"), "{field}");
            let set = value.at(&parse_path(&format!(".{field}")));
            assert!(
                set.is_some_and(|set| *set != Json::Null),
                "{field}: {set:?}"
            );
        }
    }

    /// A tree's felling, a group of fields that's off when left out, is
    /// turned on from the menu, with both the fields it needs, and off with
    /// its remove button.
    #[test]
    fn an_optional_group_of_fields_turns_on_and_off() {
        // The blocks have all their fields, so the one menu is the tree's.
        let blocks = r#"log: { block: "log", properties: {} },
            leaves: { block: "leaves", properties: {} }, forms: []"#;
        let tree = |fields: &str| Json::parse(&format!(r#"{{ type: "tree", {fields} }}"#)).unwrap();
        let mut value = tree(blocks);
        let menu = ["+ Add field", "felling"];
        assert!(click_each(DefKind::Features, &mut value, &menu));
        let felled = format!(r#"{blocks}, felling: {{ tool: "", cost: 0.0 }}"#);
        assert_eq!(value, tree(&felled));

        // The first remove button is the first optional field's.
        let mut value = tree(&format!(
            r#"felling: {{ tool: "axe", cost: 0.3 }}, {blocks}"#
        ));
        assert!(click(DefKind::Features, &mut value, "🗙"));
        assert_eq!(value, tree(blocks));
    }

    /// Each of a tree's felling rules is added from the menu as the
    /// default it had when left out, so adding one changes nothing by
    /// itself.
    #[test]
    fn felling_rules_are_added_as_their_defaults() {
        let tree = |rule: &str| {
            Json::parse(&format!(
                r#"{{ type: "tree", log: {{ block: "log", properties: {{}} }},
                leaves: {{ block: "leaves", properties: {{}} }}, leaf_decay: 60, forms: [],
                felling: {{ tool: "axe", cost: 0.3{rule} }} }}"#
            ))
            .unwrap()
        };
        for (field, default) in [
            ("sneaking", r#""log""#),
            ("too_worn", r#""log""#),
            ("logs", r#""all""#),
            ("min_hits", "2"),
            ("wear", "1.0"),
        ] {
            let mut value = tree("");
            assert!(
                click_each(DefKind::Features, &mut value, &["+ Add field", field]),
                "{field}"
            );
            assert_eq!(value, tree(&format!(", {field}: {default}")), "{field}");
        }
    }

    /// A tree's form is switched from one kind to another with its picker,
    /// and starts with the fields that kind needs.
    #[test]
    fn a_trees_form_switches_between_kinds() {
        let tree = |form: &str| {
            Json::parse(&format!(
                r#"{{ type: "tree", log: {{ block: "log" }}, leaves: {{ block: "leaves" }},
                forms: [{form}] }}"#
            ))
            .unwrap()
        };
        let kinds = [
            (
                "trunk and crown",
                "{ trunk: [0, 0], crown: { layers: [] } }",
            ),
            ("from structure", r#"{ structure: "" }"#),
            ("from script", r#"{ script: "" }"#),
        ];
        let mut value = tree(kinds[0].1);
        for i in 0..kinds.len() {
            let ((from, _), (to, form)) = (kinds[i], kinds[(i + 1) % kinds.len()]);
            assert!(
                click_each(DefKind::Features, &mut value, &[from, to]),
                "{to}"
            );
            assert_eq!(value, tree(form));
        }
    }

    /// Drawing the form of every definition under `assets/`, with
    /// every fold open and its references resolved, leaves it as it was: showing a file never
    /// changes it.
    #[test]
    fn showing_every_file_changes_nothing() {
        let ctx = egui::Context::default();
        let mut shown = 0;
        for mods in ["mods", "test-mods"] {
            let project = crate::project::Project::scan(&assets_dir().join(mods));
            let index = RefIndex::build(&project, &Default::default());
            for file in project.files() {
                let Some(schema) = crate::editor::Editor::schema_of(&file) else {
                    continue;
                };
                let text = fs::read_to_string(project.path_of(&file)).unwrap();
                let original = Json::parse(&text).unwrap();
                let mut value = original.clone();
                for _ in 0..2 {
                    let mut output = ctx.run_ui(Default::default(), |ui| {
                        // Every fold open, so every field is drawn.
                        let schema = Node::root(schema.as_value());
                        let refs = Refs {
                            index: &index,
                            module: &file.module,
                        };
                        let id = Id::new((mods, &file));
                        let changed =
                            show_with(ui, id, schema, &mut value, Some(refs), true).changed;
                        assert!(!changed, "{file}");
                    });
                    output.textures_delta.clear();
                    assert!(
                        !clashes(&output.shapes),
                        "two widgets share an id in {file}"
                    );
                }
                assert_eq!(value, original, "{file}");
                shown += 1;
            }
        }
        assert!(shown > 100, "only {shown}");
    }
}
