use std::collections::BTreeSet;

use super::*;
use crate::{
    content::fixture,
    inventory::{ItemStack, model::ItemData},
    testing::test_content,
};

fn item(content: &Content, id: &str, values: &[(&str, &str)]) -> ItemState {
    content.item(id).unwrap().state(values).unwrap()
}

fn recipe<'a>(content: &'a Content, id: &str) -> &'a Recipe {
    content
        .recipe(id)
        .unwrap_or_else(|| panic!("no recipe `{id}`"))
}

fn have(pairs: &[(ItemState, u32)]) -> BTreeMap<ItemState, u32> {
    pairs.iter().copied().collect()
}

const OAK_PICKAXE: &str = "fixture:rock_pickaxe[rock=fixture:stone,wood=fixture:oak]";
const OAK_STICKS: &str = "fixture:sticks[wood=fixture:oak]";
const OAK_PLANKS: &str = "fixture:planks[wood=fixture:oak]";

/// With the ingredients there, a recipe is one step, taking them from
/// the player and giving its items.
#[test]
fn a_recipe_with_its_ingredients_is_one_step() {
    let content = fixture();
    let log = item(content, "fixture:log", &[("wood", "fixture:oak")]);
    let planks = item(content, "fixture:planks", &[("wood", "fixture:oak")]);
    let plan = plan(content, &have(&[(log, 3)]), recipe(content, OAK_PLANKS), 2);
    assert_eq!(plan.units, 2);
    assert!(!plan.has_intermediates());
    assert_eq!(plan.steps.len(), 2);
    assert_eq!(plan.steps[0].from_player, [(log, 1)]);
    assert_eq!(plan.steps[0].outputs, [(planks, 4)]);
    assert!(plan.steps.iter().all(|step| step.last));
    assert_eq!(plan.taken(), [(log, 2)]);
    assert_eq!(plan.steps.iter().map(|step| step.ticks).sum::<u32>(), 20);
}

/// Missing ingredients another hand recipe makes are made first: a
/// pickaxe from logs and stone makes planks, then sticks, then the
/// pickaxe, and what's made along the way is used up by the steps after.
#[test]
fn missing_ingredients_are_made_first() {
    let content = fixture();
    let log = item(content, "fixture:log", &[("wood", "fixture:oak")]);
    let stone = content.default_item("fixture:stone").unwrap();
    let planks = item(content, "fixture:planks", &[("wood", "fixture:oak")]);
    let sticks = item(content, "fixture:stick", &[("wood", "fixture:oak")]);
    let plan = plan(
        content,
        &have(&[(log, 5), (stone, 10)]),
        recipe(content, OAK_PICKAXE),
        1,
    );
    assert_eq!(plan.units, 1);
    let recipes: Vec<&str> = plan.steps.iter().map(|s| s.recipe.as_str()).collect();
    assert_eq!(recipes, [OAK_PLANKS, OAK_STICKS, OAK_PICKAXE]);
    assert_eq!(plan.steps[1].from_job, [(planks, 2)]);
    assert_eq!(plan.steps[2].from_job, [(sticks, 2)]);
    assert_eq!(plan.steps[2].from_player, [(stone, 3)]);
    assert!(plan.has_intermediates());
    assert_eq!(sorted(plan.taken()), sorted(vec![(stone, 3), (log, 1)]));
    // Two more pickaxes use the planks and sticks left over before making
    // any more.
    let plan = plan_for(content, &[(log, 5), (stone, 10)], OAK_PICKAXE, 3);
    assert_eq!(plan.units, 3);
    let made = |id: &str| plan.steps.iter().filter(|s| s.recipe == id).count();
    // 3 pickaxes: 6 sticks, from 2 crafts of 4 (4 planks, 1 log).
    assert_eq!((made(OAK_PLANKS), made(OAK_STICKS)), (1, 2));
    assert_eq!(plan.steps.last().unwrap().unit, 2);
}

fn sorted(mut items: Items) -> Items {
    items.sort();
    items
}

fn plan_for(content: &Content, items: &[(ItemState, u32)], id: &str, times: u32) -> Plan {
    plan(content, &have(items), recipe(content, id), times)
}

