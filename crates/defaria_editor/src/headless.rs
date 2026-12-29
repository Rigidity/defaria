//! Running the editor from a script, with no window: `defaria editor
//! --headless <script>` (`cargo editor --headless <script>`). It renders
//! offscreen, runs the script a frame at a time and exits when it ends,
//! so agents and tests can drive it and look at it.
//!
//! A headless run edits a copy of the mods folder in the temporary
//! folder, never the mods themselves, so a script may save freely.
//!
//! One command a line; `#` at the start of a line or after a space starts
//! a comment.
//!
//! - `wait <frames>`: let that many frames pass.
//! - `settle`: wait for the loader's check of the files as they are now.
//! - `open <mod>/<path>`: open a file (`open defaria/blocks/stone.json5`).
//! - `set <path> <json5>`: set a value in the open file (`set
//!   .layers[0].image "stone"`), adding the key if it's missing.
//! - `outside <json5>`: simulate another editor saving the open form in
//!   the headless copy, then scan for changes.
//! - `outside-set <mod>/<path> <field> <json5>`: simulate another editor
//!   changing one value of a file in the headless copy, open or not,
//!   keeping the rest of its text, then scan for changes.
//! - `remove <path>`: remove a key or a list's item from the open file.
//! - `undo`, `redo` (failing when there's nothing to undo or redo, in the
//!   view shown), `save`, `save-all`.
//! - `new <mod> <kind> <name>`: make a file (`new defaria blocks marble`;
//!   the kind is its folder) and open it.
//! - `delete <mod>/<path>`: delete a file.
//! - `rename <name>`: rename the open file (`rename marble` for
//!   `blocks/marble.json5`), and every reference to it.
//! - `new-image <mod> <name> [frames]`: make a clear image and open it.
//! - `pixel <x> <y> <ink>`: paint a pixel of the open image (`y` down the
//!   whole strip); the ink is a gray level, `0` to `7`, or `clear`. A
//!   pixel outside the image fails the run.
//! - `fill <x> <y> <ink>`: fill the area around a pixel, in its frame.
//! - `material <id>`: color the pixel editor's previews with a material's
//!   palette (`defaria:stone`); a material the mods don't have fails.
//! - `layout <alone|row|floor|column>`: how the 3D preview lays out the
//!   block shown.
//! - `turn <yaw> <pitch>`: turn the 3D preview's camera, in degrees.
//! - `new-script <mod> <name>`: make a script from the template and open
//!   it.
//! - `append <text>`: add text to the end of the open script (`\n` is a
//!   new line, `\t` a tab).
//! - `tab form` or `tab json5`: show the open file as a form or as text.
//! - `search <text>`: filter the file list.
//! - `view files` or `view balance`: show the files, or the balance table.
//!   `open` shows the files.
//! - `group <name>`: show a group of the balance table (`group tools`).
//! - `filter <text>`: filter the rows of the group shown.
//! - `sort <column> [down]`: sort it by a column, named by its field's path
//!   (`stats.speed`), or by `=` and a name where the game works it out
//!   (`=rate`; `=name` is the row's name). The columns are in
//!   `balance/table/groups.rs`.
//! - `cell <row> <column>`: click a cell, scrolling to it first. A row is
//!   `<mod>/<path>`, with the state it's of in brackets if its file has
//!   several (`mymod/items/axe.json5[head=mymod:gold]`).
//! - `expect-cell <row> <column> <text>`: fail unless a cell says that
//!   (nothing, for a blank one).
//! - `expect-rows <mod>/<path>...`: fail unless the table starts with rows
//!   of those files, in order.
//! - `cursor <x> <y>`: move the pointer to a point, in logical pixels.
//! - `click <x> <y>`: click there: the pointer moves there, presses and
//!   lets go, a frame each.
//! - `type <text>`: type text into whatever has the keyboard.
//! - `key <name>`: press and let go of a key: `Enter`, `Escape`, `Tab`,
//!   `Backspace`, or one with `cmd+` or `shift+` before it (`cmd+S`,
//!   `shift+Tab`).
//! - `errors <count>`: settle, then fail unless the loader finds that many
//!   errors; `errors some` fails unless it finds at least one.
//! - `print`: print the open file as it would be saved.
//! - `expect <path> <json5>`: fail unless the open file has that value
//!   there.
//! - `expect-open <mod>/<path>`: fail unless that file is the one open.
//! - `unsaved <count>`: fail unless that many files have changes that
//!   aren't saved.
//! - `screenshot <path>`: save the frame as a PNG (skipped with
//!   `--no-render`).

use std::{
    fs,
    path::{Path, PathBuf},
};

