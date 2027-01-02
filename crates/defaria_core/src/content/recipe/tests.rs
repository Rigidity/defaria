use super::*;
use crate::{
    content::{
        MODS_DIR, NONE, assets_dir, fixture,
        load::{ModFiles, read_mods},
    },
    testing::test_mods,
};

/// The fixture and mod `test`, with `files`.
fn with(files: &[(&str, &str)]) -> Content {
    Content::from_mods(test_mods(files))
}

/// The errors loading `recipe` as `recipes/r.json5` gives.
fn errors(recipe: &str) -> String {
    with(&[("recipes/r.json5", recipe)]).errors.join("\n")
}

fn item(content: &Content, id: &str, values: &[(&str, &str)]) -> ItemState {
    content.item(id).unwrap().state(values).unwrap()
}

/// One file smelts every ore that has an ingot into it, whatever rock it's
/// in: coal, an ore with no ingot, makes no recipe.
#[test]
fn a_templated_recipe_smelts_each_ore_into_its_ingot() {
    let content = fixture();
    let ids: Vec<&str> = content
        .recipes_of(&["smelting".into()])
        .map(|recipe| recipe.id.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "fixture:smelt_ore[ore=fixture:copper]",
            "fixture:smelt_ore[ore=fixture:gold]",
            "fixture:smelt_ore[ore=fixture:iron]",
            "fixture:smelt_sand",
        ]
    );
    let iron = content
        .recipe("fixture:smelt_ore[ore=fixture:iron]")
        .unwrap();
    let ore =
        |rock: &str, ore: &str| item(content, "fixture:stone", &[("rock", rock), ("ore", ore)]);
    assert!(iron.inputs[0].takes(ore("fixture:granite", "fixture:iron")));
    assert!(iron.inputs[0].takes(ore("fixture:stone", "fixture:iron")));
    assert!(!iron.inputs[0].takes(ore("fixture:stone", "fixture:copper")));
    assert!(!iron.inputs[0].takes(ore("fixture:stone", NONE)));
    assert_eq!(
        iron.outputs,
        [RecipeOutput::Item(ItemOutput::exactly(
            item(content, "fixture:ingot", &[("metal", "fixture:iron")]),
            1
        ))]
    );
    assert_eq!(
        content.item_name(item(content, "fixture:ingot", &[("metal", "fixture:gold")])),
        Some("Gold Ingot")
    );
    assert_eq!((iron.uses(), iron.ticks), (2000, 80));
    assert!(
        content
            .recipe("fixture:smelt_ore[ore=fixture:coal]")
            .is_none()
    );
}

/// Fluids are counted in thousandths of a block, and a generator's recipe
/// makes energy.
#[test]
fn recipes_take_fluids_and_make_energy() {
    let content = fixture();
    let lava = content.recipe("fixture:burn_lava").unwrap();
    assert_eq!(
        lava.inputs,
        [RecipeInput::Fluid {
            fluid: "fixture:lava".into(),
            amount: 100,
        }]
    );
    assert_eq!((lava.uses(), lava.generates(), lava.ticks), (0, 20000, 400));
    // A log of any wood, any way up.
    let log = content.recipe("fixture:burn_log").unwrap();
    let logs = content.item("fixture:log").unwrap();
    for offset in 0..logs.state_count {
        assert!(log.inputs[0].takes(ItemState(logs.first_state + offset)));
    }
}

/// A tick's share of an amount: the ticks add up to it exactly.
#[test]
fn shares_add_up_to_the_whole() {
    for (total, ticks) in [(0, 1), (2000, 80), (7, 3), (1, 20), (40000, 800), (5, 1)] {
        let sum: u64 = (0..ticks).map(|t| share(total, t, ticks)).sum();
        assert_eq!(sum, total, "{total} over {ticks}");
    }
    assert_eq!(share(2000, 0, 80), 25);
}

/// Turning iron into iron changes nothing, so a material that does makes no
/// recipe, and it's an error if they all do; but making more of what it
/// takes is one.
#[test]
fn a_recipe_that_only_gives_back_what_it_takes_is_none() {
    let recipe = |materials: &str, makes: &str, count: u32| {
        let text = format!(
            r##"{{
                tags: "pressing",
                {materials}
                inputs: [
                    {{ item: "fixture:ingot", when: {{ metal: "fixture:iron" }}, count: 2 }},
                    {{ item: "fixture:planks", when: {{ wood: "fixture:oak" }} }},
                ],
                outputs: [{{ item: "fixture:ingot", properties: {{ metal: "{makes}" }}, count: {count} }}],
                time: 1,
            }}"##
        );
        let content = with(&[("recipes/turn.json5", &text)]);
        let ids: Vec<String> = (content.recipes_of(&["pressing".into()]))
            .map(|r| r.id.clone())
            .collect();
        (ids, content.errors)
    };
    let to = r##"materials: { to: ["fixture:gold", "fixture:iron"] },"##;
    let (ids, errors) = recipe(to, "{to}", 2);
    assert_eq!(ids, ["test:turn[to=fixture:gold]"]);
    assert!(errors.is_empty(), "{errors:#?}");
    let (ids, errors) = recipe(to, "{to}", 3);
    assert_eq!(ids.len(), 2, "{errors:#?}");
    let iron = r#"materials: { to: ["fixture:iron"] },"#;
    let (ids, errors) = recipe(iron, "{to}", 2);
    assert!(ids.is_empty());
    let why = "it only gives back what it takes";
    assert!(errors.iter().any(|e| e.contains(why)), "{errors:#?}");
}

/// What a templated recipe `r` of the test mods' makes, its combination of
/// iron (or the first material listed), if it isn't skipped.
fn kept(tags: &str, rest: &str) -> bool {
    let text = format!(
        r##"{{ tags: "{tags}", time: 1, materials: {{ to: ["fixture:gold", "fixture:iron"] }}, {rest} }}"##
    );
    let content = with(&[("recipes/r.json5", &text)]);
    let made = content.recipe("test:r[to=fixture:iron]").is_some();
    let other = content.recipe("test:r[to=fixture:gold]").is_some();
    assert!(other, "{rest}: {:#?}", content.errors);
    made
}

