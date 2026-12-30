use serde_json::json;

use super::merge;
use crate::{
    content::{Content, load::ModFiles},
    testing::{test_content, test_mods},
};

/// Objects merge key by key, lists and other values are replaced, and a
/// `null` removes a field.
#[test]
fn patches_merge_key_by_key() {
    let mut value = json!({
        "name": "Oak",
        "palette": ["#100000", "#200000"],
        "stats": { "a": 1, "b": 2 },
        "tags": ["wood"],
    });
    merge(
        &mut value,
        &json!({
            "palette": ["#300000"],
            "stats": { "b": 3, "c": 4, "a": null },
            "name": null,
            "new": { "x": 1, "y": null },
        }),
    );
    assert_eq!(
        value,
        json!({
            "palette": ["#300000"],
            "stats": { "b": 3, "c": 4 },
            "tags": ["wood"],
            "new": { "x": 1 },
        })
    );
}

/// A mod changes another's definitions: what the patch names, merged into
/// the definition before it bakes; the rest as it was.
#[test]
fn a_patch_changes_another_mods_definition() {
    let content = test_content(&[
        (
            "patches/fixture/materials/oak.json5",
            r#"{ hardness: 9, stats: { flammability: 3 } }"#,
        ),
        (
            "patches/fixture/recipes/burn_planks.json5",
            r#"{ time: 8 }"#,
        ),
    ]);
    let fixture = crate::content::fixture();
    let oak = &content.materials["fixture:oak"];
    assert_eq!(oak.hardness, 9.0);
    assert_eq!(oak.stat("flammability"), Some(3.0));
    assert_eq!(oak.weight, fixture.materials["fixture:oak"].weight);
    assert_eq!(oak.palette, fixture.materials["fixture:oak"].palette);
    let burn = content.recipe("fixture:burn_planks").unwrap();
    assert_eq!(burn.ticks, 8 * 20);
}

/// Patches apply in load order: a mod loaded later changes what an
/// earlier one's patch made.
#[test]
fn patches_apply_in_load_order() {
    let mut mods = test_mods(&[(
        "patches/fixture/materials/oak.json5",
        r#"{ hardness: 2, weight: 3 }"#,
    )]);
    mods.push(ModFiles::new(
        "test-mods/later",
        r#"{ id: "later", name: "Later", dependencies: ["test", "fixture"] }"#,
        &[("patches/fixture/materials/oak.json5", r#"{ hardness: 5 }"#)],
    ));
    let content = Content::from_mods(mods);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let oak = &content.materials["fixture:oak"];
    assert_eq!((oak.hardness, oak.weight), (5.0, 3.0));
}

/// Every patch mistake is an error naming the patch.
#[test]
fn patch_mistakes_are_errors() {
    for (path, text, error) in [
        (
            "patches/fixture/materials/nothing.json5",
            "{ hardness: 1 }",
            "it patches `fixture:nothing` in materials, which isn't there",
        ),
        (
            "patches/other/materials/oak.json5",
            "{ hardness: 1 }",
            "which this mod doesn't depend on",
        ),
        (
            "patches/test/materials/oak.json5",
            "{ hardness: 1 }",
            "changes its own definitions in place",
        ),
        (
            "patches/fixture/cheese/oak.json5",
            "{ hardness: 1 }",
            "not `cheese`",
        ),
        (
            "patches/fixture/oak.json5",
            "{}",
            "patches/<mod>/<kind>/<name>.json5",
        ),
        (
            "patches/fixture/materials/oak.json5",
            "[1]",
            "an object of the fields it changes",
        ),
        (
            "patches/fixture/materials/oak.json5",
            "{ hardness: \"hard\" }",
            "as patched by test-mods/test/patches/fixture/materials/oak.json5",
        ),
    ] {
        let content = Content::from_mods(test_mods(&[(path, text)]));
        let errors = content.errors.join("\n");
        assert!(errors.contains(error), "{path}: {errors}");
    }
}

/// Every definition reads the same through a patch, which goes through
/// JSON, as from its own JSON5: an empty patch to each of the fixture's
/// files changes nothing.
#[test]
fn an_empty_patch_changes_nothing() {
    let (mods, _) = crate::content::load::read_mods(
        &crate::content::assets_dir().join(crate::content::TEST_MODS_DIR),
        crate::content::TEST_MODS_DIR,
    );
    let fixture = mods.iter().find(|m| m.dir.ends_with("fixture")).unwrap();
    let paths: Vec<String> = fixture
        .files
        .keys()
        .map(|path| format!("patches/fixture/{path}"))
        .collect();
    assert!(paths.len() > 100, "{} files", paths.len());
    let files: Vec<(&str, &str)> = paths.iter().map(|path| (path.as_str(), "{}")).collect();
    let patched = test_content(&files);
    let plain = test_content(&[]);
    assert_eq!(
        format!("{:?}", patched.blocks),
        format!("{:?}", plain.blocks)
    );
    assert_eq!(
        format!("{:?}", patched.states),
        format!("{:?}", plain.states)
    );
    assert_eq!(format!("{:?}", patched.items), format!("{:?}", plain.items));
    assert_eq!(
        format!("{:?}", patched.recipes),
        format!("{:?}", plain.recipes)
    );
    assert_eq!(
        format!("{:?}", patched.planets),
        format!("{:?}", plain.planets)
    );
    assert_eq!(
        format!("{:?}", patched.materials),
        format!("{:?}", plain.materials)
    );
    assert_eq!(
        format!("{:?}", patched.features),
        format!("{:?}", plain.features)
    );
}

/// A patched definition that doesn't read is its own error, not one
/// about the patch naming nothing.
#[test]
fn a_patch_to_a_broken_definition_isnt_to_nothing() {
    let mut mods = test_mods(&[]);
    let fixture = mods
        .iter_mut()
        .find(|m| m.dir.ends_with("fixture"))
        .unwrap();
    fixture
        .files
        .insert("materials/broken.json5".into(), "{ nope".into());
    let test = mods.iter_mut().find(|m| m.dir.ends_with("test")).unwrap();
    test.files.insert(
        "patches/fixture/materials/broken.json5".into(),
        "{ hardness: 1 }".into(),
    );
    let errors = Content::from_mods(mods).errors.join("\n");
    assert!(errors.contains("materials/broken.json5"), "{errors}");
    assert!(!errors.contains("which isn't there"), "{errors}");
}

#[test]
fn duplicate_patches_across_folders_report_both_paths() {
    let first = "patches/fixture/materials/a/oak.json5";
    let second = "patches/fixture/materials/b/oak.json5";
    let loaded = Content::from_mods(test_mods(&[(first, "{}"), (second, "{}")]));
    assert!(
        loaded
            .errors
            .iter()
            .any(|message| message.contains(first) && message.contains(second)),
        "{:?}",
        loaded.errors
    );
}
