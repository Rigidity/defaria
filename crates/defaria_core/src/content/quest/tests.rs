use super::*;
use crate::{
    content::fixture,
    testing::{test_content, test_mods},
};

fn quests(files: &[(&str, &str)]) -> Content {
    Content::from_mods(test_mods(files))
}

/// The fixture's quest line loads, in load order, with what each
/// follows as indices and the goals' texts made where none is given.
#[test]
fn the_fixture_quests_load() {
    let content = fixture();
    let ids: Vec<&str> = content.quests.iter().map(|q| q.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "fixture:descend",
            "fixture:gather",
            "fixture:machines",
            "fixture:prospect",
            "fixture:tools",
            "fixture:waystone"
        ]
    );
    let index = |id| content.quest_index(id).unwrap();
    let tools = content.quest("fixture:tools").unwrap();
    assert_eq!(
        tools.after,
        [index("fixture:gather"), index("fixture:descend")]
    );
    assert_eq!(tools.line, "First Steps");
    let gather = content.quest("fixture:gather").unwrap();
    assert_eq!(gather.goals[0].text, "Have 2 ingots of any metal");
    assert_eq!(gather.goals[1].text, "Place Oak Planks");
    assert_eq!(gather.goals[1].count, 4);
    let stick = content.default_item("fixture:stick").unwrap();
    assert_eq!(gather.rewards, [(stick, 4)]);
    let descend = content.quest("fixture:descend").unwrap();
    assert_eq!(descend.goals[0].text, "Go below height 0");
    assert_eq!(
        content.quest("fixture:machines").unwrap().goals[1].text,
        "Go to 0 64 0"
    );
    let prospect = content.quest("fixture:prospect").unwrap();
    let goals: Vec<(&str, u32)> = (prospect.goals.iter())
        .map(|goal| (goal.text.as_str(), goal.count))
        .collect();
    assert_eq!(
        goals,
        [
            ("Mine 3 ores", 3),
            ("Find The Plaque", 1),
            ("Survey the land", 5)
        ]
    );
    assert_eq!(
        prospect.goals[1].kind,
        GoalKind::Clue("fixture:plaque".into())
    );
}

/// A quest with no `line` is listed under its mod's name; references
/// in `after` without a mod are the quest's own mod's.
#[test]
fn line_defaults_to_the_mods_name() {
    let content = test_content(&[
        (
            "quests/a.json5",
            r#"{ title: "A", goals: [{ have: "fixture:glass" }] }"#,
        ),
        (
            "quests/b.json5",
            r#"{ title: "B", after: ["a", "fixture:waystone"], goals: [{ have: "fixture:glass" }] }"#,
        ),
    ]);
    let a = content.quest("test:a").unwrap();
    assert_eq!(a.line, "Test");
    assert_eq!(a.goals[0].text, "Have Glass");
    let b = content.quest("test:b").unwrap();
    assert_eq!(
        b.after,
        [
            content.quest_index("test:a").unwrap(),
            content.quest_index("fixture:waystone").unwrap()
        ]
    );
}

#[test]
fn reach_holds_where_every_part_does() {
    let reach = Reach {
        near: Some((DVec3::new(0.0, 10.0, 0.0), 4.0)),
        below: Some(12.0),
        above: None,
    };
    assert!(reach.contains(DVec3::new(0.0, 10.0, 3.9)));
    assert!(!reach.contains(DVec3::new(0.0, 10.0, 4.1)));
    let reach = Reach {
        near: Some((DVec3::ZERO, 100.0)),
        below: Some(0.0),
        above: Some(-5.0),
    };
    assert!(reach.contains(DVec3::new(0.0, -1.0, 0.0)));
    assert!(!reach.contains(DVec3::new(0.0, 0.0, 0.0)));
    assert!(!reach.contains(DVec3::new(0.0, -6.0, 0.0)));
    let far = bake_reach(&ReachDef {
        near: Some([9_999_999.5, 0.0, 0.0]),
        within: Some(0.25),
        below: None,
        above: None,
    })
    .unwrap();
    assert!(far.contains(DVec3::X * 9_999_999.5));
    assert!(!far.contains(DVec3::X * 9_999_999.76));
}