/// All that a recipe gives of an item counts against all it takes of it: one
/// that may give more than it takes isn't one that gives back what it takes.
#[test]
fn what_a_recipe_gives_back_is_added_up() {
    let iron = r#"{ item: "fixture:ingot", when: { metal: "fixture:iron" } }"#;
    let to = r#"item: "fixture:ingot", properties: { metal: "{to}" }"#;
    let makes = |inputs: &str, outputs: &str| {
        kept(
            "pressing",
            &format!("inputs: [{inputs}], outputs: [{outputs}]"),
        )
    };
    let (one, maybe) = (format!("{{ {to} }}"), format!("{{ {to}, chance: 0.5 }}"));
    assert!(!makes(iron, &one));
    assert!(makes(iron, &format!("{one}, {maybe}")));
    assert!(makes(iron, &format!("{one}, {one}")));
    let two = r#"{ item: "fixture:ingot", when: { metal: "fixture:iron" }, count: 2 }"#;
    assert!(!makes(two, &format!("{one}, {maybe}")));
    assert!(!makes(two, &format!("{one}, {one}")));
    assert!(!makes(&format!("{iron}, {iron}"), &format!("{one}, {one}")));
}

/// What a recipe keeps isn't taken, so giving another like it makes one more.
#[test]
fn a_recipe_that_copies_what_it_keeps_is_one() {
    let inputs = |keep: bool| {
        format!(
            r#"inputs: [
                {{ item: "fixture:ingot", when: {{ metal: "fixture:iron" }}, keep: {keep} }},
                {{ item: "fixture:planks", when: {{ wood: "fixture:oak" }} }},
            ],
            outputs: [{{ item: "fixture:ingot", properties: {{ metal: "{{to}}" }} }}]"#
        )
    };
    assert!(kept("hand", &inputs(true)));
    assert!(!kept("hand", &inputs(false)));
}

/// A machine can make a worn tool new again: the copy it gives isn't the
/// one it took.
#[test]
fn a_recipe_that_gives_a_new_copy_of_a_tool_is_one() {
    assert!(kept(
        "pressing",
        r#"inputs: [
               { item: "fixture:pickaxe", when: { head: "fixture:iron", handle: "fixture:oak" } },
           ],
           outputs: [
               { item: "fixture:pickaxe", properties: { head: "{to}", handle: "fixture:oak" } },
           ]"#
    ));
}

/// A recipe's materials can be listed, and a combination that names no
/// state is skipped while the rest load.
#[test]
fn materials_can_be_listed_and_missing_combinations_skipped() {
    let content = with(&[(
        "recipes/press.json5",
        r##"{
            tags: "pressing",
            materials: { metal: ["fixture:iron", "fixture:coal"], wood: "#wood" },
            inputs: [
                { item: "fixture:ingot", when: { metal: "{metal}" }, count: 2 },
                { item: "fixture:planks", when: { wood: "{wood}" } },
            ],
            outputs: [{ item: "fixture:ingot", properties: { metal: "{metal}" }, count: 3 }],
            time: 1,
        }"##,
    )]);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let ids: Vec<&str> = content
        .recipes_of(&["pressing".into()])
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "test:press[metal=fixture:iron,wood=fixture:birch]",
            "test:press[metal=fixture:iron,wood=fixture:oak]",
            "test:press[metal=fixture:iron,wood=fixture:spruce]",
        ]
    );
    let recipe = &content.recipe(ids[1]).unwrap();
    let RecipeInput::Item { items, count, .. } = &recipe.inputs[1] else {
        panic!()
    };
    assert_eq!(
        (items.as_slice(), *count),
        (
            &[item(&content, "fixture:planks", &[("wood", "fixture:oak")])][..],
            1
        )
    );
    assert_eq!(recipe.ticks, 20);
}

#[test]
fn bad_recipes_are_errors() {
    let cases = [
        (
            r#"{ tags: "s", inputs: [], time: 1 }"#,
            "at least one input",
        ),
        (
            r#"{ tags: "s", inputs: [{ item: "fixture:glass" }], time: 0 }"#,
            "must be over 0",
        ),
        (
            r#"{ tags: "S", inputs: [{ item: "fixture:glass" }], time: 1 }"#,
            "recipe tag",
        ),
        (
            r#"{ tags: [], inputs: [{ item: "fixture:glass" }], time: 1 }"#,
            "at least one tag",
        ),
        (
            r#"{ tags: "s", inputs: [{ item: "fixture:glass" }, { energy: 0 }], time: 1 }"#,
            "`energy` is 0",
        ),
        (
            r#"{ tags: "s", inputs: [{ energy: 5, count: 2 }], time: 1 }"#,
            "a number of joules on its own",
        ),
        (
            r#"{ tags: "hand", inputs: [{ fluid: "fixture:water", amount: 1 }], outputs: [{ item: "fixture:glass" }], time: 1 }"#,
            "takes and gives only items",
        ),
        (
            r#"{ tags: ["s", "hand"], inputs: [{ item: "fixture:glass" }, { energy: 5 }], outputs: [{ item: "fixture:glass" }], time: 1 }"#,
            "takes and gives only items",
        ),
        (
            r#"{ tags: "hand", inputs: [{ item: "fixture:glass" }], time: 1 }"#,
            "gives at least one item",
        ),
        (
            r#"{ tags: "s", inputs: [{ item: "nope" }], time: 1 }"#,
            "input 1: no item `test:nope`",
        ),
        (
            r#"{ tags: "s", inputs: [{ item: "fixture:glass", fluid: "fixture:water" }], time: 1 }"#,
            "an `item`, a `fluid` or `energy`",
        ),
        (
            r#"{ tags: "s", inputs: [{ fluid: "fixture:stone", amount: 1 }], time: 1 }"#,
            "`fixture:stone` isn't a fluid",
        ),
        (
            r#"{ tags: "s", inputs: [{ fluid: "fixture:water" }], time: 1 }"#,
            "needs an `amount`",
        ),
        (
            r#"{ tags: "s", inputs: [{ item: "fixture:glass", count: 101 }], time: 1 }"#,
            "`count` is 101",
        ),
        (
            r#"{ tags: "s", inputs: [{ item: "fixture:log", when: { colour: "red" } }], time: 1 }"#,
            "no property `colour`",
        ),
        (
            r#"{ tags: "s", inputs: [{ item: "fixture:glass" }], outputs: [{ energy: 0 }], time: 1 }"#,
            "`energy` is 0",
        ),
        (
            r#"{ tags: "s", inputs: [{ item: "fixture:glass" }], outputs: [{ item: "fixture:ingot", properties: { metal: "fixture:oak" } }], time: 1 }"#,
            "output 1: item `fixture:ingot` has no `metal` of `fixture:oak`",
        ),
        (
            r#"{ tags: "s", inputs: [{ item: "fixture:{x}" }], time: 1 }"#,
            "isn't one of the recipe's `materials`",
        ),
        (
            r##"{ tags: "s", materials: { m: "#rock" }, inputs: [{ item: "fixture:ingot", when: { metal: "{m}" } }], time: 1 }"##,
            "no combination of its materials makes a recipe",
        ),
        (
            r##"{ tags: "s", materials: { m: "#nothing" }, inputs: [{ item: "fixture:glass" }], time: 1 }"##,
            "names no materials",
        ),
        (
            r#"{ tags: "s", inputs: [{ item: "fixture:glass" }], time: 1, speed: 2 }"#,
            "unknown field",
        ),
    ];
    for (recipe, error) in cases {
        let errors = errors(recipe);
        assert!(errors.contains(error), "{recipe}: {errors}");
    }
}

