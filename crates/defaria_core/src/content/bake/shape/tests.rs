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

/// The test mods' stairs are shaped as their corners say, facing each
/// way: straight, the tall back the side they face; an outer corner, the
/// step on the quarter of that side and the one to its left or right; an
/// inner corner, the step on that side and the whole of its left or right.
#[test]
fn the_fixtures_stairs_are_shaped_as_their_corners_say() {
    let content = fixture();
    let stairs = content.block("fixture:stairs(fixture:planks)").unwrap();
    // The upper half's boxes, as cells of a 2x2 grid: (x, z), 0 or 1.
    let steps = |facing: &str, shape: &str| {
        let state = stairs
            .state(&[("facing", facing), ("shape", shape)])
            .unwrap();
        let mut cells = Vec::new();
        for b in &content.state(state).collision {
            if b.min.y < 0.5 {
                continue;
            }
            for x in 0..2 {
                for z in 0..2 {
                    let middle =
                        Vec3::new(x as f32 + 0.5, 0.75, z as f32 + 0.5) / Vec3::new(2.0, 1.0, 2.0);
                    if middle.cmpgt(b.min).all() && middle.cmplt(b.max).all() {
                        cells.push((x, z));
                    }
                }
            }
        }
        cells.sort();
        cells
    };
    // North is -Z (z = 0), west is -X (x = 0).
    assert_eq!(steps("north", "straight"), [(0, 0), (1, 0)]);
    assert_eq!(steps("east", "straight"), [(1, 0), (1, 1)]);
    assert_eq!(steps("south", "straight"), [(0, 1), (1, 1)]);
    assert_eq!(steps("west", "straight"), [(0, 0), (0, 1)]);
    // Left of north is west.
    assert_eq!(steps("north", "outer_left"), [(0, 0)]);
    assert_eq!(steps("north", "outer_right"), [(1, 0)]);
    assert_eq!(steps("north", "inner_left"), [(0, 0), (0, 1), (1, 0)]);
    assert_eq!(steps("north", "inner_right"), [(0, 0), (1, 0), (1, 1)]);
    // Left of east is north.
    assert_eq!(steps("east", "outer_left"), [(1, 0)]);
    assert_eq!(steps("east", "inner_right"), [(0, 1), (1, 0), (1, 1)]);
    // Hanging, the step is below and the slab above, the same way round.
    let top = stairs
        .state(&[("facing", "west"), ("half", "top")])
        .unwrap();
    let boxes = &content.state(top).collision;
    assert!(boxes.contains(&BlockBox {
        min: Vec3::new(0.0, 0.5, 0.0),
        max: Vec3::ONE,
    }));
    assert!(boxes.contains(&BlockBox {
        min: Vec3::ZERO,
        max: Vec3::new(0.5, 0.5, 1.0),
    }));
}

/// A shape's own variants may name `{block}` too; one of the block's
/// variants that turns it or changes its model is an error unless the
/// properties it reads are left out; a shape can't be made from a shape's
/// block; and `category` lists its blocks elsewhere.
#[test]
fn a_shapes_variants_names_and_category() {
    let shape = r###"{
        name: "{block} Slab",
        blocks: ["#cuttable"],
        properties: { half: ["bottom", "top"] },
        model: "bottom",
        variants: [{ when: { half: "top" }, name: "Upper {block} Slab" }],
        category: "stuff",
    }"###;
    let content = cut(
        shape,
        &[("categories/stuff.json5", r###"{ name: "Stuff" }"###)],
    );
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let block = content.block("test:slab(test:rock)").unwrap();
    let upper = block.state(&[("half", "top")]).unwrap();
    assert_eq!(
        content.state(upper).name,
        "Upper {rock} Rock Slab".replace("{rock}", "Granite")
    );
    let item = content.item("test:slab(test:rock)").unwrap();
    assert_eq!(
        content.item_category(item.default_state()).unwrap().id,
        "test:stuff"
    );

    let turned = [(
        "blocks/log.json5",
        r###"{ model: "quad", textures: { all: "a" }, properties: { axis: ["y", "x"] },
             variants: [{ when: { axis: "x" }, rotate: [0, 0, 90] }], tags: ["cuttable"] }"###,
    )];
    let content = cut(SLAB, &turned);
    assert_eq!(content.errors.len(), 1, "{}", errors(&content));
    assert!(content.errors[0].contains("variant 1 changes its model or turns it"));
    let left_out = r###"{ model: "quad", textures: { all: "a" },
        properties: { axis: { values: ["y", "x"], shaped: false } },
        variants: [{ when: { axis: "x" }, rotate: [0, 0, 90] }], tags: ["cuttable"] }"###;
    let content = cut(SLAB, &[("blocks/log.json5", left_out)]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    assert!(content.block("test:slab(test:log)").is_some());

    let content = cut(
        SLAB,
        &[(
            "shapes/twice.json5",
            r###"{ name: "{block}", blocks: "slab(rock)", model: "bottom" }"###,
        )],
    );
    assert_eq!(content.errors.len(), 1, "{}", errors(&content));
    assert!(content.errors[0].contains("shapes aren't made from shapes"));
}

/// A shaped block weighs, and leaves room for fluid, by its model's
/// boxes, whatever it bumps into.
#[test]
fn a_shapes_share_is_its_models_boxes_not_its_collision() {
    let content = cut(
        SLAB,
        &[(
            "models/bottom.json5",
            r###"{ boxes: [{ from: [0, 0, 0], to: [1, 0.5, 1] }],
                 collision: [{ from: [0, 0, 0], to: [1, 1, 1] }] }"###,
        )],
    );
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let state = content.state(content.default_state("test:slab(test:rock)").unwrap());
    assert_eq!(state.collision, [BlockBox::FULL]);
    assert_eq!(state.weight, 1000.0);
    assert_eq!(state.fluid_room, FULL_FLUID / 2);
}

/// A shape burns for its share of its block's fuel, as it weighs its
/// share: cutting planks into slabs or stairs makes no fuel.
#[test]
fn a_shape_burns_for_its_share_of_the_fuel() {
    let content = Content::load(crate::content::MODS_DIR);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let fuel = |id: &str| {
        let state = content.state(content.default_state(id).unwrap());
        state.stats[crate::content::FUEL_STAT]
    };
    let planks = fuel("defaria:planks");
    assert!(planks > 0.0);
    assert_eq!(fuel("defaria:slab(defaria:planks)"), planks * 0.5);
    assert_eq!(fuel("defaria:stairs(defaria:planks)"), planks * 0.75);
    // And its item, which the furnace reads.
    let slab = content
        .default_item_info("defaria:slab(defaria:planks)")
        .unwrap();
    assert_eq!(slab.stat(crate::content::FUEL_STAT), Some(planks * 0.5));
}
