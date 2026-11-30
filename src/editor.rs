//! `defaria editor` (`cargo editor`): the content editor, in a window of
//! its own, or headless from a script.
//!
//! ```text
//! defaria editor [--mods FOLDER] [--headless SCRIPT] [--no-render] [--size WxH]
//! ```
//!
//! `--mods` is a folder of `assets/` (`test-mods`) or an absolute path,
//! as for the game; it edits `assets/mods` without it. A headless run
//! edits a copy of the folder in the temporary folder, and prints where.

use std::{path::PathBuf, time::Duration};

use bevy::{
    app::ScheduleRunnerPlugin,
    prelude::*,
    winit::{UpdateMode, WinitSettings},
};
use defaria_core::content::{MODS_DIR, assets_dir};
use defaria_editor::{
    EditorPlugin,
    headless::{EditorScript, EditorScriptPlugin, copy_folder},
};

use crate::headless;

/// Runs the editor with `args` (those after `editor`).
pub fn run(args: &[String]) -> AppExit {
    let mut mods = MODS_DIR.to_string();
    let mut script = None;
    let mut rendering = true;
    let mut size = UVec2::new(1280, 800);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--mods" => mods = args.next().cloned().unwrap_or_default(),
            "--headless" => script = args.next().map(PathBuf::from),
            "--no-render" => rendering = false,
            "--size" => {
                let parsed = args.next().and_then(|text| {
                    let (w, h) = text.split_once('x')?;
                    Some(UVec2::new(w.parse().ok()?, h.parse().ok()?))
                });
                match parsed {
                    Some(parsed) => size = parsed,
                    None => return usage(),
                }
            }
            _ => return usage(),
        }
    }
    let folder = assets_dir().join(&mods);
    if !folder.is_dir() {
        eprintln!("error: no mods folder at {}", folder.display());
        return AppExit::error();
    }
    let mut app = App::new();
    match script {
        Some(path) => {
            let script = match EditorScript::load(&path) {
                Ok(script) => script,
                Err(error) => {
                    eprintln!("error: {error}");
                    return AppExit::error();
                }
            };
            let copy = std::env::temp_dir().join(format!("defaria-editor-{}", std::process::id()));
            if let Err(error) = copy_folder(&folder, &copy.join(&mods)) {
                eprintln!("error: can't copy the mods: {error}");
                return AppExit::error();
            }
            println!(
                "editing a copy of {} in {}",
                folder.display(),
                copy.display()
            );
            app.add_plugins((
                headless::sized_plugins(rendering, size),
                ScheduleRunnerPlugin::run_loop(Duration::ZERO),
                EditorPlugin {
                    mods: copy.join(&mods),
                },
                EditorScriptPlugin { script, rendering },
            ));
            let exit = app.run();
            let _ = std::fs::remove_dir_all(copy);
            exit
        }
        None => {
            app.add_plugins(DefaultPlugins.set(WindowPlugin {
                primary_window: Some(Window {
                    title: "Defaria Editor".into(),
                    resolution: (size.x, size.y).into(),
                    ..default()
                }),
                // The editor asks about unsaved changes first.
                close_when_requested: false,
                ..default()
            }))
            // Redraw on input, and otherwise only now and then (for the
            // loader's check, and files changed elsewhere), not every frame.
            .insert_resource(WinitSettings {
                focused_mode: UpdateMode::reactive(Duration::from_millis(250)),
                unfocused_mode: UpdateMode::reactive_low_power(Duration::from_secs(1)),
            })
            .add_plugins(EditorPlugin { mods: folder });
            app.run()
        }
    }
}

fn usage() -> AppExit {
    eprintln!("usage: editor [--mods FOLDER] [--headless SCRIPT] [--no-render] [--size WxH]");
    AppExit::error()
}

#[cfg(test)]
mod tests {
    use defaria_core::content::TEST_MODS_DIR;

    use super::*;

    #[test]
    fn every_editor_scenario_parses() {
        let mut parsed = 0;
        for entry in std::fs::read_dir("scenarios/editor").unwrap() {
            let path = entry.unwrap().path();
            EditorScript::load(&path).unwrap();
            parsed += 1;
        }
        assert!(parsed > 0);
    }

    /// The editor, with no GPU, playing a script on a copy of the test
    /// mods: an edit checks clean, a broken one doesn't, and a save writes
    /// the file.
    #[test]
    fn a_script_edits_checks_and_saves() {
        let copy = std::env::temp_dir().join(format!("defaria-editor-test-{}", std::process::id()));
        copy_folder(&assets_dir().join(TEST_MODS_DIR), &copy).unwrap();
        let script = EditorScript::parse(
            "wait 2
            open fixture/materials/coal.json5
            errors 0
            set .hardness 3.5
            save
            set .palette \"not a list\"
            settle
            undo
            errors 0
            click 80 119
            wait 2",
        )
        .unwrap();
        let mut app = App::new();
        app.add_plugins((
            headless::default_plugins(false),
            EditorPlugin { mods: copy.clone() },
            EditorScriptPlugin {
                script,
                rendering: false,
            },
        ));
        app.finish();
        app.cleanup();
        let mut frames = 0;
        let exit = loop {
            app.update();
            if let Some(exit) = app.should_exit() {
                break exit;
            }
            frames += 1;
            assert!(frames < 2000, "the script never ended");
        };
        assert_eq!(exit, AppExit::Success);
        let saved = std::fs::read_to_string(copy.join("fixture/materials/coal.json5")).unwrap();
        assert!(saved.contains("hardness: 3.5,"), "{saved}");
        std::fs::remove_dir_all(copy).unwrap();
    }
}
