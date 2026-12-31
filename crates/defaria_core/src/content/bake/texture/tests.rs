use bevy::prelude::*;

use super::*;
use crate::content::{QUAD, bake::test_util::*, load::ModFiles, test_mod as content};

#[test]
fn textures_use_materials_or_inline_palettes() {
    let content = content(&[]);
    let [a, b] =
        ["test:a", "test:b"].map(|id| &content.textures[content.texture(id).unwrap() as usize]);
    assert_eq!(a.layers[0].image, "mods/test/images/a.png");
    assert_eq!(a.layers[0].palette, content.materials["test:grey"].palette);
    let red = b.layers[0].palette.color(0).to_u8_array();
    assert_eq!(red, [255, 0, 0, 255]);
}

/// A layer whose `material` is an empty list is an error, not a crash.
#[test]
fn an_empty_material_list_is_an_error() {
    let content = content(&[(
        "textures/x.json5",
        r#"{ layers: [{ image: "a", material: [] }] }"#,
    )]);
    let all = errors(&content);
    assert!(all.contains("can't be an empty list"), "{all}");
    assert!(content.texture("test:x").is_none());
}

/// An image file that isn't there is reported, but the texture still
/// loads, so blocks using it show the placeholder instead of vanishing.
#[test]
fn a_missing_image_is_reported_and_the_texture_kept() {
    let content = content(&[
        (
            "textures/x.json5",
            r#"{ layers: [{ image: "missing", material: "grey" }] }"#,
        ),
        (
            "blocks/x.json5",
            r#"{ model: "quad", textures: { all: "x" } }"#,
        ),
    ]);
    let all = errors(&content);
    assert_eq!(content.errors.len(), 1, "{all}");
    assert!(
        all.contains("mods/test/textures/x.json5")
            && all.contains("there's no mods/test/images/missing.png"),
        "{all}"
    );
    let texture = content.texture("test:x").unwrap();
    assert_eq!(
        content.textures[texture as usize].layers[0].image,
        "mods/test/images/missing.png"
    );
    assert!(content.block("test:x").is_some());
}

/// A base mod with soils `dirt` and `sand` and turfs `fern` and `moss`,
/// textures `soil` and `soil_turf` with `#tag` inputs, which show dirt's
/// image for a soil and which sand has its own image for, and a block of
/// any soil with optional turf; plus `extra` files.
fn soil_mod(extra: &[(&str, &str)]) -> ModFiles {
    let mut files = vec![
        ("images/dirt.png", ""),
        ("images/sand.png", ""),
        ("images/overhang.png", ""),
        (
            "materials/dirt.json5",
            r##"{ tags: ["soil"], palette: ["#100000", "#200000"], hardness: 1, weight: 1 }"##,
        ),
        (
            "materials/sand.json5",
            r##"{ tags: ["soil"], palette: ["#001000", "#002000"], hardness: 1, weight: 1,
                  images: { soil: "sand", soil_turf: { soil: "sand" } } }"##,
        ),
        (
            "materials/moss.json5",
            r##"{ tags: ["turf"], palette: ["#000010", "#000020"], hardness: 1, weight: 1 }"##,
        ),
        (
            "materials/fern.json5",
            r##"{ tags: ["turf"], palette: ["#001010", "#002020"], hardness: 1, weight: 1 }"##,
        ),
        (
            "textures/soil.json5",
            r##"{ layers: [{ image: "dirt", material: "#soil" }] }"##,
        ),
        (
            "textures/soil_turf.json5",
            r##"{ layers: [
                { image: "dirt", material: "#soil" },
                { image: "overhang", material: "#turf" },
            ] }"##,
        ),
        ("models/quad.json5", QUAD),
        (
            "blocks/ground.json5",
            r##"{
                properties: {
                    soil: { materials: "#soil" },
                    turf: { materials: "#turf", optional: true },
                },
                model: "quad",
                textures: { all: { texture: "soil", materials: { soil: "{soil}" } } },
                variants: [{
                    when: { turf: { not: "none" } },
                    textures: { all: {
                        texture: "soil_turf",
                        materials: { soil: "{soil}", turf: "{turf}" },
                    } },
                }],
            }"##,
        ),
    ];
    files.extend_from_slice(extra);
    ModFiles::new("mods/base", r##"{ id: "base", name: "Base" }"##, &files)
}