use bevy::{
    camera::RenderTarget,
    prelude::*,
    render::{
        render_resource::{TextureFormat, TextureUsages},
        view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk},
    },
    window::PrimaryWindow,
};
use bevy_egui::{
    PrimaryEguiContext, egui,
    input::{EguiInputEvent, FocusedNonWindowEguiContext},
};
use defaria_core::content::DefKind;

use crate::{
    balance::table::{Group, Place, RowKey},
    editor::Editor,
    image::Ink,
    project::FileRef,
    ui::{self, EditorUi, Tab, View},
    value::{Json, Step, parse_path},
    write,
};

/// A script's commands, with the line each is on.
#[derive(Debug, Clone, Default)]
pub struct EditorScript {
    pub commands: Vec<(usize, Command)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Wait(u32),
    Settle,
    Open(FileRef),
    Set(Vec<Step>, Json),
    Remove(Vec<Step>),
    Outside(String),
    OutsideSet(FileRef, Vec<Step>, Json),
    Undo,
    Redo,
    Save,
    SaveAll,
    New(String, DefKind, String),
    Delete(FileRef),
    Rename(String),
    NewImage(String, String, u32),
    Pixel(i32, i32, Ink),
    Fill(i32, i32, Ink),
    Material(String),
    Layout(crate::preview3d::Layout),
    NewScript(String, String),
    Append(String),
    Turn(f32, f32),
    Tab(Tab),
    Search(String),
    View(View),
    Group(Group),
    Filter(String),
    Sort(String, bool),
    Cell(RowKey, String),
    /// A cell's click, once it's been scrolled to.
    ClickCell(RowKey, String),
    ExpectCell(RowKey, String, String),
    ExpectRows(Vec<FileRef>),
    Cursor(f32, f32),
    Click(f32, f32),
    Type(String),
    Key(egui::Key, egui::Modifiers),
    Errors(ErrorCount),
    Print,
    Expect(Vec<Step>, Json),
    ExpectOpen(FileRef),
    Unsaved(usize),
    Screenshot(PathBuf),
}

/// How many errors a check should find.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ErrorCount {
    /// Any number: `settle`.
    Any,
    /// At least one: `errors some`.
    Some,
    Exactly(usize),
}

impl ErrorCount {
    fn holds(self, count: usize) -> bool {
        match self {
            ErrorCount::Any => true,
            ErrorCount::Some => count > 0,
            ErrorCount::Exactly(expected) => count == expected,
        }
    }
}

impl EditorScript {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|error| format!("can't read {}: {error}", path.display()))?;
        Self::parse(&text).map_err(|error| format!("{}: {error}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut commands = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let line = strip_comment(line).trim();
            if line.is_empty() {
                continue;
            }
            let command =
                parse_command(line).map_err(|error| format!("line {}: {error}", i + 1))?;
            commands.push((i + 1, command));
        }
        Ok(Self { commands })
    }
}

/// The line without its comment: from a `#` at its start or after a
/// space (so `"#8a7650"` isn't one).
fn strip_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let start = (0..bytes.len())
        .find(|&i| bytes[i] == b'#' && (i == 0 || bytes[i - 1].is_ascii_whitespace()));
    &line[..start.unwrap_or(line.len())]
}

