use crate::{
    content::{Content, Recipe, RecipeInput},
    testing::test_mods,
};

/// A shape cut from every cuttable block, three into four.
const STEP: (&str, &str) = (
    "shapes/step.json5",
    r##"{ name: "{block} Step", blocks: "#cuttable", model: "fixture:slab_bottom",
         recipe: { tags: "hand", takes: 3, makes: 4, time: 1 } }"##,
);

/// The test mods and mod `test`, with `recipe` as its `recipes/r.json5`.
fn with(recipe: &str, more: &[(&str, &str)]) -> Content {
    let mut files = vec![("recipes/r.json5", recipe)];
    files.extend_from_slice(more);
    Content::from_mods(test_mods(&files))
}

/// Bricks of plain stone into the same smoothed, `rest` beside them.
fn smooth(takes: u32, gives: &str, rest: &str) -> String {
    format!(
        r#"{{ tags: "hand", time: 1, shapes: true, {rest}
             inputs: [{{ item: "fixture:stone_bricks", when: {{ rock: "fixture:stone" }}, count: {takes} }}],
             outputs: [{{ item: "fixture:smooth_stone", count: {gives} }}] }}"#
    )
}

/// How many of its first item a recipe takes, and the least and most of its
/// first it gives.
fn counts(recipe: &Recipe) -> (u32, u32, u32) {
    let RecipeInput::Item { count, .. } = &recipe.inputs[0] else {
        panic!("{recipe:?}");
    };
    let output = recipe.item_outputs().next().unwrap();
    (*count, output.min, output.max)
}

/// The counts of test recipe `r` in `shape`.
fn in_shape(content: &Content, shape: &str) -> Option<(u32, u32, u32)> {
    content.recipe(&format!("test:r({shape})")).map(counts)
}

/// Each material's pieces turn into the same material's, in every shape
/// blocks are cut into, another mod's too, and the file's own recipes stay.
#[test]
fn a_recipe_with_shapes_works_on_every_shape() {
    let content = Content::from_mods(test_mods(&[STEP]));
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let file = "fixture:smooth_bricks";
    let state = |id: &str, rock: &str| {
        let item = content.item(id).unwrap();
        item.state(&[("rock", rock)]).unwrap()
    };
    for rock in ["fixture:stone", "fixture:granite"] {
        assert!(content.recipe(&format!("{file}[rock={rock}]")).is_some());
        for shape in ["fixture:slab", "test:step"] {
            let id = format!("{file}({shape})[rock={rock}]");
            let recipe = content.recipe(&id).unwrap_or_else(|| panic!("no `{id}`"));
            assert_eq!(recipe.file, file);
            assert_eq!(recipe.template(), format!("{file}({shape})"));
            assert_eq!(recipe.tags, ["hand"]);
            let bricks = state(&format!("{shape}(fixture:stone_bricks)"), rock);
            let smooth = state(&format!("{shape}(fixture:smooth_stone)"), rock);
            let RecipeInput::Item { items, .. } = &recipe.inputs[0] else {
                panic!("{recipe:?}");
            };
            assert_eq!(*items, [bricks]);
            assert_eq!(recipe.makes(), Some(smooth));
        }
    }
    // Nothing cuts blocks into the test mods' stairs, so nothing says how
    // many a block is.
    let stairs = format!("{file}(fixture:stairs)");
    assert!(!content.recipes.iter().any(|r| r.template() == stairs));
}