/// The images of the texture baked as `key`, by file name.
fn images_of(content: &Content, key: &str) -> Vec<String> {
    let layer = content
        .texture(key)
        .unwrap_or_else(|| panic!("no tile {key}"));
    content.textures[layer as usize]
        .layers
        .iter()
        .map(|layer| layer.image.rsplit('/').next().unwrap().to_owned())
        .collect()
}

/// A texture whose inputs are `#tag`s is baked at load for every
/// combination of materials with those tags, whether or not anything
/// uses it, and a material's own image for a texture takes its layer's
/// place in that texture alone.
#[test]
fn tagged_inputs_bake_every_combination() {
    let content = Content::from_mods(vec![soil_mod(&[(
        "textures/unused.json5",
        r##"{ layers: [
            { image: "dirt", material: "#soil" },
            { image: "overhang", material: "#turf" },
        ] }"##,
    )])]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    for key in [
        "base:soil(soil=base:dirt)",
        "base:soil(soil=base:sand)",
        "base:unused(soil=base:dirt,turf=base:fern)",
        "base:unused(soil=base:dirt,turf=base:moss)",
        "base:unused(soil=base:sand,turf=base:fern)",
        "base:unused(soil=base:sand,turf=base:moss)",
    ] {
        assert!(content.texture(key).is_some(), "no tile {key}");
    }
    assert_eq!(
        images_of(&content, "base:soil(soil=base:sand)"),
        ["sand.png"]
    );
    assert_eq!(
        images_of(&content, "base:unused(soil=base:sand,turf=base:moss)"),
        ["dirt.png", "overhang.png"]
    );
    // Two soils and two turfs make four tiles.
    for (soil, turf) in [
        ("dirt", "fern"),
        ("dirt", "moss"),
        ("sand", "fern"),
        ("sand", "moss"),
    ] {
        let key = format!("base:soil_turf(soil=base:{soil},turf=base:{turf})");
        assert_eq!(
            images_of(&content, &key),
            [format!("{soil}.png"), "overhang.png".into()]
        );
    }
    // Each layer takes its own material's palette.
    let turfed = content
        .texture("base:soil_turf(soil=base:dirt,turf=base:moss)")
        .unwrap();
    let layers = &content.textures[turfed as usize].layers;
    assert_eq!(layers[0].palette, content.materials["base:dirt"].palette);
    assert_eq!(layers[1].palette, content.materials["base:moss"].palette);
    // Blocks use the tiles baked at load rather than making more.
    let ground = content.block("base:ground").unwrap();
    assert_eq!(ground.state_count, 2 * 3);
    let sand = content.state(ground.state(&[("soil", "base:sand")]).unwrap());
    assert_eq!(
        sand.faces[0].layer,
        content.texture("base:soil(soil=base:sand)").unwrap()
    );
    assert_eq!(content.textures.len(), 2 + 2 * 2 + 2 * 2);
}