/// A plan makes as many as the ingredients allow, up to what's asked for,
/// and none without them.
#[test]
fn a_plan_makes_as_many_as_it_can() {
    let content = fixture();
    let log = item(content, "fixture:log", &[("wood", "fixture:oak")]);
    let stone = content.default_item("fixture:stone").unwrap();
    // Four stone: one pickaxe.
    let plan = plan_for(content, &[(log, 5), (stone, 4)], OAK_PICKAXE, 5);
    assert_eq!(plan.units, 1);
    // No stone at all.
    let plan = plan_for(content, &[(log, 5)], OAK_PICKAXE, 5);
    assert_eq!(plan, Plan::default());
    assert_eq!(
        craftable(content, &have(&[(log, 5)]), recipe(content, OAK_PICKAXE)),
        Craftable::No
    );
    assert_eq!(
        craftable(
            content,
            &have(&[(log, 5), (stone, 3)]),
            recipe(content, OAK_PICKAXE)
        ),
        Craftable::WithIntermediates
    );
    assert_eq!(
        craftable(content, &have(&[(log, 5)]), recipe(content, OAK_PLANKS)),
        Craftable::Now
    );
    // Ingredients only a machine makes are never made by hand.
    let wrench = "fixture:wrench[metal=fixture:iron,wood=fixture:oak]";
    let plan = plan_for(content, &[(log, 5), (stone, 4)], wrench, 1);
    assert_eq!(plan.units, 0);
}

/// An ingredient of any of several items is made from whichever a recipe
/// can make it from: a crate's planks of any wood, from the one wood the
/// player has logs of.
#[test]
fn any_of_several_ingredients_is_made_from_what_there_is() {
    let content = fixture();
    let spruce = item(content, "fixture:log", &[("wood", "fixture:spruce")]);
    let planks = item(content, "fixture:planks", &[("wood", "fixture:spruce")]);
    let plan = plan_for(content, &[(spruce, 2)], "fixture:crate", 1);
    assert_eq!(plan.units, 1);
    assert_eq!(plan.taken(), [(spruce, 2)]);
    assert_eq!(plan.steps[2].from_job, [(planks, 8)]);
    // Only what's missing is made, and what's made is used first (so
    // none of it is left over): five oak planks there, three short, makes
    // four spruce, and takes four oak.
    let oak = item(content, "fixture:planks", &[("wood", "fixture:oak")]);
    let plan = plan_for(content, &[(spruce, 2), (oak, 5)], "fixture:crate", 1);
    assert_eq!(sorted(plan.taken()), sorted(vec![(oak, 4), (spruce, 1)]));
}

