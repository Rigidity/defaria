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
            "has no value `cheese`",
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