/// Another mod adds a soil with only a material tagged `soil`: the base
/// mod's textures and block take it in, showing their own image in its
/// colors. With `images` it has its own for the textures it names, by their
/// full ids; one that's missing is reported, its tiles show the
/// placeholder, and the block still loads.
#[test]
fn a_mod_adds_a_soil_with_a_material_alone_or_an_image_too() {
    let load = |images: &str, files: &[(&str, &str)]| {
        let material = format!(
            r##"{{ tags: ["soil"], palette: ["#101010", "#202020"], hardness: 1, weight: 1,
                   images: {{ {images} }} }}"##
        );
        let mut files = files.to_vec();
        files.push(("materials/clay.json5", &material));
        let clay = ModFiles::new(
            "mods/clay",
            r##"{ id: "clay", name: "Clay", dependencies: ["base"] }"##,
            &files,
        );
        Content::from_mods(vec![soil_mod(&[]), clay])
    };
    let soil = "base:soil(soil=clay:clay)";
    let turfed = "base:soil_turf(soil=clay:clay,turf=base:moss)";
    let content = load("", &[]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    assert_eq!(images_of(&content, soil), ["dirt.png"]);
    assert_eq!(images_of(&content, turfed), ["dirt.png", "overhang.png"]);
    let layer = content.texture(soil).unwrap() as usize;
    assert_eq!(
        content.textures[layer].layers[0].palette,
        content.materials["clay:clay"].palette
    );
    let ground = content.block("base:ground").unwrap();
    assert!(
        ground
            .state(&[("soil", "clay:clay"), ("turf", "base:moss")])
            .is_some()
    );

    let own = r#""base:soil": "clay""#;
    let content = load(own, &[("images/clay.png", "")]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let layer = content.texture(soil).unwrap() as usize;
    assert_eq!(
        content.textures[layer].layers[0].image,
        "mods/clay/images/clay.png"
    );
    assert_eq!(images_of(&content, turfed), ["dirt.png", "overhang.png"]);

    let content = load(own, &[]);
    let all = errors(&content);
    assert_eq!(content.errors.len(), 1, "{all}");
    assert!(
        all.contains("mods/clay/materials/clay.json5")
            && all.contains("there's no mods/clay/images/clay.png"),
        "{all}"
    );
    assert!(content.block("base:ground").is_some(), "{all}");
    assert!(
        content
            .image_paths()
            .contains(&"mods/clay/images/clay.png".to_owned())
    );
}

/// A wood with textures that take it in several layers, with and without
/// roles.
fn wood_mod(images: &str) -> Content {
    let oak = format!(
        r##"{{ tags: ["wood"], palette: ["#100000", "#200000"], hardness: 1, weight: 1,
               images: {{ {images} }} }}"##
    );
    let files = [
        ("materials/oak.json5", oak.as_str()),
        ("images/rings.png", ""),
        ("images/bark.png", ""),
        ("images/own.png", ""),
        (
            "textures/log_top.json5",
            r##"{ layers: [
                { image: "rings", material: "$wood", role: "heartwood" },
                { image: "bark", material: "$wood", role: "bark" },
                { image: "bark", material: "dirt" },
            ] }"##,
        ),
        (
            "textures/tool.json5",
            r##"{ layers: [
                { image: "rings", material: "$handle" },
                { image: "bark", material: "$head" },
            ] }"##,
        ),
        (
            "blocks/log.json5",
            r##"{ model: "quad", textures: { all: { texture: "log_top", materials: { wood: "oak" } } } }"##,
        ),
        (
            "blocks/tool.json5",
            r##"{ model: "quad", textures: { all: { texture: "tool", materials: { handle: "oak", head: "oak" } } } }"##,
        ),
    ];
    Content::from_mods(vec![soil_mod(&files)])
}

/// Where a material colors several layers of a texture, its images say
/// which they're for: by role, or by the input without one. A layer that
/// isn't given one keeps the texture's.
#[test]
fn own_images_are_by_layer() {
    let content = wood_mod(r#"log_top: { bark: "own" }, "base:tool": { head: "own" }"#);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    assert_eq!(
        images_of(&content, "base:log_top(wood=base:oak)"),
        ["rings.png", "own.png", "bark.png"]
    );
    assert_eq!(
        images_of(&content, "base:tool(handle=base:oak,head=base:oak)"),
        ["rings.png", "own.png"]
    );
}

/// The pieces of a connected texture are strips, so they stay the
/// texture's own, in the material's colors.
#[test]
fn own_images_leave_connected_pieces() {
    let content = content(&[
        ("images/own.png", ""),
        ("images/strip.png", ""),
        (
            "materials/oak.json5",
            r##"{ palette: ["#101010", "#202020"], hardness: 1, weight: 1,
                 images: { pieced: "own" } }"##,
        ),
        (
            "textures/pieced.json5",
            r#"{ layers: [{ image: "a", material: "$any" }],
                connect: { pieces: [{ image: "strip", material: "$any" }] } }"#,
        ),
        (
            "blocks/pane.json5",
            r#"{ model: "quad",
                textures: { all: { texture: "pieced", materials: { any: "oak" } } } }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let id = "test:pieced(any=test:oak)";
    assert_eq!(images_of(&content, id), ["own.png"]);
    let texture = &content.textures[content.texture(id).unwrap() as usize];
    let ConnectPieces::Layers(pieces) = &texture.connect.as_ref().unwrap().pieces else {
        panic!("{texture:?}");
    };
    assert!(pieces[0].image.ends_with("/strip.png"), "{pieces:?}");
}

