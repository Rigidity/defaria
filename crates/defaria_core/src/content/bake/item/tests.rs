use crate::content::{bake::test_util::*, test_mod as content};

/// An item with a block's id changes the block's item; other items are
/// new. Blocks can opt out of an item.
#[test]
fn items_extend_or_replace_block_items() {
    let content = content(&[
        (
            "blocks/thing.json5",
            r#"{ name: "Oak thing", model: "quad", textures: { all: "a" } }"#,
        ),
        (
            "blocks/plain.json5",
            r#"{ name: "Plain thing", model: "quad", textures: { all: "a" } }"#,
        ),
        ("items/plain.json5", r#"{ unique: true }"#),
        (
            "blocks/hidden.json5",
            r#"{ model: "quad", textures: { all: "a" }, item: false }"#,
        ),
        ("items/thing.json5", r#"{ name: "Special thing" }"#),
        ("items/seeds.json5", r#"{ texture: "b", block: "hidden" }"#),
    ]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let thing = content.default_item_info("test:thing").unwrap();
    assert_eq!(thing.name, "Special thing");
    assert!(!content.item("test:thing").unwrap().unique);
    assert_eq!(thing.block, content.default_state("test:thing"));
    // What an item file leaves out comes from the block.
    let plain = content.default_item_info("test:plain").unwrap();
    assert_eq!(plain.name, "Plain thing");
    assert!(content.item("test:plain").unwrap().unique);
    assert_eq!(plain.block, content.default_state("test:plain"));
    assert!(content.item("test:hidden").is_none());
    let seeds = content.default_item_info("test:seeds").unwrap();
    assert_eq!(seeds.name, "Seeds");
    assert_eq!(seeds.block, content.default_state("test:hidden"));
    assert_eq!(seeds.texture, content.texture("test:b"));
    assert_eq!(content.items.len(), 3);
}

/// Items have properties of their own, fill texture inputs from them,
/// and pass the ones a block shares on to the state they place.
#[test]
fn items_carry_their_property_values() {
    let content = materials(&[
        (
            "blocks/plank.json5",
            r##"{ properties: { wood: { materials: "#wood" } }, model: "quad", textures: { all: "a" } }"##,
        ),
        (
            "items/tool.json5",
            r##"{
                name: "{head} Tool",
                properties: { head: { materials: "#metal" }, wood: { materials: "#wood" } },
                texture: { texture: "ore", materials: { rock: "{wood}", ore: "{head}" } },
                block: "plank",
                unique: true,
            }"##,
        ),
    ]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let tool = content.item("test:tool").unwrap();
    assert_eq!(tool.state_count, 2);
    // Oak, not the default (birch comes first by id), so the value
    // has to reach the block.
    let oak = tool.state(&[("wood", "test:oak")]).unwrap();
    assert_ne!(oak, tool.default_state());
    let look = content.item_state(oak).unwrap();
    assert_eq!(look.name, "Iron Tool");
    assert_eq!(
        look.values,
        [
            ("head".into(), "test:iron".into()),
            ("wood".into(), "test:oak".into())
        ]
    );
    let plank = content.block("test:plank").unwrap();
    assert_ne!(look.block, Some(plank.default_state()));
    assert_eq!(look.block, plank.state(&[("wood", "test:oak")]));
    assert_eq!(
        look.texture,
        content.texture("test:ore(ore=test:iron,rock=test:oak)")
    );

    // An item offering a value the block doesn't have is a mistake.
    let content = materials(&[
        (
            "blocks/plank.json5",
            r##"{ properties: { wood: { materials: "birch" } }, model: "quad", textures: { all: "a" } }"##,
        ),
        (
            "items/tool.json5",
            r##"{ properties: { wood: { materials: "#wood" } }, block: "plank" }"##,
        ),
    ]);
    let all = errors(&content);
    assert!(
        all.contains("items/tool.json5")
            && all.contains("block `test:plank` has no `wood` value `test:oak`"),
        "{all}"
    );
    assert!(content.item("test:tool").is_none());
}

/// `item: true` puts a plain property in the block's item and
/// `item: false` leaves a material one out; the item places the block
/// with its values and the rest at their defaults.
#[test]
fn the_item_flag_picks_the_block_items_properties() {
    let content = materials(&[(
        "blocks/x.json5",
        r##"{
            properties: {
                color: { values: ["red", "blue"], item: true },
                wood: { materials: "#wood", item: false },
                rock: { materials: "#rock" },
            },
            model: "quad",
            textures: { all: "a" },
        }"##,
    )]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let block = content.block("test:x").unwrap();
    let item = content.item("test:x").unwrap();
    let names: Vec<&str> = item.properties.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["color", "rock"]);
    assert_eq!(item.state_count, 2);
    let blue = item.state(&[("color", "blue")]).unwrap();
    assert_eq!(
        content.item_state(blue).unwrap().block,
        block.state(&[("color", "blue")])
    );
}

/// A block's item file fills `{property}` in its name and texture from
/// each item state's values.
#[test]
fn a_block_items_file_fills_in_its_values() {
    let content = materials(&[
        (
            "blocks/log.json5",
            r##"{ properties: { wood: { materials: "#wood" } }, model: "quad", textures: { all: "a" } }"##,
        ),
        (
            "items/log.json5",
            r##"{ name: "{wood} Thing", texture: { texture: "bark", materials: { wood: "{wood}" } } }"##,
        ),
    ]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let item = content.item("test:log").unwrap();
    let oak = content
        .item_state(item.state(&[("wood", "test:oak")]).unwrap())
        .unwrap();
    assert_eq!(oak.name, "Oak Thing");
    assert_eq!(oak.texture, content.texture("test:bark(wood=test:oak)"));
    assert_eq!(
        content.textures[oak.texture.unwrap() as usize].template,
        "test:bark"
    );
}

/// An item's variants change the name and icon of the states their
/// `when` matches, by tag; the others keep the item's own, and a later
/// variant wins.
#[test]
fn item_variants_change_matching_states() {
    let content = materials(&[(
        "items/tool.json5",
        r##"{
            name: "{head} Tool",
            properties: { head: { materials: ["#metal", "#rock"], default: "iron" } },
            texture: { texture: "bark", materials: { wood: "{head}" } },
            variants: [
                {
                    when: { head: "#rock" },
                    texture: { texture: "ore", materials: { rock: "{head}", ore: "{head}" } },
                },
                { when: { head: "rock" }, name: "Rough {head} Tool" },
                // Matches too, after the others, so it wins.
                {
                    when: { head: "#rock" },
                    name: "Rocky {head} Tool",
                    texture: { texture: "ore", materials: { rock: "{head}", ore: "iron" } },
                },
            ],
        }"##,
    )]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let tool = content.item("test:tool").unwrap();
    assert_eq!(tool.state_count, 2);
    let state = |head: &str| {
        content
            .item_state(tool.state(&[("head", head)]).unwrap())
            .unwrap()
    };
    let iron = state("test:iron");
    assert_eq!(iron.name, "Iron Tool");
    assert_eq!(iron.texture, content.texture("test:bark(wood=test:iron)"));
    let rock = state("test:rock");
    assert_eq!(rock.name, "Rocky Rock Tool");
    assert_eq!(
        rock.texture,
        content.texture("test:ore(ore=test:iron,rock=test:rock)")
    );
    // Only the tiles states use are made: not the first rock variant's
    // (which the last replaced), nor the rock look for the metal head.
    assert!(
        content
            .texture("test:ore(ore=test:rock,rock=test:rock)")
            .is_none()
    );
    assert!(
        content
            .texture("test:ore(ore=test:iron,rock=test:iron)")
            .is_none()
    );
}

/// A block's item file takes variants too, over the item's properties,
/// and a variant naming a property the item hasn't got is an error.
#[test]
fn item_variants_work_on_block_items_and_report_mistakes() {
    let content = materials(&[
        (
            "blocks/log.json5",
            r##"{ properties: { wood: { materials: "#wood" } }, model: "quad", textures: { all: "a" } }"##,
        ),
        (
            "items/log.json5",
            r##"{ variants: [{
                when: { wood: "#pale" },
                name: "Pale {wood} Log",
                texture: { texture: "bark", materials: { wood: "{wood}" } },
            }] }"##,
        ),
    ]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let item = content.item("test:log").unwrap();
    let name = |wood: &str| {
        &content
            .item_state(item.state(&[("wood", wood)]).unwrap())
            .unwrap()
            .name
    };
    assert_eq!(name("test:birch"), "Pale Birch Log");
    assert_eq!(name("test:oak"), "Log");
    let texture = |wood: &str| {
        content
            .item_state(item.state(&[("wood", wood)]).unwrap())
            .unwrap()
            .texture
    };
    assert_eq!(
        texture("test:birch"),
        content.texture("test:bark(wood=test:birch)")
    );
    // Oak's icon is still the block, drawn in 3D.
    assert_eq!(texture("test:oak"), None);

    let content = materials(&[(
        "items/tool.json5",
        r##"{
            properties: { head: { materials: "#metal" } },
            variants: [{ when: { handle: "#wood" }, name: "x" }],
        }"##,
    )]);
    let all = errors(&content);
    assert!(
        all.contains("items/tool.json5") && all.contains("variant 1: no property `handle`"),
        "{all}"
    );
    assert!(content.item("test:tool").is_none());
}

/// A tool's damage, level and durability are its stats, worked out per
/// state; it may be of several kinds. Mistakes are reported.
#[test]
fn tools() {
    let content = content(&[
        (
            "items/pick.json5",
            r#"{ texture: "a", unique: true, tool: { kind: "pickaxe", damage: 3, level: 2, interval: 0.4,
                 durability: 100, wear: 0.5 } }"#,
        ),
        (
            "blocks/placed.json5",
            r#"{ model: "quad", textures: { all: "a" }, stats: { tool_interval: 0.3 } }"#,
        ),
        (
            "items/multi.json5",
            r#"{ texture: "a", block: "placed", tool: { kind: ["pickaxe", "shovel"], damage: 1.5 } }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let tool = |id| content.tool(content.default_item(id).unwrap()).unwrap();
    let pick = tool("test:pick");
    assert!(pick.is("pickaxe") && !pick.is("shovel"));
    assert_eq!((pick.damage, pick.level, pick.interval), (3.0, 2.0, 0.4));
    let each = crate::durability::WEAR_PER_USE;
    assert_eq!((pick.durability, pick.wear), (Some(100 * each), each / 2));
    let multi = tool("test:multi");
    assert!(multi.is("pickaxe") && multi.is("shovel") && !multi.is("axe"));
    // Even a stat on the placed block can't override the hand default.
    let hand = content.player_rules().hand.interval;
    assert_eq!((multi.level, multi.interval), (0.0, hand));
    assert_eq!((multi.durability, multi.wear), (None, each));

    for (tool, error) in [
        (
            r#"kind: "pickaxe", damage: 0"#,
            "`tool.damage` must be more than 0, not 0",
        ),
        (
            r#"kind: "hand", damage: 1"#,
            "`tool.kind` can't be `hand` here: leave out `tool`",
        ),
        (
            r#"kind: "pickaxe", damage: 1, interval: { materials: { head: 1 } }"#,
            "`tool.interval` averages stat `tool_interval`, which no material has",
        ),
        (r#"kind: [], damage: 1"#, "`tool.kind` lists no kinds"),
        (
            r#"kind: "pickaxe", damage: 1, interval: 0"#,
            "`tool.interval` must be 0.05 to 5 seconds, not 0",
        ),
        (
            r#"kind: "pickaxe", damage: 1, wear: -1"#,
            "`tool.wear` must be a number of at least 0, not -1",
        ),
        (
            r#"kind: "pickaxe", damage: { materials: { head: 1 } }"#,
            "`tool.damage` averages stat `tool_damage`, which no material has",
        ),
    ] {
        let text = format!(
            r#"{{ texture: "a", properties: {{ head: {{ materials: ["grey"] }} }}, tool: {{ {tool} }} }}"#
        );
        let bad = crate::content::test_mod(&[("items/bad.json5", &text)]);
        assert!(
            bad.errors.iter().any(|e| e.ends_with(error)),
            "{text}: {}",
            errors(&bad)
        );
    }
    for name in ["tool_damage", "tool_interval"] {
        let text = format!(
            r#"{{ texture: "a", stats: {{ {name}: 2 }}, tool: {{ kind: "pickaxe", damage: 1 }} }}"#
        );
        let bad = crate::content::test_mod(&[("items/bad.json5", &text)]);
        let error = format!("`stats.{name}` is the tool's: set it in `tool`");
        assert!(errors(&bad).contains(&error), "{}", errors(&bad));
    }
}

/// Properties have display names (their `name`, or their own in title
/// case), and blocks and items descriptions, filled in from property
/// values, line by line; a block's item takes its block's unless it has
/// its own. The tooltip is the name, each value the name doesn't already
/// give (no material left out), then the description.
#[test]
fn tooltips_have_properties_and_descriptions() {
    let content = content(&[
        (
            "materials/oak.json5",
            r##"{ name: "Oak", description: "Sturdy.", palette: ["#000000", "#ffffff"], hardness: 1, weight: 1 }"##,
        ),
        (
            "items/tool.json5",
            r#"{
                name: "{head_part} Tool",
                description: "Has a head of {head_part}. {head_part.description}",
                texture: "a",
                properties: {
                    head_part: { materials: ["grey", "oak"] },
                    trim: { name: "Edging", materials: ["oak"], optional: true },
                    finish: ["matte", "glossy_coat"],
                },
            }"#,
        ),
        (
            "blocks/plank.json5",
            r#"{ model: "quad", textures: { all: "a" }, description: "Flat.\nVery flat." }"#,
        ),
        (
            "blocks/sign.json5",
            r#"{ model: "quad", textures: { all: "a" }, description: "Says things." }"#,
        ),
        ("items/sign.json5", r#"{ description: "Says more." }"#),
        (
            "blocks/log.json5",
            r#"{ name: "{wood} Log", model: "quad", textures: { all: "a" },
                 properties: { wood: { materials: ["oak"] } } }"#,
        ),
        ("items/log.json5", r#"{ name: "Firewood" }"#),
    ]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let tool = content.item("test:tool").unwrap();
    let oak = tool
        .state(&[
            ("head_part", "test:oak"),
            ("trim", "test:oak"),
            ("finish", "glossy_coat"),
        ])
        .unwrap();
    assert_eq!(
        content.item_tooltip(oak).unwrap(),
        "Oak Tool\nFinish: Glossy coat\nEdging: Oak\nHas a head of Oak. Sturdy.",
        "the name gives the head"
    );
    let plain = tool.default_state();
    assert_eq!(
        content.item_tooltip(plain).unwrap(),
        "Grey Tool\nFinish: Matte\nHas a head of Grey.",
        "no trim, no line"
    );
    let plank = content.default_item("test:plank").unwrap();
    assert_eq!(
        content.item_tooltip(plank).unwrap(),
        "Plank\nFlat.\nVery flat."
    );
    let sign = content.default_item("test:sign").unwrap();
    assert_eq!(content.item_tooltip(sign).unwrap(), "Sign\nSays more.");
    // The item's own name doesn't give the wood, as the block's would.
    let log = content.default_item("test:log").unwrap();
    assert_eq!(content.item_tooltip(log).unwrap(), "Firewood\nWood: Oak");
    // A block's own name fills in its rock, so its item doesn't list it.
    let stone = crate::content::fixture()
        .default_item("fixture:stone")
        .unwrap();
    assert_eq!(
        crate::content::fixture().item_tooltip(stone).unwrap(),
        "Stone"
    );
    let bad = crate::content::test_mod(&[(
        "items/bad.json5",
        r#"{ texture: "a", description: "Runs along {axis}." }"#,
    )]);
    assert!(
        bad.errors
            .iter()
            .any(|e| e.ends_with("which isn't a property the item has")),
        "{}",
        errors(&bad)
    );
    let bad = crate::content::test_mod(&[(
        "items/bad.json5",
        r#"{ texture: "a", description: "Runs {axis" }"#,
    )]);
    assert!(
        bad.errors
            .iter()
            .any(|e| e.ends_with("`description`: `Runs {axis` has a `{` with no `}`")),
        "{}",
        errors(&bad)
    );
}

/// A unique item's copies start with its `data`; any other item's can't
/// have any.
#[test]
fn only_unique_items_have_data() {
    let content = content(&[
        (
            "items/journal.json5",
            r#"{ texture: "a", unique: true, data: { pages: 2, title: "Notes" } }"#,
        ),
        (
            "items/pebble.json5",
            r#"{ texture: "a", data: { pages: 2 } }"#,
        ),
    ]);
    let all = errors(&content);
    assert!(all.contains("`data` is for unique items"), "{all}");
    let journal = content.item("test:journal").unwrap();
    assert_eq!(
        journal.data["pages"],
        crate::block_entity::Value::Int(2),
        "{:?}",
        journal.data
    );
}

/// An item's `bar` shows a number its `data` starts with, called what the
/// number is unless it says.
#[test]
fn an_items_bar_is_for_a_number_in_its_data() {
    let with = |item: &str| {
        content(&[(
            "items/lamp.json5",
            &format!(
                r#"{{ texture: "a", unique: true, data: {{ charge_left: 2.5, on: true }}, {item} }}"#
            ),
        )])
    };
    let lamp = with(r##"bar: { data: "charge_left", max: 5, color: "#ffffff" }"##);
    assert!(lamp.errors.is_empty(), "{}", errors(&lamp));
    let bar = lamp.item("test:lamp").unwrap().bar.as_ref().unwrap();
    assert_eq!(
        (&*bar.data, &*bar.name, bar.max),
        ("charge_left", "Charge left", 5.0)
    );
    let lamp = with(r##"bar: { data: "charge_left", name: "Power", max: 5, color: "#ffffff" }"##);
    let bar = lamp.item("test:lamp").unwrap().bar.as_ref().unwrap();
    assert_eq!(bar.name, "Power");

    for (bar, error) in [
        (
            r##"{ data: "power", max: 5, color: "#ffffff" }"##,
            "`bar.data`: there's no `power` in the item's `data`",
        ),
        (
            r##"{ data: "on", max: 5, color: "#ffffff" }"##,
            "`bar.data`: `on` in `data` isn't a number",
        ),
        (
            r##"{ data: "charge_left", max: 0, color: "#ffffff" }"##,
            "`bar.max` must be more than 0, not 0",
        ),
        (
            r#"{ data: "charge_left", max: 5, color: "red" }"#,
            "`bar.color`: `red` isn't a hex color",
        ),
    ] {
        let bad = with(&format!("bar: {bar}"));
        let all = errors(&bad);
        assert!(all.contains(error), "{bar}: {all}");
        assert!(bad.item("test:lamp").is_none());
    }
}

/// An item says whether its icon is turned over in hand, a block's own
/// item too; left out, it isn't.
#[test]
fn items_say_whether_theyre_turned_over_in_hand() {
    let content = content(&[
        ("items/axe.json5", r#"{ texture: "a", flip_in_hand: true }"#),
        ("items/pick.json5", r#"{ texture: "a" }"#),
        (
            "blocks/sign.json5",
            r#"{ model: "quad", textures: { all: "a" } }"#,
        ),
        (
            "items/sign.json5",
            r#"{ texture: "b", flip_in_hand: true }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let flipped =
        ["axe", "pick", "sign"].map(|id| content.item(&format!("test:{id}")).unwrap().flip_in_hand);
    assert_eq!(flipped, [true, false, true]);
}

/// What places a block stands upright in hand, and other items don't,
/// unless their files say otherwise.
#[test]
fn items_say_whether_they_stand_upright_in_hand() {
    let content = content(&[
        ("items/pick.json5", r#"{ texture: "a" }"#),
        (
            "items/bucket.json5",
            r#"{ texture: "a", upright_in_hand: true }"#,
        ),
        (
            "blocks/torch.json5",
            r#"{ model: "quad", textures: { all: "a" } }"#,
        ),
        ("items/torch.json5", r#"{ texture: "b" }"#),
        (
            "blocks/lever.json5",
            r#"{ model: "quad", textures: { all: "a" } }"#,
        ),
        (
            "items/lever.json5",
            r#"{ texture: "b", upright_in_hand: false }"#,
        ),
        ("items/seeds.json5", r#"{ texture: "b", block: "torch" }"#),
    ]);
    assert!(content.errors.is_empty(), "{}", errors(&content));
    let upright = ["pick", "bucket", "torch", "lever", "seeds"].map(|id| {
        let item = content.item(&format!("test:{id}")).unwrap();
        item.upright_in_hand
    });
    assert_eq!(upright, [false, true, true, false, true]);
}

#[test]
fn tool_intervals_follow_heads_and_bits_independently_of_damage() {
    let made = content(&[
        (
            "materials/fast.json5",
            r##"{ palette: ["#000000", "#ffffff"], hardness: 1, weight: 1, stats: { tool_interval: 0.05 } }"##,
        ),
        (
            "materials/slow.json5",
            r##"{ palette: ["#000000", "#ffffff"], hardness: 1, weight: 1, stats: { tool_interval: 5 } }"##,
        ),
        (
            "items/pick.json5",
            r#"{ texture: "a", properties: { head: { materials: ["fast", "slow", "grey"] } },
            tool: { kind: "pickaxe", damage: 2, interval: { materials: { head: 1 }, default: 0.4 } } }"#,
        ),
        (
            "items/drill.json5",
            r#"{ texture: "a", properties: { bit: { materials: ["fast", "slow", "grey"] } },
            tool: { kind: "pickaxe", steady: true, damage: 2, interval: { materials: { bit: 1 }, default: 0.4 } } }"#,
        ),
    ]);
    assert!(made.errors.is_empty(), "{}", errors(&made));
    for (id, part) in [("test:pick", "head"), ("test:drill", "bit")] {
        let item = made.item(id).unwrap();
        for (material, seconds) in [("test:fast", 0.05), ("test:slow", 5.0), ("test:grey", 0.4)] {
            let state = item.state(&[(part, material)]).unwrap();
            let tool = made.tool(state).unwrap();
            assert_eq!((tool.damage, tool.interval), (2.0, seconds));
            let pace = crate::tool_heat::pace(&made, Some(state), None, false).unwrap();
            assert_eq!(pace.seconds, seconds);
        }
    }
}

#[test]
fn a_bad_interval_in_one_state_rejects_the_tool() {
    for stat in ["0.02", "3", "3e38"] {
        let bad = content(&[
            (
                "materials/fast.json5",
                &format!(
                    r##"{{ palette: ["#000000", "#ffffff"], hardness: 1, weight: 1, stats: {{ tool_interval: {stat} }} }}"##
                ),
            ),
            (
                "items/drill.json5",
                r#"{ texture: "a", properties: { bit: { materials: ["grey", "fast"] } },
            tool: { kind: "pickaxe", damage: 1, interval: { materials: { bit: 1 }, base: 2, default: 1 } } }"#,
            ),
        ]);
        assert!(bad.item("test:drill").is_none());
        assert!(
            errors(&bad).contains("state bit=test:fast: `tool.interval` must be 0.05 to 5 seconds"),
            "{}",
            errors(&bad)
        );
    }
}
