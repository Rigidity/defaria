use super::*;
use crate::content::{
    BakedFace, BlockBox, Direction, MAX_LIGHT, SideTexture, bake::state::side_texture,
    bake::test_util::*, test_mod as content,
};

#[test]
fn a_minimal_block_loads_with_an_item() {
    let content = content(&[(
        "blocks/thing.json5",
        r#"{ model: "quad", textures: { all: "a" } }"#,
    )]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let block = content.block("test:thing").unwrap();
    assert_eq!(content.state(block.default_state()).name, "Thing");
    let state = content.state(block.default_state());
    assert_eq!(state.faces.len(), 1);
    assert_eq!(state.faces[0].layer, content.texture("test:a").unwrap());
    assert_eq!(state.faces[0].normal, Vec3::Y);
    assert!(state.occludes(Direction::Up));
    assert!(!state.occludes(Direction::Down));
    let item = content.default_item_info("test:thing").unwrap();
    assert_eq!(item.block, Some(block.default_state()));
    assert_eq!(item.name, "Thing");
    assert!(!content.item("test:thing").unwrap().unique);
}

/// `light` gives a block's light per colour channel; variants replace
/// it. Cubes are opaque to light, other shapes aren't.
#[test]
fn blocks_give_off_the_light_they_say() {
    let content = content(&[
        (
            "blocks/lamp.json5",
            r#"{
                properties: { color: ["red", "off", "blue"] },
                extended_light: true,
                model: "quad",
                textures: { all: "a" },
                light: [15, 2, 0],
                variants: [
                    { when: { color: "off" }, light: [0, 0, 0] },
                    { when: { color: "blue" }, light: [0, 0, 15], extended_light: false },
                ],
            }"#,
        ),
        (
            "blocks/plain.json5",
            r#"{ model: "quad", textures: { all: "a" } }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let lamp = content.block("test:lamp").unwrap();
    let red = content.state(lamp.state(&[("color", "red")]).unwrap());
    assert_eq!(red.light, [15, 2, 0]);
    assert!(red.emits_light());
    assert!(red.extended_light);
    assert!(
        !content
            .state(lamp.state(&[("color", "blue")]).unwrap())
            .extended_light
    );
    let off = content.state(lamp.state(&[("color", "off")]).unwrap());
    assert!(!off.emits_light());
    assert!(off.extended_light);
    let plain = content.state(content.default_state("test:plain").unwrap());
    assert_eq!(plain.light, [0; 3]);
    assert!(!plain.extended_light);
    assert!(!plain.is_opaque(), "a quad lets light through");
    assert!(
        crate::content::fixture()
            .state(crate::content::block("stone"))
            .is_opaque()
    );
    assert!(!content.state(crate::content::BlockState::AIR).is_opaque());
}

/// `render` says how a block's faces are drawn (opaque unless it says
/// otherwise), and variants replace it. A see-through block lets light
/// through its covered sides, and its covered sides hide only the
/// faces they should. `fluid` is off unless set.
#[test]
fn blocks_are_drawn_as_their_render_says() {
    // The quad covers its top.
    let content = content(&[
        (
            "blocks/pane.json5",
            r#"{
                properties: { kind: ["clear", "leafy", "solid"] },
                model: "quad",
                textures: { all: "a" },
                render: "translucent",
                variants: [
                    { when: { kind: "leafy" }, render: "cutout" },
                    { when: { kind: "solid" }, render: "opaque" },
                ],
            }"#,
        ),
        (
            "blocks/pool.json5",
            &format!(r#"{{ textures: {{ all: "a" }}, {TEST_FLUID} }}"#),
        ),
        (
            "blocks/tar.json5",
            &format!(r#"{{ textures: {{ all: "a" }}, {TEST_FLUID} }}"#),
        ),
        (
            "blocks/deep.json5",
            &format!(r#"{{ textures: {{ all: "a" }}, {TEST_FLUID} }}"#),
        ),
        (
            "blocks/box.json5",
            r#"{ model: "pair", textures: { top: "a", bottom: "a" } }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let pane = content.block("test:pane").unwrap();
    let state = |kind| pane.state(&[("kind", kind)]).unwrap();
    let [clear, leafy, solid] = ["clear", "leafy", "solid"].map(state);
    let render = |s| content.state(s).render;
    assert_eq!(
        [clear, leafy, solid].map(render),
        [Render::Translucent, Render::Cutout, Render::Opaque]
    );
    for see_through in [clear, leafy] {
        let state = content.state(see_through);
        assert!(state.occludes(Direction::Up) && !state.blocks_light(Direction::Up));
    }
    assert!(content.state(solid).blocks_light(Direction::Up));
    let pool = content.default_state("test:pool").unwrap();
    assert!(content.state(pool).is_fluid() && !content.state(solid).is_fluid());
    assert_eq!(render(pool), Render::Opaque);
    // A fluid has no collision.
    let collision = |id| &content.state(content.default_state(id).unwrap()).collision;
    assert_eq!(collision("test:box"), &[BlockBox::FULL]);
    assert!(collision("test:deep").is_empty());

    // What hides a block's bottom face, from below.
    let hides = |block, neighbour| content.hides(block, neighbour, Direction::Down);
    assert!(hides(clear, solid) && hides(leafy, solid));
    assert!(
        hides(clear, pool),
        "an opaque fluid hides see-through faces"
    );
    // Two different opaque fluids: exactly one face between them.
    let tar = content.default_state("test:tar").unwrap();
    assert!(
        hides(pool, tar) != hides(tar, pool),
        "one face between two fluids"
    );
    assert!(!hides(solid, pool), "but not a solid opaque block's");
    assert!(hides(pool, pool), "an opaque fluid hides itself");
    // The quad has no face on its bottom: nothing to make a seam with.
    assert!(hides(clear, clear), "the same translucent block");
    assert!(
        !hides(solid, clear),
        "only the same block's translucent faces"
    );
    assert!(!hides(pool, clear), "another translucent block");
    assert!(
        !hides(pool, leafy) && !hides(leafy, leafy),
        "cut-outs hide nothing"
    );
}

/// A translucent block hides its own faces against it only where the
/// two faces that meet have the same texture, so a seam shows between
/// two colors of one block. Other properties don't split it, nor does
/// how a face is culled on another side.
#[test]
fn translucent_faces_hide_only_faces_with_their_texture() {
    // A top face culled up and a bottom face culled down, covering both.
    let layer = r#"{
        slots: { all: null, top: "all", bottom: "all" },
        occludes: ["up", "down"],
        faces: [
            { texture: "top", cull: "up", vertices: [
                { pos: [0, 1, 1], uv: [0, 1] }, { pos: [1, 1, 1], uv: [1, 1] },
                { pos: [1, 1, 0], uv: [1, 0] }, { pos: [0, 1, 0], uv: [0, 0] },
            ] },
            { texture: "bottom", cull: "down", vertices: [
                { pos: [0, 0, 0], uv: [0, 1] }, { pos: [1, 0, 0], uv: [1, 1] },
                { pos: [1, 0, 1], uv: [1, 0] }, { pos: [0, 0, 1], uv: [0, 0] },
            ] },
        ],
    }"#;
    let content = content(&[
        ("models/layer.json5", layer),
        (
            "blocks/pane.json5",
            r#"{
                properties: {
                    color: ["grey", "red", "red_under"],
                    lit: ["no", "yes"],
                },
                model: "layer",
                render: "translucent",
                textures: { all: "a" },
                variants: [
                    { when: { color: "red" }, textures: { all: "b" } },
                    { when: { color: "red_under" }, textures: { all: "a", bottom: "b" } },
                ],
            }"#,
        ),
        (
            "blocks/other.json5",
            r#"{ model: "layer", render: "translucent", textures: { all: "a" } }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let pane = content.block("test:pane").unwrap();
    let state = |color, lit| pane.state(&[("color", color), ("lit", lit)]).unwrap();
    let (grey, red, under) = (
        state("grey", "no"),
        state("red", "no"),
        state("red_under", "no"),
    );
    // `block`'s top against `above`'s bottom.
    let hides = |block, above| content.hides(block, above, Direction::Up);
    assert!(hides(grey, grey) && hides(red, red), "one color");
    assert!(
        hides(grey, state("grey", "yes")),
        "another state, the same texture"
    );
    assert!(
        !hides(grey, red) && !hides(red, grey),
        "a seam between colors"
    );
    // `under`'s top is grey and its bottom red: what meets decides.
    assert!(!hides(grey, under) && hides(under, grey));
    assert!(hides(red, under) && !hides(under, red));
    let other = content.default_state("test:other").unwrap();
    assert!(
        !hides(grey, other),
        "another block, even with the same texture"
    );
}

/// A block that gives off light is drawn fully lit all over, unless
/// `glows` says which faces are and how brightly: by slot, a side with
/// none of its own taking its fallback's.
#[test]
fn faces_glow_as_the_block_says() {
    let content = content(&[
        (
            "models/box.json5",
            r#"{ boxes: [{ from: [0, 0, 0], to: [1, 1, 1] }] }"#,
        ),
        (
            "blocks/oven.json5",
            r#"{
                properties: { lit: ["off", "all", "front", "sides", "none"] },
                model: "box",
                textures: { all: "a" },
                variants: [
                    { when: { lit: { not: "off" } }, light: [4, 2, 1] },
                    { when: { lit: "front" }, glows: { north: 9 } },
                    { when: { lit: "sides" }, glows: { side: 3, north: 9 } },
                    { when: { lit: "none" }, glows: {} },
                ],
            }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let oven = content.block("test:oven").unwrap();
    let glow = |lit, side| {
        let state = content.state(oven.state(&[("lit", lit)]).unwrap());
        let face = state.faces.iter().find(|face| face.cull == Some(side));
        face.unwrap().glow
    };
    use Direction::{East, North, South, Up};
    let faces = [North, South, East, Up];
    assert_eq!(faces.map(|side| glow("off", side)), [0; 4]);
    assert_eq!(faces.map(|side| glow("all", side)), [MAX_LIGHT; 4]);
    assert_eq!(faces.map(|side| glow("front", side)), [9, 0, 0, 0]);
    assert_eq!(faces.map(|side| glow("sides", side)), [9, 3, 3, 0]);
    assert_eq!(faces.map(|side| glow("none", side)), [0; 4]);
}

/// A slot no model has, or a level past the most, is a mistake.
#[test]
fn glow_mistakes_are_reported() {
    for (glows, error) in [("{ lid: 3 }", "slot `lid`"), ("{ all: 16 }", "level 16")] {
        let file = format!(r#"{{ model: "quad", textures: {{ all: "a" }}, glows: {glows} }}"#);
        let content = content(&[("blocks/oven.json5", &file)]);
        assert!(content.block("test:oven").is_none());
        assert!(errors(&content).contains(error), "{}", errors(&content));
    }
}

/// A side's faces bake to the one texture they share, or none, or
/// mixed; mixed never matches, and no faces match anything.
#[test]
fn a_side_bakes_to_its_faces_texture() {
    let face = |layer, cull| BakedFace {
        vertices: Vec::new(),
        normal: Vec3::Y,
        layer,
        cull,
        glow: 0,
    };
    let up = Some(Direction::Up);
    let side = |faces: &[BakedFace]| side_texture(faces, Direction::Up);
    assert_eq!(side(&[]), SideTexture::None);
    assert_eq!(
        side(&[face(3, None), face(4, Some(Direction::Down))]),
        SideTexture::None
    );
    assert_eq!(side(&[face(3, up), face(3, up)]), SideTexture::One(3));
    assert_eq!(side(&[face(3, up), face(4, up)]), SideTexture::Mixed);

    let (none, three, four, mixed) = (
        SideTexture::None,
        SideTexture::One(3),
        SideTexture::One(4),
        SideTexture::Mixed,
    );
    assert!(three.matches(three) && !three.matches(four));
    assert!(none.matches(three) && three.matches(none) && none.matches(none));
    assert!(!mixed.matches(mixed) && !mixed.matches(three) && !none.matches(mixed));
}

#[test]
fn an_unknown_render_is_an_error() {
    let content = content(&[(
        "blocks/odd.json5",
        r#"{ model: "quad", textures: { all: "a" }, render: "glowing" }"#,
    )]);
    assert!(content.block("test:odd").is_none());
    assert!(errors(&content).contains("glowing"), "{}", errors(&content));
}

/// Variants apply in order where they match, textures merge, and
/// `{property}` picks a texture per state.
#[test]
fn variants_and_property_names_pick_the_look() {
    let content = content(&[(
        "blocks/thing.json5",
        r#"{
            properties: { tex: ["a", "b"], turn: ["no", "yes"] },
            model: "quad",
            textures: { all: "{tex}" },
            variants: [
                { when: { turn: "yes" }, rotate: [0, 0, 90] },
                { when: { tex: "b", turn: ["yes"] }, textures: { side: "a" } },
            ],
        }"#,
    )]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let block = content.block("test:thing").unwrap();
    assert_eq!(block.state_count, 4);
    let [a, b] = ["test:a", "test:b"].map(|id| content.texture(id).unwrap());
    let face =
        |values: &[(&str, &str)]| content.state(block.state(values).unwrap()).faces[0].clone();
    assert_eq!(face(&[("tex", "a")]).layer, a);
    assert_eq!(face(&[("tex", "b")]).layer, b);
    // Turned a quarter about Z, the top face faces west.
    let turned = face(&[("tex", "b"), ("turn", "yes")]);
    assert_eq!(turned.normal, Vec3::NEG_X);
    assert_eq!(turned.cull, Some(Direction::West));
    // About the block's centre: the quad on the top moves to the west
    // side, still inside the block.
    for vertex in &turned.vertices {
        assert_eq!(vertex.pos.x, 0.0, "{vertex:?}");
        assert!(vertex.pos.cmpge(Vec3::ZERO).all() && vertex.pos.cmple(Vec3::ONE).all());
    }
    // The second variant's `side` beats the block's `all`.
    assert_eq!(turned.layer, a);
    let state = content.state(block.state(&[("turn", "yes")]).unwrap());
    assert!(state.occludes(Direction::West) && !state.occludes(Direction::Up));
}

/// When several matching variants set the same thing, the last wins:
/// the model and rotation are replaced, and textures are merged slot by
/// slot, so a slot only the block sets survives. A block can set slots
/// for one model and switch to another with different slots.
#[test]
fn later_variants_win_and_textures_merge_by_slot() {
    let content = content(&[(
        "blocks/thing.json5",
        r#"{
            properties: { p: ["x", "y"] },
            model: "quad",
            rotate: [0, 0, 90],
            textures: { all: "a", top: "a", bottom: "b" },
            variants: [
                { when: { p: "y" }, rotate: [0, 0, 180], textures: { top: "b" } },
                { when: { p: "y" }, model: "pair", rotate: [0, 0, 0], textures: { top: "c" } },
            ],
        }"#,
    )]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let [a, b, c] = ["test:a", "test:b", "test:c"].map(|id| content.texture(id).unwrap());
    let block = content.block("test:thing").unwrap();

    let x = content.state(block.state(&[("p", "x")]).unwrap());
    assert_eq!(x.faces.len(), 1);
    assert_eq!(x.faces[0].normal, Vec3::NEG_X);
    assert_eq!(x.faces[0].layer, a);

    let y = content.state(block.state(&[("p", "y")]).unwrap());
    let faces: Vec<(Vec3, u32)> = y.faces.iter().map(|f| (f.normal, f.layer)).collect();
    assert_eq!(faces, [(Vec3::Y, c), (Vec3::NEG_Y, b)]);
}

/// Two tools and materials that need them: rock a pickaxe, iron one of
/// level 2, oak an axe, coal none.
const NEEDS: &[(&str, &str)] = &[
    (
        "materials/rock.json5",
        r##"{ tags: ["rock"], palette: ["#000010", "#000020"], hardness: 2, weight: 1,
             tool: { kind: "pickaxe" } }"##,
    ),
    (
        "materials/iron.json5",
        r##"{ tags: ["ore"], palette: ["#101010", "#202020"], hardness: 4, weight: 1,
             tool: { kind: "pickaxe", level: 2 } }"##,
    ),
    (
        "materials/coal.json5",
        r##"{ tags: ["ore"], palette: ["#050505", "#060606"], hardness: 1, weight: 1 }"##,
    ),
    (
        "materials/oak.json5",
        r##"{ tags: ["wood"], palette: ["#100000", "#200000"], hardness: 1, weight: 1,
             tool: { kind: "axe", level: 1 } }"##,
    ),
    (
        "items/pick.json5",
        r#"{ texture: "a", tool: { kind: "pickaxe", damage: 1, level: 3 } }"#,
    ),
    (
        "items/axe.json5",
        r#"{ texture: "a", tool: { kind: "axe", damage: 1, level: 1 } }"#,
    ),
];

/// A block with `fields`, as the only one of a mod with [`NEEDS`].
fn needing(fields: &str) -> Content {
    let block = format!(r#"{{ model: "quad", textures: {{ all: "a" }}, {fields} }}"#);
    let mut files = NEEDS.to_vec();
    files.push(("blocks/thing.json5", &block));
    content(&files)
}

/// The tool each state of a block needs is its main material's, at the
/// highest level any of its materials asks for the same kind; a block with
/// a number for its hardness says what it's `made_of`; and its own `tool`
/// is over either.
#[test]
fn blocks_need_their_materials_tools() {
    const ORE: &str = r##"properties: { rock: { materials: "#rock" }, wood: { materials: "#wood" },
        ore: { materials: "#ore", optional: true, default: "none" } },
        hardness: { materials: { rock: 2, ore: 1 } }"##;
    let needs = |fields: &str, values: &[(&str, &str)]| {
        let content = needing(fields);
        assert!(content.errors.is_empty(), "{fields}: {}", errors(&content));
        let state = content.state(content.block_state("test:thing", values).unwrap());
        (state.tool.as_ref()).map(|tool| (tool.kind.clone(), tool.level))
    };
    let tool = |kind: &str, level| Some((kind.to_owned(), level));
    assert_eq!(needs(ORE, &[]), tool("pickaxe", 0.0));
    let iron = [("ore", "test:iron")];
    assert_eq!(needs(ORE, &iron), tool("pickaxe", 2.0));
    assert_eq!(needs(ORE, &[("ore", "test:coal")]), tool("pickaxe", 0.0));
    // The most of it says the kind; what needs another kind has no say in
    // the level.
    let mixed = |shares: &str| ORE.replace("rock: 2, ore: 1", shares);
    assert_eq!(needs(&mixed("rock: 1, wood: 2"), &[]), tool("axe", 1.0));
    assert_eq!(needs(&mixed("rock: 2, wood: 1"), &[]), tool("pickaxe", 0.0));
    // Equal shares: the first property's.
    assert_eq!(needs(&mixed("wood: 1, rock: 1"), &[]), tool("pickaxe", 0.0));

    assert_eq!(needs("hardness: 2", &[]), None);
    let iron_made = r#"hardness: 2, made_of: "iron""#;
    assert_eq!(needs(iron_made, &[]), tool("pickaxe", 2.0));
    // One of its own materials, whatever else counts as much.
    let own =
        mixed(r#"wood: 1, rock: 1"#).replace("properties", r#"made_of: "{wood}", properties"#);
    assert_eq!(needs(&own, &[]), tool("axe", 1.0));
    // Any wood.
    assert_eq!(
        needs(r##"hardness: 2, made_of: "#wood""##, &[]),
        tool("axe", 1.0)
    );
    let over = |tool: &str| format!("{iron_made}, tool: {{ {tool} }}");
    assert_eq!(needs(&over("level: 1"), &[]), tool("pickaxe", 1.0));
    assert_eq!(needs(&over(r#"kind: "axe""#), &[]), tool("axe", 0.0));
    assert_eq!(needs(&over(r#"kind: "hand""#), &[]), None);
    assert_eq!(
        needs(r#"hardness: 1, tool: { kind: "pickaxe", level: 3 }"#, &[]),
        tool("pickaxe", 3.0)
    );

    for (fields, error) in [
        (r#"made_of: "mud""#, "`made_of`: no material `test:mud`"),
        (
            r##"made_of: "#mud""##,
            "`made_of`: no material is tagged `mud`",
        ),
        // Coal needs none.
        (
            r##"made_of: "#ore""##,
            "`made_of`: `test:coal` and `test:iron`, both `#ore`, need different tools",
        ),
        (
            "tool: { level: 1 }",
            "`tool` has no `kind`, and neither does the material it's made of",
        ),
        (
            r#"tool: { kind: "hand", level: 1 }"#,
            "`tool.level` is for a tool, not a hand",
        ),
        (
            r#"tool: { kind: "pickaxe", level: -1 }"#,
            "`tool.level` must be a number of at least 0, not -1",
        ),
        // Nothing could ever mine these.
        (
            r#"tool: { kind: "pickaxe", level: 4 }"#,
            "it can't be mined: no item is a `pickaxe` of level 4 or more",
        ),
        (
            r#"tool: { kind: "saw" }"#,
            "it can't be mined: no item is a `saw` of level 0 or more",
        ),
    ] {
        let bad = needing(fields);
        assert!(errors(&bad).contains(error), "{fields}: {}", errors(&bad));
    }
}

/// What a block says of mining it, landing on it and losing its support:
/// one nobody can mine needs no tool that could, its shapes neither; and
/// each mistake is an error naming the field.
#[test]
fn blocks_say_who_can_mine_them_and_how_they_break() {
    let look = r#"model: "fixture:cube", textures: { all: "fixture:crate_side" }"#;
    let load = |fields: &str| {
        crate::content::Content::from_mods(crate::testing::test_mods(&[(
            "blocks/odd.json5",
            &format!("{{ {look}, {fields} }}"),
        )]))
    };
    let content =
        load(r#"mineable: false, tool: { kind: "nothing" }, fall_damage: 0.5, tags: ["cuttable"]"#);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    // Itself, and the slab made of it.
    for id in ["test:odd", "fixture:slab(test:odd)"] {
        let odd = content.default_state(id).unwrap();
        assert!(!content.is_mineable(odd), "{id}");
        assert_eq!(content.block_of(odd).fall_damage, 0.5, "{id}");
    }
    let content = load("hardness: 1");
    let odd = content.default_state("test:odd").unwrap();
    assert!(content.is_mineable(odd));
    let block = content.block_of(odd);
    assert_eq!((block.fall_damage, block.drops_unsupported), (1.0, false));
    for (fields, error) in [
        (
            r#"tool: { kind: "nothing" }"#,
            "it can't be mined: no item is a `nothing` of level 0 or more",
        ),
        (
            "grave: true",
            "a `grave` needs `mineable: false`: mining it would lose what it holds",
        ),
        (
            r#"grave: true, mineable: false, support: { blocks: [{ block: "fixture:stone" }] }"#,
            "a `grave` can't have `support`: it would lose what it holds",
        ),
        (
            "grave: true, mineable: false, replaceable: true",
            "a `grave` can't be `replaceable`: it would lose what it holds",
        ),
        (
            "fall_damage: -1",
            "`fall_damage` must be a number of at least 0, not -1",
        ),
        (
            "drops_unsupported: true",
            "`drops_unsupported` is for a block with `support`",
        ),
    ] {
        let content = load(fields);
        assert!(
            content.errors.iter().any(|e| e.ends_with(error)),
            "{fields}: {:#?}",
            content.errors
        );
    }
}