/// Mistakes in a material's `images` are its own file's errors, and leave
/// the texture's images as they were.
#[test]
fn own_image_mistakes_are_reported() {
    let cases: &[(&str, &str)] = &[
        (r#"nothing: "own""#, "`nothing`: no texture `base:nothing`"),
        (
            r#"soil: "own""#,
            "`soil`: none of its layers takes this material",
        ),
        (
            r#"log_top: "own""#,
            "colors 2 of its layers, so say which the image is for (`heartwood`, `bark`)",
        ),
        (
            r#"log_top: { leaves: "own" }"#,
            "colors no layer `leaves` of it, only `heartwood`, `bark`",
        ),
        (
            r#"log_top: { bark: "other:own" }"#,
            "no mod `other` is loaded",
        ),
        (
            "log_top: 3",
            "an image, or an image for each layer by its role",
        ),
    ];
    for &(images, expected) in cases {
        let content = wood_mod(images);
        let all = errors(&content);
        assert!(all.contains("mods/base/materials/oak.json5"), "{all}");
        assert!(all.contains(expected), "expected `{expected}` in: {all}");
        if images != "log_top: 3" {
            assert_eq!(content.errors.len(), 1, "{all}");
            assert_eq!(
                images_of(&content, "base:log_top(wood=base:oak)"),
                ["rings.png", "bark.png", "bark.png"]
            );
        }
    }
}

/// 46 materials tagged `a` and 46 tagged `b`: 2116 combinations, more
/// than [`MAX_TILES`].
fn many_materials() -> Vec<(String, String)> {
    (0..46)
        .flat_map(|i| {
            ["a", "b"].map(|tag| {
                (
                    format!("materials/{tag}{i}.json5"),
                    format!(
                        r##"{{ tags: ["{tag}"], palette: ["#000000", "#ffffff"], hardness: 1, weight: 1 }}"##
                    ),
                )
            })
        })
        .collect()
}

fn load_with(files: &[(String, String)]) -> Content {
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    Content::from_mods(vec![soil_mod(&refs)])
}

/// Tags whose combinations would make more tiles than the game has
/// room for are reported against the texture, which is left out, and
/// what uses it fails rather than making the tiles one at a time.
#[test]
fn too_many_combinations_are_reported() {
    let mut files = many_materials();
    files.push((
        "textures/x.json5".into(),
        r##"{ layers: [
            { image: "overhang", material: "#a" },
            { image: "overhang", material: "#b" },
        ] }"##
            .into(),
    ));
    files.push((
        "blocks/x.json5".into(),
        r##"{ model: "quad", textures: { all: {
            texture: "x", materials: { a: "a0", b: "b0" },
        } } }"##
            .into(),
    ));
    let content = load_with(&files);
    let all = errors(&content);
    assert!(
        all.contains("mods/base/textures/x.json5: its combinations make more tiles"),
        "{all}"
    );
    assert!(all.contains("mods/base/blocks/x.json5"), "{all}");
    assert!(content.textures.iter().all(|t| t.template != "base:x"));
    assert!(content.textures.len() < MAX_TILES);
}

/// Tiles made as blocks use `$name` inputs stop at [`MAX_TILES`]: the
/// block that would go past it fails, and the tiles fit the GPU.
#[test]
fn tiles_made_on_use_stop_at_the_limit() {
    let mut files = many_materials();
    files.push((
        "textures/y.json5".into(),
        r##"{ layers: [
            { image: "overhang", material: "$a" },
            { image: "overhang", material: "$b" },
        ] }"##
            .into(),
    ));
    files.push((
        "blocks/y.json5".into(),
        r##"{
            properties: { a: { materials: "#a" }, b: { materials: "#b" } },
            model: "quad",
            textures: { all: { texture: "y", materials: { a: "{a}", b: "{b}" } } },
        }"##
        .into(),
    ));
    let content = load_with(&files);
    let all = errors(&content);
    assert!(all.contains("no room for more than 2048 tiles"), "{all}");
    assert!(content.block("base:y").is_none());
    assert_eq!(content.textures.len(), MAX_TILES);
}

/// Mistakes with `#tag` inputs are reported.
#[test]
fn tagged_input_mistakes_are_reported() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "textures/x.json5",
            r##"{ layers: [
                { image: "overhang", material: "#soil" },
                { image: "overhang", material: "$other" },
            ] }"##,
            "all `$name` or all `#tag`",
        ),
        (
            "textures/x.json5",
            r##"{ layers: [
                { image: "overhang", material: "#soil" },
                { image: "overhang", material: "$soil" },
            ] }"##,
            "can't both be inputs",
        ),
        (
            "blocks/x.json5",
            r##"{ model: "quad", textures: { all: {
                texture: "soil", materials: { soil: "moss" },
            } } }"##,
            "takes `#soil` materials, and `base:moss` isn't one",
        ),
        (
            "blocks/x.json5",
            r##"{ model: "quad", textures: { all: "soil" } }"##,
            "needs a material for `#soil`",
        ),
    ];
    for &(path, text, expected) in cases {
        let content = Content::from_mods(vec![soil_mod(&[(path, text)])]);
        let all = errors(&content);
        assert_eq!(content.errors.len(), 1, "{text}\n{all}");
        assert!(all.contains(&format!("mods/base/{path}")), "{all}");
        assert!(all.contains(expected), "expected `{expected}` in: {all}");
    }
}

