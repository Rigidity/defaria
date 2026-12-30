use super::*;

fn patched_model(name: &str) -> (PathBuf, Editor, FileRef) {
    let root = scratch(name);
    for folder in ["demo/models", "demo/blocks", "other/patches/demo/models"] {
        fs::create_dir_all(root.join(folder)).unwrap();
    }
    fs::write(
        root.join("other/mod.json5"),
        "{id:'other',name:'Other',dependencies:['demo']}",
    )
    .unwrap();
    fs::write(
        root.join("other/patches/demo/models/cube.json5"),
        "// patch\n{}",
    )
    .unwrap();
    fs::write(root.join("demo/models/cube.json5"), "// original\n{}").unwrap();
    for block in ["a", "b"] {
        fs::write(
            root.join(format!("demo/blocks/{block}.json5")),
            "// reference\n{model:'cube'}",
        )
        .unwrap();
    }
    let mut editor = Editor::new(Project::scan(&root));
    let cube = FileRef::new("demo", "models/cube.json5");
    editor.open(&cube).unwrap();
    editor
        .docs
        .get_mut(&cube)
        .unwrap()
        .type_json("// mine\n{}".into(), 0.);
    (root, editor, cube)
}

#[test]
fn blocked_patch_folder_leaves_source_and_editor_in_place() {
    let (root, mut editor, cube) = patched_model("blocked-patch");
    let blocker = root.join("other/patches/demo/models/sub");
    fs::write(&blocker, "blocked").unwrap();
    assert!(editor.rename(&cube, "sub/new").is_err());
    assert_eq!(editor.open.as_ref(), Some(&cube));
    assert!(editor.is_dirty(&cube));
    assert_eq!(
        fs::read_to_string(editor.project.path_of(&cube)).unwrap(),
        "// original\n{}"
    );
    assert!(!root.join("demo/models/sub/new.json5").exists());
    fs::remove_file(blocker).unwrap();
    editor.rename(&cube, "sub/new").unwrap();
    assert_eq!(
        fs::read_to_string(root.join("demo/models/sub/new.json5")).unwrap(),
        "// mine\n{}"
    );
    assert!(
        root.join("other/patches/demo/models/sub/new.json5")
            .exists()
    );
    fs::remove_dir_all(root.parent().unwrap()).unwrap();
}

use transaction::interrupt;

fn failure() -> std::io::Result<()> {
    Err(std::io::Error::other("injected failure"))
}

#[test]
fn failed_save_preserves_original_and_dirty_state() {
    let (root, mut editor, cube) = patched_model("partial-write");
    let path = editor.project.path_of(&cube);
    for step in ["write", "install"] {
        interrupt(step, path.clone(), failure);
        assert!(editor.save(&cube).unwrap_err().contains("injected failure"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "// original\n{}");
        assert!(editor.is_dirty(&cube));
        assert_eq!(editor.docs[&cube].text(), "// mine\n{}");
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }
    editor.save(&cube).unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), "// mine\n{}");
    assert!(!editor.any_dirty());
    fs::remove_dir_all(root.parent().unwrap()).unwrap();
}

#[test]
fn keep_only_replaces_the_version_reviewed_even_during_commit() {
    let (root, mut editor, cube) = patched_model("keep-race");
    let path = editor.project.path_of(&cube);
    for step in ["install", "replace"] {
        let outside = path.clone();
        interrupt(step, path.clone(), move || {
            fs::write(outside, format!("// {step}\n{{}}"))
        });
        if step == "install" {
            assert!(editor.save(&cube).is_err());
        } else {
            assert!(editor.keep(&cube).is_err());
        }
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("// {step}\n{{}}")
        );
        assert_eq!(editor.conflicts[&cube], Some(fs::read(&path).unwrap()));
        assert!(editor.is_dirty(&cube));
    }
    editor.keep(&cube).unwrap();
    assert!(!editor.any_dirty());
    fs::remove_file(&path).unwrap();
    editor
        .docs
        .get_mut(&cube)
        .unwrap()
        .type_json("// new\n{}".into(), 2.);
    assert!(editor.save(&cube).is_err());
    interrupt("write", path.clone(), failure);
    assert!(editor.keep(&cube).is_err());
    assert!(!path.exists());
    assert!(editor.is_dirty(&cube));
    let outside = path.clone();
    interrupt("install", path.clone(), move || {
        fs::write(outside, "// back\n{}")
    });
    assert!(editor.keep(&cube).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "// back\n{}");
    assert!(editor.is_dirty(&cube));
    editor.keep(&cube).unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), "// new\n{}");
    fs::remove_dir_all(root.parent().unwrap()).unwrap();
}