fn parse_command(line: &str) -> Result<Command, String> {
    let (name, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let rest = rest.trim();
    let file =
        |text: &str| FileRef::parse(text).ok_or_else(|| format!("`{text}` isn't <mod>/<path>"));
    let number = |text: &str| {
        text.parse::<f32>()
            .map_err(|_| format!("`{text}` isn't a number"))
    };
    let point = |rest: &str| -> Result<(f32, f32), String> {
        let (x, y) = rest
            .split_once(char::is_whitespace)
            .ok_or("needs <x> <y>")?;
        Ok((number(x)?, number(y.trim())?))
    };
    let row = |text: &str| -> Result<RowKey, String> {
        let (path, state) = match text.split_once('[') {
            Some((path, state)) => (
                path,
                state.strip_suffix(']').ok_or("a row's `[` needs a `]`")?,
            ),
            None => (text, ""),
        };
        Ok(RowKey {
            file: file(path)?,
            state: state.into(),
        })
    };
    Ok(match name {
        "wait" => Command::Wait(rest.parse().map_err(|_| "wait needs a number of frames")?),
        "settle" => Command::Settle,
        "open" => Command::Open(file(rest)?),
        "set" => {
            let (path, value) = rest
                .split_once(char::is_whitespace)
                .ok_or("set needs <path> <json5>")?;
            Command::Set(parse_path(path), Json::parse(value.trim())?)
        }
        "outside" => {
            Json::parse(rest)?;
            Command::Outside(rest.into())
        }
        "outside-set" => {
            let words: Vec<&str> = rest.splitn(3, char::is_whitespace).collect();
            let [path, field, value] = words[..] else {
                return Err("outside-set needs <mod>/<path> <field> <json5>".into());
            };
            Command::OutsideSet(file(path)?, parse_path(field), Json::parse(value.trim())?)
        }
        "remove" => Command::Remove(parse_path(rest)),
        "undo" => Command::Undo,
        "redo" => Command::Redo,
        "save" => Command::Save,
        "save-all" => Command::SaveAll,
        "new" => {
            let words: Vec<&str> = rest.split_whitespace().collect();
            let [module, kind, name] = words[..] else {
                return Err("new needs <mod> <kind> <name>".into());
            };
            let kind = DefKind::from_folder(kind).ok_or_else(|| format!("no kind `{kind}`"))?;
            Command::New(module.into(), kind, name.into())
        }
        "delete" => Command::Delete(file(rest)?),
        "rename" => Command::Rename(rest.into()),
        "new-image" => {
            let words: Vec<&str> = rest.split_whitespace().collect();
            let (module, name, frames) = match words[..] {
                [module, name] => (module, name, 1),
                [module, name, frames] => (
                    module,
                    name,
                    frames.parse().map_err(|_| "frames is a number")?,
                ),
                _ => return Err("new-image needs <mod> <name> [frames]".into()),
            };
            Command::NewImage(module.into(), name.into(), frames)
        }
        "pixel" | "fill" => {
            let words: Vec<&str> = rest.split_whitespace().collect();
            let [x, y, ink] = words[..] else {
                return Err(format!("{name} needs <x> <y> <ink>"));
            };
            let (x, y) = (number(x)? as i32, number(y)? as i32);
            let ink = match ink {
                "clear" => Ink::Clear,
                level => Ink::Level(
                    level
                        .parse()
                        .ok()
                        .filter(|l| *l < 8)
                        .ok_or("an ink is 0 to 7 or clear")?,
                ),
            };
            if name == "pixel" {
                Command::Pixel(x, y, ink)
            } else {
                Command::Fill(x, y, ink)
            }
        }
        "material" => Command::Material(rest.into()),
        "new-script" => {
            let (module, name) = rest
                .split_once(char::is_whitespace)
                .ok_or("new-script needs <mod> <name>")?;
            Command::NewScript(module.into(), name.trim().into())
        }
        "append" => Command::Append(rest.replace("\\n", "\n").replace("\\t", "\t")),
        "layout" => {
            use crate::preview3d::Layout;
            Command::Layout(match rest {
                "alone" => Layout::Alone,
                "row" => Layout::Row,
                "floor" => Layout::Floor,
                "column" => Layout::Column,
                _ => return Err("layout is alone, row, floor or column".into()),
            })
        }
        "turn" => {
            let (yaw, pitch) = point(rest)?;
            Command::Turn(yaw, pitch)
        }
        "tab" => Command::Tab(match rest {
            "form" => Tab::Form,
            "json5" => Tab::Json5,
            _ => return Err("tab is `form` or `json5`".into()),
        }),
        "search" => Command::Search(rest.into()),
        "view" => Command::View(match rest {
            "files" => View::Files,
            "balance" => View::Balance,
            _ => return Err("view is `files` or `balance`".into()),
        }),
        "group" => Command::Group(Group::parse(rest).ok_or_else(|| format!("no group `{rest}`"))?),
        "filter" => Command::Filter(rest.into()),
        "sort" => match rest.split_once(char::is_whitespace) {
            Some((column, "down")) => Command::Sort(column.into(), true),
            None if !rest.is_empty() => Command::Sort(rest.into(), false),
            _ => return Err("sort needs <column> [down]".into()),
        },
        "cell" => {
            let (key, column) = rest
                .split_once(char::is_whitespace)
                .ok_or("cell needs <row> <column>")?;
            Command::Cell(row(key)?, column.trim().into())
        }
        "expect-cell" => {
            let mut words = rest.splitn(3, char::is_whitespace);
            let (Some(key), Some(column)) = (words.next(), words.next()) else {
                return Err("expect-cell needs <row> <column> <text>".into());
            };
            let text = words.next().unwrap_or_default().trim();
            Command::ExpectCell(row(key)?, column.into(), text.into())
        }
        "expect-rows" => Command::ExpectRows(
            rest.split_whitespace()
                .map(file)
                .collect::<Result<_, _>>()?,
        ),
        "cursor" => {
            let (x, y) = point(rest)?;
            Command::Cursor(x, y)
        }
        "click" => {
            let (x, y) = point(rest)?;
            Command::Click(x, y)
        }
        "type" => Command::Type(rest.into()),
        "key" => {
            let (modifiers, name) = if let Some(name) = rest.strip_prefix("cmd+") {
                (egui::Modifiers::COMMAND, name)
            } else if let Some(name) = rest.strip_prefix("shift+") {
                (egui::Modifiers::SHIFT, name)
            } else {
                (egui::Modifiers::NONE, rest)
            };
            let key = egui::Key::from_name(name).ok_or_else(|| format!("no key `{name}`"))?;
            Command::Key(key, modifiers)
        }
        "errors" => Command::Errors(match rest {
            "some" => ErrorCount::Some,
            count => ErrorCount::Exactly(
                count
                    .parse()
                    .map_err(|_| "errors needs a count, or `some`")?,
            ),
        }),
        "print" => Command::Print,
        "expect" => {
            let (path, value) = rest
                .split_once(char::is_whitespace)
                .ok_or("expect needs <path> <json5>")?;
            Command::Expect(parse_path(path), Json::parse(value.trim())?)
        }
        "expect-open" => Command::ExpectOpen(file(rest)?),
        "unsaved" => Command::Unsaved(rest.parse().map_err(|_| "unsaved needs a count")?),
        "screenshot" => Command::Screenshot(PathBuf::from(rest)),
        _ => return Err(format!("no command `{name}`")),
    })
}

/// Runs a script in the editor's app.
pub struct EditorScriptPlugin {
    pub script: EditorScript,
    /// Whether frames are rendered (and screenshots taken).
    pub rendering: bool,
}

impl Plugin for EditorScriptPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Runner {
            commands: self.script.commands.clone(),
            rendering: self.rendering,
            ..default()
        })
        .add_systems(Update, run);
        if self.rendering {
            app.add_systems(PreStartup, create_target)
                .add_observer(render_to_image);
        }
    }
}

