use super::*;
use crate::{
    content::{HAND, MODS_DIR, Recipe, RecipeInput, fixture},
    durability,
    inventory::{Inventory, ItemStack},
    testing::test_mods,
};

fn state(content: &Content, id: &str, values: &[(&str, &str)]) -> ItemState {
    content.item(id).unwrap().state(values).unwrap()
}

/// Every state of `id`.
fn states(content: &Content, id: &str) -> Vec<ItemState> {
    let item = content.item(id).unwrap();
    (item.first_state..item.first_state + item.state_count)
        .map(ItemState)
        .collect()
}

/// A chainsaw is its chain and its body, of the metals its properties say,
/// weighs what they do, and wears as its chain does.
#[test]
fn a_tool_is_what_its_parts_are() {
    let content = fixture();
    let of = [("metal", "fixture:iron")];
    let (chain, body) = (
        state(content, "fixture:saw_chain", &of),
        state(
            content,
            "fixture:chainsaw_body",
            &[("metal", "fixture:copper")],
        ),
    );
    let saw = state(
        content,
        "fixture:chainsaw",
        &[("chain", "fixture:iron"), ("body", "fixture:copper")],
    );
    let named: Vec<_> = content.parts(saw).iter().map(|p| p.name.as_str()).collect();
    assert_eq!(named, ["body", "chain"]);
    assert_eq!(content.part(saw, 0), Some(body));
    assert_eq!(content.part(saw, 1), Some(chain));
    assert_eq!(content.part(saw, 2), None);
    let weight = |item: ItemState| content.item_state(item).unwrap().weight;
    assert!((weight(saw) - weight(chain) - weight(body)).abs() < 1e-5);
    assert_eq!(content.wearing_part(saw), Some(1));
    assert_eq!(content.durability(chain), content.durability(saw));
    assert!(content.durability(chain).unwrap() > 0);
    assert_eq!(content.durability(body), None);

    // Another body, and back.
    let iron_body = state(content, "fixture:chainsaw_body", &of);
    let other = content.with_part(saw, 0, iron_body).unwrap();
    assert_eq!(content.part(other, 0), Some(iron_body));
    assert_eq!(content.part(other, 1), Some(chain));
    assert_eq!(content.with_part(other, 0, body), Some(saw));
    // Each goes only in its own place.
    assert_eq!(content.with_part(saw, 1, iron_body), None);
    assert_eq!(content.with_part(saw, 0, chain), None);
    let any = content.item("fixture:chainsaw").unwrap().default_state();
    assert_eq!(content.assembled(any, &[body, chain]), Some(saw));
    assert_eq!(content.assembled(any, &[chain, body]), None);
    assert_eq!(content.assembled(any, &[body]), None);
    assert_eq!(content.assembled(chain, &[]), None);

    let fits: Vec<_> = content.part_of(chain).collect();
    assert_eq!(fits.len(), 1);
    assert_eq!(content.item_of(fits[0].0).unwrap().id, "fixture:chainsaw");
    let worn_by = content.worn_by(chain);
    assert!(worn_by.contains(&saw) && worn_by.contains(&other));
    assert!(
        worn_by
            .iter()
            .all(|&tool| content.part(tool, 1) == Some(chain))
    );
    assert_eq!(content.worn_by(body), []);
}

