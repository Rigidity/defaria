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
        drops[1].output,
        ItemOutput {
            item: stick,
            min: 1,
            max: 1,
            chance: 0.25
        }
    );
    assert_eq!((drops[2].output.min, drops[2].output.max), (2, 3));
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

/// A drop with a `tool` comes only when mined with one of that kind and
/// level; one without, however the block breaks.
#[test]
fn some_drops_take_a_tool() {
    let content = Content::from_mods(test_mods(&[
        (
            "blocks/hive.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
                 drops: [
                   { item: "wax" },
                   { item: "honey", tool: { kind: "smoker", level: 2 } },
                 ] }"#,
        ),
        ("items/wax.json5", "{}"),
        ("items/honey.json5", "{}"),
        (
            "items/smoker.json5",
            r#"{ tool: { kind: ["smoker", "fan"], damage: 1, level: 2 } }"#,
        ),
        (
            "items/weak_smoker.json5",
            r#"{ tool: { kind: "smoker", damage: 1, level: 1 } }"#,
        ),
        (
            "items/net.json5",
            r#"{ tool: { kind: "net", damage: 1, level: 5 } }"#,
        ),
    ]));
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let hive = content.default_state("test:hive").unwrap();
    let item = |id: &str| content.default_item(id).unwrap();
    let (wax, honey) = ((item("test:wax"), 1), (item("test:honey"), 1));
    let with = |held: &str| content.roll_drops_with(hive, Some(item(held)), &mut 0);
    assert_eq!(with("test:smoker"), [wax, honey]);
    for held in ["test:weak_smoker", "test:net", "test:wax"] {
        assert_eq!(with(held), [wax], "{held}");
    }
    assert_eq!(content.roll_drops(hive, &mut 0), [wax]);
}