#[derive(Resource, Default)]
struct Runner {
    commands: Vec<(usize, Command)>,
    next: usize,
    rendering: bool,
    /// Frames left to wait.
    waiting: u32,
    /// Waiting for the check of the files as they are.
    settling: Option<ErrorCount>,
    /// Input to send on the frames to come, one list a frame (a click is
    /// the pointer moving there, then its button pressed, then let go: egui
    /// clicks only what was under the pointer the frame before).
    input: std::collections::VecDeque<Vec<egui::Event>>,
    pending_captures: usize,
    failed: bool,
}

#[derive(Resource)]
struct Target(Handle<Image>);

fn create_target(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    window: Query<&Window, With<PrimaryWindow>>,
) {
    let size = window
        .single()
        .map_or(UVec2::new(1280, 720), Window::physical_size);
    let mut image = Image::new_target_texture(size.x, size.y, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    commands.insert_resource(Target(images.add(image)));
}

/// With no window, the editor's camera draws into the offscreen image.
fn render_to_image(add: On<Add<crate::EditorCamera>>, target: Res<Target>, mut commands: Commands) {
    commands
        .entity(add.entity)
        .insert(RenderTarget::Image(target.0.clone().into()));
}

fn run(world: &mut World) {
    let context = world
        .query_filtered::<Entity, With<PrimaryEguiContext>>()
        .iter(world)
        .next();
    let mut runner = world.remove_resource::<Runner>().unwrap();
    // No animations, so a screenshot a frame after a click shows its end.
    for mut ctx in world.query::<&mut bevy_egui::EguiContext>().iter_mut(world) {
        ctx.get_mut()
            .all_styles_mut(|style| style.animation_time = 0.0);
    }
    // The editor drawn into an image is no window's, so without this egui
    // would take it for a window that isn't in use.
    if let Some(context) = context {
        world.insert_resource(FocusedNonWindowEguiContext(context));
    }
    if let Some(events) = runner.input.pop_front()
        && let Some(context) = context
    {
        for event in events {
            world.write_message(EguiInputEvent { context, event });
        }
    }
    loop {
        if !runner.input.is_empty() {
            break;
        }
        if runner.waiting > 0 {
            runner.waiting -= 1;
            break;
        }
        if let Some(expected) = runner.settling {
            let editor = world.resource::<Editor>();
            let ui_state = world.resource::<EditorUi>();
            if !ui_state.checker.is_current(editor.generation) {
                break;
            }
            runner.settling = None;
            let errors = ui_state.checker.errors();
            if !expected.holds(errors.len()) {
                fail(
                    &mut runner,
                    &format!(
                        "expected {expected:?} errors, found {}: {errors:#?}",
                        errors.len()
                    ),
                );
            } else {
                println!("settled: {} errors", errors.len());
            }
            continue;
        }
        let Some((line, command)) = runner.commands.get(runner.next).cloned() else {
            break;
        };
        runner.next += 1;
        if let Err(error) = execute(world, &mut runner, context, command) {
            fail(&mut runner, &format!("line {line}: {error}"));
            break;
        }
    }
    let done =
        runner.next >= runner.commands.len() && runner.waiting == 0 && runner.settling.is_none();
    // Screenshots taken finish saving first, even when the run failed.
    if (runner.failed || done) && runner.pending_captures == 0 && runner.input.is_empty() {
        world.write_message(if runner.failed {
            AppExit::error()
        } else {
            AppExit::Success
        });
    }
    world.insert_resource(runner);
}

fn fail(runner: &mut Runner, error: &str) {
    eprintln!("error: {error}");
    runner.failed = true;
    runner.commands.clear();
}

fn execute(
    world: &mut World,
    runner: &mut Runner,
    context: Option<Entity>,
    command: Command,
) -> Result<(), String> {
    let mut editor = world.resource_mut::<Editor>();
    match command {
        Command::Wait(frames) => runner.waiting = frames,
        Command::Settle => runner.settling = Some(ErrorCount::Any),
        Command::Errors(count) => runner.settling = Some(count),
        Command::Open(file) => {
            editor.open(&file)?;
            world.resource_mut::<EditorUi>().view = View::Files;
        }
        Command::Set(path, value) => editor.set(&path, value)?,
        Command::Remove(path) => editor.remove(&path)?,
        Command::Outside(text) => {
            let file = editor.current().ok_or("open a form first")?.file.clone();
            fs::write(editor.project.path_of(&file), text).map_err(|e| e.to_string())?;
            editor.rescan();
        }
        Command::OutsideSet(file, path, value) => {
            let on_disk = editor.project.path_of(&file);
            let text = fs::read_to_string(&on_disk).map_err(|e| format!("{file}: {e}"))?;
            let before = Json::parse(&text)?;
            let mut after = before.clone();
            after.set(&path, value)?;
            let text = write::patch(&text, &before, &after, None)?;
            fs::write(on_disk, text).map_err(|e| format!("{file}: {e}"))?;
            editor.rescan();
        }
        Command::Undo => {
            if !with_ui(world, ui::undo) {
                return Err("nothing to undo".into());
            }
        }
        Command::Redo => {
            if !with_ui(world, ui::redo) {
                return Err("nothing to redo".into());
            }
        }
        Command::Save => {
            let file = editor.open.clone().ok_or("no file is open")?;
            editor.save(&file)?;
        }
        Command::SaveAll => editor.save_all()?,
        Command::New(module, kind, name) => {
            editor.create(&module, kind, &name)?;
        }
        Command::Delete(file) => editor.delete(&file)?,
        Command::NewImage(module, name, frames) => {
            editor.create_image(&module, &name, frames)?;
        }
        Command::Pixel(x, y, ink) | Command::Fill(x, y, ink) => {
            let image = editor.current_image().ok_or("no image is open")?;
            if x < 0 || y < 0 || x >= crate::image::SIZE as i32 || y >= image.height as i32 {
                return Err(format!("{x} {y} isn't in the image"));
            }
            image.checkpoint();
            if matches!(command, Command::Pixel(..)) {
                image.paint(x, y, ink);
            } else {
                image.fill(x, y, ink);
            }
            if image.keep_checkpoint() {
                editor.image_changed();
            }
        }
        Command::Material(id) => {
            let image = editor.open.clone().ok_or("no image is open")?;
            let mut ui_state = world.resource_mut::<EditorUi>();
            if let Some(content) = ui_state.checker.content()
                && !content.materials.contains_key(&id)
            {
                return Err(format!("no material `{id}`"));
            }
            ui_state.pixels.choose_material(id, image);
        }
        Command::NewScript(module, name) => {
            editor.create_script(&module, &name)?;
        }
        Command::Append(text) => {
            let script = editor.current_script().ok_or("no script is open")?;
            let new = script.text.clone() + &text;
            script.set_text(new);
            editor.generation += 1;
        }
        Command::Layout(layout) => world.resource_mut::<EditorUi>().preview.layout = layout,
        Command::Turn(yaw, pitch) => {
            let mut ui_state = world.resource_mut::<EditorUi>();
            ui_state.preview.yaw = yaw.to_radians();
            ui_state.preview.pitch = pitch.to_radians();
        }
        Command::Rename(name) => {
            let file = editor.open.clone().ok_or("no file is open")?;
            editor.rename(&file, &name)?;
        }
        Command::Expect(path, expected) => {
            let doc = editor.current().ok_or("no file is open")?;
            if doc.has_draft() {
                return Err(format!("{} has JSON5 that doesn't read", doc.file));
            }
            let value = doc.value.as_ref().map_err(Clone::clone)?;
            let found = value.at(&path);
            if found != Some(&expected) {
                return Err(format!(
                    "expected {} at {}, found {}",
                    write::inline(&expected),
                    crate::value::path_text(&path),
                    found.map_or("nothing".into(), write::inline)
                ));
            }
        }
        Command::ExpectOpen(file) => {
            if editor.open.as_ref() != Some(&file) {
                let open = editor
                    .open
                    .as_ref()
                    .map_or("nothing".into(), FileRef::to_string);
                return Err(format!("expected {file} open, found {open}"));
            }
        }
        Command::Unsaved(count) => {
            let dirty = editor.dirty_files();
            if dirty.len() != count {
                return Err(format!("expected {count} unsaved files, found {dirty:?}"));
            }
        }
        Command::Print if editor.current_script().is_some() => {
            print!("{}", editor.current_script().unwrap().text);
        }
        Command::Print => {
            let doc = editor.current().ok_or("no file is open")?;
            print!("{}", doc.text());
        }
        Command::Tab(tab) => world.resource_mut::<EditorUi>().tab = tab,
        Command::Search(text) => world.resource_mut::<EditorUi>().search = text,
        // What reads the table waits for it to be drawn.
        Command::View(view) => {
            world.resource_mut::<EditorUi>().view = view;
            runner.waiting = 2;
        }
        Command::Group(group) => {
            with_ui(world, |editor, ui_state| {
                ui_state.balance.show(group, editor)
            });
            runner.waiting = 2;
        }
        Command::Filter(text) => {
            world.resource_mut::<EditorUi>().balance.filter(&text);
            runner.waiting = 2;
        }
        Command::Sort(column, down) => {
            let mut ui_state = world.resource_mut::<EditorUi>();
            ui_state.balance.sort(Some((&column, down)));
            runner.waiting = 2;
        }
        Command::Cell(row, column) => {
            let balance = &mut world.resource_mut::<EditorUi>().balance;
            if balance.text(&row, &column).is_none() {
                return Err(format!("no cell {column} of {}{}", row.file, row.state));
            }
            balance.goto(Place {
                group: balance.group(),
                row: row.clone(),
                column: column.clone(),
            });
            let line = runner.commands[runner.next - 1].0;
            let click = Command::ClickCell(row, column);
            runner.commands.insert(runner.next, (line, click));
            runner.waiting = 3;
        }
        Command::ClickCell(row, column) => {
            let rect = (world.resource::<EditorUi>().balance)
                .rect(&row, &column)
                .ok_or_else(|| format!("{column} of {} isn't in view", row.file))?;
            let (x, y) = rect.center().into();
            return execute(world, runner, context, Command::Click(x, y));
        }
        Command::ExpectCell(row, column, expected) => {
            let found = (world.resource::<EditorUi>().balance)
                .text(&row, &column)
                .ok_or_else(|| format!("no cell {column} of {}", row.file))?;
            if found != expected {
                return Err(format!(
                    "expected `{expected}` in {column}, found `{found}`"
                ));
            }
        }
        Command::ExpectRows(expected) => {
            let found: Vec<FileRef> = (world.resource::<EditorUi>().balance.rows().iter())
                .take(expected.len())
                .map(|row| row.file.clone())
                .collect();
            if found != expected {
                let names: Vec<String> = found.iter().map(FileRef::to_string).collect();
                return Err(format!("the first rows are {}", names.join(", ")));
            }
        }
        Command::Cursor(x, y) => {
            context.ok_or("no egui context yet")?;
            runner
                .input
                .push_back(vec![egui::Event::PointerMoved(egui::pos2(x, y))]);
        }
        Command::Click(x, y) => {
            context.ok_or("no egui context yet")?;
            let pos = egui::pos2(x, y);
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            runner.input.extend([
                vec![egui::Event::PointerMoved(pos)],
                vec![button(true)],
                vec![button(false)],
            ]);
        }
        Command::Key(key, modifiers) => {
            context.ok_or("no egui context yet")?;
            let event = |pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            };
            runner.input.extend([vec![event(true)], vec![event(false)]]);
        }
        Command::Type(text) => {
            context.ok_or("no egui context yet")?;
            runner.input.push_back(vec![egui::Event::Text(text)]);
        }
        Command::Screenshot(path) => {
            if !runner.rendering {
                println!("skipped screenshot {} (rendering is off)", path.display());
                return Ok(());
            }
            if let Some(folder) = path.parent() {
                fs::create_dir_all(folder).map_err(|error| error.to_string())?;
            }
            let image = world.resource::<Target>().0.clone();
            runner.pending_captures += 1;
            println!("screenshot {}", path.display());
            world
                .spawn(Screenshot::image(image))
                .observe(save_to_disk(path))
                .observe(|_: On<ScreenshotCaptured>, mut runner: ResMut<Runner>| {
                    runner.pending_captures -= 1;
                });
        }
    }
    Ok(())
}