/// What's wrong with a tool's `parts` is said, and it goes without.
#[test]
fn parts_that_dont_go_together_are_refused() {
    let content = |tool: &str, bit: &str| {
        let file = |properties: &str, rest: &str| {
            format!("{{ properties: {{ {properties} }}, texture: \"fixture:moss\", {rest} }}")
        };
        let borer = file("bit: { materials: \"#metal\", name: \"Cutter\" }", tool);
        let bit = file("metal: { materials: \"#metal\" }", bit);
        Content::from_mods(test_mods(&[
            ("items/borer.json5", &borer),
            ("items/bit.json5", &bit),
        ]))
    };
    const TOOL: &str = r#"unique: true, tool: { kind: "pickaxe", damage: 1, durability: 10 }"#;
    const PARTS: &str = r#"parts: { bit: { item: "bit", wears: true } }"#;
    let good = format!("{TOOL}, {PARTS}");
    let with = |from: &str, to: &str| {
        assert!(good.contains(from));
        good.replace(from, to)
    };
    let made = content(&good, "unique: true");
    assert!(made.errors.is_empty(), "{:#?}", made.errors);
    let borer = made.default_item("test:borer").unwrap();
    assert_eq!(made.parts(borer).len(), 1);
    assert_eq!(made.part_name(borer, 0).as_deref(), Some("Cutter"));
    for (tool, bit, why) in [
        // Nothing of one that doesn't wear does, tool or not.
        (
            format!("unique: true, {PARTS}"),
            "unique: true",
            "none of its `parts` `wears`",
        ),
        (
            with(", durability: 10", ""),
            "unique: true",
            "none of its `parts` `wears`",
        ),
        (
            "parts: { bit: { item: \"bit\" } }".to_owned(),
            "",
            "it must be `unique`",
        ),
        (
            format!("{good}, weight: 3"),
            "unique: true",
            "leave out `weight`",
        ),
        (
            good.clone(),
            r#"unique: true, block: "fixture:glass""#,
            "can't place a block that would lose its wear",
        ),
        (good.clone(), "", "must be `unique`"),
        (
            with("wears: true", "wears: false"),
            "unique: true",
            "can't be `unique`",
        ),
        (with("wears: true", "wears: false"), "", "only one, `wears`"),
        (
            good.clone(),
            "unique: true, data: { a: 1 }",
            "can't be a tool or have `data`",
        ),
        (
            with("item: \"bit\"", "item: \"bat\""),
            "unique: true",
            "no item `test:bat`",
        ),
        (
            with("item: \"bit\"", "item: \"fixture:wrench\""),
            "unique: true",
            "must have one property",
        ),
        (
            with("bit: {", "bat: {"),
            "unique: true",
            "has none for `bit`",
        ),
    ] {
        let content = content(&tool, bit);
        let errors = &content.errors;
        assert!(
            errors.len() == 1 && errors[0].contains(why),
            "{tool} {bit}: {errors:#?}"
        );
        let borer = content.default_item("test:borer");
        assert!(borer.is_none_or(|borer| content.parts(borer).is_empty()));
    }
}

/// A saw called `id` made of the fixture's chainsaw's parts, as `fields`
/// has them: its errors.
fn saws(files: &[(&str, &str)]) -> Vec<String> {
    let file = |fields: &str| {
        format!(
            r##"{{ texture: "fixture:moss", unique: true,
                  properties: {{ chain: {{ materials: "#metal" }}, body: {{ materials: "#metal" }} }},
                  {fields} }}"##
        )
    };
    let files: Vec<_> = (files.iter())
        .map(|(id, fields)| (format!("items/{id}.json5"), file(fields)))
        .collect();
    let files: Vec<_> = (files.iter())
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    Content::from_mods(test_mods(&files)).errors
}

const SAW_PARTS: &str = r#"parts: {
    chain: { item: "fixture:saw_chain", wears: true },
    body: { item: "fixture:chainsaw_body" } }"#;

