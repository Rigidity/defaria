use bevy::prelude::Vec3;

use crate::content::{
    BlockBox, Content, FULL_FLUID, bake::test_util::errors, fixture, test_mod as content,
};

/// A block to cut, its slab's model and a shape of it, with the tags it
/// takes: rock in any `#stone` material, with a `marked` property its
/// shapes leave out.
fn cut(shape: &str, extra: &[(&str, &str)]) -> Content {
    let mut files = vec![
        (
            "materials/granite.json5",
            r###"{ tags: ["stone"], palette: ["#000000", "#ffffff"], hardness: 2, weight: 2000 }"###,
        ),
        (
            "blocks/rock.json5",
            r###"{
                name: "{rock} Rock",
                properties: {
                    rock: { materials: "#stone" },
                    marked: { values: ["no", "yes"], shaped: false },
                },
                model: "quad",
                textures: { all: "a" },
                variants: [
                    { when: { marked: "yes" }, textures: { all: "b" } },
                    { when: { rock: "granite" }, name: "Grand {rock}" },
                ],
                hardness: { materials: { rock: 1 } },
                weight: { materials: { rock: 1 } },
                tags: ["building", "cuttable"],
            }"###,
        ),
        (
            "models/bottom.json5",
            r###"{ boxes: [{ from: [0, 0, 0], to: [1, 0.5, 1] }] }"###,
        ),
        ("shapes/slab.json5", shape),
    ];
    files.extend_from_slice(extra);
    content(&files)
}

const SLAB: &str = r###"{
    name: "{block} Slab",
    blocks: ["#cuttable"],
    properties: { half: ["bottom"] },
    model: "bottom",
}"###;

/// A shape makes a block of each block it names, `<shape>(<block>)`: the
/// block's name in its own, its properties but those it leaves out, the
/// shape's model, half its weight and room for fluid in the other half,
/// and an item.
#[test]
fn a_shape_makes_a_block_of_each_it_names() {
    let content = cut(SLAB, &[]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let id = "test:slab(test:rock)";
    let block = content.block(id).unwrap();
    let names: Vec<&str> = block.properties.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["half", "rock"]);
    let state = content.state(block.default_state());
    // Its block's variants that read only what it keeps still apply.
    assert_eq!(state.name, "Grand Granite Slab");
    assert_eq!(
        state.collision,
        [BlockBox {
            min: Vec3::ZERO,
            max: Vec3::new(1.0, 0.5, 1.0),
        }]
    );
    assert_eq!(state.weight, 1000.0);
    assert_eq!(state.hardness, 2.0);
    assert_eq!(state.fluid_room, FULL_FLUID / 2);
    assert_eq!(
        content.item(id).unwrap().default_state().0 as usize + 1,
        content.item_states.len()
    );
    // It isn't a block shapes cut again: it has no tags.
    assert!(content.block("test:slab(test:slab(test:rock))").is_none());
}

/// A shape picks blocks by any of several tags or ids, and an id with
/// no block is reported.
#[test]
fn a_shape_picks_blocks_by_tags_and_ids() {
    let extra = [
        (
            "blocks/plain.json5",
            r###"{ model: "quad", textures: { all: "a" }, tags: ["plain"] }"###,
        ),
        (
            "blocks/named.json5",
            r###"{ model: "quad", textures: { all: "a" } }"###,
        ),
        (
            "blocks/left_out.json5",
            r###"{ model: "quad", textures: { all: "a" }, tags: ["other"] }"###,
        ),
    ];
    let shape = r###"{
        name: "{block} Slab",
        blocks: ["#cuttable", "#plain", "named", "nothing"],
        model: "bottom",
    }"###;
    let content = cut(shape, &extra);
    assert_eq!(
        content.errors,
        ["mods/test/shapes/slab.json5: `blocks`: no block `test:nothing`"]
    );
    for id in ["rock", "plain", "named"] {
        assert!(
            content.block(&format!("test:slab(test:{id})")).is_some(),
            "{id}"
        );
    }
    assert!(content.block("test:slab(test:left_out)").is_none());
    // One tag alone, not in a list, picks too.
    let content = cut(
        &SLAB.replace(r###"["#cuttable"]"###, r###""#building""###),
        &[],
    );
    assert!(content.errors.is_empty(), "{}", errors(&content));
    assert!(content.block("test:slab(test:rock)").is_some());
}

/// A shape is only a plain block's, it can't give a property the block
/// has, nor one with materials; each such block is reported with the
/// shape's file and left out, and the shape goes on with the others.
#[test]
fn a_shape_reports_what_it_cant_be_made_from() {
    let extra = [
        (
            "blocks/scripted.json5",
            r###"{ model: "quad", textures: { all: "a" }, script: "s", tags: ["cuttable"] }"###,
        ),
        ("scripts/s.luau", "return {}"),
        (
            "blocks/halved.json5",
            r###"{ model: "quad", textures: { all: "a" }, properties: { half: ["x"] },
                 tags: ["cuttable"] }"###,
        ),
    ];
    let content = cut(SLAB, &extra);
    assert_eq!(
        content.errors,
        [
            "mods/test/shapes/slab.json5: can't make it from `test:halved`: it has a property \
             `half`, as the shape does",
            "mods/test/shapes/slab.json5: can't make it from `test:scripted`: it has a \
             `script`, and a shape is only a plain block's",
        ]
    );
    assert!(content.block("test:slab(test:rock)").is_some());
    let materials = SLAB.replace(
        r###"properties: { half: ["bottom"] }"###,
        r###"properties: { stuff: { materials: "#stone" } }"###,
    );
    let content = cut(&materials, &[]);
    assert_eq!(content.errors.len(), 1, "{}", errors(&content));
    assert!(
        content.errors[0].contains("has materials"),
        "{}",
        errors(&content)
    );
}

/// A shape's models and rules are its own mod's, while the textures and
/// materials it takes from the block are the block's mod's.
#[test]
fn a_shapes_references_are_its_own_mods() {
    let content = fixture();
    let stairs = content.block("fixture:stairs(fixture:planks)").unwrap();
    assert_eq!(stairs.corners.as_ref().unwrap().rule, "fixture:stairs");
    let state = content.state(stairs.default_state());
    assert_eq!(state.parts[0].model, "fixture:stairs_straight_bottom");
    assert_eq!(state.name, "Oak Planks Stairs");
    // Three quarters of a block: as heavy, and a quarter left to fluid.
    let planks = content.state(content.default_state("fixture:planks").unwrap());
    assert_eq!(state.weight, planks.weight * 0.75);
    assert_eq!(state.fluid_room, FULL_FLUID / 4);
    // An inner corner fills seven eighths, an outer five.
    let corner = |shape: &str| {
        let state = stairs.state(&[("shape", shape)]).unwrap();
        content.state(state).fluid_room
    };
    assert_eq!(corner("inner_left"), FULL_FLUID / 8);
    assert_eq!(corner("outer_right"), FULL_FLUID * 3 / 8);
}

/// `shaped` is for block properties only.
#[test]
fn shaped_is_only_for_blocks() {
    let content = content(&[(
        "items/thing.json5",
        r###"{ properties: { size: { values: ["a"], shaped: false } } }"###,
    )]);
    assert_eq!(content.errors.len(), 1, "{}", errors(&content));
    assert!(content.errors[0].contains("`shaped` is only for block properties"));
}