/// It takes the pieces its blocks are cut into, rounded down, and rounding
/// never gives more for them than the recipe does for its blocks.
#[test]
fn pieces_are_counted_as_their_blocks_are_cut() {
    let shapes = |takes: u32, gives: &str| {
        let content = with(&smooth(takes, gives, ""), &[STEP]);
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        ["fixture:slab", "test:step"].map(|shape| in_shape(&content, shape))
    };
    // A block is two slabs, and three are four steps.
    assert_eq!(shapes(4, "4"), [Some((8, 8, 8)), Some((5, 5, 5))]);
    assert_eq!(shapes(3, "3"), [Some((6, 6, 6)), Some((4, 4, 4))]);
    assert_eq!(shapes(1, "1"), [Some((2, 2, 2)), Some((1, 1, 1))]);
    // Two blocks are 2.7 steps: two of them give three, as the blocks do.
    assert_eq!(shapes(2, "3"), [Some((4, 6, 6)), Some((2, 3, 3))]);
    assert_eq!(shapes(4, "[1, 2]"), [Some((8, 2, 4)), Some((5, 1, 2))]);
    // No more than a slot's worth, in proportion.
    assert_eq!(
        shapes(100, "50"),
        [Some((100, 50, 50)), Some((100, 50, 50))]
    );
    // Nor to give: 2 blocks for 60 are 3 slabs for 90, not 4 for 120.
    assert_eq!(shapes(2, "60"), [Some((3, 90, 90)), Some((2, 60, 60))]);
    assert_eq!(shapes(1, "[1, 60]"), [Some((1, 1, 60)), Some((1, 1, 60))]);
}

/// What isn't cut stays as it is, and so does what's kept.
#[test]
fn only_the_blocks_it_uses_up_are_pieces() {
    let recipe = r#"{ tags: "hand", time: 1, shapes: true,
        inputs: [
            { item: "fixture:cobblestone", when: { rock: "fixture:stone" }, count: 2 },
            { item: "fixture:moss", count: 3 },
            { item: "fixture:planks", keep: true },
        ],
        outputs: [
            { item: "fixture:stone_bricks", count: 2 },
            { item: "fixture:stick", count: 5 },
        ] }"#;
    let content = with(recipe, &[]);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let whole = content.recipe("test:r").unwrap();
    let slabs = content.recipe("test:r(fixture:slab)").unwrap();
    assert_eq!(counts(slabs), (4, 4, 4));
    assert_ne!(slabs.inputs[0], whole.inputs[0]);
    assert_eq!(slabs.inputs[1..], whole.inputs[1..]);
    assert_eq!(slabs.outputs[1], whole.outputs[1]);
}

/// A shape of fewer, bigger pieces than blocks: what gives less than one is
/// left out.
#[test]
fn too_few_blocks_for_a_piece_make_none() {
    let step = STEP.1.replace("takes: 3, makes: 4", "takes: 2, makes: 1");
    let count = |gives| {
        let content = with(&smooth(4, gives, ""), &[(STEP.0, &step)]);
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        in_shape(&content, "test:step")
    };
    assert_eq!(count("4"), Some((2, 2, 2)));
    assert_eq!(count("1"), None);
}