/// A machine's `recipes` finds its input and output slot groups and tanks
/// by name, or by being called `input` and `output`.
#[test]
fn machines_find_their_recipe_slots_and_tanks() {
    let content = fixture();
    let furnace = content
        .machine(content.default_state("fixture:electric_furnace").unwrap())
        .unwrap();
    let recipes = furnace.recipes.as_ref().unwrap();
    assert_eq!(recipes.tags, ["smelting"]);
    assert_eq!(recipes.input_slots, [furnace.slot_group("input").unwrap()]);
    assert_eq!(
        recipes.output_slots,
        [furnace.slot_group("output").unwrap()]
    );
    assert!(recipes.input_tanks.is_empty() && recipes.output_tanks.is_empty());
    let generator = content
        .machine(
            content
                .default_state("fixture:combustion_generator")
                .unwrap(),
        )
        .unwrap();
    let recipes = generator.recipes.as_ref().unwrap();
    assert_eq!(
        (
            recipes.input_slots.as_slice(),
            recipes.input_tanks.as_slice()
        ),
        (&[0][..], &[0][..])
    );
    assert!(recipes.output_slots.is_empty() && recipes.output_tanks.is_empty());
}

/// A recipe machine's input groups take only what one of its type's
/// recipes takes; its other groups, and other machines', take anything.
#[test]
fn input_groups_take_only_what_a_recipe_takes() {
    let content = fixture();
    let furnace = content
        .machine(content.default_state("fixture:electric_furnace").unwrap())
        .unwrap();
    let (input, output) = (
        furnace.slot_group("input").unwrap(),
        furnace.slot_group("output").unwrap(),
    );
    let iron_ore = item(content, "fixture:stone", &[("ore", "fixture:iron")]);
    let sand = item(content, "fixture:soil", &[("soil", "fixture:sand")]);
    let glass = content.default_item("fixture:glass").unwrap();
    let coal_ore = item(content, "fixture:stone", &[("ore", "fixture:coal")]);
    assert!(content.slot_group_takes(furnace, input, iron_ore));
    assert!(content.slot_group_takes(furnace, input, sand));
    assert!(!content.slot_group_takes(furnace, input, glass));
    // Coal ore has no ingot to smelt into; it burns in a generator.
    assert!(!content.slot_group_takes(furnace, input, coal_ore));
    assert!(content.recipes_take(&["combustion".into()], coal_ore));
    assert!(content.slot_group_takes(furnace, output, glass));
    let crate_box = content
        .machine(content.default_state("fixture:crate").unwrap())
        .unwrap();
    assert!(content.slot_group_takes(crate_box, 0, glass));
}