/// Each mistake is reported, naming what's wrong, and the quest is left
/// out.
#[test]
fn bad_quests_are_reported_and_left_out() {
    for (text, error) in [
        (
            r#"{ title: "X", goals: [] }"#,
            "`goals` is empty: a quest needs at least one",
        ),
        (
            r#"{ title: "X", goals: [{}] }"#,
            "`goals` 1: give exactly one of `have`, `make`, `place`, `mine`, `reach`, `clue` and `script`",
        ),
        (
            r#"{ title: "X", goals: [{ have: "fixture:glass", place: "fixture:glass" }] }"#,
            "`goals` 1: give exactly one of",
        ),
        (
            r#"{ title: "X", goals: [{ have: "fixture:glass", count: 0 }] }"#,
            "`goals` 1: a `count` of 0",
        ),
        (
            r#"{ title: "X", goals: [{ have: "nothing" }] }"#,
            "`goals` 1: the matcher: ",
        ),
        (
            r#"{ title: "X", goals: [{ have: "fixture:ingot" }] }"#,
            "`goals` 1: its matcher matches things of more than one name, so it needs a `text`",
        ),
        (
            r#"{ title: "X", goals: [{ script: "a" }] }"#,
            "`goals` 1: a script goal needs a `text`",
        ),
        (
            r#"{ title: "X", goals: [{ script: " ", text: "A" }] }"#,
            "`goals` 1: a script goal's name is empty",
        ),
        (
            r#"{ title: "X", goals: [{ script: "a", text: "A" }, { script: "a", text: "B" }] }"#,
            "`goals` 2: there's already a script goal `a`",
        ),
        (
            r#"{ title: "X", goals: [{ clue: "fixture:plaque", count: 2 }] }"#,
            "`goals` 1: `count` is only for `have`, `make`, `place`, `mine` and `script`",
        ),
        (
            r#"{ title: "X", goals: [{ reach: { below: 0 }, count: 2 }] }"#,
            "`goals` 1: `count` is only for",
        ),
        (
            r#"{ title: "X", goals: [{ clue: "plaque" }] }"#,
            "`goals` 1: `clue`: no clue `test:plaque`",
        ),
        (
            r#"{ title: "X", goals: [{ mine: "nothing" }] }"#,
            "`goals` 1: the matcher: ",
        ),
        (
            r#"{ title: "X", goals: [{ reach: {} }] }"#,
            "`goals` 1: `reach` needs `near`, `below` or `above`",
        ),
        (
            r#"{ title: "X", goals: [{ reach: { near: [0, 0, 0], within: 0 } }] }"#,
            "`goals` 1: `reach.within` must be more than 0, not 0",
        ),
        (
            r#"{ title: "X", goals: [{ reach: { below: 0, within: 3 } }] }"#,
            "`goals` 1: `reach.within` goes with `near`",
        ),
        (
            r#"{ title: "X", goals: [{ have: "fixture:glass" }], rewards: [{ item: "nothing" }] }"#,
            "`rewards` 1: no item `test:nothing`",
        ),
        (
            r#"{ title: "X", after: ["x"], goals: [{ have: "fixture:glass" }] }"#,
            "`after` names the quest itself, so it would never open",
        ),
        (
            r#"{ title: "X", after: ["nope"], goals: [{ have: "fixture:glass" }] }"#,
            "`after`: no quest `test:nope`",
        ),
        (
            r#"{ title: "X", goals: [{ have: "fixture:glass" }], extra: 1 }"#,
            "unknown field",
        ),
    ] {
        let content = quests(&[("quests/x.json5", text)]);
        assert!(
            content
                .errors
                .iter()
                .any(|e| e.starts_with("test-mods/test/quests/x.json5: ") && e.contains(error)),
            "{text}: {:#?}",
            content.errors
        );
        assert!(content.quest("test:x").is_none(), "{text}");
        assert_eq!(content.quests.len(), fixture().quests.len(), "{text}");
    }
}

/// A quest after one that failed fails too, and so does each of those
/// in a circle of `after`s, and any after them.
#[test]
fn quests_after_missing_or_circular_ones_are_left_out() {
    let goal = r#"goals: [{ have: "fixture:glass" }]"#;
    let content = quests(&[
        ("quests/broken.json5", r#"{ title: "Broken", goals: [] }"#),
        (
            "quests/next.json5",
            &format!(r#"{{ title: "N", after: ["broken"], {goal} }}"#),
        ),
        (
            "quests/then.json5",
            &format!(r#"{{ title: "T", after: ["next"], {goal} }}"#),
        ),
        (
            "quests/a.json5",
            &format!(r#"{{ title: "A", after: ["b"], {goal} }}"#),
        ),
        (
            "quests/b.json5",
            &format!(r#"{{ title: "B", after: ["a"], {goal} }}"#),
        ),
        (
            "quests/c.json5",
            &format!(r#"{{ title: "C", after: ["a"], {goal} }}"#),
        ),
        ("quests/fine.json5", &format!(r#"{{ title: "F", {goal} }}"#)),
    ]);
    let has = |file: &str, error: &str| {
        content
            .errors
            .iter()
            .any(|e| e == &format!("test-mods/test/quests/{file}.json5: {error}"))
    };
    assert!(
        has("next", "`after`: no quest `test:broken`"),
        "{:#?}",
        content.errors
    );
    assert!(
        has("then", "`after`: no quest `test:next`"),
        "{:#?}",
        content.errors
    );
    let circle = "`after` goes round in a circle, so it would never open";
    for file in ["a", "b", "c"] {
        assert!(has(file, circle), "{file}: {:#?}", content.errors);
    }
    let ours: Vec<&str> = (content.quests.iter())
        .map(|q| q.id.as_str())
        .filter(|id| id.starts_with("test:"))
        .collect();
    assert_eq!(ours, ["test:fine"]);
}