/// Mistakes are errors naming the drop.
#[test]
fn bad_drops_are_errors() {
    for (drops, error) in [
        (
            r#"[{ item: "fixture:glass", tool: { kind: "axe" }, unless_tool: { kind: "axe" } }]"#,
            "choose either",
        ),
        (
            r#"[{ item: "fixture:glass", unless_tool: { kind: "axe", level: 99 } }]"#,
            "unless_tool: no item",
        ),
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
        (
            r#"[{ item: "fixture:glass", tool: { kind: "axe", level: 99 } }]"#,
            "drop 1: nothing gets it: no item is a `axe` of level 99 or more",
        ),
        (
            r#"[{ item: "fixture:glass", tool: { kind: "hand" } }]"#,
            "drop 1: `tool.kind` can't be `hand`",
        ),
        (r#"[{ item: "fixture:glass", count: 0 }]"#, "give 1 to 100"),
        (
            r#"[{ item: "fixture:glass", count: 101 }]"#,
            "give 1 to 100",
        ),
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
            "has no `wood` of `test:cheese`",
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

/// A material named in a drop's `properties` can leave out its mod, as
/// in the block's own files.
#[test]
fn drop_materials_need_no_mod() {
    let content = Content::from_mods(test_mods(&[(
        "blocks/chips.json5",
        r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
             drops: [{ item: "fixture:planks", properties: { wood: "fixture:birch" } }] }"#,
    )]));
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let local = Content::from_mods(test_mods(&[
        (
            "materials/ash.json5",
            r##"{ tags: ["wood"], palette: ["#000000", "#ffffff"], hardness: 1, weight: 1 }"##,
        ),
        (
            "blocks/chips.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
                 drops: [{ item: "fixture:planks", properties: { wood: "ash" } }] }"#,
        ),
    ]));
    assert!(local.errors.is_empty(), "{:#?}", local.errors);
    let chips = local.default_state("test:chips").unwrap();
    let ash = local
        .item("fixture:planks")
        .unwrap()
        .state(&[("wood", "test:ash")])
        .unwrap();
    assert_eq!(local.roll_drops(chips, &mut 0), [(ash, 1)]);
}

/// The base game's leaves drop, now and then and however they break, a
/// stick and a sapling of their wood (and themselves for an axe:
/// `leaves_are_kept_only_with_an_axe`).
#[test]
fn base_leaves_drop_sticks_and_saplings() {
    let content = Content::load(crate::content::MODS_DIR);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    for wood in crate::content::tests::base_woods(&content) {
        let of = [("wood", wood)];
        let leaves = content.block("defaria:leaves").unwrap();
        let leaves = leaves.state(&of).unwrap();
        let drops = content.state(leaves).drops.as_ref().unwrap();
        for id in ["defaria:stick", "defaria:sapling"] {
            let item = content.item(id).unwrap().state(&of).unwrap();
            let drop = drops.iter().find(|drop| drop.output.item == item).unwrap();
            assert!(drop.tool.is_none() && drop.output.chance < 1.0, "{drop:?}");
        }
    }
}

/// Every wood in the base game has a tree feature of the same id, which
/// its saplings grow into (`scripts/sapling.luau`): a wood without one
/// would drop saplings that never grow.
#[test]
fn every_base_wood_has_a_tree_for_its_saplings() {
    let content = Content::load(crate::content::MODS_DIR);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let woods: Vec<_> = crate::content::tests::base_woods(&content).collect();
    assert!(woods.len() >= 4, "{woods:?}");
    for wood in woods {
        assert!(
            matches!(
                content.feature(wood),
                Some(crate::content::Feature::Tree(_))
            ),
            "no tree feature `{wood}`"
        );
    }
}

/// Mining keeps both the host rock and the vein, even for coal.
#[test]
fn base_ores_drop_one_placeable_block() {
    let content = Content::load(crate::content::MODS_DIR);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let stone = content.block("defaria:stone").unwrap();
    for state in stone.states() {
        let drops = content.roll_drops(state, &mut 0);
        let &[(item, 1)] = drops.as_slice() else {
            panic!("{state:?}: {drops:?}")
        };
        assert_eq!(content.item_state(item).unwrap().block, Some(state));
    }
}

/// A block says which tool keeps it only while what's in hand wouldn't, and
/// only if its own item is what the tool's for.
#[test]
fn a_block_says_which_tool_keeps_it() {
    let block = |drops: &str| {
        format!(
            r#"{{ model: "fixture:cube", textures: {{ all: "fixture:crate_side" }}, drops: [{drops}] }}"#
        )
    };
    let needs = r#"tool: { kind: "shears", level: 1 }"#;
    let moss = block(&format!(
        r#"{{ item: "moss", {needs} }}, {{ item: "seed" }}"#
    ));
    let bush = block(&format!(
        r#"{{ item: "bush" }}, {{ item: "seed", {needs} }}"#
    ));
    let both = block(&format!(
        r#"{{ item: "both", {needs} }}, {{ item: "both", chance: 0.1 }}"#
    ));
    let either = block(&format!(
        r#"{{ item: "either", tool: {{ kind: "axe" }} }}, {{ item: "either", {needs} }}"#
    ));
    let content = Content::from_mods(test_mods(&[
        ("blocks/moss.json5", &moss),
        ("blocks/bush.json5", &bush),
        ("blocks/both.json5", &both),
        ("blocks/either.json5", &either),
        ("blocks/dust.json5", &block("")),
        ("items/seed.json5", "{}"),
        (
            "items/shears.json5",
            r#"{ tool: { kind: "shears", damage: 1, level: 1 } }"#,
        ),
        (
            "items/dull_shears.json5",
            r#"{ tool: { kind: "shears", damage: 1 } }"#,
        ),
    ]));
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let kept_with = |block: &str, held: Option<&str>| {
        let held = held.map(|id| content.default_item(id).unwrap());
        let tool = content.kept_with(content.default_state(block).unwrap(), held);
        tool.map(|tool| tool.kind.as_str())
    };
    for held in [None, Some("test:seed"), Some("test:dull_shears")] {
        assert_eq!(kept_with("test:moss", held), Some("shears"), "{held:?}");
    }
    assert_eq!(kept_with("test:moss", Some("test:shears")), None);
    // For either of two tools, the first, or the one that's in hand.
    assert_eq!(kept_with("test:either", None), Some("axe"));
    let dull = kept_with("test:either", Some("test:dull_shears"));
    assert_eq!(dull, Some("shears"));
    assert_eq!(kept_with("test:either", Some("test:shears")), None);
    for id in ["test:bush", "test:both", "test:dust", "fixture:stone"] {
        assert_eq!(kept_with(id, None), None, "{id}");
    }
}

#[test]
fn rattlebrush_gives_either_sticks_or_a_placeable_shrub() {
    let content = Content::load(crate::content::MODS_DIR);
    let bush = content.default_state("defaria:rattlebrush").unwrap();
    let item = |id| content.default_item(id).unwrap();
    let shrub = item("defaria:rattlebrush");
    assert_eq!(
        crate::game_mode::item_for_block(&content, bush),
        Some(shrub)
    );
    for held in [
        None,
        Some(item("defaria:pickaxe")),
        Some(item("defaria:axe")),
        Some(item("defaria:chainsaw")),
    ] {
        let axe = held
            .and_then(|i| content.tool(i))
            .is_some_and(|t| t.is("axe"));
        let expected = if axe { shrub } else { item("defaria:stick") };
        assert_eq!(content.kept_with(bush, held).is_none(), axe);
        assert_eq!(content.guaranteed_drops(bush, held), [(expected, 1)]);
        for mut seed in 0..32 {
            let drops = content.roll_drops_with(bush, held, &mut seed);
            assert_eq!(drops.len(), 1);
            assert_eq!(drops[0].0, expected);
            assert!((1..=if axe { 1 } else { 2 }).contains(&drops[0].1));
        }
    }
}