/// How long the tool lasts has to be its part's to say, whatever else it's
/// fitted with and whichever tool it's fitted to, or changing the rest would
/// wear it or mend it.
#[test]
fn only_the_part_that_wears_says_for_how_long() {
    let tool = |durability: &str| {
        format!(r#"tool: {{ kind: "axe", damage: 1, durability: {durability} }}, {SAW_PARTS}"#)
    };
    let chains = "{ materials: { chain: 1 }, default: 300 }";
    assert_eq!(saws(&[("saw", &tool(chains))]), Vec::<String>::new());
    for durability in [
        // By its body.
        "{ materials: { body: 1 }, default: 300 }",
        // Not what the fixture's own chainsaw makes of the same chains.
        "7",
    ] {
        let errors = saws(&[("saw", &tool(durability))]);
        assert!(
            errors.len() == 1 && errors[0].contains("only the part's that `wears`"),
            "{durability}: {errors:#?}"
        );
    }
}

/// A tool wears by one part, each comes in every material it does, and none
/// can place a block that could hold something.
#[test]
fn parts_that_would_lose_something_are_refused() {
    let tool = r#"tool: { kind: "axe", damage: 1,
                          durability: { materials: { chain: 1 }, default: 300 } }"#;
    let whole = format!("{tool}, {SAW_PARTS}");
    let two = whole.replace(
        r#"item: "fixture:chainsaw_body""#,
        r#"item: "fixture:saw_chain", wears: true"#,
    );
    let errors = saws(&[("saw", &two)]);
    assert!(
        errors.len() == 1 && errors[0].contains("only one, `wears`"),
        "{errors:#?}"
    );
    let content = |body: &str, files: &[(&str, &str)]| {
        let saw = format!(
            r##"{{ texture: "fixture:moss", unique: true, {},
                  properties: {{ chain: {{ materials: "#metal" }}, body: {{ materials: "#metal" }} }} }}"##,
            whole.replace("fixture:chainsaw_body", body)
        );
        let mut all = vec![("items/saw.json5", saw.as_str())];
        all.extend(files);
        Content::from_mods(test_mods(&all)).errors
    };
    let errors = content(
        "copper_body",
        &[(
            "items/copper_body.json5",
            r#"{ texture: "fixture:moss", properties: { metal: { materials: ["fixture:copper"] } } }"#,
        )],
    );
    assert!(
        errors
            .iter()
            .any(|error| error.contains("comes in no such part")),
        "{errors:#?}"
    );
    // A plain block can also be a part. Anything with its own block
    // entity could carry contents, even if the item itself has no data.
    let body = |extra: &str| {
        let block = format!(
            r##"{{ properties: {{ metal: {{ materials: "#metal" }} }}, model: "fixture:cube",
                    textures: {{ all: "fixture:moss" }}, {extra} }}"##
        );
        content("body_block", &[("blocks/body_block.json5", &block)])
    };
    let errors = body("");
    assert!(errors.is_empty(), "{errors:#?}");
    for extra in ["block_entity: {}", "machine: { slots: { items: 1 } }"] {
        let errors = body(extra);
        assert!(
            errors
                .iter()
                .any(|error| error.contains("can't place a block with a block entity")),
            "{errors:#?}"
        );
    }
}

/// The base game's tools all come apart, each into parts only it takes: a
/// drill bit doesn't fit a chainsaw, nor a saw chain a drill.
#[test]
fn the_base_games_tools_take_only_their_own_parts() {
    let content = Content::load(MODS_DIR);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let tools = ["pickaxe", "axe", "shovel", "wrench", "drill", "chainsaw"]
        .map(|id| format!("defaria:{id}"));
    let parts = [
        "pickaxe_head",
        "axe_head",
        "shovel_head",
        "wrench_head",
        "drill_bit",
        "drill_body",
        "saw_chain",
        "chainsaw_body",
        "stick",
    ];
    for tool in &tools {
        let own: Vec<&str> = (content.parts(content.default_item(tool).unwrap()).iter())
            .map(|part| content.items[part.item].id.as_str())
            .collect();
        assert_eq!(own.len(), 2, "{tool}");
        for state in states(&content, tool) {
            for id in parts.map(|id| format!("defaria:{id}")) {
                for part in states(&content, &id) {
                    let fits = (0..2).any(|at| content.with_part(state, at, part).is_some());
                    assert_eq!(fits, own.contains(&id.as_str()), "{id} in {tool}");
                }
            }
        }
    }
    let of = |tool: &str| {
        let tool = content.default_item(tool).unwrap();
        (0..2)
            .map(|at| content.part(tool, at).unwrap())
            .collect::<Vec<_>>()
    };
    let (drill, saw) = (of("defaria:drill"), of("defaria:chainsaw"));
    for (tool, others) in [("defaria:drill", saw), ("defaria:chainsaw", drill)] {
        let tool = content.default_item(tool).unwrap();
        for at in 0..2 {
            for &other in &others {
                assert_eq!(content.with_part(tool, at, other), None);
            }
        }
    }
}