/// Recipes that make each other's ingredients don't plan forever: a
/// recipe isn't made to make its own ingredients.
#[test]
fn cycles_end() {
    let content = test_content(&[
        (
            "recipes/up.json5",
            r#"{ tags: "hand", inputs: [{ item: "fixture:glass", count: 2 }], outputs: [{ item: "fixture:planks" }], time: 1 }"#,
        ),
        (
            "recipes/down.json5",
            r#"{ tags: "hand", inputs: [{ item: "fixture:planks" }], outputs: [{ item: "fixture:glass", count: 2 }], time: 1 }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let glass = content.default_item("fixture:glass").unwrap();
    let up = content.recipe("test:up").unwrap();
    assert_eq!(plan(&content, &have(&[]), up, 1).units, 0);
    assert_eq!(plan(&content, &have(&[(glass, 3)]), up, 5).units, 1);
}

/// Items with data of their own (a filled bucket) aren't ingredients.
#[test]
fn only_plain_items_are_ingredients() {
    let content = fixture();
    let bucket = content.default_item("fixture:bucket").unwrap();
    let mut inventory = Inventory::new();
    inventory.add(content, ItemStack::new(bucket, 2));
    let full = ItemStack {
        data: ItemData::holding("fixture:water", 1000),
        ..ItemStack::new(bucket, 3)
    };
    inventory.add(content, full);
    assert_eq!(craftable_items(&inventory), have(&[(bucket, 2)]));
}

/// A machine with several tags runs the recipes with any of them, and a
/// recipe with several tags runs in machines with any of them, in load
/// order.
#[test]
fn recipes_run_on_any_of_their_tags() {
    let content = fixture();
    let tags = |tags: &[&str]| tags.iter().map(|t| t.to_string()).collect::<Vec<_>>();
    let ids = |tags: &[String]| -> Vec<String> {
        content.recipes_of(tags).map(|r| r.id.clone()).collect()
    };
    assert_eq!(ids(&tags(&["assembling"])), ["fixture:crate"]);
    let both = ids(&tags(&["assembling", "combustion"]));
    assert_eq!(both[0], "fixture:burn_coal");
    assert!(both.contains(&"fixture:crate".to_string()));
    assert!(content.hand_recipes().any(|r| r.id == "fixture:crate"));
    let mut sorted = both.clone();
    sorted.sort();
    assert_eq!(both, sorted, "in load order: each mod's by id");
}

/// An input of several items is named by what their names share.
#[test]
fn inputs_are_named_by_what_their_items_share() {
    let content = fixture();
    let crate_recipe = recipe(content, "fixture:crate");
    let RecipeInput::Item { items, .. } = &crate_recipe.inputs[0] else {
        panic!("an item input");
    };
    assert_eq!(input_name(content, items), "any Planks");
    let log = item(content, "fixture:log", &[("wood", "fixture:oak")]);
    assert_eq!(input_name(content, &[log]), "Oak Log");
}

/// The base game's hand recipes are made from what the terrain gives:
/// oak logs and leaves, stone and grass tufts make every one, a stone
/// pickaxe on an oak handle with its sticks first, and the building
/// blocks' slabs and stairs with their blocks first.
#[test]
fn the_base_game_crafts_from_the_terrain() {
    let content = Content::load(crate::content::MODS_DIR);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let oak = [("wood", "defaria:sailwood")];
    let have = have(&[
        (item(&content, "defaria:log", &oak), 4),
        (item(&content, "defaria:leaves", &oak), 4),
        (content.default_item("defaria:stone").unwrap(), 8),
        (content.default_item("defaria:loose_stone").unwrap(), 4),
        (content.default_item("defaria:ribbon_grass").unwrap(), 16),
    ]);
    for id in [
        "defaria:sticks[wood=defaria:sailwood]",
        "defaria:pickaxe[head=defaria:greystone,wood=defaria:sailwood]",
        "defaria:torch",
        "defaria:stone_slab[rock=defaria:greystone]",
        "defaria:stone_stairs[rock=defaria:greystone]",
        "defaria:stone_vertical_slab[rock=defaria:greystone]",
        "defaria:planks[wood=defaria:sailwood]",
        "defaria:cobblestone[rock=defaria:greystone]",
        "defaria:stone_bricks[rock=defaria:greystone]",
        "defaria:thatch",
        "defaria:stairs(defaria:planks)[wood=defaria:sailwood]",
        "defaria:slab(defaria:cobblestone)[rock=defaria:greystone]",
        "defaria:vertical_slab(defaria:stone_bricks)[rock=defaria:greystone]",
        "defaria:stairs(defaria:thatch)",
        "defaria:stairs(defaria:wool)[color=defaria:white]",
    ] {
        let recipe = recipe(&content, id);
        assert_ne!(craftable(&content, &have, recipe), Craftable::No, "{id}");
    }
    let pickaxe = recipe(
        &content,
        "defaria:pickaxe[head=defaria:greystone,wood=defaria:sailwood]",
    );
    assert_eq!(
        craftable(&content, &have, pickaxe),
        Craftable::WithIntermediates
    );
    // The furnace makes the rest: glass from sand, smooth stone from
    // cobbles.
    for id in [
        "defaria:glass",
        "defaria:smooth_stone[rock=defaria:greystone]",
    ] {
        assert_eq!(recipe(&content, id).tags, ["smelting"], "{id}");
    }
    let glass = recipe(&content, "defaria:glass");
    assert_eq!(
        glass.sure_outputs().collect::<Vec<_>>(),
        [(content.default_item("defaria:glass").unwrap(), 1)]
    );
}

/// Check the base mod's recipes alongside its other terrain crafts. The
/// first light needs neither a tool nor a furnace, even for the paste.
#[test]
fn meadow_plants_make_a_light_by_hand() {
    use crate::{
        game_mode::GameMode,
        hotbar::{ActiveSlot, Hotbar, item_light},
    };

    let content = Content::load(crate::content::MODS_DIR);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let one = |id| content.default_item(id).unwrap();
    let lantern = one("defaria:wick_lantern");
    let make = recipe(&content, "defaria:wick_lantern");
    let tile = recipe(&content, "defaria:light_tile");
    let placed_light = |id| content.state(content.default_state(id).unwrap()).light;
    let grass = one("defaria:ribbon_grass");
    let craft = |carried: &BTreeMap<ItemState, u32>, recipe: &Recipe| {
        let known = crate::recipe_knowledge::known_recipes(
            &content,
            &carried.keys().copied().collect(),
            &default(),
        );
        plan_known(&content, carried, recipe, 1, Known::Only(&known))
    };
    assert_eq!(craft(&have(&[(grass, 2)]), make).units, 0);
    for id in [
        "defaria:wick_tip",
        "defaria:duskbell",
        "defaria:pinlight",
        "defaria:milkcap",
    ] {
        assert_ne!(placed_light(id), [0; 3], "{id}");
        let carried = have(&[(one(id), 1), (grass, 2)]);
        assert_eq!(craft(&have(&[(one(id), 1), (grass, 1)]), make).units, 0);
        let job = craft(&carried, make);
        assert_eq!(job.units, 1, "{id}");
        assert_eq!(job.steps[0].recipe, "defaria:glow_paste");
        assert_eq!(job.steps[1].outputs, [(lantern, 1)]);
        let stone = have(&[(one(id), 1), (one("defaria:stone"), 1)]);
        let job = craft(&stone, tile);
        assert_eq!(job.units, 1, "{id}");
        assert_eq!(job.steps[1].outputs, [(one("defaria:light_tile"), 1)]);
    }

    let tile_light = placed_light("defaria:light_tile");
    let lamp_light = placed_light("defaria:wick_lantern");
    assert!(tile_light.iter().max() < lamp_light.iter().max());
    // The headlamp's levels are the same worn as in the hand, below the
    // lantern's in every colour, and its brightest is above a tile's.
    let id = "defaria:wick_headlamp";
    let worn_light = content.wear(one(id)).unwrap().light;
    assert_eq!(content.item(id).unwrap().light, Some(worn_light));
    assert!(worn_light.iter().max() > tile_light.iter().max());
    for (worn, placed) in worn_light.iter().zip(lamp_light) {
        assert!(*worn < placed, "{worn_light:?} {lamp_light:?}");
    }
    for item in [lantern, one("defaria:light_tile")] {
        let mut bar = Hotbar::default();
        bar.0[0] = Some(item);
        let slot = ActiveSlot(0);
        let placed = content.state(bar.block(slot, &content).unwrap()).light;
        assert_ne!(placed, [0; 3]);
        let mut pack = Inventory::new();
        let light =
            |pack: &Inventory| item_light(&content, &bar, slot, Some(pack), GameMode::Survival);
        assert_eq!(light(&pack), [0; 3]);
        assert!(pack.add(&content, ItemStack::one(item)).is_none());
        assert_eq!(light(&pack), placed);
    }
}

/// What comes in colors is dyed by hand, with dye made from plants or
/// mixed from other dyes along the way.
#[test]
fn the_base_games_colors_come_from_plants() {
    let content = Content::load(crate::content::MODS_DIR);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let one = |id: &str| content.default_item(id).unwrap();
    let bloom = |color: &str| {
        let color = format!("defaria:{color}");
        item(
            &content,
            "defaria:cinderbloom",
            &[("color", color.as_str())],
        )
    };
    let craft = |have: &BTreeMap<ItemState, u32>, id: &str, color: &str| {
        let id = match id.split_once('/') {
            // `dye_wool/slab`: the shape's of `dye_wool`.
            Some((file, shape)) => {
                format!("{file}(defaria:{shape})")
            }
            _ => id.to_owned(),
        };
        let id = format!("defaria:{id}[color=defaria:{color}]");
        craftable(&content, have, recipe(&content, &id))
    };
    let red = have(&[
        (one("defaria:glass"), 4),
        (one("defaria:lamp"), 4),
        (one("defaria:torch"), 4),
        (one("defaria:ribbon_grass"), 24),
        (bloom("red"), 1),
    ]);
    assert_eq!(craft(&red, "bloom", "red"), Craftable::Now);
    // The dye's made first, and white wool from the tufts, cut or not.
    for id in [
        "glass",
        "lamp",
        "torch",
        "wool",
        "wool/slab",
        "wool/vertical_slab",
        "wool/stairs",
    ] {
        let id = format!("dye_{id}");
        assert_eq!(
            craft(&red, &id, "red"),
            Craftable::WithIntermediates,
            "{id}"
        );
        assert_eq!(craft(&red, &id, "blue"), Craftable::No, "{id}");
        // Orange takes yellow too.
        assert_eq!(craft(&red, &id, "orange"), Craftable::No, "{id}");
    }
    // Pieces already cut are dyed as they are.
    for (shape, count) in [("slab", 8), ("vertical_slab", 8), ("stairs", 5)] {
        let dye = item(&content, "defaria:dye", &[("color", "defaria:blue")]);
        let pieces = one(&format!("defaria:{shape}(defaria:wool)"));
        let cut = have(&[(pieces, count), (dye, 1)]);
        let id = format!("dye_wool/{shape}");
        assert_eq!(craft(&cut, &id, "blue"), Craftable::Now, "{id}");
    }
    let mut both = red;
    both.insert(bloom("yellow"), 1);
    assert_eq!(
        craft(&both, "dye_glass", "orange"),
        Craftable::WithIntermediates
    );
}

/// Every color of dye can be made by hand from what the wild plants give
/// when they're picked, and charcoal.
#[test]
fn every_base_dye_comes_from_wild_plants_and_charcoal() {
    let content = Content::load(crate::content::MODS_DIR);
    let mut have: BTreeSet<ItemState> = [content.default_item("defaria:charcoal").unwrap()].into();
    let biomes = (content.planets.iter()).flat_map(|planet| &planet.biomes);
    let features = biomes.flat_map(|biomes| &biomes.list).map(|b| &b.features);
    for cover in features.flat_map(|features| &features.covers) {
        for &block in &cover.blocks {
            have.extend((content.guaranteed_drops(block, None).iter()).map(|&(item, _)| item));
        }
    }
    let hand = [crate::content::HAND.to_owned()];
    loop {
        let before = have.len();
        for recipe in content.recipes_of(&hand) {
            let had = |input: &RecipeInput| have.iter().any(|&item| input.takes(item));
            if recipe.inputs.iter().all(had) {
                have.extend(recipe.sure_outputs().map(|(item, _)| item));
            }
        }
        if have.len() == before {
            break;
        }
    }
    let dye = content.item("defaria:dye").unwrap();
    let missing: Vec<&str> = (dye.first_state..dye.first_state + dye.state_count)
        .map(ItemState)
        .filter(|item| !have.contains(item))
        .filter_map(|item| content.item_name(item))
        .collect();
    assert!(missing.is_empty(), "{missing:?}");
}

/// The same metal runs from its ore through smelting to the finished
/// product. A player searching for the deposit's name can find each step.
#[test]
fn base_metal_names_follow_the_material_through_crafting() {
    let content = Content::load(crate::content::MODS_DIR);
    let name = |state| &content.item_state(state).unwrap().name;
    for (id, metal) in [
        ("defaria:brindle", "Brindle"),
        ("defaria:luma", "Luma"),
        ("defaria:veyrite", "Veyrite"),
    ] {
        let ore = item(
            &content,
            "defaria:stone",
            &[("rock", "defaria:greystone"), ("ore", id)],
        );
        assert_eq!(name(ore), &format!("{metal} Ore in Greystone"));
        let chunk = item(&content, "defaria:metal_chunk", &[("metal", id)]);
        assert_eq!(name(chunk), &format!("{metal} Chunk"));
        let melt = recipe(&content, &format!("defaria:smelt_metal_chunk[metal={id}]"));
        let (ingot, _) = melt.sure_outputs().next().unwrap();
        assert_eq!(name(ingot), &format!("{metal} Ingot"));
        let carried = have(&[
            (ingot, 3),
            (content.default_item("defaria:stick").unwrap(), 1),
        ]);
        // The pickaxe's head is made first.
        for (product, noun, how) in [
            (format!("wire[metal={id}]"), "Wire", Craftable::Now),
            (format!("pipe[metal={id}]"), "Pipe", Craftable::Now),
            (
                format!("metal_pickaxe_head[metal={id}]"),
                "Pickaxe Head",
                Craftable::Now,
            ),
            (
                format!("pickaxe[head={id},wood=defaria:sailwood]"),
                "Pickaxe",
                Craftable::WithIntermediates,
            ),
        ] {
            let recipe = recipe(&content, &format!("defaria:{product}"));
            assert_eq!(craftable(&content, &carried, recipe), how, "{product}");
            let (made, _) = recipe.sure_outputs().next().unwrap();
            assert_eq!(name(made), &format!("{metal} {noun}"));
        }
    }
}

#[test]
fn crates_keep_the_wood_of_five_matching_planks() {
    let content = Content::load(crate::content::MODS_DIR);
    let ingot = item(&content, "defaria:ingot", &[("metal", "defaria:brindle")]);
    let planks = |wood: &str| item(&content, "defaria:planks", &[("wood", wood)]);
    let mixed = have(&[
        (ingot, 1),
        (planks("defaria:sailwood"), 3),
        (planks("defaria:wickwood"), 2),
    ]);
    for wood in [
        "sailwood",
        "wickwood",
        "driftwillow",
        "hushwood",
        "paperthorn",
    ] {
        let wood = format!("defaria:{wood}");
        let make = recipe(&content, &format!("defaria:crate[wood={wood}]"));
        assert_eq!(craftable(&content, &mixed, make), Craftable::No);
        let stock = have(&[(ingot, 1), (planks(&wood), 5)]);
        let made = plan(&content, &stock, make, 1);
        assert_eq!(made.taken().into_iter().collect::<BTreeMap<_, _>>(), stock);
        let result = item(&content, "defaria:crate", &[("wood", &wood)]);
        assert_eq!(made.steps[0].outputs, [(result, 1)]);
    }
}

/// The base game's tools, conduits and machines are made by hand from
/// ingots, glass, planks, sticks and a furnace: the machines from a casing
/// made first, and the tools from their heads.
#[test]
fn the_base_games_machines_are_made_from_ingots() {
    let content = Content::load(crate::content::MODS_DIR);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let one = |id: &str| content.default_item(id).unwrap();
    let ingot = |metal: &str| item(&content, "defaria:ingot", &[("metal", metal)]);
    let carried = have(&[
        (ingot("defaria:brindle"), 12),
        (ingot("defaria:luma"), 4),
        (ingot("defaria:veyrite"), 1),
        (one("defaria:glass"), 4),
        (one("defaria:furnace"), 1),
        (
            item(&content, "defaria:planks", &[("wood", "defaria:sailwood")]),
            5,
        ),
        (
            item(&content, "defaria:stick", &[("wood", "defaria:sailwood")]),
            2,
        ),
        (one("defaria:loose_stone"), 4),
        (one("defaria:lamp"), 1),
    ]);
    for id in [
        "defaria:wire[metal=defaria:luma]",
        "defaria:pipe[metal=defaria:brindle]",
        "defaria:tube[metal=defaria:brindle]",
        "defaria:metal_wrench_head[metal=defaria:brindle]",
        "defaria:bucket",
        "defaria:metal_pickaxe_head[metal=defaria:brindle]",
        "defaria:metal_axe_head[metal=defaria:luma]",
        "defaria:rock_axe_head[rock=defaria:greystone]",
        "defaria:rock_shovel_head[rock=defaria:greystone]",
        "defaria:drill_bit[metal=defaria:brindle]",
        "defaria:drill_body[metal=defaria:brindle]",
        "defaria:saw_chain[metal=defaria:brindle]",
        "defaria:chainsaw_body[metal=defaria:brindle]",
        "defaria:machine_casing",
        "defaria:crate[wood=defaria:sailwood]",
    ] {
        assert_eq!(
            craftable(&content, &carried, recipe(&content, id)),
            Craftable::Now,
            "{id}"
        );
    }
    for id in [
        "defaria:pickaxe[head=defaria:brindle,wood=defaria:sailwood]",
        "defaria:axe[head=defaria:luma,wood=defaria:sailwood]",
        "defaria:shovel[head=defaria:greystone,wood=defaria:sailwood]",
        "defaria:wrench[head=defaria:brindle,wood=defaria:sailwood]",
        "defaria:drill[bit=defaria:brindle,body=defaria:brindle]",
        "defaria:chainsaw[body=defaria:brindle,chain=defaria:brindle]",
    ] {
        assert_eq!(
            craftable(&content, &carried, recipe(&content, id)),
            Craftable::WithIntermediates,
            "{id}"
        );
    }
    for id in [
        "defaria:battery",
        "defaria:combustion_generator",
        "defaria:electric_furnace",
        "defaria:separator",
        "defaria:crusher",
        "defaria:solar_panel",
        "defaria:pump",
        "defaria:outlet",
        "defaria:tank",
        "defaria:powered_lamp",
    ] {
        let machine = recipe(&content, id);
        assert!(machine.has_tag("hand"), "{id}");
        assert_eq!(
            machine.sure_outputs().collect::<Vec<_>>(),
            [(one(id), 1)],
            "{id}"
        );
        assert_eq!(
            craftable(&content, &carried, machine),
            Craftable::WithIntermediates,
            "{id}"
        );
    }
    // Every tool head mends with its own rock or metal.
    for id in [
        "defaria:repair_rock_axe_head[rock=defaria:greystone]",
        "defaria:repair_rock_shovel_head[rock=defaria:greystone]",
        "defaria:repair_metal_pickaxe_head[metal=defaria:brindle]",
        "defaria:repair_metal_axe_head[metal=defaria:luma]",
        "defaria:repair_metal_shovel_head[metal=defaria:veyrite]",
    ] {
        assert!(recipe(&content, id).repair.is_some(), "{id}");
    }
}

/// Mod `test`'s `carve`: a knife, kept, and a plank make two sticks, and
/// a stick more half the time.
fn carving() -> Content {
    let content = test_content(&[(
        "recipes/carve.json5",
        r#"{ tags: "hand",
             inputs: [{ item: "fixture:knife", keep: true }, { item: "fixture:planks", when: { wood: "fixture:oak" } }],
             outputs: [{ item: "fixture:stick", properties: { wood: "fixture:oak" }, count: 2 },
                       { item: "fixture:stick", properties: { wood: "fixture:oak" }, chance: 0.5 }],
             time: 1 }"#,
    )]);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    content
}

/// A kept input is taken with the job and given back to it as each step
/// finishes, so one knife carves as many times as there are planks.
#[test]
fn a_kept_input_is_needed_once_and_not_used_up() {
    let content = carving();
    let knife = content.item("fixture:knife").unwrap().default_state();
    let planks = item(&content, "fixture:planks", &[("wood", "fixture:oak")]);
    let carve = recipe(&content, "test:carve");
    let plan = plan(&content, &have(&[(knife, 1), (planks, 3)]), carve, 3);
    assert_eq!(plan.units, 3);
    assert_eq!(
        sorted(plan.steps[0].from_player.clone()),
        sorted(vec![(knife, 1), (planks, 1)])
    );
    assert_eq!(plan.steps[0].kept, [(knife, 1)]);
    // The knife comes back to the job, so the steps after take it there.
    assert_eq!(plan.steps[1].from_player, [(planks, 1)]);
    assert_eq!(plan.steps[1].from_job, [(knife, 1)]);
    assert_eq!(sorted(plan.taken()), sorted(vec![(knife, 1), (planks, 3)]));
    // Without a knife, nothing.
    assert_eq!(plan_for(&content, &[(planks, 3)], "test:carve", 3).units, 0);
}

/// A plan counts only the guaranteed sticks, even over a large batch.
#[test]
fn a_plan_only_counts_guaranteed_outputs() {
    let content = carving();
    let knife = content.default_item("fixture:knife").unwrap();
    let planks = item(&content, "fixture:planks", &[("wood", "fixture:oak")]);
    let stick = item(&content, "fixture:stick", &[("wood", "fixture:oak")]);
    let plan = plan_for(&content, &[(knife, 1), (planks, 200)], "test:carve", 200);
    assert_eq!(plan.units, 200);
    assert!(plan.steps.iter().all(|step| step.outputs == [(stick, 2)]));
}

/// A tool kept along a chain of recipes is found whatever order a
/// recipe lists its inputs in: the ingredient's step gives it back to the
/// job before the step that needs it again looks.
#[test]
fn a_kept_tool_serves_a_chain_of_recipes() {
    let content = test_content(&[
        (
            "recipes/rod.json5",
            r#"{ tags: "hand",
                 inputs: [{ item: "fixture:knife", keep: true }, { item: "fixture:stick", when: { wood: "fixture:oak" } }],
                 outputs: [{ item: "fixture:glass" }], time: 1 }"#,
        ),
        (
            "recipes/whittle.json5",
            r#"{ tags: "hand",
                 inputs: [{ item: "fixture:knife", keep: true }, { item: "fixture:planks", when: { wood: "fixture:oak" } }],
                 outputs: [{ item: "fixture:stick", properties: { wood: "fixture:oak" } }], time: 1 }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let knife = content.item("fixture:knife").unwrap().default_state();
    let planks = item(&content, "fixture:planks", &[("wood", "fixture:oak")]);
    let plan = plan_for(&content, &[(knife, 1), (planks, 2)], "test:rod", 2);
    assert_eq!(plan.units, 2);
    // One knife, taken once.
    assert_eq!(sorted(plan.taken()), sorted(vec![(knife, 1), (planks, 2)]));
}

/// A plan only uses recipes the player knows: without the sticks recipe,
/// a pickaxe can't be made from logs, though its own recipe is known.
#[test]
fn plans_use_only_known_recipes() {
    use crate::recipe_knowledge::Known;
    let content = fixture();
    let log = item(content, "fixture:log", &[("wood", "fixture:oak")]);
    let stone = content.default_item("fixture:stone").unwrap();
    let have = have(&[(log, 3), (stone, 3)]);
    let pickaxe = recipe(content, OAK_PICKAXE);
    assert_eq!(plan(content, &have, pickaxe, 1).units, 1);
    let only_pickaxe: std::collections::BTreeSet<String> = [OAK_PICKAXE.to_owned()].into();
    let known = Known::Only(&only_pickaxe);
    assert_eq!(plan_known(content, &have, pickaxe, 1, known).units, 0);
    assert_eq!(
        craftable_known(content, &have, pickaxe, known),
        Craftable::No
    );
    // Not known itself: nothing, whatever's carried.
    let only_sticks: std::collections::BTreeSet<String> = [OAK_STICKS.to_owned()].into();
    assert_eq!(
        plan_known(content, &have, pickaxe, 1, Known::Only(&only_sticks)).units,
        0
    );
    // Knowing every recipe along the way: one.
    let all: std::collections::BTreeSet<String> =
        content.recipes.iter().map(|r| r.id.clone()).collect();
    assert_eq!(
        plan_known(content, &have, pickaxe, 1, Known::Only(&all)).units,
        1
    );
}

/// Something a recipe gives beside its first item isn't a reason to make
/// it, but is used once it's there: glass that's only a by-product of
/// planks is never made for its own sake, and saves making more when the
/// planks are wanted too.
#[test]
fn by_products_are_used_but_not_made_for() {
    let content = test_content(&[
        (
            "recipes/crack.json5",
            r#"{ tags: "hand", inputs: [{ item: "fixture:moss" }], outputs: [{ item: "fixture:planks" }, { item: "fixture:glass" }], time: 1 }"#,
        ),
        (
            "recipes/pane.json5",
            r#"{ tags: "hand", inputs: [{ item: "fixture:glass" }], outputs: [{ item: "fixture:knife" }], time: 1 }"#,
        ),
        (
            "recipes/window.json5",
            r#"{ tags: "hand", inputs: [{ item: "fixture:planks" }, { item: "fixture:glass" }], outputs: [{ item: "fixture:knife" }], time: 1 }"#,
        ),
        (
            "recipes/backwards.json5",
            r#"{ tags: "hand", inputs: [{ item: "fixture:glass" }, { item: "fixture:planks" }], outputs: [{ item: "fixture:knife" }], time: 1 }"#,
        ),
    ]);
    let moss = content.default_item("fixture:moss").unwrap();
    let glass = content.default_item("fixture:glass").unwrap();
    assert_eq!(plan_for(&content, &[(moss, 5)], "test:pane", 1).units, 0);
    assert_eq!(plan_for(&content, &[(glass, 1)], "test:pane", 1).units, 1);
    let window = plan_for(&content, &[(moss, 5)], "test:window", 1);
    assert_eq!(window.units, 1);
    assert_eq!(window.taken(), [(moss, 1)]);
    // Inputs are made in the order they're listed, so the glass is wanted
    // before there is any.
    assert_eq!(
        plan_for(&content, &[(moss, 5)], "test:backwards", 1).units,
        0
    );
}

/// The base game's ore gives what's in it and its own rock back, but
/// nothing made of rock cracks ore to get it.
#[test]
fn base_ore_is_never_cracked_for_its_rock() {
    let content = Content::load(crate::content::MODS_DIR);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let ore = item(&content, "defaria:stone", &[("ore", "defaria:brindle")]);
    let log = item(&content, "defaria:log", &[("wood", "defaria:sailwood")]);
    let carried = [(ore, 20), (log, 5)];
    let have = have(&carried);
    let mut made = 0;
    for recipe in content.hand_recipes() {
        let plan = plan(&content, &have, recipe, 1);
        let cracks = recipe.template() == "defaria:refine_ore";
        let spent = plan.taken().iter().any(|&(item, _)| item == ore);
        assert_eq!(spent, cracks && plan.units == 1, "{}", recipe.id);
        made += plan.units;
    }
    assert!(made > 1, "the ore, and what logs make");
    // Every ore asked for is cracked, one at a time.
    let refine = "defaria:refine_ore[metal=defaria:brindle,rock=defaria:greystone]";
    assert_eq!(plan_for(&content, &carried, refine, 50).units, 20);
    // Nor is coal split for its rock, though it is for its coal.
    let coal = item(&content, "defaria:stone", &[("ore", "defaria:volcanite")]);
    let cobbles = "defaria:cobblestone[rock=defaria:greystone]";
    let split = "defaria:split_volcanite[rock=defaria:greystone]";
    assert_eq!(plan_for(&content, &[(coal, 5)], cobbles, 1).units, 0);
    assert_eq!(plan_for(&content, &[(coal, 5)], split, 9).units, 5);
}