#[test]
fn bad_recipe_machines_are_errors() {
    let block = |machine: &str| {
        let text = format!(
            r#"{{ model: "fixture:cube", textures: {{ all: "fixture:machine_side" }}, machine: {machine} }}"#
        );
        with(&[("blocks/m.json5", &text)]).errors.join("\n")
    };
    let errors = block(r#"{ slots: { input: 1 }, recipes: { tags: "s", inputs: ["nope"] } }"#);
    assert!(
        errors.contains("names `nope`, which isn't one of its slot groups or tanks"),
        "{errors}"
    );
    let errors = block(
        r#"{ slots: { input: 1, output: 1 }, recipes: { tags: "s", inputs: ["input", "input"] } }"#,
    );
    assert!(
        errors.contains("machine `recipes` names `input` twice"),
        "{errors}"
    );
    let errors = block(r#"{ energy: { capacity: 10, use: 5 }, recipes: "s" }"#);
    assert!(errors.contains("leave out `energy.use`"), "{errors}");
    let errors = block(r#"{ recipes: { tags: "s", tier: 2 } }"#);
    assert!(errors.contains("unknown field"), "{errors}");
}

/// Recipe machines that can never run are errors once everything has
/// loaded, naming the block and the recipes; one that can run some of its
/// type's recipes only gets a warning, and the fixture has none.
#[test]
fn recipe_machines_that_cant_run_are_errors() {
    assert_eq!(check_recipe_machines(fixture()), (vec![], vec![]));
    let block = |machine: &str, recipe: &str| {
        let text = format!(
            r#"{{ model: "fixture:cube", textures: {{ all: "fixture:machine_side" }}, machine: {machine} }}"#
        );
        let content = with(&[("blocks/m.json5", &text), ("recipes/r.json5", recipe)]);
        let (_, warnings) = check_recipe_machines(&content);
        (content.errors.join("\n"), warnings.join("\n"))
    };
    let ore = r#"{ tags: "smelting", inputs: [{ item: "fixture:planks" }, { energy: 100 }], outputs: [{ item: "fixture:glass" }], time: 1 }"#;
    // No recipes of its type at all.
    let (errors, _) = block(r#"{ slots: { input: 1 }, recipes: "nothing" }"#, ore);
    assert!(
        errors.contains("block `test:m` runs `nothing` recipes, and there are none"),
        "{errors}"
    );
    // No input slots, no output slots, no energy buffer: it can run none
    // of the smelting recipes, the fixture's or the test's.
    let (errors, _) = block(
        r#"{ tanks: { input: { capacity: 1 } }, recipes: "smelting" }"#,
        ore,
    );
    assert!(
        errors.contains("block `test:m` can't run any of its `smelting` recipes"),
        "{errors}"
    );
    assert!(
        errors.contains("`test:r` takes items, and the machine has no input slot group"),
        "{errors}"
    );
    let (errors, _) = block(r#"{ slots: { input: 1 }, recipes: "smelting" }"#, ore);
    assert!(
        errors.contains("gives items, and the machine has no output slot group"),
        "{errors}"
    );
    let (errors, _) = block(
        r#"{ slots: { input: 1, output: 1 }, recipes: "smelting" }"#,
        ore,
    );
    assert!(
        errors.contains("uses energy, and the machine has no energy buffer"),
        "{errors}"
    );
    // A generator making more in a tick than its buffer holds.
    let burn = r#"{ tags: "burning", inputs: [{ item: "fixture:planks" }], outputs: [{ energy: 1000 }], time: 1 }"#;
    let (errors, _) = block(
        r#"{ energy: { capacity: 10, max_out: 10 }, slots: { input: 1 }, recipes: "burning" }"#,
        burn,
    );
    assert!(
        errors.contains("`test:r` makes 50 J a tick, more than the machine's buffer holds (10 J)"),
        "{errors}"
    );
    let (errors, _) = block(
        r#"{energy:{capacity:500,generate:20},slots:{input:1,output:1,fuel:1},burns:{stat:"fuel",heat_stat:"grade",slots:"fuel",power:100},recipes:"smelting"}"#,
        r#"{tags:"smelting",inputs:[{item:"fixture:planks"}],outputs:[{item:"fixture:glass"}],time:1}"#,
    );
    assert!(
        errors.contains("only fuel can supply its energy"),
        "{errors}"
    );
    // Fluids its tanks don't take.
    let melt = r#"{ tags: "melting", inputs: [{ fluid: "fixture:lava", amount: 1 }], outputs: [{ fluid: "fixture:water", amount: 1 }], time: 1 }"#;
    let (errors, _) = block(
        r#"{ tanks: { input: { capacity: 1, accepts: ["fixture:water"] }, output: { capacity: 1 } }, recipes: "melting" }"#,
        melt,
    );
    assert!(
        errors.contains("takes `fixture:lava`, and no input tank of the machine holds it"),
        "{errors}"
    );
    // Able to run the fixture's smelting but not the test's: a warning.
    let (errors, warnings) = block(
        r#"{ ports: [{ faces: ["up"], network: "fixture:electric", role: "consume" }], energy: { capacity: 100, max_in: 100 }, slots: { input: 1, output: 1 }, recipes: "smelting" }"#,
        r#"{ tags: "smelting", inputs: [{ item: "fixture:planks" }], outputs: [{ fluid: "fixture:water", amount: 1 }], time: 1 }"#,
    );
    assert_eq!(errors, "");
    assert!(
        warnings.contains("block `test:m` can't run some of its `smelting` recipes: `test:r` gives `fixture:water`"),
        "{warnings}"
    );
    // Fluid amounts larger than the tanks that take that fluid hold, in
    // or out.
    let big = r#"{ tags: "melting", inputs: [{ fluid: "fixture:lava", amount: 3 }], outputs: [{ fluid: "fixture:water", amount: 1 }], time: 1 }"#;
    let (errors, _) = block(
        r#"{ tanks: { a: { capacity: 2 }, b: { capacity: 4, accepts: ["fixture:water"] }, output: { capacity: 1 } }, recipes: { tags: "melting", inputs: ["a", "b"], outputs: ["output"] } }"#,
        big,
    );
    assert!(
        errors.contains("`test:r` takes 3 blocks of `fixture:lava`, more than the machine's input tanks hold (2)"),
        "{errors}"
    );
    let (errors, _) = block(
        r#"{ tanks: { input: { capacity: 1 }, output: { capacity: 1 } }, recipes: "melting" }"#,
        r#"{ tags: "melting", inputs: [{ fluid: "fixture:lava", amount: 1 }], outputs: [{ fluid: "fixture:water", amount: 2 }], time: 1 }"#,
    );
    assert!(
        errors.contains("`test:r` gives 2 blocks of `fixture:water`, more than the machine's output tanks hold (1)"),
        "{errors}"
    );
    // More unique items than slots: each takes a slot of its own.
    let unique = |recipe: &str| {
        let machine = r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" }, machine: { slots: { input: 2, output: 2 }, recipes: "bench" } }"#;
        let content = with(&[
            ("blocks/m.json5", machine),
            ("items/gem.json5", r#"{ unique: true }"#),
            ("recipes/r.json5", recipe),
        ]);
        content.errors.join("\n")
    };
    let errors = unique(
        r#"{ tags: "bench", inputs: [{ item: "test:gem", count: 3 }], outputs: [{ item: "fixture:glass" }], time: 1 }"#,
    );
    assert!(
        errors.contains("`test:r` takes 3 unique items, more than the machine's input slots (2)"),
        "{errors}"
    );
    let errors = unique(
        r#"{ tags: "bench", inputs: [{ item: "fixture:glass" }], outputs: [{ item: "test:gem", count: 3 }], time: 1 }"#,
    );
    assert!(
        errors.contains("`test:r` gives 3 unique items, more than the machine's output slots (2)"),
        "{errors}"
    );
    for (input, output, side) in [(51, 1, "takes"), (1, 51, "gives")] {
        let (errors, _) = block(
            r#"{slots:{input:1,output:1},recipes:"mixing"}"#,
            &format!(
                r#"{{tags:"mixing",inputs:[{{item:"fixture:stone",when:{{ore:"none"}},count:{input}}}],outputs:[{{item:"fixture:glass",count:{output}}}],time:1}}"#
            ),
        );
        assert!(
            errors.contains(&format!("{side} items needing 2 slots")),
            "{errors}"
        );
    }
    let (errors, _) = block(
        r#"{slots:{input:1,output:1},recipes:"mixing"}"#,
        r#"{tags:"mixing",inputs:[{item:"fixture:glass",count:26},{item:"fixture:glass",count:26}],outputs:[{item:"fixture:planks"}],time:1}"#,
    );
    assert!(errors.contains("takes items needing 2 slots"), "{errors}");
    let (errors, _) = block(
        r#"{slots:{input:1,output:1,extra:{count:1,size:2}},recipes:{tags:"mixing",outputs:["output","extra"]}}"#,
        r#"{tags:"mixing",inputs:[{item:"fixture:planks"}],outputs:[{item:"fixture:glass",count:52}],time:1}"#,
    );
    assert!(errors.contains("gives items needing 3 slots"), "{errors}");
    let machine = r#"{slots:{input:1,output:1,a:{count:1,size:2},b:{count:1,size:2}},recipes:{tags:"mixing",inputs:["input","a"],outputs:["output","b"]}}"#;
    let (errors, _) = block(
        machine,
        r#"{tags:"mixing",inputs:[{item:"fixture:glass",count:26},{item:"fixture:stone",count:26}],outputs:[{item:"fixture:log"}],time:1}"#,
    );
    assert!(errors.contains("large input slots"), "{errors}");
    let (errors, _) = block(
        machine,
        r#"{tags:"mixing",inputs:[{item:"fixture:log"}],outputs:[{item:"fixture:glass",count:26},{item:"fixture:stone",count:26}],time:1}"#,
    );
    assert!(
        errors.contains("fit in the machine's output slots"),
        "{errors}"
    );
    for (slots, count) in [(1, 25), (1, 26), (2, 50), (2, 51)] {
        let (errors, _) = block(
            &format!(r#"{{slots:{{input:{slots},output:1}},recipes:"mixing"}}"#),
            &format!(
                r#"{{tags:"mixing",inputs:[{{item:"fixture:stone",when:{{ore:"none"}},count:{count}}},{{item:"fixture:stone",when:{{ore:"none",rock:"fixture:stone"}},count:{count}}}],outputs:[{{item:"fixture:log"}}],time:1}}"#
            ),
        );
        assert_eq!(errors.is_empty(), count == 25 * slots, "{errors}");
    }
    let (errors, _) = block(
        r#"{slots:{input:2,output:1},recipes:"mixing"}"#,
        r#"{tags:"mixing",inputs:[{item:"fixture:stone",when:{ore:"none"},count:26},{item:"fixture:stone",when:{ore:"none",rock:"fixture:stone"},count:25},{item:"fixture:glass"}],outputs:[{item:"fixture:log"}],time:1}"#,
    );
    assert!(errors.contains("takes items needing 3 slots"), "{errors}");
    // More kinds of item, or of fluid, than slots or tanks to hold them
    // apart.
    let (errors, _) = block(
        r#"{ slots: { input: 1, output: 2 }, recipes: "mixing" }"#,
        r#"{ tags: "mixing", inputs: [{ item: "fixture:planks" }, { item: "fixture:glass" }], outputs: [{ item: "fixture:log" }], time: 1 }"#,
    );
    assert!(
        errors.contains(
            "`test:r` takes items needing 2 slots, more than the machine's input slots (1)"
        ),
        "{errors}"
    );
    let (errors, _) = block(
        r#"{ slots: { input: 2, output: 1 }, recipes: "mixing" }"#,
        r#"{ tags: "mixing", inputs: [{ item: "fixture:planks" }, { item: "fixture:glass" }], outputs: [{ item: "fixture:log" }, { item: "fixture:planks", count: 2 }], time: 1 }"#,
    );
    assert!(
        errors.contains(
            "`test:r` gives items needing 2 slots, more than the machine's output slots (1)"
        ),
        "{errors}"
    );
    let (errors, _) = block(
        r#"{ tanks: { input: { capacity: 1 }, output: { capacity: 1 } }, recipes: "mixing" }"#,
        r#"{ tags: "mixing", inputs: [{ fluid: "fixture:lava", amount: 1 }, { fluid: "fixture:water", amount: 1 }], outputs: [{ fluid: "fixture:water", amount: 1 }], time: 1 }"#,
    );
    assert!(
        errors.contains(
            "`test:r` takes 2 fluids, more than the machine's input tanks that hold them (1)"
        ),
        "{errors}"
    );
    // Two of the same item, or inputs that could share a slot, are fine.
    let (errors, _) = block(
        r#"{ slots: { input: 1, output: 1 }, recipes: "mixing" }"#,
        r#"{ tags: "mixing", inputs: [{ item: "fixture:log" }, { item: "fixture:log", when: { wood: "fixture:oak" } }], outputs: [{ item: "fixture:planks" }, { item: "fixture:planks", count: 3 }], time: 1 }"#,
    );
    assert_eq!(errors, "");
    // Uses energy, and nothing fills its buffer: no port that takes it, or
    // one with no `max_in`.
    for machine in [
        r#"{ energy: { capacity: 100, max_in: 100 }, slots: { input: 1, output: 1 }, recipes: "smelting" }"#,
        r#"{ ports: [{ faces: ["up"], network: "fixture:electric", role: "consume" }], energy: { capacity: 100 }, slots: { input: 1, output: 1 }, recipes: "smelting" }"#,
        r#"{ ports: [{ faces: ["up"], network: "fixture:electric", role: "produce" }], energy: { capacity: 100, max_in: 100, max_out: 100 }, slots: { input: 1, output: 1 }, recipes: "smelting" }"#,
    ] {
        let (errors, _) = block(machine, ore);
        assert!(
            errors.contains("`test:r` uses energy, and nothing can fill the machine's buffer"),
            "{machine}: {errors}"
        );
    }
    // A script may fill it, up to its `max_generate`.
    let (errors, _) = block(
        r#"{ energy: { capacity: 100, max_generate: 100 }, slots: { input: 1, output: 1 }, recipes: "smelting" }"#,
        ore,
    );
    assert_eq!(errors, "");
    // A recipe tag no machine runs.
    let (_, warnings) = block(
        r#"{ slots: { input: 1, output: 1 }, recipes: "smelting" }"#,
        burn,
    );
    assert!(
        warnings.contains("no machine runs recipes tagged `burning`"),
        "{warnings}"
    );
}

/// Tagged blocks and items for the item tag tests: `peat` a block whose
/// item has its block's tag and one its item file adds, `charcoal` an
/// item, and `ember` and `coal` items with a property of the same name
/// and different values.
const TAGGED: [(&str, &str); 5] = [
    (
        "blocks/peat.json5",
        r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" }, tags: ["fuel", "bog-land"] }"#,
    ),
    ("items/peat.json5", r#"{ tags: ["soft", "fuel"] }"#),
    ("items/charcoal.json5", r#"{ tags: ["fuel"] }"#),
    (
        "items/ember.json5",
        r#"{ tags: ["fuel"], properties: { hot: { values: ["false", "true"] } } }"#,
    ),
    // Another `hot` with other values: a `when` asking for `hot: "true"`
    // passes it by rather than failing.
    (
        "items/coal.json5",
        r#"{ tags: ["fuel"], properties: { hot: { values: ["cold", "warm"] } } }"#,
    ),
];

/// A `#tag` input takes every state of every item with the tag, and a
/// block's item has its block's tags and its own.
#[test]
fn a_tag_input_takes_every_item_with_the_tag() {
    let mut files = TAGGED.to_vec();
    files.push((
        "recipes/burn.json5",
        r##"{ tags: "hand", inputs: [{ item: "#fuel" }], outputs: [{ item: "fixture:glass" }], time: 1 }"##,
    ));
    files.push((
        "recipes/hot.json5",
        r##"{ tags: "hand", inputs: [{ item: "#fuel", when: { hot: "true" } }], outputs: [{ item: "fixture:glass" }], time: 1 }"##,
    ));
    let content = with(&files);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    // Tags are names as block tags are, `-` and all.
    assert_eq!(
        content.item("test:peat").unwrap().tags,
        ["fuel", "bog-land", "soft"]
    );
    let burn = content.recipe("test:burn").unwrap();
    let ember = |hot: &str| item(&content, "test:ember", &[("hot", hot)]);
    for taken in [
        item(&content, "test:peat", &[]),
        item(&content, "test:charcoal", &[]),
        item(&content, "test:coal", &[("hot", "warm")]),
        ember("false"),
        ember("true"),
    ] {
        assert!(burn.inputs[0].takes(taken));
    }
    assert!(!burn.inputs[0].takes(item(&content, "fixture:glass", &[])));
    // `when` picks among the tagged items that have its properties.
    let hot = content.recipe("test:hot").unwrap();
    let RecipeInput::Item { items, .. } = &hot.inputs[0] else {
        panic!()
    };
    assert_eq!(items, &[ember("true")]);
}

/// A tag no item has, or none with what `when` asks, is an error.
#[test]
fn a_tag_input_must_take_something() {
    let mut files = TAGGED.to_vec();
    files.push((
        "recipes/none.json5",
        r##"{ tags: "hand", inputs: [{ item: "#nothing" }], outputs: [{ item: "fixture:glass" }], time: 1 }"##,
    ));
    files.push((
        "recipes/cold.json5",
        r##"{ tags: "hand", inputs: [{ item: "#fuel", when: { wet: "true" } }], outputs: [{ item: "fixture:glass" }], time: 1 }"##,
    ));
    let errors = with(&files).errors.join("\n");
    assert!(errors.contains("no item has tag `nothing`"), "{errors}");
    assert!(
        errors.contains("matches no item: `test:peat` has no property `wet`"),
        "{errors}"
    );
}

/// In a templated recipe, a `when` filled with a material picks among
/// the tagged items for each combination, passing by those without it.
#[test]
fn templated_tag_inputs_pick_by_material() {
    let mut files = TAGGED.to_vec();
    files.push((
        "items/log_fuel.json5",
        r##"{ tags: ["fuel"], properties: { wood: { materials: "#wood" } } }"##,
    ));
    files.push((
        "recipes/by_wood.json5",
        r##"{ tags: "hand", materials: { wood: ["fixture:oak", "fixture:birch"] },
              inputs: [{ item: "#fuel", when: { wood: "{wood}" } }],
              outputs: [{ item: "fixture:glass" }], time: 1 }"##,
    ));
    let content = with(&files);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let log = |wood: &str| item(&content, "test:log_fuel", &[("wood", wood)]);
    let oak = content.recipe("test:by_wood[wood=fixture:oak]").unwrap();
    let RecipeInput::Item { items, .. } = &oak.inputs[0] else {
        panic!()
    };
    assert_eq!(items, &[log("fixture:oak")]);
}

/// A recipe's item input is a matcher's object form: `item` any matcher,
/// with `when` and `materials`, filled per combination of the recipe's
/// materials.
#[test]
fn item_inputs_are_matchers() {
    let content = with(&[(
        "recipes/r.json5",
        r##"{ tags: "hand", materials: { wood: "#wood" },
              inputs: [{ item: ["fixture:planks", "fixture:log"], materials: "{wood}", count: 2 }],
              outputs: [{ item: "fixture:glass" }], time: 1 }"##,
    )]);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let recipe = content.recipe("test:r[wood=fixture:oak]").unwrap();
    let planks = |wood: &str| item(&content, "fixture:planks", &[("wood", wood)]);
    assert!(recipe.inputs[0].takes(planks("fixture:oak")));
    assert!(!recipe.inputs[0].takes(planks("fixture:birch")));
    let log = content.item("fixture:log").unwrap();
    assert!(recipe.inputs[0].takes(log.state(&[("wood", "fixture:oak")]).unwrap()));
    let errors = errors(
        r#"{ tags: "s", inputs: [{ fluid: "fixture:water", amount: 1, materials: "fixture:oak" }],
             outputs: [{ energy: 1 }], time: 1 }"#,
    );
    assert!(
        errors.contains("not a `count`, `when`, `materials` or `keep`"),
        "{errors}"
    );
}

/// A repair names the tools it mends, one recipe a combination, and needs
/// no outputs; the fixture's mends rock-headed pickaxes of each rock.
#[test]
fn repairs_name_the_tools_they_mend() {
    let content = fixture();
    let id = "fixture:repair_pickaxe[rock=fixture:stone]";
    let recipe = content.recipe(id).unwrap();
    let repair = recipe.repair.as_ref().unwrap();
    assert_eq!(repair.share, 0.5);
    assert!(recipe.outputs.is_empty());
    let stone_head = item(content, "fixture:pickaxe", &[("head", "fixture:stone")]);
    let iron_head = item(content, "fixture:pickaxe", &[("head", "fixture:iron")]);
    assert!(repair.items.contains(&stone_head));
    assert!(!repair.items.contains(&iron_head));
    assert!(content.hand_recipes().any(|r| r.id == id));
}

#[test]
fn bad_repairs_are_errors() {
    let pickaxe = r#"repair: { item: "fixture:pickaxe" }"#;
    for (recipe, error) in [
        (
            format!(r#"{{ tags: "s", inputs: [{{ item: "fixture:stone" }}], {pickaxe}, time: 1 }}"#),
            "only the player repairs",
        ),
        (
            format!(
                r#"{{ tags: ["hand", "s"], inputs: [{{ item: "fixture:stone" }}], {pickaxe}, time: 1 }}"#
            ),
            "only the player repairs",
        ),
        (
            r#"{ tags: "hand", inputs: [{ item: "fixture:stone" }], repair: { item: "fixture:axe" }, time: 1 }"#.into(),
            "doesn't wear",
        ),
        (
            r#"{ tags: "hand", inputs: [{ item: "fixture:stone" }], repair: { item: "fixture:pickaxe", share: 1.5 }, time: 1 }"#.into(),
            "`share` is 1.5",
        ),
        (
            format!(
                r#"{{ tags: "hand", inputs: [{{ item: "fixture:stone", keep: true }}], {pickaxe}, time: 1 }}"#
            ),
            "not as a kept input",
        ),
        (
            r#"{ tags: "hand", inputs: [{ item: "fixture:stone" }], time: 1 }"#.into(),
            "or repairs something",
        ),
    ] {
        let errors = errors(&recipe);
        assert!(errors.contains(error), "{recipe}: {errors}");
    }
    // A good one loads.
    let good =
        format!(r#"{{ tags: "hand", inputs: [{{ item: "fixture:stone" }}], {pickaxe}, time: 1 }}"#);
    assert_eq!(errors(&good), "");
}

/// A hidden recipe is taught by the items naming its file in `teaches`,
/// every combination of it; naming something that isn't a recipe is an
/// error, and a hidden recipe nothing teaches a warning.
#[test]
fn items_teach_hidden_recipes() {
    let content = fixture();
    let split = content
        .recipe("fixture:split_planks[wood=fixture:oak]")
        .unwrap();
    assert!(split.hidden);
    let notes = content.item("fixture:carpenters_notes").unwrap();
    assert!(notes.teaches.contains(&split.id));
    assert!(
        notes
            .teaches
            .iter()
            .all(|id| id.starts_with("fixture:split_planks["))
    );
    assert!(notes.teaches.len() > 1, "every wood");
    let errors = with(&[(
        "items/t.json5",
        r#"{ name: "T", texture: "fixture:moss", teaches: ["nowhere"] }"#,
    )])
    .errors
    .join("\n");
    assert!(
        errors.contains("`teaches` names `test:nowhere`, which isn't a recipe"),
        "{errors}"
    );
    // Using it analyses it, so it does nothing else on use.
    let errors = with(&[(
        "items/t.json5",
        r#"{ name: "T", texture: "fixture:moss", teaches: ["fixture:planks"], food: { feeds: { health: 1 } } }"#,
    )])
    .errors
    .join("\n");
    assert!(errors.contains("also is food"), "{errors}");
    let content = with(&[(
        "recipes/r.json5",
        r#"{ tags: "hand", hidden: true, inputs: [{ item: "fixture:stone" }], outputs: [{ item: "fixture:glass" }], time: 1 }"#,
    )]);
    let (_, warnings) = check_recipe_machines(&content);
    assert!(
        warnings.iter().any(|w| w.contains("`test:r` is hidden")),
        "{warnings:?}"
    );
}

/// The base game with another mod's rock beside its own.
fn base_with_basalt() -> Content {
    let (mut mods, errors) = read_mods(&assets_dir().join(MODS_DIR), MODS_DIR);
    assert!(errors.is_empty(), "{errors:?}");
    mods.push(ModFiles::new(
        "mods/test",
        r#"{ id: "test", name: "Test", dependencies: ["defaria"] }"#,
        &[(
            "materials/basalt.json5",
            r##"{ name: "Basalt", tags: ["rock"], palette: ["#101010", "#202020"], hardness: 2, weight: 5,
                  tool: { kind: "pickaxe" },
                  stats: { tool_damage: 1, tool_level: 1, tool_durability: 100 } }"##,
        )],
    ));
    let content = Content::from_mods(mods);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    content
}

/// Ore is opened by hand or in a separator, and nothing else takes it.
/// Either gives what's in it first (a metal's chunk, or one or two coal) and
/// then its own rock with no ore in it, whichever rock that is, and never
/// more weight than the ore had.
#[test]
fn base_rocky_ore_is_split_by_hand_or_machine() {
    let content = base_with_basalt();
    let rocks = ["defaria:greystone", "test:basalt"];
    let stone = |rock, ore| item(&content, "defaria:stone", &[("rock", rock), ("ore", ore)]);
    let weight = |item| content.item_state(item).unwrap().weight;
    for ore in [
        "defaria:brindle",
        "defaria:luma",
        "defaria:veyrite",
        "defaria:volcanite",
    ] {
        let inside = if ore == "defaria:volcanite" {
            ItemOutput {
                max: 2,
                ..ItemOutput::exactly(content.default_item("defaria:volcanite").unwrap(), 1)
            }
        } else {
            ItemOutput::exactly(item(&content, "defaria:metal_chunk", &[("metal", ore)]), 1)
        };
        for rock in rocks {
            let (block, plain) = (stone(rock, ore), stone(rock, NONE));
            let uses: Vec<&Recipe> = (content.recipes.iter())
                .filter(|r| r.inputs.iter().any(|input| input.takes(block)))
                .collect();
            let (powered, by_hand): (Vec<&Recipe>, Vec<&Recipe>) =
                uses.iter().partition(|r| r.has_tag("separating"));
            let ([powered], [by_hand]) = (powered.as_slice(), by_hand.as_slice()) else {
                panic!("{ore} in {rock}: {uses:?}");
            };
            assert_eq!(by_hand.tags, [HAND]);
            assert_eq!(by_hand.ticks, TICKS_PER_SECOND);
            assert_eq!(powered.ticks, 2 * TICKS_PER_SECOND);
            let input = RecipeInput::Item {
                items: vec![block],
                count: 1,
                keep: false,
            };
            assert_eq!(by_hand.inputs, std::slice::from_ref(&input));
            assert_eq!(powered.inputs, [input, RecipeInput::Energy(1000)]);
            let rest = ItemOutput::exactly(plain, 1);
            let outputs = [inside, rest].map(RecipeOutput::Item);
            assert_eq!(by_hand.outputs, outputs);
            assert_eq!(powered.outputs, outputs);

            // A block weighs its rock and the most that comes out of it.
            let gives = weight(plain) + inside.max as f32 * weight(inside.item);
            assert!((weight(block) - gives).abs() < 1e-4, "{ore} in {rock}");
            // Nothing puts ore back in rock, so the rock is no way to more.
            assert!(
                (content.recipes.iter())
                    .flat_map(Recipe::item_outputs)
                    .all(|output| output.item != block)
            );
        }
    }
}

/// Existing loose stacks and saved furnace jobs keep their ids.
#[test]
fn the_base_game_smelts_ore_into_ingots() {
    let content = Content::load(crate::content::MODS_DIR);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    for metal in ["defaria:luma", "defaria:veyrite", "defaria:brindle"] {
        let recipe = content
            .recipe(&format!("defaria:smelt_metal_chunk[metal={metal}]"))
            .unwrap();
        let chunk = item(&content, "defaria:metal_chunk", &[("metal", metal)]);
        assert!(recipe.has_tag("smelting"));
        assert_eq!(recipe.ticks, 12 * TICKS_PER_SECOND);
        assert_eq!(
            recipe.inputs,
            [
                RecipeInput::Item {
                    items: vec![chunk],
                    count: 1,
                    keep: false
                },
                RecipeInput::Energy(6000),
            ]
        );
        assert_eq!(
            recipe.outputs,
            [RecipeOutput::Item(ItemOutput::exactly(
                item(&content, "defaria:ingot", &[("metal", metal)]),
                1
            ))]
        );
    }
    assert!(
        content
            .recipe("defaria:smelt_metal_chunk[metal=defaria:volcanite]")
            .is_none()
    );
}

/// Crushing is optional and only pays out on a full batch of one metal.
/// A dust melt costs the same as melting an existing chunk.
#[test]
fn base_crusher_turns_four_matching_chunks_into_five_ingots_via_dust() {
    let content = Content::load(crate::content::MODS_DIR);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let runs = |machine: &str, recipe: &Recipe| {
        let machine = content
            .machine(content.default_state(machine).unwrap())
            .unwrap();
        recipe.runs_on(&machine.recipes.as_ref().unwrap().tags)
    };
    for metal in ["defaria:luma", "defaria:veyrite", "defaria:brindle"] {
        let recipe = |name: &str| {
            content
                .recipe(&format!("defaria:{name}[metal={metal}]"))
                .unwrap()
        };
        let dust = item(&content, "defaria:metal_dust", &[("metal", metal)]);
        let chunk = item(&content, "defaria:metal_chunk", &[("metal", metal)]);
        let crush = recipe("crush_chunks");
        assert!(runs("defaria:crusher", crush));
        assert_eq!(crush.ticks, 6 * TICKS_PER_SECOND);
        assert_eq!(
            crush.inputs,
            [
                RecipeInput::Item {
                    items: vec![chunk],
                    count: 4,
                    keep: false
                },
                RecipeInput::Energy(3000),
            ]
        );
        assert_eq!(
            crush.outputs,
            [RecipeOutput::Item(ItemOutput::exactly(dust, 5))]
        );
        let melt = recipe("smelt_dust");
        assert_eq!(melt.min_heat, 1);
        assert_eq!(melt.min_heat, recipe("smelt_metal_chunk").min_heat);
        for furnace in ["defaria:furnace", "defaria:electric_furnace"] {
            assert!(runs(furnace, melt));
            assert!(runs(furnace, recipe("smelt_metal_chunk")));
        }
        assert_eq!(
            melt.inputs,
            [
                RecipeInput::Item {
                    items: vec![dust],
                    count: 1,
                    keep: false
                },
                RecipeInput::Energy(6000),
            ]
        );
        assert_eq!(melt.ticks, 12 * TICKS_PER_SECOND);
        assert_eq!(melt.outputs, recipe("smelt_metal_chunk").outputs);
    }
}

/// The base game as it is.
fn base() -> Content {
    let (mods, errors) = read_mods(&assets_dir().join(MODS_DIR), MODS_DIR);
    assert!(errors.is_empty(), "{errors:?}");
    Content::from_mods(mods)
}

/// A machine that makes what's made by hand takes only what a hand does: a
/// worn part or a full bucket would come out of it mended or be lost.
#[test]
fn a_base_machine_takes_no_worn_parts_or_full_buckets() {
    use crate::inventory::{ItemStack, model::ItemData};
    let content = base();
    let state = content.default_state("defaria:fabricator").unwrap();
    let machine = content.machine(state).unwrap();
    let input = machine.recipes.as_ref().unwrap().input_slots[0];
    let slots = crate::machine::Slots::of(&machine.slots);
    let room = |stack: &ItemStack| slots.0[input].room_for(&content, stack);
    for id in ["defaria:pickaxe_head", "defaria:bucket"] {
        let mut stack = ItemStack::one(content.default_item(id).unwrap());
        assert!(content.slot_group_takes(machine, input, stack.item), "{id}");
        assert!(room(&stack) > 0, "{id}");
        if id == "defaria:bucket" {
            stack.data = ItemData::holding("defaria:water", 1000);
        } else {
            stack.data.wear = 30;
        }
        assert_eq!(room(&stack), 0, "{id}");
    }
}

/// Every base machine that only keeps items says so, or tubes would fill it
/// as if it worked with them, before the crates told what to keep.
#[test]
fn base_machines_that_only_keep_items_are_storage() {
    let content = base();
    let mut stores = BTreeSet::new();
    for block in &content.blocks {
        for state in block.states() {
            let Some(machine) = content.machine(state) else {
                continue;
            };
            let works = machine.recipes.is_some()
                || machine.burns.is_some()
                || machine.charges.is_some()
                || machine.drill.is_some()
                || block.script.is_some();
            for group in &machine.slots {
                assert!(works || group.storage, "{}: {}", block.id, group.name);
                if group.storage {
                    stores.insert(block.id.as_str());
                }
            }
        }
    }
    let stores: Vec<&str> = stores.into_iter().collect();
    assert_eq!(
        stores,
        ["defaria:batch_bin", "defaria:cargo_crate", "defaria:crate"]
    );
}
