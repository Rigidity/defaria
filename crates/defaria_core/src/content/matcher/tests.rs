use super::*;
use crate::content::fixture;

fn parse(text: &str) -> MatcherDef {
    json5::from_str(text).unwrap()
}

fn blocks(text: &str) -> Result<Vec<BlockState>, String> {
    block_states(&parse(text), "fixture", fixture())
}

fn items(text: &str) -> Result<Vec<ItemState>, String> {
    item_states(&parse(text), "fixture", fixture())
}

fn all_of(id: &str) -> Vec<BlockState> {
    let block = fixture().block(id).unwrap();
    (0..block.state_count)
        .map(|offset| BlockState(block.first_state + offset))
        .collect()
}

fn state(id: &str, values: &[(&str, &str)]) -> BlockState {
    fixture().block(id).unwrap().state(values).unwrap()
}

/// An id is every state of its block; a `#tag` every state of every block
/// with it; a list any of them.
#[test]
fn ids_tags_and_lists() {
    assert_eq!(blocks(r#""planks""#).unwrap(), all_of("fixture:planks"));
    let cuttable = blocks(r##""#cuttable""##).unwrap();
    assert!(
        all_of("fixture:planks")
            .iter()
            .all(|s| cuttable.contains(s))
    );
    assert!(!cuttable.contains(&state("fixture:log", &[])));
    let both = blocks(r#"["planks", "fixture:log"]"#).unwrap();
    assert_eq!(
        both.len(),
        all_of("fixture:planks").len() + all_of("fixture:log").len()
    );
    assert!(both.is_sorted());
}

/// `{ not }` is every other state, air included.
#[test]
fn not_is_everything_else() {
    let not = blocks(r#"{ not: "planks" }"#).unwrap();
    assert!(not.contains(&BlockState::AIR));
    assert!(!not.contains(&state("fixture:planks", &[])));
    assert_eq!(
        not.len() + all_of("fixture:planks").len(),
        fixture().states.len()
    );
}

/// `when` narrows a block to its states that match; `materials` to those
/// made of one of them.
#[test]
fn when_and_materials_narrow() {
    let dirt = blocks(r#"{ block: "soil", when: { soil: "dirt" } }"#).unwrap();
    assert!(dirt.contains(&state("fixture:soil", &[("soil", "fixture:dirt")])));
    assert!(!dirt.contains(&state("fixture:soil", &[("soil", "fixture:sand")])));
    let metal = blocks(r##"{ block: "stone", materials: "#metal" }"##).unwrap();
    assert!(metal.contains(&state("fixture:stone", &[("ore", "fixture:iron")])));
    assert!(!metal.contains(&state("fixture:stone", &[("ore", "fixture:coal")])));
    assert!(!metal.contains(&state("fixture:stone", &[])));
    // Left out, `block` is every block: those without the property don't
    // match.
    let any_oak = blocks(r#"{ when: { wood: "oak" } }"#).unwrap();
    assert!(any_oak.contains(&state("fixture:log", &[("axis", "x")])));
    assert!(any_oak.contains(&state("fixture:planks", &[])));
    assert!(!any_oak.contains(&state("fixture:stone", &[])));
}

/// Items match the same way, by `item`.
#[test]
fn items_match_by_item() {
    let fixture = fixture();
    let planks = fixture.item("fixture:planks").unwrap();
    let birch = planks.state(&[("wood", "fixture:birch")]).unwrap();
    let oak = planks.default_state();
    assert_eq!(
        items(r#"{ item: "planks", when: { wood: "birch" } }"#).unwrap(),
        [birch]
    );
    assert!(items(r##"{ materials: "#wood" }"##).unwrap().contains(&oak));
}

/// Mistakes are errors saying what's wrong, never a matcher matching
/// nothing.
#[test]
fn mistakes_are_errors() {
    for (text, error) in [
        (r#""cheese""#, "no block `fixture:cheese`"),
        (r##""#cheesy""##, "no block has tag `cheesy`"),
        ("[]", "an empty list matches nothing"),
        (
            r#"{ block: "planks", when: { soil: "dirt" } }"#,
            "matches no block: `fixture:planks` has no property `soil`",
        ),
        (
            r#"{ block: "soil", when: { soil: "cheese" } }"#,
            "`fixture:soil` has no `soil` of `cheese`",
        ),
        (
            r#"{ item: "planks" }"#,
            "names them with `block`, not `item`",
        ),
        (
            r##"{ materials: "#cheesy" }"##,
            "no material has tag `cheesy`",
        ),
    ] {
        let found = blocks(text).unwrap_err();
        assert!(found.contains(error), "{text}: {found}");
    }
    for (text, error) in [
        (r#"{ not: "a", block: "b" }"#, "`not` stands on its own"),
        ("{}", "an empty matcher matches nothing"),
        (r#"{ block: "a", item: "b" }"#, "not both"),
    ] {
        let found = json5::from_str::<MatcherDef>(text).unwrap_err().to_string();
        assert!(found.contains(error), "{text}: {found}");
    }
}

/// With several blocks to look at, a `when` value one of them hasn't got
/// passes that one by, in a list or a `not`; a value none has is an error.
#[test]
fn when_is_lenient_across_blocks() {
    let content = Content::from_mods(crate::testing::test_mods(&[
        (
            "blocks/sprout.json5",
            r#"{ properties: { age: ["0", "1", "2", "3"], stage: ["b"] }, model: "fixture:cube",
                 textures: { all: "fixture:crate_side" }, tags: ["crop"] }"#,
        ),
        (
            "blocks/wheat.json5",
            r#"{ properties: { age: ["0", "1", "2", "3", "4", "5", "6", "7"], stage: ["a"] },
                 model: "fixture:cube", textures: { all: "fixture:crate_side" }, tags: ["crop"] }"#,
        ),
    ]));
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let at = |id: &str, age: &str| {
        let stage = if id == "test:wheat" { "a" } else { "b" };
        let block = content.block(id).unwrap();
        block.state(&[("age", age), ("stage", stage)]).unwrap()
    };
    let crops = |text: &str| block_states(&parse(text), "test", &content);
    // A value is looked for in every property, even past one that rules a
    // block out: sprout has stage `b`, though it has no age 7.
    assert_eq!(
        crops(r##"{ block: "#crop", when: { age: "7", stage: ["a", "b"] } }"##).unwrap(),
        [at("test:wheat", "7")]
    );
    let some = crops(r##"{ block: "#crop", when: { age: ["2", "7"] } }"##).unwrap();
    assert_eq!(
        some,
        [
            at("test:sprout", "2"),
            at("test:wheat", "2"),
            at("test:wheat", "7")
        ]
    );
    let young = crops(r##"{ block: "#crop", when: { age: { not: "7" } } }"##).unwrap();
    assert!(young.contains(&at("test:sprout", "3")));
    assert!(!young.contains(&at("test:wheat", "7")));
    let error = crops(r##"{ block: "#crop", when: { age: ["2", "9"] } }"##).unwrap_err();
    assert!(error.contains("has a `age` of `9`"), "{error}");
    // One state at a time, as scripts ask, gives the same.
    for state in [
        at("test:sprout", "2"),
        at("test:wheat", "7"),
        at("test:sprout", "1"),
    ] {
        let def = parse(r##"{ block: "#crop", when: { age: ["2", "7"] } }"##);
        assert_eq!(
            block_matches(&def, "test", &content, state).unwrap(),
            some.contains(&state)
        );
    }
    // A tag or material no mod has matches nothing, one state at a time.
    let mithril = parse(r#"{ materials: "other:mithril" }"#);
    assert!(!block_matches(&mithril, "test", &content, at("test:wheat", "1")).unwrap());
    assert!(
        !block_matches(
            &parse(r##""#nothing""##),
            "test",
            &content,
            at("test:wheat", "1")
        )
        .unwrap()
    );
}
