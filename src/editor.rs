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
            // Always a folder of our own in the temporary folder, whatever
            // `--mods` names (an absolute path would replace it in a join).
            let copy = copy_path();
            if let Err(error) = copy_folder(&folder, &copy) {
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
                EditorPlugin { mods: copy.clone() },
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

fn copy_path() -> PathBuf {
    std::env::temp_dir().join(format!("defaria-editor-{}", std::process::id()))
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
    fn a_headless_run_leaves_an_existing_destination_alone() {
        let copy = copy_path();
        std::fs::create_dir(&copy).unwrap();
        let script = copy.join("keep.txt");
        std::fs::write(&script, "wait 1").unwrap();
        let exit = run(&[
            "--headless".into(),
            script.to_str().unwrap().into(),
            "--no-render".into(),
            "--mods".into(),
            TEST_MODS_DIR.into(),
        ]);
        assert_eq!(exit, AppExit::error());
        assert_eq!(std::fs::read_to_string(&script).unwrap(), "wait 1");
        std::fs::remove_dir_all(copy).unwrap();
    }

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

    /// A copy of the test mods in the temporary folder, named for `test`.
    fn test_mods_copy(test: &str) -> PathBuf {
        let copy =
            std::env::temp_dir().join(format!("defaria-editor-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&copy);
        copy_folder(&assets_dir().join(TEST_MODS_DIR), &copy).unwrap();
        copy
    }

    /// Plays `script` in the editor, with no GPU, on the mods in `mods`,
    /// and gives back how it ended and the app.
    fn play(mods: &std::path::Path, script: &str) -> (AppExit, App) {
        let script = EditorScript::parse(script).unwrap();
        let mut app = App::new();
        app.add_plugins((
            headless::default_plugins(false),
            EditorPlugin {
                mods: mods.to_path_buf(),
            },
            EditorScriptPlugin {
                script,
                rendering: false,
            },
        ));
        app.finish();
        app.cleanup();
        // Bounded by time, not frames: frames run as fast as they can
        // while the loader's check runs beside them, which takes longer
        // on a busy machine.
        let start = std::time::Instant::now();
        loop {
            app.update();
            if let Some(exit) = app.should_exit() {
                return (exit, app);
            }
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "the script never ended"
            );
        }
    }

    /// An edit checks clean, a broken one doesn't, and a save writes the
    /// file.
    #[test]
    fn a_script_edits_checks_and_saves() {
        let copy = test_mods_copy("saves");
        let (exit, mut app) = play(
            &copy,
            "wait 2
            open fixture/materials/coal.json5
            errors 0
            set .hardness 3.5
            save
            set .palette \"not a list\"
            errors some
            undo
            errors 0
            click 80 119
            open fixture/blocks/lamp.json5
            settle
            wait 10
            set .model \"cross\"
            settle
            wait 10",
        );
        assert_eq!(exit, AppExit::Success);
        // The lamp the script opened is meshed for its 3D preview, by the
        // client's own meshing, in the background: given time to.
        let mut meshed = app
            .world_mut()
            .query_filtered::<(), With<defaria_client::meshing::Meshed>>();
        let start = std::time::Instant::now();
        while meshed.iter(app.world()).count() == 0 && start.elapsed() < Duration::from_secs(30) {
            app.update();
        }
        assert_eq!(meshed.iter(app.world()).count(), 1);
        // And the preview draws it as edited (a cross, not a cube): its
        // content is the check's of the edit, not the first.
        let faces = |content: &defaria_core::content::Content| {
            let lamp = content.block("fixture:lamp").unwrap();
            content.state(lamp.default_state()).faces.len()
        };
        let before = defaria_core::content::Content::load(TEST_MODS_DIR);
        let shown = app.world().resource::<defaria_core::content::Content>();
        assert_ne!(faces(shown), faces(&before));
        let saved = std::fs::read_to_string(copy.join("fixture/materials/coal.json5")).unwrap();
        assert!(saved.contains("hardness: 3.5,"), "{saved}");
        std::fs::remove_dir_all(copy).unwrap();
    }

    #[test]
    fn a_script_cannot_save_over_an_external_edit() {
        let copy = test_mods_copy("outside");
        let (exit, _) = play(
            &copy,
            "open fixture/materials/coal.json5
            set .hardness 3
            outside {hardness:7}
            expect .hardness 3
            unsaved 1",
        );
        assert_eq!(exit, AppExit::Success);
        let (exit, _) = play(
            &copy,
            "open fixture/materials/coal.json5
            set .hardness 3
            outside {hardness:8}
            save",
        );
        assert_ne!(exit, AppExit::Success);
        assert_eq!(
            std::fs::read_to_string(copy.join("fixture/materials/coal.json5")).unwrap(),
            "{hardness:8}"
        );
        std::fs::remove_dir_all(copy).unwrap();
    }

    /// The commands scenarios check with fail the run when they don't hold.
    #[test]
    fn failed_checks_fail_the_script() {
        let copy = test_mods_copy("fails");
        for script in [
            "open fixture/materials/coal.json5\nerrors 1",
            "open fixture/materials/coal.json5\nerrors some",
            "open fixture/materials/coal.json5\nexpect .hardness 999",
            "open fixture/materials/coal.json5\nexpect-open fixture/materials/iron.json5",
            "open fixture/materials/coal.json5\nset .hardness 2\nunsaved 0",
            "open fixture/materials/no_such_file.json5",
            // A draft typed in the JSON5 tab: what the file holds isn't
            // known until it reads.
            "open fixture/materials/coal.json5\ntab json5\nwait 2\nclick 600 300\ntype {\nwait 2\nunsaved 1\nexpect .hardness 1.2",
        ] {
            assert_eq!(play(&copy, script).0, AppExit::error(), "{script}");
        }
        std::fs::remove_dir_all(copy).unwrap();
    }

    /// A headless run given a mods folder by its absolute path edits a
    /// copy, leaving the folder as it was.
    #[test]
    fn an_absolute_mods_folder_is_copied_not_emptied() {
        let copy = test_mods_copy("absolute");
        let script = copy.with_extension("txt");
        std::fs::write(&script, "wait 2\n").unwrap();
        let args = [
            "--mods",
            copy.to_str().unwrap(),
            "--headless",
            script.to_str().unwrap(),
            "--no-render",
        ]
        .map(String::from);
        assert_eq!(run(&args), AppExit::Success);
        assert!(copy.join("fixture/materials/coal.json5").is_file());
        std::fs::remove_dir_all(copy).unwrap();
        std::fs::remove_file(script).unwrap();
    }
}
