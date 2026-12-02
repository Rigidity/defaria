use super::*;
use crate::{
    content::fixture,
    testing::{test_content, test_mods},
};

fn clues(files: &[(&str, &str)]) -> Content {
    Content::from_mods(test_mods(files))
}

/// The fixture's clues load, in load order, with their links as indices
/// and the blocks and items that find them.
#[test]
fn the_fixture_clues_load() {
    let content = fixture();
    let ids: Vec<&str> = content.clues.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "fixture:fragment",
            "fixture:plaque",
            "fixture:unread",
            "fixture:waystone"
        ]
    );
    let index = |id| content.clue_index(id).unwrap();
    let plaque = content.clue("fixture:plaque").unwrap();
    assert_eq!(plaque.title, "The Plaque");
    assert_eq!(plaque.thread, "Test Site");
    assert_eq!(plaque.connects, [index("fixture:fragment")]);
    let block = content.default_state("fixture:plaque").unwrap();
    assert_eq!(content.clues_read[&block], [index("fixture:plaque")]);
    let item = content.default_item("fixture:fragment").unwrap();
    assert_eq!(content.clues_analysed[&item], [index("fixture:fragment")]);
    // Links go both ways.
    assert_eq!(
        content.clue_links(index("fixture:plaque")),
        [index("fixture:fragment"), index("fixture:waystone")]
    );
    assert_eq!(
        content.clue_links(index("fixture:waystone")),
        [index("fixture:plaque"), index("fixture:unread")]
    );
}

/// A clue with no `thread` is listed under its mod's name; references
/// without a mod are the clue's own mod's.
#[test]
fn thread_defaults_to_the_mods_name() {
    let content = test_content(&[
        ("clues/a.json5", r#"{ title: "A" }"#),
        (
            "clues/b.json5",
            r#"{ title: "B", connects: ["a", "fixture:plaque", "a"] }"#,
        ),
    ]);
    let a = content.clue("test:a").unwrap();
    assert_eq!(a.thread, "Test");
    assert_eq!(a.text, "");
    let b = content.clue("test:b").unwrap();
    assert_eq!(
        b.connects,
        [
            content.clue_index("test:a").unwrap(),
            content.clue_index("fixture:plaque").unwrap()
        ]
    );
}

/// What a clue can't be, each left out with its error.
#[test]
fn broken_clues_are_left_out() {
    for (text, error) in [
        (r#"{ title: " " }"#, "`title` is empty"),
        (
            r#"{ title: "X", connects: ["x"] }"#,
            "`connects` names the clue itself",
        ),
        (
            r#"{ title: "X", connects: ["nope"] }"#,
            "`connects`: no clue `test:nope`",
        ),
        (r#"{ title: "X", read: "nothing" }"#, "`read`:"),
        (
            r#"{ title: "X", read: "fixture:electric_furnace" }"#,
            "does something else when used",
        ),
        (
            r#"{ title: "X", read: "fixture:gravestone" }"#,
            "does something else when used",
        ),
        (
            r#"{ title: "X", read: "fixture:bedroll" }"#,
            "does something else when used",
        ),
        (
            r#"{ title: "X", read: "fixture:waystone" }"#,
            "has a script",
        ),
        (
            r#"{ title: "X", analyse: "fixture:bucket" }"#,
            "but it also holds fluid",
        ),
        (
            r#"{ title: "X", analyse: "fixture:glass" }"#,
            "but it also places a block",
        ),
        (
            r#"{ title: "X", analyse: "fixture:ration" }"#,
            "but it also is food",
        ),
        (r#"{ title: "X", extra: 1 }"#, "unknown field"),
    ] {
        let content = clues(&[("clues/x.json5", text)]);
        assert!(
            content
                .errors
                .iter()
                .any(|e| e.starts_with("test-mods/test/clues/x.json5: ") && e.contains(error)),
            "{text}: {:#?}",
            content.errors
        );
        assert!(content.clue("test:x").is_none(), "{text}");
        assert_eq!(content.clues.len(), fixture().clues.len(), "{text}");
    }
}

/// A clue linked to one that failed fails too, and so on down the line.
#[test]
fn clues_linked_to_missing_ones_are_left_out() {
    let content = clues(&[
        ("clues/broken.json5", r#"{ title: "" }"#),
        (
            "clues/next.json5",
            r#"{ title: "N", connects: ["broken"] }"#,
        ),
        ("clues/then.json5", r#"{ title: "T", connects: ["next"] }"#),
        ("clues/fine.json5", r#"{ title: "F", connects: ["then"] }"#),
        ("clues/ok.json5", r#"{ title: "O" }"#),
    ]);
    let ours: Vec<&str> = (content.clues.iter())
        .map(|c| c.id.as_str())
        .filter(|id| id.starts_with("test:"))
        .collect();
    assert_eq!(ours, ["test:ok"], "{:#?}", content.errors);
    assert!(
        (content.errors.iter())
            .any(|e| e.ends_with("next.json5: `connects`: no clue `test:broken`")),
        "{:#?}",
        content.errors
    );
}