/// Runs `action` with the editor and its UI's state.
fn with_ui<T>(world: &mut World, action: impl FnOnce(&mut Editor, &mut EditorUi) -> T) -> T {
    world.resource_scope(|world, mut ui_state: Mut<EditorUi>| {
        action(&mut world.resource_mut::<Editor>(), &mut ui_state)
    })
}

/// Copies the folder `from` into `to` (made fresh), for a headless run to
/// edit a copy of the mods.
pub fn copy_folder(from: &Path, to: &Path) -> std::io::Result<()> {
    copy_with_link_limit(from, to, 1024)
}

fn copy_with_link_limit(from: &Path, to: &Path, mut links_left: usize) -> std::io::Result<()> {
    if to.starts_with(from) {
        return Err(std::io::Error::other(format!(
            "{} is inside {}",
            to.display(),
            from.display()
        )));
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    // Own the destination before writing or cleaning anything under it.
    fs::create_dir(to)?;
    let result = to
        .canonicalize()
        .and_then(|root| copy_contents(from, to, &root, &mut Vec::new(), &mut links_left));
    if result.is_err() {
        let _ = fs::remove_dir_all(to);
    }
    result
}

fn copy_contents(
    from: &Path,
    to: &Path,
    root: &Path,
    ancestors: &mut Vec<PathBuf>,
    links_left: &mut usize,
) -> std::io::Result<()> {
    let source = from.canonicalize()?;
    // Check the current branch only: two mods can link to the same folder.
    if root.starts_with(&source)
        || source.starts_with(root)
        || ancestors.iter().any(|dir| dir.starts_with(&source))
    {
        return Err(std::io::Error::other(format!(
            "copying {} would loop back into the mods or their copy",
            from.display()
        )));
    }
    // Bound the stack, and the work even when links branch without cycling.
    if ancestors.len() >= 64 {
        return Err(std::io::Error::other(
            "mods nested more than 64 folders deep",
        ));
    }
    ancestors.push(source);
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let path = entry.path();
        let target = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() || (kind.is_symlink() && fs::metadata(&path)?.is_dir()) {
            if kind.is_symlink() {
                *links_left = links_left
                    .checked_sub(1)
                    .ok_or_else(|| std::io::Error::other("too many folder links in the mods"))?;
            }
            fs::create_dir(&target)?;
            copy_contents(&path, &target, root, ancestors, links_left)?;
        } else {
            fs::copy(path, target)?;
        }
    }
    ancestors.pop();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy_paths(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let folder =
            std::env::temp_dir().join(format!("defaria-copy-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let mods = folder.join("mods");
        fs::create_dir_all(&mods).unwrap();
        let copy = folder.join("copy");
        (folder, mods, copy)
    }

    #[cfg(unix)]
    #[test]
    fn links_back_to_the_mods_or_into_the_copy_leave_no_partial_copy() {
        let (folder, mods, copy) = copy_paths("loops");
        fs::create_dir_all(mods.join("blocks")).unwrap();
        let link = mods.join("blocks/back");
        for target in [&mods, &copy, &copy.join("blocks"), &folder] {
            std::os::unix::fs::symlink(target, &link).unwrap();
            let error = copy_folder(&mods, &copy).unwrap_err();
            assert!(error.to_string().contains("loop back"), "{error}");
            assert!(!copy.exists(), "partial copy for {target:?} after {error}");
            fs::remove_file(&link).unwrap();
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn copying_never_reuses_or_cleans_an_existing_folder() {
        let (folder, mods, copy) = copy_paths("existing");
        fs::create_dir(&copy).unwrap();
        fs::write(mods.join("file"), "new").unwrap();
        fs::write(copy.join("file"), "old").unwrap();
        assert!(copy_folder(&mods, &copy).is_err());
        assert_eq!(fs::read_to_string(copy.join("file")).unwrap(), "old");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn copying_stops_at_the_depth_limit() {
        let (folder, mods, copy) = copy_paths("depth");
        fs::create_dir_all(mods.join("d/".repeat(64))).unwrap();
        let error = copy_folder(&mods, &copy).unwrap_err();
        assert!(error.to_string().contains("64 folders"), "{error}");
        assert!(!copy.exists());
        fs::remove_dir_all(&folder).unwrap();
    }

    /// A mods folder may link to another's mod, which is copied as if it
    /// were there.
    #[cfg(unix)]
    #[test]
    fn a_linked_mod_is_copied() {
        let (folder, mods, copy) = copy_paths("links");
        let other = folder.join("other");
        fs::create_dir_all(other.join("blocks")).unwrap();
        fs::write(other.join("blocks/stone.json5"), "{}").unwrap();
        std::os::unix::fs::symlink("../other", mods.join("linked")).unwrap();
        std::os::unix::fs::symlink("../other", mods.join("second")).unwrap();
        // Even separate branches of the copy share one link budget.
        let error = copy_with_link_limit(&mods, &copy, 1).unwrap_err();
        assert!(
            error.to_string().contains("too many folder links"),
            "{error}"
        );
        assert!(!copy.exists());

        copy_folder(&mods, &copy).unwrap();
        let copied = copy.join("linked");
        assert!(!copied.is_symlink(), "or editing the copy edits the mod");
        fs::write(copied.join("blocks/stone.json5"), "edited").unwrap();
        for original in [other, copy.join("second")] {
            assert_eq!(
                fs::read_to_string(original.join("blocks/stone.json5")).unwrap(),
                "{}"
            );
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn scripts_parse() {
        let script = EditorScript::parse(
            "# a comment\nopen defaria/blocks/stone.json5\nset .hardness 2.5 # inline\nset .palette[0] \"#fff\"\nnew defaria blocks marble\nclick 10 20\nerrors 0\nerrors some\nexpect-open defaria/mod.json5\nunsaved 2\n",
        )
        .unwrap();
        assert_eq!(
            script.commands,
            vec![
                (
                    2,
                    Command::Open(FileRef::new("defaria", "blocks/stone.json5"))
                ),
                (
                    3,
                    Command::Set(parse_path("hardness"), Json::parse("2.5").unwrap())
                ),
                (
                    4,
                    Command::Set(parse_path("palette.0"), Json::String("#fff".into()))
                ),
                (
                    5,
                    Command::New("defaria".into(), DefKind::Blocks, "marble".into())
                ),
                (6, Command::Click(10.0, 20.0)),
                (7, Command::Errors(ErrorCount::Exactly(0))),
                (8, Command::Errors(ErrorCount::Some)),
                (9, Command::ExpectOpen(FileRef::new("defaria", "mod.json5"))),
                (10, Command::Unsaved(2)),
            ]
        );
        assert_eq!(
            parse_command("outside {a:1}").unwrap(),
            Command::Outside("{a:1}".into())
        );
        assert!(parse_command("outside {").is_err());
        let axe = FileRef::new("demo", "items/axe.json5");
        assert_eq!(
            parse_command("outside-set demo/items/axe.json5 .tool.damage 1.5").unwrap(),
            Command::OutsideSet(
                axe.clone(),
                parse_path("tool.damage"),
                Json::parse("1.5").unwrap()
            )
        );
        assert_eq!(
            parse_command("group tools").unwrap(),
            Command::Group(Group::Tools)
        );
        assert_eq!(
            parse_command("group wires").unwrap(),
            Command::Group(Group::Conduits)
        );
        assert!(parse_command("group").is_err());
        assert_eq!(
            parse_command("sort =rate down").unwrap(),
            Command::Sort("=rate".into(), true)
        );
        assert!(parse_command("sort").is_err());
        let gold = RowKey {
            file: axe.clone(),
            state: "head=demo:gold".into(),
        };
        assert_eq!(
            parse_command("cell demo/items/axe.json5[head=demo:gold] =rate").unwrap(),
            Command::Cell(gold, "=rate".into())
        );
        assert_eq!(
            parse_command("expect-cell demo/items/axe.json5 =takes1 3 × ingot").unwrap(),
            Command::ExpectCell(RowKey::of(&axe), "=takes1".into(), "3 × ingot".into())
        );
        assert!(parse_command("cell demo/items/axe.json5[head =rate").is_err());
        assert!(EditorScript::parse("frobnicate").is_err());
        assert!(EditorScript::parse("new defaria nonsense x").is_err());
    }
}