/// A layer's `material` can be several tags: one input, named after the
/// first, taking materials with any of them, so the texture is made for
/// each; a material with none of them is reported. A list is of tags
/// alone.
#[test]
fn a_tagged_input_takes_any_of_its_tags() {
    let content = Content::from_mods(vec![soil_mod(&[
        (
            "textures/ground.json5",
            r##"{ layers: [{ image: "overhang", material: ["#soil", "#turf"] }] }"##,
        ),
        (
            "materials/rock.json5",
            r##"{ palette: ["#000000", "#111111"], hardness: 1, weight: 1 }"##,
        ),
    ])]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    for material in ["dirt", "sand", "moss", "fern"] {
        let key = format!("base:ground(soil=base:{material})");
        assert!(content.texture(&key).is_some(), "{key}");
    }
    assert!(content.texture("base:ground(soil=base:rock)").is_none());
    // A material with neither tag is refused.
    let content = Content::from_mods(vec![soil_mod(&[
        (
            "textures/ground.json5",
            r##"{ layers: [{ image: "overhang", material: ["#soil", "#turf"] }] }"##,
        ),
        (
            "materials/rock.json5",
            r##"{ palette: ["#000000", "#111111"], hardness: 1, weight: 1 }"##,
        ),
        (
            "blocks/x.json5",
            r##"{ model: "quad", textures: { all: { texture: "ground", materials: { soil: "rock" } } } }"##,
        ),
    ])]);
    let expected = "takes `#soil` or `#turf` materials, and `base:rock` isn't one";
    assert!(errors(&content).contains(expected), "{}", errors(&content));
    let content = Content::from_mods(vec![soil_mod(&[(
        "textures/x.json5",
        r##"{ layers: [{ image: "overhang", material: ["#soil", "dirt"] }] }"##,
    )])]);
    assert!(
        errors(&content).contains("a list of `#tag`s"),
        "{}",
        errors(&content)
    );
}

/// A texture's `animation` loads onto it, and onto every tile a
/// templated one makes; one with a frame time or scroll out of range
/// is reported and left out.
#[test]
fn textures_load_their_animation() {
    let content = content(&[
        (
            "textures/moving.json5",
            r#"{
                layers: [{ image: "a", material: "grey" }],
                animation: { frame_time: 0.25, blend: true, scroll: 2 },
            }"#,
        ),
        (
            "textures/stepping.json5",
            r#"{
                layers: [{ image: "a", material: "$any" }],
                animation: { scroll: 1 },
            }"#,
        ),
        (
            "blocks/thing.json5",
            r#"{ model: "quad", textures: { all: { texture: "stepping", materials: { any: "grey" } } } }"#,
        ),
        (
            "textures/never.json5",
            r#"{ layers: [{ image: "a", material: "grey" }], animation: { frame_time: 0 } }"#,
        ),
        (
            "textures/backwards.json5",
            r#"{ layers: [{ image: "a", material: "grey" }], animation: { frame_time: 1, scroll: -1 } }"#,
        ),
        (
            "textures/endless.json5",
            r#"{ layers: [{ image: "a", material: "grey" }], animation: { frame_time: Infinity } }"#,
        ),
        (
            "textures/invalid_tip.json5",
            r#"{ layers: [{ image: "a", material: "grey" }], animation: { flicker: { base: 0.5, tip: 0.5, motion: 0.1, glow: 1, rate: 2 } } }"#,
        ),
        (
            "textures/unknown.json5",
            r#"{ layers: [{ image: "a", material: "grey" }], animation: { scroll: NaN } }"#,
        ),
    ]);
    let texture = |id: &str| content.texture(id).map(|i| &content.textures[i as usize]);
    assert_eq!(
        texture("test:moving").unwrap().animation,
        Some(Animation {
            frame_time: Some(0.25),
            blend: true,
            scroll: 2.0,
            flicker: None,
        })
    );
    assert_eq!(
        texture("test:stepping(any=test:grey)").unwrap().animation,
        Some(Animation {
            frame_time: None,
            blend: false,
            scroll: 1.0,
            flicker: None,
        })
    );
    assert_eq!(texture("test:a").unwrap().animation, None);
    for (id, message) in [
        ("never", "frame_time"),
        ("backwards", "scroll"),
        ("endless", "frame_time"),
        ("unknown", "scroll"),
        ("invalid_tip", "flicker"),
    ] {
        assert!(texture(&format!("test:{id}")).is_none(), "{id}");
        assert!(
            content
                .errors
                .iter()
                .any(|e| e.contains(&format!("{id}.json5")) && e.contains(message)),
            "{}",
            errors(&content)
        );
    }
}