/// Stone's `ore` isn't kept by its slabs, so only plain stone has any: a
/// recipe that needs ore, or gives it, makes nothing of plain slabs.
#[test]
fn what_a_shape_leaves_out_has_no_pieces() {
    let recipe = |ore: &str, from: &str, to: &str| {
        let text = format!(
            r##"{{ tags: "hand", time: 1, shapes: true, {ore}
                 inputs: [{{ item: "fixture:stone", when: {{ rock: "fixture:stone" {from} }} }}],
                 outputs: [{{ item: "fixture:{to} }}] }}"##
        );
        let content = with(&text, &[]);
        let slabs: Vec<String> = (content.recipes.iter())
            .filter(|recipe| recipe.template() == "test:r(fixture:slab)")
            .map(|recipe| recipe.id.clone())
            .collect();
        (slabs, content.errors)
    };
    let smooth = r#"smooth_stone""#;
    let (slabs, errors) = recipe("", "", smooth);
    assert_eq!(slabs, ["test:r(fixture:slab)"], "{errors:#?}");
    for (from, to) in [
        (r#", ore: "fixture:iron""#, smooth),
        ("", r#"stone", properties: { ore: "fixture:iron" }"#),
        // It would only make plain slabs of plain slabs.
        ("", r#"stone""#),
    ] {
        let (slabs, errors) = recipe("", from, to);
        assert!(slabs.is_empty(), "{from} to {to}");
        assert!(errors.iter().any(|e| e.contains("`shapes`")), "{errors:#?}");
    }
    // One for each ore, which are all the same of slabs.
    let ores = r##"materials: { ore: "#ore" },"##;
    let (slabs, errors) = recipe(ores, r#", ore: ["none", "{ore}"]"#, smooth);
    assert_eq!(slabs.len(), 1, "{slabs:#?} {errors:#?}");
}

/// A shape's own properties aren't the block's, even with the name of one
/// it leaves out: it takes pieces with any value of them, and gives the
/// default.
#[test]
fn a_shapes_own_properties_are_any_taken_and_the_default_given() {
    let tile = r##"{ name: "{block} Tile", blocks: "#cuttable", model: "fixture:slab_bottom",
        properties: { ore: { values: ["rough", "fine"], default: "fine", item: true } },
        recipe: { tags: "hand", makes: 2, time: 1 } }"##;
    let recipe = r#"{ tags: "hand", time: 1, shapes: true,
        inputs: [
            { item: "fixture:stone", when: { rock: "fixture:stone" } },
            { item: "fixture:stone", when: { rock: "fixture:stone", ore: "fixture:iron" } },
        ],
        outputs: [{ item: "fixture:stone", properties: { rock: "fixture:granite" } }] }"#;
    let content = with(recipe, &[("shapes/tile.json5", tile)]);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let tiles = content.item("test:tile(fixture:stone)").unwrap();
    let state = |rock: &str, ore: &str| tiles.state(&[("rock", rock), ("ore", ore)]).unwrap();
    let recipe = content.recipe("test:r(test:tile)").unwrap();
    for ore in ["rough", "fine"] {
        assert!(recipe.inputs[0].takes(state("fixture:stone", ore)));
        // Ore in stone is one of what it leaves out: that stays a block.
        assert!(!recipe.inputs[1].takes(state("fixture:stone", ore)));
    }
    assert_eq!(recipe.makes(), Some(state("fixture:granite", "fine")));
}

/// A shape's recipe may give the pieces it takes, as long as it gives more:
/// all of them together count.
#[test]
fn a_shape_that_gives_back_only_what_it_takes_has_no_recipe() {
    let recipe = |gives: &str| {
        let ore = r#"when: { rock: "fixture:stone", ore: ["none", "fixture:iron"] }"#;
        let text = format!(
            r#"{{ tags: "hand", time: 1, shapes: true,
                 inputs: [{{ item: "fixture:stone", {ore}, count: 2 }}], outputs: [{gives}] }}"#
        );
        let content = with(&text, &[]);
        (
            in_shape(&content, "fixture:slab").is_some(),
            content.errors.join("\n"),
        )
    };
    let one = r#"{ item: "fixture:stone" }"#;
    let (made, errors) = recipe(&format!("{one}, {one}"));
    assert!(!made);
    assert!(errors.contains("`shapes`"), "{errors}");
    let (made, errors) = recipe(&format!("{one}, {one}, {one}"));
    assert!(made, "{errors}");
}

/// An item that teaches the file teaches what it does to every shape.
#[test]
fn teaching_the_file_teaches_its_shapes() {
    let note = r#"{ name: "Note", texture: "fixture:moss", teaches: ["r"] }"#;
    let content = with(
        &smooth(1, "1", "hidden: true,"),
        &[("items/note.json5", note), STEP],
    );
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    assert_eq!(
        content.item("test:note").unwrap().teaches,
        ["test:r", "test:r(fixture:slab)", "test:r(test:step)",]
    );
}

/// `shapes` on a recipe that turns no cut block into another is a mistake,
/// and the recipe is still made.
#[test]
fn shapes_need_blocks_that_are_cut() {
    let sticks = r#"{ tags: "hand", time: 1, shapes: true,
        inputs: [{ item: "fixture:planks" }], outputs: [{ item: "fixture:stick" }] }"#;
    let content = with(sticks, &[]);
    let errors = content.errors.join("\n");
    assert!(
        errors.contains("`shapes`: it doesn't turn a block that shapes cut into another"),
        "{errors}"
    );
    assert!(content.recipe("test:r").is_some());
}