#[test]
fn rename_rolls_back_each_write_and_move_and_can_retry() {
    let (root, mut editor, cube) = patched_model("rename-transaction");
    let reference = FileRef::new("demo", "blocks/a.json5");
    editor.open(&reference).unwrap();
    editor
        .set(&parse_path("name"), Json::String("Mine".into()))
        .unwrap();
    let snapshot = editor.docs[&reference].clone();
    let original = editor
        .project
        .files()
        .map(|f| {
            let path = editor.project.path_of(&f);
            let bytes = fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect::<Vec<_>>();
    let patch = "other/patches/demo/models/cube.json5";
    let new_patch = "other/patches/demo/models/new.json5";
    for (step, path) in [
        ("write", new_patch),
        ("install", "demo/blocks/b.json5"),
        ("move", "demo/models/cube.json5"),
        ("install", new_patch),
        ("move", patch),
    ] {
        interrupt(step, root.join(path), failure);
        let error = editor.rename(&cube, "new").unwrap_err();
        assert!(error.contains("injected failure"), "{error}");
        for (path, bytes) in &original {
            assert_eq!(&fs::read(path).unwrap(), bytes, "{path:?}");
        }
        assert!(!root.join("demo/models/new.json5").exists());
        assert!(!root.join(new_patch).exists());
        assert_eq!(editor.open.as_ref(), Some(&reference));
        assert_eq!(editor.docs[&reference].current, snapshot.current);
        assert_eq!(editor.docs[&reference].undo, snapshot.undo);
        assert_eq!(editor.docs.len(), 2);
        assert!(editor.is_dirty(&cube));
        assert!(editor.conflicts.is_empty());
    }
    let late = root.join(new_patch);
    interrupt("install", late.clone(), move || fs::write(late, "outside"));
    assert!(editor.rename(&cube, "new").is_err());
    assert_eq!(fs::read_to_string(root.join(new_patch)).unwrap(), "outside");
    for (path, bytes) in &original {
        assert_eq!(&fs::read(path).unwrap(), bytes);
    }
    assert!(!root.join("demo/models/new.json5").exists());
    fs::remove_file(root.join(new_patch)).unwrap();
    editor.rename(&cube, "new").unwrap();
    assert!(!root.join(patch).exists());
    assert_eq!(
        fs::read_to_string(root.join(new_patch)).unwrap(),
        "// patch\n{}"
    );
    assert!(!editor.any_dirty());
    let text = fs::read_to_string(editor.project.path_of(&reference)).unwrap();
    assert!(
        text.contains("// reference") && text.contains("Mine") && text.contains("new"),
        "{text}"
    );
    assert!(editor.undo());
    assert!(editor.docs[&reference].text().contains("new"));
    fs::remove_dir_all(root.parent().unwrap()).unwrap();
}

#[test]
fn an_outside_edit_blocks_rollback_without_losing_either_version() {
    let (root, mut editor, cube) = patched_model("recover-backup");
    let reference = FileRef::new("demo", "blocks/a.json5");
    let path = editor.project.path_of(&reference);
    let original = fs::read(&path).unwrap();
    editor.open(&reference).unwrap();
    editor
        .set(&parse_path("name"), Json::String("Unsaved".into()))
        .unwrap();
    let outside = path.clone();
    interrupt("move", editor.project.path_of(&cube), move || {
        fs::write(outside, "// outside\n{model:'cube'}")?;
        failure()
    });
    let error = editor.rename(&cube, "new").unwrap_err();
    editor.rescan();
    assert_eq!(editor.status.as_ref(), Some(&error));
    let recovery = error.split_once("Recover files from ").unwrap().1;
    let original_path = PathBuf::from(recovery).join("original");
    assert_eq!(fs::read(&original_path).unwrap(), original);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "// outside\n{model:'cube'}"
    );
    assert!(editor.docs[&reference].text().contains("Unsaved"));
    assert!(editor.conflicts.contains_key(&reference));
    assert!(editor.is_dirty(&cube));
    assert!(editor.project.path_of(&cube).is_file());
    assert!(!root.join("demo/models/new.json5").exists());
    // Simulate the author choosing the backup after inspecting both.
    fs::copy(original_path, path).unwrap();
    editor.rename(&cube, "new").unwrap();
    assert!(!editor.any_dirty());
    fs::remove_dir_all(root.parent().unwrap()).unwrap();
}

#[test]
fn changed_source_between_publishing_and_moving_is_restored() {
    let (root, mut editor, cube) = patched_model("late-source");
    let path = editor.project.path_of(&cube);
    let outside = path.clone();
    interrupt("move", path.clone(), move || {
        fs::write(outside, "// late\n{}")
    });
    assert!(editor.rename(&cube, "new").is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "// late\n{}");
    assert!(editor.conflicts.contains_key(&cube));
    assert!(editor.is_dirty(&cube));
    assert!(!root.join("demo/models/new.json5").exists());
    assert_eq!(
        fs::read_to_string(root.join("demo/blocks/a.json5")).unwrap(),
        "// reference\n{model:'cube'}"
    );
    fs::remove_dir_all(root.parent().unwrap()).unwrap();
}

#[test]
fn scripts_and_images_keep_unsaved_edits_after_rename_failure() {
    let root = scratch("rename-binary");
    let mut editor = Editor::new(Project::scan(&root));
    let script = editor.create_script("demo", "old").unwrap();
    editor.current_script().unwrap().set_text("-- mine".into());
    let image = editor.create_image("demo", "old", 1).unwrap();
    editor
        .current_image()
        .unwrap()
        .paint(1, 1, crate::image::Ink::Level(2));
    editor.image_changed();

    for file in [script, image] {
        editor.open(&file).unwrap();
        let path = editor.project.path_of(&file);
        let before = fs::read(&path).unwrap();
        let after = editor.encoded(&file).unwrap();
        interrupt("move", path.clone(), failure);
        assert!(editor.rename(&file, "new").is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(editor.is_dirty(&file));
        assert_eq!(editor.encoded(&file).unwrap(), after);
        assert_eq!(editor.open.as_ref(), Some(&file));
        let renamed = editor.rename(&file, "new").unwrap();
        assert_eq!(fs::read(editor.project.path_of(&renamed)).unwrap(), after);
        assert!(!path.exists());
        assert!(!editor.is_dirty(&renamed));
        assert_eq!(editor.open.as_ref(), Some(&renamed));
    }
    fs::remove_dir_all(root.parent().unwrap()).unwrap();
}

#[test]
fn failed_balance_save_keeps_reconciled_numbers_and_outside_comments() {
    let root = scratch("balance-retry");
    let mut editor = Editor::new(Project::scan(&root));
    let rock = FileRef::new("demo", "materials/rock.json5");
    let hardness = parse_path("hardness");
    editor
        .edit_value(
            &rock,
            &hardness,
            Some(Json::parse("3").unwrap()),
            &hardness,
            Some(&Json::parse("1").unwrap()),
        )
        .unwrap();
    let path = editor.project.path_of(&rock);
    let outside = fs::read_to_string(&path)
        .unwrap()
        .replace("Grey.", "Outside.")
        .replace("weight: 2", "weight: 4");
    fs::write(&path, &outside).unwrap();
    interrupt("write", path.clone(), failure);
    assert!(editor.save(&rock).unwrap_err().contains("injected failure"));
    assert_eq!(fs::read_to_string(&path).unwrap(), outside);
    assert!(editor.is_dirty(&rock));
    assert_eq!(editor.docs[&rock].current.balance, BalanceState::Edited);
    editor.save(&rock).unwrap();
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        outside.replace("hardness: 1", "hardness: 3")
    );
    fs::remove_dir_all(root.parent().unwrap()).unwrap();
}

#[test]
fn rollback_preserves_an_outside_deletion_and_reports_the_backup() {
    let (root, mut editor, cube) = patched_model("deleted-during-rename");
    let reference = FileRef::new("demo", "blocks/a.json5");
    let path = editor.project.path_of(&reference);
    let original = fs::read(&path).unwrap();
    editor.open(&reference).unwrap();
    editor
        .set(&parse_path("name"), Json::String("Unsaved".into()))
        .unwrap();
    let outside = path.clone();
    interrupt("move", editor.project.path_of(&cube), move || {
        fs::remove_file(outside)?;
        failure()
    });
    let error = editor.rename(&cube, "new").unwrap_err();
    editor.rescan();
    assert_eq!(editor.status.as_ref(), Some(&error));
    let recovery = error.split_once("Recover files from ").unwrap().1;
    assert_eq!(
        fs::read(PathBuf::from(recovery).join("original")).unwrap(),
        original
    );
    assert!(!path.exists());
    assert_eq!(editor.conflicts[&reference], None);
    assert!(editor.docs[&reference].text().contains("Unsaved"));
    assert!(editor.project.path_of(&cube).is_file());
    assert!(!root.join("demo/models/new.json5").exists());
    fs::remove_dir_all(root.parent().unwrap()).unwrap();
}

#[cfg(unix)]
#[test]
fn saves_respect_permissions_and_leave_symlinks_intact() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let (root, mut editor, cube) = patched_model("save-permissions");
    let path = editor.project.path_of(&cube);
    let original = fs::read(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
    assert!(editor.save(&cube).is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
    let target = path.with_extension("target");
    fs::rename(&path, &target).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
    symlink(&target, &path).unwrap();
    assert!(editor.save(&cube).is_err());
    assert!(path.is_symlink());
    assert_eq!(fs::read(&target).unwrap(), original);
    assert!(editor.is_dirty(&cube));
    fs::remove_file(&path).unwrap();
    fs::rename(&target, &path).unwrap();
    editor.save(&cube).unwrap();
    assert_eq!(
        fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    fs::remove_dir_all(root.parent().unwrap()).unwrap();
}

#[test]
fn portable_save_restores_after_backup_but_never_overwrites_a_new_arrival() {
    transaction::PORTABLE.set(true);
    let (root, mut editor, cube) = patched_model("portable-save");
    let path = editor.project.path_of(&cube);
    let original = fs::read(&path).unwrap();
    interrupt("publish", path.clone(), failure);
    assert!(editor.save(&cube).unwrap_err().contains("injected failure"));
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(editor.is_dirty(&cube));
    editor.save(&cube).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "// mine\n{}");

    editor
        .current()
        .unwrap()
        .type_json("// next\n{}".into(), 2.);
    let outside = path.clone();
    interrupt("publish", path.clone(), move || {
        fs::write(outside, "// outside\n{}")
    });
    let error = editor.save(&cube).unwrap_err();
    let recovery = error.split_once("Recover files from ").unwrap().1;
    assert_eq!(
        fs::read_to_string(PathBuf::from(recovery).join("original")).unwrap(),
        "// mine\n{}"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "// outside\n{}");
    assert!(editor.is_dirty(&cube));
    assert_eq!(editor.conflicts[&cube], Some(fs::read(&path).unwrap()));
    editor.keep(&cube).unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), "// next\n{}");
    transaction::PORTABLE.set(false);
    fs::remove_dir_all(root.parent().unwrap()).unwrap();
}

#[test]
fn renaming_into_an_existing_nested_patch_changes_nothing() {
    let (root, _, cube) = patched_model("nested-patch");
    let patches = root.join("other/patches/demo/models");
    fs::create_dir_all(patches.join("nested")).unwrap();
    let other = patches.join("nested/new.json5");
    fs::write(&other, "// existing\n{}").unwrap();
    let mut editor = Editor::new(Project::scan(&root));
    assert!(editor.rename(&cube, "sub/new").is_err());
    assert_eq!(fs::read_to_string(&other).unwrap(), "// existing\n{}");
    assert_eq!(
        fs::read_to_string(patches.join("cube.json5")).unwrap(),
        "// patch\n{}"
    );
    assert_eq!(
        fs::read_to_string(editor.project.path_of(&cube)).unwrap(),
        "// original\n{}"
    );
    assert!(!root.join("demo/models/sub/new.json5").exists());
    fs::remove_dir_all(root).unwrap();
}
