use super::*;
use crate::{content::Content, testing::test_mods};

/// The fixture and mod `test`, with `bush`, a block of any wood that
/// drops itself, a stick of its wood one time in four, and 2 to 3 more
/// when it's `ripe`.
fn content() -> Content {
    let content = Content::from_mods(test_mods(&[
        (
            "blocks/bush.json5",
            r##"{ properties: { wood: { materials: "#wood" }, ripe: ["false", "true"] },
                 model: "fixture:cube", textures: { all: "fixture:crate_side" },
                 drops: [
                   { item: "bush", properties: { wood: "{wood}" } },
                   { item: "stick", properties: { wood: "{wood}" }, chance: 0.25 },
                   { item: "stick", properties: { wood: "{wood}" }, count: [2, 3], when: { ripe: "true" } },
                 ] }"##,
        ),
        (
            "items/stick.json5",
            r##"{ properties: { wood: { materials: "#wood" } } }"##,
        ),
        (
            "blocks/air_plant.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" }, drops: [] }"#,
        ),
    ]));
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    content
}

fn bush(content: &Content, wood: &str, ripe: &str) -> BlockState {
    content
        .block("test:bush")
        .unwrap()
        .state(&[("wood", wood), ("ripe", ripe)])
        .unwrap()
}

/// Each state drops what its `when`s match, with its own wood filled in.
#[test]
fn drops_are_baked_per_state() {
    let content = content();
    let birch = bush(&content, "fixture:birch", "true");
    let stick = content
        .item("test:stick")
        .unwrap()
        .state(&[("wood", "fixture:birch")])
        .unwrap();
    let drops = content.state(birch).drops.as_ref().unwrap();
    assert_eq!(drops.len(), 3);
    assert_eq!(
        drops[1],
        Drop {
            item: stick,
            min: 1,
            max: 1,
            chance: 0.25
        }
    );
    assert_eq!((drops[2].min, drops[2].max), (2, 3));
    let unripe = bush(&content, "fixture:birch", "false");
    assert_eq!(content.state(unripe).drops.as_ref().unwrap().len(), 2);
    // `[]` drops nothing; left out, a block drops its own item.
    let air_plant = content.default_state("test:air_plant").unwrap();
    assert!(content.roll_drops(air_plant, &mut 1).is_empty());
    let planks = content.default_state("fixture:planks").unwrap();
    let rolled = content.roll_drops(planks, &mut 1);
    assert_eq!(rolled.len(), 1);
    assert_eq!(rolled[0].1, 1);
}

/// Over many breaks, a chance comes up about that often, and a range
/// gives each count in it.
#[test]
fn rolls_follow_chance_and_range() {
    let content = content();
    let unripe = bush(&content, "fixture:oak", "false");
    let ripe = bush(&content, "fixture:oak", "true");
    let stick = content
        .item("test:stick")
        .unwrap()
        .state(&[("wood", "fixture:oak")])
        .unwrap();
    let mut rng = 7;
    let sticks = |state, rng: &mut u64| {
        content
            .roll_drops(state, rng)
            .iter()
            .find(|(item, _)| *item == stick)
            .map_or(0, |(_, n)| *n)
    };
    let with_stick = (0..4000).filter(|_| sticks(unripe, &mut rng) > 0).count();
    assert!((800..1200).contains(&with_stick), "{with_stick} of 4000");
    let counts: std::collections::BTreeSet<u32> =
        (0..200).map(|_| sticks(ripe, &mut rng)).collect();
    // 2 or 3 from the ripe drop, and 1 more a quarter of the time.
    assert_eq!(counts, [2, 3, 4].into());
}

/// Mistakes are errors naming the drop.
#[test]
fn bad_drops_are_errors() {
    for (drops, error) in [
        (r#"[{ item: "cheese" }]"#, "drop 1: no item `test:cheese`"),
        (r#"[{ item: "fixture:glass", chance: 0 }]"#, "`chance` is 0"),
        (
            r#"[{ item: "fixture:glass", chance: 1.5 }]"#,
            "`chance` is 1.5",
        ),
        (
            r#"[{ item: "fixture:glass", count: [3, 2] }]"#,
            "the least is more than the most",
        ),
        (r#"[{ item: "fixture:glass", count: 0 }]"#, "give 1 to 64"),
        (r#"[{ item: "fixture:glass", count: 65 }]"#, "give 1 to 64"),
        (
            r#"[{ item: "fixture:glass", when: { wet: "true" } }]"#,
            "no property `wet`",
        ),
        (
            r#"[{ item: "fixture:planks", properties: { wood: "{wood}" } }]"#,
            "the block has no property `wood`",
        ),
        (
            r#"[{ item: "fixture:planks", properties: { wood: "cheese" } }]"#,
            "has no state",
        ),
    ] {
        let block = format!(
            r#"{{ model: "fixture:cube", textures: {{ all: "fixture:crate_side" }}, drops: {drops} }}"#
        );
        let content = Content::from_mods(test_mods(&[("blocks/bad.json5", &block)]));
        let errors = content.errors.join("\n");
        assert!(errors.contains(error), "{drops}: {errors}");
    }
}