/// A texture's `connect` loads its pieces, from layers (with its inputs
/// filled, as its own layers' are) or a border, and its `with` once the
/// blocks are in; mistakes in it are reported and the texture left out.
#[test]
fn textures_load_how_they_connect() {
    let content = content(&[
        (
            "textures/framed.json5",
            r#"{ layers: [{ image: "a", material: "grey" }], connect: { border: 2 } }"#,
        ),
        (
            "textures/pieced.json5",
            r##"{
                layers: [{ image: "a", material: "$any" }],
                connect: { pieces: [{ image: "a", material: "$any" }], with: "#joins" },
            }"##,
        ),
        (
            "blocks/pane.json5",
            r#"{
                model: "quad",
                tags: ["joins"],
                textures: { all: { texture: "pieced", materials: { any: "grey" } } },
            }"#,
        ),
        (
            "textures/both.json5",
            r#"{ layers: [{ image: "a", material: "grey" }], connect: { border: 1, pieces: [{ image: "a", material: "grey" }] } }"#,
        ),
        (
            "textures/neither.json5",
            r#"{ layers: [{ image: "a", material: "grey" }], connect: {} }"#,
        ),
        (
            "textures/wide.json5",
            r#"{ layers: [{ image: "a", material: "grey" }], connect: { border: 8 } }"#,
        ),
        (
            "textures/moving.json5",
            r#"{ layers: [{ image: "a", material: "grey" }], animation: { scroll: 1 }, connect: { border: 1 } }"#,
        ),
        (
            "textures/nothing.json5",
            r#"{ layers: [{ image: "a", material: "grey" }], connect: { border: 1, with: "nowhere" } }"#,
        ),
    ]);
    let texture = |id: &str| content.texture(id).map(|i| &content.textures[i as usize]);
    let framed = texture("test:framed").unwrap();
    assert_eq!(
        framed.connect,
        Some(Connect {
            pieces: ConnectPieces::Border(2),
            with: Vec::new(),
        })
    );
    let pieced = texture("test:pieced(any=test:grey)").unwrap();
    let connect = pieced.connect.as_ref().unwrap();
    assert_eq!(connect.pieces, ConnectPieces::Layers(pieced.layers.clone()));
    let pane = content.block("test:pane").unwrap();
    assert!(connect.with(BlockState(pane.first_state)));
    assert!(!connect.with(BlockState::AIR));
    assert_eq!(texture("test:a").unwrap().connect, None);

    for (id, message) in [
        ("both", "either `pieces` or a `border`"),
        ("neither", "either `pieces` or a `border`"),
        ("wide", "1 to 7 pixels, not 8"),
        ("moving", "can't have an `animation`"),
    ] {
        assert!(texture(&format!("test:{id}")).is_none(), "{id}");
        assert!(
            content
                .errors
                .iter()
                .any(|e| e.contains(&format!("{id}.json5")) && e.contains(message)),
            "{id}: {}",
            errors(&content)
        );
    }
    // A `with` matching nothing is reported, and the texture joins only
    // its own look.
    assert!(
        content
            .errors
            .iter()
            .any(|e| e.contains("nothing.json5") && e.contains("`with`")),
        "{}",
        errors(&content)
    );
    assert_eq!(
        texture("test:nothing")
            .unwrap()
            .connect
            .as_ref()
            .unwrap()
            .with,
        Vec::new()
    );
}

/// Each quarter's piece, from which of its neighbours it joins.
#[test]
fn a_quarter_picks_its_piece_from_its_neighbours() {
    use Piece::*;
    for (across, above, corner, piece) in [
        (false, false, false, Outer),
        (false, false, true, Outer),
        (true, false, false, Horizontal),
        (true, false, true, Horizontal),
        (false, true, false, Vertical),
        (false, true, true, Vertical),
        (true, true, false, Inner),
        (true, true, true, Middle),
    ] {
        assert_eq!(
            Piece::of(across, above, corner),
            piece,
            "{across} {above} {corner}"
        );
    }
}