/// Mending any of the base game's heads, bits and chains all the way from
/// broken costs at most as much as making it new, counting every mend, the
/// last one's leftover part included. So does mending it on each tool
/// that has it.
#[test]
fn the_base_games_mending_never_costs_more_than_a_new_part() {
    let content = Content::load(MODS_DIR);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    // What a recipe takes: one kind of thing, and how many.
    let takes = |recipe: &Recipe| -> Option<(ItemState, u32)> {
        match &recipe.inputs[..] {
            [RecipeInput::Item { items, count, .. }] if items.len() == 1 => {
                Some((items[0], *count))
            }
            _ => None,
        }
    };
    let mut checked = 0;
    let wearing = content.items.iter().filter(|item| item.wears);
    for part in wearing.flat_map(|item| states(&content, &item.id)) {
        let name = &content.item_state(part).unwrap().name;
        let made: Vec<_> = (content.recipes.iter())
            .filter(|recipe| recipe.item_outputs().any(|output| output.item == part))
            .collect();
        assert!(!made.is_empty(), "{name} can't be made");
        let mends: Vec<_> = (content.recipes.iter())
            .filter(|recipe| {
                (recipe.repair.as_ref()).is_some_and(|repair| repair.items.contains(&part))
            })
            .collect();
        assert!(!mends.is_empty(), "{name} can't be mended");
        for mend in mends {
            let repair = mend.repair.as_ref().unwrap();
            let fitted = content.worn_by(part);
            assert!(!fitted.is_empty(), "{name} goes on nothing");
            for item in fitted.into_iter().chain([part]) {
                // From broken until there's no wear left on it at all.
                let mut inventory = Inventory::new();
                let mut broken = ItemStack::one(item);
                broken.data.wear = content.durability(item).unwrap();
                assert!(durability::is_broken(&content, &broken));
                inventory.add(&content, broken);
                let mut times = 0;
                while durability::repair(&content, &mut inventory, &repair.items, repair.share)
                    .is_some()
                {
                    times += 1;
                    assert!(times < 100, "{name} is never whole");
                }
                assert_eq!(inventory.entries()[0].data.wear, 0);
                let (with, count) = takes(mend).expect("one kind of item");
                for new in &made {
                    // Cells also need other ingredients. Count only the
                    // matching metal, even if the others cost nothing.
                    let (from, needs) = takes(new).unwrap_or_else(|| {
                        let needs = new
                            .inputs
                            .iter()
                            .filter_map(|input| match input {
                                RecipeInput::Item { items, count, .. }
                                    if items.as_slice() == [with] =>
                                {
                                    Some(*count)
                                }
                                _ => None,
                            })
                            .sum::<u32>();
                        (with, needs)
                    });
                    // In what's made of what the new one takes: five sticks
                    // to a log.
                    let each = if from == with {
                        1
                    } else {
                        let split = (content.recipes.iter()).find(|recipe| {
                            recipe.has_tag(HAND)
                                && takes(recipe) == Some((from, 1))
                                && recipe.item_outputs().any(|output| output.item == with)
                        });
                        let split = split.unwrap_or_else(|| {
                            panic!("{}: nothing to compare with {}", mend.id, new.id)
                        });
                        let outputs = split.sure_outputs();
                        outputs
                            .filter(|&(item, _)| item == with)
                            .map(|(_, n)| n)
                            .sum()
                    };
                    assert!(
                        times * count <= needs * each,
                        "{name}: {times} mends of {count} against {needs}, {each} to each"
                    );
                }
                checked += 1;
            }
        }
    }
    assert!(checked > 50, "{checked}");
}
