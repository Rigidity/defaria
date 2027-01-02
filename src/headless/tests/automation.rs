//! Automation from end to end: the base game's factory of
//! `scenarios/automation.txt`, from ore and oil to what's in its last crate,
//! through a power cut; making its poles and machines in survival; and
//! telling a machine what to make.

use bevy::{ecs::system::RunSystemOnce, prelude::*};
use defaria_client::{machine_screen::MachineScreen, net::ToServer};
use defaria_core::{
    content::{BlockState, Content, ItemState, RecipeInput, RecipeOutput},
    inventory::{Inventory, ItemStack},
    machine::{EnergyBuffer, Order, Orders, Slots},
    net::{ClientMessage, Transfer},
    player::Player,
    recipe::{RecipeProgress, RecipeStatus},
    world::Voxels,
};
use defaria_server::{
    block_entity::BlockEntities,
    network::{Carried, Networks, energy::EnergyReport},
};

use crate::headless::{Script, run_more, server, server_world, settle, test_game};

/// Where things are in the factory.
const MAST: IVec3 = IVec3::new(41, 81, 37);
const QUARRY: IVec3 = IVec3::new(55, 81, 35);
const ROCK: IVec3 = IVec3::new(62, 82, 35);
const INGOTS: IVec3 = IVec3::new(66, 82, 45);
const PRODUCTS: IVec3 = IVec3::new(66, 82, 48);
/// What its two Fabricators are told to make.
const MAKES: [&str; 2] = ["defaria:machine_casing", "defaria:wire[metal=defaria:luma]"];

fn content(app: &App) -> Content {
    server_world(app).resource::<Content>().clone()
}

/// What's in the machine at `pos`.
fn held(app: &App, pos: IVec3) -> Vec<ItemStack> {
    let world = server_world(app);
    let entity = world.resource::<BlockEntities>().get(pos).unwrap();
    let slots = &world.get::<Slots>(entity).unwrap().0;
    (slots
        .iter()
        .flat_map(|group| group.slots.iter().flatten())
        .cloned())
    .collect()
}

/// How many of the item `id` with these properties are in `stacks`.
fn count(content: &Content, stacks: &[ItemStack], id: &str, values: &[(&str, &str)]) -> u32 {
    let item: ItemState = content.item(id).unwrap().state(values).unwrap();
    (stacks.iter().filter(|stack| stack.item == item))
        .map(|stack| stack.count)
        .sum()
}

/// How much Brindle and Luma there is between the quarry and the last
/// crate, in the ground, machines and tubes and in what's made of them, in
/// whatever part of an ingot makes all of it whole.
fn metal(app: &mut App) -> [u32; 2] {
    let content = content(app);
    let world = server(app);
    let mut stacks: Vec<ItemStack> = Vec::new();
    for slots in world.query::<&Slots>().iter(world) {
        stacks.extend(
            slots
                .0
                .iter()
                .flat_map(|group| group.slots.iter().flatten())
                .cloned(),
        );
    }
    stacks.extend(
        world
            .query::<&Carried>()
            .iter(world)
            .map(|carried| carried.stack.clone()),
    );
    // What a machine's working on is out of its slots until it's done.
    for progress in world.query::<&RecipeProgress>().iter(world) {
        let Some(recipe) = progress.recipe.as_deref().and_then(|id| content.recipe(id)) else {
            continue;
        };
        for input in &recipe.inputs {
            if let RecipeInput::Item { items, count, .. } = input {
                stacks.push(ItemStack::new(items[0], *count));
            }
        }
    }
    let ground: Vec<BlockState> = world
        .run_system_once(|voxels: Voxels| {
            let shaft = (-15..0).flat_map(|y| {
                (-1..=1).flat_map(move |x| (-1..=1).map(move |z| QUARRY + IVec3::new(x, y, z)))
            });
            shaft
                .map(|pos| voxels.get(pos).unwrap())
                .collect::<Vec<_>>()
        })
        .unwrap();
    // What they take is the base game's to change.
    let [(casing_takes, casings), (wire_takes, wires)] = MAKES.map(|id| {
        let recipe = content.recipe(id).unwrap();
        match (&recipe.inputs[..], &recipe.outputs[..]) {
            ([RecipeInput::Item { count, .. }], [RecipeOutput::Item(made)]) => (*count, made.min),
            other => panic!("{other:?}"),
        }
    });
    ["defaria:brindle", "defaria:luma"].map(|metal| {
        let rock = [("ore", metal), ("rock", "defaria:greystone")];
        let ore = content.block_state("defaria:stone", &rock).unwrap();
        let ore = ground.iter().filter(|&&state| state == ore).count() as u32
            + count(&content, &stacks, "defaria:stone", &rock);
        let of = |id: &str| count(&content, &stacks, id, &[("metal", metal)]);
        let in_casings = match metal {
            "defaria:brindle" => count(&content, &stacks, "defaria:machine_casing", &[]),
            _ => 0,
        };
        let whole = ore + of("defaria:metal_chunk") + of("defaria:ingot");
        whole * casings * wires
            + in_casings * casing_takes * wires
            + of("defaria:wire") * wire_takes * casings
    })
}

fn consumed(app: &App) -> u64 {
    let world = server_world(app);
    let id = world
        .resource::<Networks>()
        .at(QUARRY + IVec3::NEG_Z)
        .unwrap();
    world.resource::<EnergyReport>().networks[&id].consumed()
}

/// The factory mines, separates, smelts and makes casings and wire out of
/// nothing but the oil and ore in the ground. A pole down stops it, and the
/// pole put back starts it again, with no metal made or lost all along.
#[test]
fn a_factory_makes_casings_and_wire_through_a_power_cut() {
    let scene = include_str!("../../../scenarios/automation.txt");
    let (setup, _) = scene.split_once("# It starts.").unwrap();
    let mut app = test_game(Script::parse(&format!("mods mods\n{setup}")).unwrap());
    run_more(&mut app, "wait 2");
    let content = content(&app);
    // What their screens were clicked on.
    let world = server(&mut app);
    let orders = |world: &mut World, pos: IVec3| {
        let entity = world.resource::<BlockEntities>().get(pos).unwrap();
        world.get::<Orders>(entity).unwrap().clone()
    };
    for (x, makes) in [58, 62].into_iter().zip(MAKES) {
        let told = orders(world, IVec3::new(x, 82, 45)).make;
        assert_eq!(told, [makes], "at {x}");
    }
    for (pos, kinds) in [(ROCK, 1), (INGOTS, 2)] {
        let keep = orders(world, pos).keep;
        assert_eq!(keep["items"].only.as_ref().unwrap().len(), kinds, "{pos}");
    }
    run_more(&mut app, "put 30 84 38 items 60 charcoal\nwait 2");
    let before = metal(&mut app);
    assert!(before.iter().all(|&metal| metal > 0), "{before:?}");

    let made = |app: &App| {
        let stacks = held(app, PRODUCTS);
        let wire = [("metal", "defaria:luma")];
        [
            count(&content, &stacks, "defaria:machine_casing", &[]),
            count(&content, &stacks, "defaria:wire", &wire),
        ]
    };
    run_more(&mut app, "wait 3000");
    let first = made(&app);
    assert!(first.iter().all(|&made| made > 0), "{first:?}");
    assert!(consumed(&app) > 0);
    let rock = content.default_item("defaria:stone").unwrap();
    let rocks = |pos| held(&app, pos).iter().all(|stack| stack.item == rock);
    assert!(rocks(ROCK) && held(&app, ROCK)[0].count > 1);

    // The mast at the power station comes down: its cables with it. What
    // the machines hold runs them a little longer.
    let [x, y, z] = MAST.to_array();
    let top = y + 4;
    let pole = "power_pole[metal=luma]";
    run_more(
        &mut app,
        &format!("fill {x} {y} {z} {x} {top} {z} air\nwait 1200"),
    );
    let out = made(&app);
    assert_eq!(consumed(&app), 0);
    run_more(&mut app, "wait 300");
    assert_eq!(made(&app), out, "nothing's made without power");

    run_more(
        &mut app,
        &format!("fill {x} {y} {z} {x} {top} {z} {pole}\nwait 60"),
    );
    assert!(consumed(&app) > 0);
    // As long as it takes for both to come out again, up to a minute and a
    // half.
    for _ in 0..9 {
        run_more(&mut app, "wait 600");
        if made(&app).iter().zip(out).all(|(&made, out)| made > out) {
            break;
        }
    }
    let after = made(&app);
    assert!(after[0] > out[0] && after[1] > out[1], "{out:?} {after:?}");
    assert_eq!(metal(&mut app), before);
}

/// The base game's separator gives only chunks below and only rock at its
/// sides, though the other has nowhere else to go: one with a crate under
/// it, one on its left and one on its right.
#[test]
fn a_separators_rock_and_chunks_go_their_own_ways() {
    let mut app = test_game(Script::parse("mods mods\nwait 2").unwrap());
    settle(&mut app);
    run_more(&mut app, "fill 50 80 30 68 90 40 air");
    let ways = [(52, 0_i32), (58, -1), (64, 1)];
    for (x, side) in ways {
        let to = x + side;
        run_more(
            &mut app,
            &format!(
                "fill {x} 85 35 {x} 85 35 separator[facing=south]\n\
                 fill {to} 84 35 {to} {} 35 tube\n\
                 fill {to} 83 35 {to} 83 35 crate\n\
                 wait 5\n\
                 put {x} 85 35 input 3 stone[ore=luma]",
                84 + side.abs()
            ),
        );
        let world = server(&mut app);
        let separator = IVec3::new(x, 85, 35);
        let entity = world.resource::<BlockEntities>().get(separator).unwrap();
        let mut energy = world.get_mut::<EnergyBuffer>(entity).unwrap();
        energy.stored = energy.capacity;
    }
    run_more(&mut app, "wait 900");
    let content = content(&app);
    let rock = content.default_item("defaria:stone").unwrap();
    for (x, side) in ways {
        let went = held(&app, IVec3::new(x + side, 83, 35));
        assert!(!went.is_empty(), "at {x}");
        let right = |stack: &ItemStack| (stack.item == rock) == (side != 0);
        assert!(went.iter().all(right), "at {x}: {went:?}");
    }
}

/// Poles and a Fabricator are made by hand in the base game's survival, by
/// someone who's only picked up what goes into them.
#[test]
fn poles_and_a_fabricator_are_made_in_survival() {
    let mut app = test_game(Script::parse("mods mods\nwait 2").unwrap());
    settle(&mut app);
    // (They start in creative here, with nothing known.)
    run_more(
        &mut app,
        "hold KeyC 1\nwait 5\n\
         give log 1\n\
         give ingot[metal=brindle] 1\n\
         give machine_casing 1\n\
         give motor 1\n\
         give circuit 2\n\
         wait 10",
    );
    let content = content(&app);
    for recipe in [
        "defaria:power_pole[metal=defaria:brindle]",
        "defaria:fabricator",
    ] {
        let craft = ClientMessage::Craft {
            recipe: recipe.to_owned(),
            count: 1,
            keep: Vec::new(),
        };
        (app.world_mut()).write_message(ToServer(craft));
    }
    run_more(&mut app, "wait 400");
    let world = server(&mut app);
    let mut players =
        world.query_filtered::<(&Inventory, &defaria_core::game_mode::GameMode), With<Player>>();
    let (inventory, mode) = players.single(world).unwrap();
    assert_eq!(*mode, defaria_core::game_mode::GameMode::Survival);
    let pole = (content.item("defaria:power_pole").unwrap())
        .state(&[("metal", "defaria:brindle")])
        .unwrap();
    let fabricator = content.default_item("defaria:fabricator").unwrap();
    assert_eq!((inventory.count(pole), inventory.count(fabricator)), (4, 1));
    let left = ["defaria:motor", "defaria:circuit", "defaria:machine_casing"]
        .map(|id| inventory.count(content.default_item(id).unwrap()));
    assert_eq!(left, [0; 3]);
}

/// Told to make sticks on its screen, an assembler makes them of the planks
/// it has, and told to make something else it hands the rest back. In
/// survival it's told only what the player knows how to make.
#[test]
fn a_machine_makes_what_its_told_on_its_screen() {
    let mut app = test_game(Script::parse("camera 64.5 70.5 92.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 60 66 84 68 74 92 air\n\
         fill 64 70 89 64 70 89 assembler\n\
         fill 67 70 89 67 70 89 assembler\n\
         fill 65 70 89 65 70 89 creative_generator[facing=south]\n\
         fill 63 69 88 66 69 88 stone\n\
         fill 64 70 88 65 70 88 wire\n\
         wait 30\n\
         hold MouseLeft 1\n\
         wait 1\n\
         hold MouseRight 1\n\
         wait 5",
    );
    let pos = IVec3::new(64, 70, 89);
    let mut screens = app.world_mut().query::<&MachineScreen>();
    assert_eq!(screens.single(app.world()).unwrap().pos, pos);
    let status = |app: &App| {
        let world = server_world(app);
        let entity = world.resource::<BlockEntities>().get(pos).unwrap();
        let progress = world.get::<RecipeProgress>(entity).unwrap();
        (
            progress.status,
            world.get::<Orders>(entity).unwrap().make.clone(),
        )
    };
    assert_eq!(status(&app), (RecipeStatus::NothingChosen, Vec::new()));

    let tell = |app: &mut App, recipe: &str| {
        let order = Order::Make(vec![recipe.to_owned()]);
        app.world_mut()
            .write_message(ToServer(ClientMessage::Order { pos, order }));
        run_more(app, "wait 120");
    };
    let content = content(&app);
    let sticks = (content.recipes.iter())
        .find(|recipe| recipe.id.starts_with("fixture:sticks") && recipe.id.contains("oak"))
        .unwrap();
    tell(&mut app, &sticks.id);
    // Only the one whose screen is open.
    let beside = IVec3::new(67, 70, 89);
    let order = Order::Make(vec![sticks.id.clone()]);
    (app.world_mut()).write_message(ToServer(ClientMessage::Order { pos: beside, order }));
    run_more(&mut app, "wait 5");
    let world = server_world(&app);
    let entity = world.resource::<BlockEntities>().get(beside).unwrap();
    assert!(world.get::<Orders>(entity).unwrap().make.is_empty());
    run_more(&mut app, "put 64 70 89 input 7 planks[wood=oak]\nwait 120");
    let oak = [("wood", "fixture:oak")];
    let stacks = held(&app, pos);
    assert_eq!(count(&content, &stacks, "fixture:stick", &oak), 12);
    assert_eq!(count(&content, &stacks, "fixture:planks", &oak), 1);

    let planks = |app: &mut App| {
        let world = server(app);
        let mut players = world.query_filtered::<&Inventory, With<Player>>();
        let item = content.item("fixture:planks").unwrap().state(&oak).unwrap();
        players.single(world).unwrap().count(item)
    };
    let carried = planks(&mut app);
    let other = (content.recipes.iter())
        .find(|recipe| recipe.id.starts_with("fixture:sticks") && recipe.id != sticks.id)
        .unwrap();
    tell(&mut app, &other.id);
    assert_eq!(status(&app).1, std::slice::from_ref(&other.id));
    assert_eq!(planks(&mut app), carried + 1);
    // Nor does it take them by hand now.
    let item = content.item("fixture:planks").unwrap().state(&oak).unwrap();
    let put = Transfer::IntoMachine {
        kind: ItemStack::one(item),
        count: 1,
        first: None,
    };
    (app.world_mut()).write_message(ToServer(ClientMessage::Transfer(put)));
    run_more(&mut app, "wait 5");
    assert_eq!(planks(&mut app), carried + 1);

    // Nothing that isn't known, in survival.
    run_more(&mut app, "press Escape\nwait 1\nrelease Escape\nwait 2");
    tell(&mut app, &sticks.id);
    let told = std::slice::from_ref(&other.id);
    assert_eq!(status(&app).1, told, "its screen's closed");
    let world = server(&mut app);
    for mut mode in world
        .query::<&mut defaria_core::game_mode::GameMode>()
        .iter_mut(world)
    {
        *mode = defaria_core::game_mode::GameMode::Survival;
    }
    run_more(&mut app, "hold MouseRight 1\nwait 5");
    let unknown = (content.recipes.iter())
        .find(|recipe| recipe.id.starts_with("fixture:chainsaw"))
        .unwrap();
    tell(&mut app, &unknown.id);
    assert_eq!(status(&app).1, std::slice::from_ref(&other.id));
}

/// A click on a row of what a machine makes has it make that, and another
/// click stops it; and the switch and buttons under storage's slots say
/// what tubes bring it.
#[test]
fn a_machine_is_told_by_clicks_on_its_screen() {
    use bevy::ui::UiGlobalTransform;
    use defaria_client::machine_screen::{
        keeping::{MostButton, OnlyToggle},
        makes::MakesRow,
    };

    let mut app = test_game(Script::parse("camera 64.5 70.5 92.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 60 66 84 68 74 92 air\n\
         fill 64 70 89 64 70 89 assembler\n\
         wait 30\n\
         hold MouseLeft 1\n\
         wait 1\n\
         hold MouseRight 1\n\
         wait 5",
    );
    let pos = IVec3::new(64, 70, 89);
    let orders = |app: &App| {
        let world = server_world(app);
        let entity = world.resource::<BlockEntities>().get(pos).unwrap();
        world.get::<Orders>(entity).unwrap().clone()
    };
    let click = |app: &mut App, at: Vec2| {
        let script = format!("cursor {} {}\nwait 1\nhold MouseLeft 1\nwait 3", at.x, at.y);
        run_more(app, &script);
    };
    // The top one, which is in view.
    let world = app.world_mut();
    let mut rows = world.query::<(&MakesRow, &UiGlobalTransform)>();
    let (row, at) = (rows.iter(world))
        .map(|(row, at)| (row.clone(), at.translation))
        .min_by(|(_, a), (_, b)| a.y.total_cmp(&b.y))
        .unwrap();
    let told: Vec<String> = row.recipes().cloned().collect();
    // None of what it takes goes in, though they carry it.
    let content_now = content(&app);
    let recipe = content_now.recipe(&told[0]).unwrap();
    let world = server(&mut app);
    let mut players = world.query_filtered::<&mut Inventory, With<Player>>();
    let mut inventory = players.single_mut(world).unwrap();
    for input in &recipe.inputs {
        if let RecipeInput::Item { items, count, .. } = input {
            inventory.add(&content_now, ItemStack::new(items[0], *count));
        }
    }
    run_more(&mut app, "wait 2");
    click(&mut app, at);
    assert!(held(&app, pos).is_empty());
    assert!(!told.is_empty());
    assert_eq!(orders(&app).make, told);
    // The second click of a double click doesn't undo it.
    click(&mut app, at);
    assert_eq!(orders(&app).make, told);
    run_more(&mut app, "wait 35");
    click(&mut app, at);
    assert!(orders(&app).make.is_empty());

    run_more(
        &mut app,
        "press Escape\nwait 1\nrelease Escape\nwait 2\n\
         fill 64 70 89 64 70 89 store\n\
         wait 5\n\
         put 64 70 89 items 3 glass\n\
         hold MouseRight 1\n\
         wait 5",
    );
    let world = app.world_mut();
    let mut toggles = world.query_filtered::<&UiGlobalTransform, With<OnlyToggle>>();
    let only = toggles.single(world).unwrap().translation;
    let mut buttons = world.query::<(&MostButton, &UiGlobalTransform)>();
    let less = (buttons.iter(world))
        .find(|(button, _)| !button.up)
        .unwrap()
        .1
        .translation;
    click(&mut app, only);
    let glass = content(&app).default_item("fixture:glass").unwrap();
    assert_eq!(orders(&app).keep["items"].only, Some(vec![glass]));
    click(&mut app, less);
    click(&mut app, less);
    // 500, then 250: it holds 900.
    assert_eq!(orders(&app).keep["items"].most, Some(250));
    click(&mut app, only);
    assert_eq!(orders(&app).keep["items"].only, None);
}

/// The screen of a machine that's told what to make says what it's told, or
/// to pick something, and what it waits for; its search narrows the list,
/// which stays in one order, with the one picked marked and in view.
#[test]
fn a_machines_screen_shows_what_its_told_to_make() {
    use bevy::ui::UiGlobalTransform;
    use defaria_client::{
        inventory_screen::search::SearchBox,
        machine_screen::makes::{MakesList, MakesRow},
        ui::UiTheme,
    };

    let mut app = test_game(Script::parse("camera 64.5 70.5 92.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 60 66 84 68 74 92 air\n\
         fill 64 70 89 64 70 89 assembler\n\
         wait 30\n\
         hold MouseLeft 1\n\
         wait 1\n\
         hold MouseRight 1\n\
         wait 5",
    );
    // Each row's first recipe, its middle and whether it's marked, in order.
    let rows = |app: &mut App| -> Vec<(String, Vec2, bool)> {
        let world = app.world_mut();
        let marked = BackgroundColor(world.resource::<UiTheme>().slot_selected_fill);
        let mut rows = world.query::<(&MakesRow, &UiGlobalTransform, &BackgroundColor)>();
        let mut rows: Vec<_> = (rows.iter(world))
            .map(|(row, at, fill)| {
                let first = row.recipes().next().unwrap().clone();
                (first, at.translation, *fill == marked)
            })
            .collect();
        rows.sort_by(|(_, a, _), (_, b, _)| a.y.total_cmp(&b.y));
        rows
    };
    let names = |rows: &[(String, Vec2, bool)]| -> Vec<String> {
        rows.iter().map(|(name, ..)| name.clone()).collect()
    };
    let marked = |rows: &[(String, Vec2, bool)]| -> Vec<String> {
        (rows.iter().filter(|(.., marked)| *marked))
            .map(|(name, ..)| name.clone())
            .collect()
    };
    let says = |app: &mut App, words: &str| {
        let world = app.world_mut();
        let mut texts = world.query::<&Text>();
        texts.iter(world).any(|text| text.0 == words)
    };
    let click = |app: &mut App, at: Vec2| {
        let script = format!("cursor {} {}\nwait 1\nhold MouseLeft 1\nwait 5", at.x, at.y);
        run_more(app, &script);
    };
    // (Its list's, which is on the right.)
    let search = |app: &mut App| {
        let world = app.world_mut();
        let mut boxes = world.query_filtered::<&UiGlobalTransform, With<SearchBox>>();
        (boxes.iter(world).map(|at| at.translation))
            .max_by(|a, b| a.x.total_cmp(&b.x))
            .unwrap()
    };

    let pick = "Pick something for it to make";
    assert!(says(&mut app, pick));
    let all = rows(&mut app);
    assert!(marked(&all).is_empty());

    // Found by a word that only its row says of it.
    let box_at = search(&mut app);
    click(&mut app, box_at);
    run_more(&mut app, "type pickaxe birch\nwait 3");
    let birch = rows(&mut app);
    assert!(!birch.is_empty());
    let wood =
        |(name, ..): &(String, Vec2, bool)| name.contains("pickaxe") && name.contains("birch");
    assert!(birch.iter().all(wood), "{birch:?}");
    let erase = "hold Backspace 1\nwait 1\n".repeat("pickaxe birch".len());
    run_more(&mut app, &erase);

    // One that's well down the list, found by its name.
    run_more(&mut app, "type wrench\nwait 3");
    let found = rows(&mut app);
    assert!(!found.is_empty() && found.len() < all.len(), "{found:?}");
    assert!(found.iter().all(|(name, ..)| name.contains("wrench")));
    let (wrench, at, _) = found[0].clone();
    let place = names(&all).iter().position(|name| *name == wrench).unwrap();
    assert!(place > 10, "it'd be in view anyway: {place}");
    click(&mut app, at);
    assert_eq!(marked(&rows(&mut app)), std::slice::from_ref(&wrench));
    assert!(!says(&mut app, pick));
    // Looked through for something else and back, it's in the same order.
    click(&mut app, box_at);
    let erase = "hold Backspace 1\nwait 1\n".repeat("wrench".len());
    run_more(&mut app, &format!("{erase}wait 3"));
    assert_eq!(names(&rows(&mut app)), names(&all));

    // What it waits for, then what it makes once it has that.
    let pos = IVec3::new(64, 70, 89);
    let of = content(&app);
    let recipe = of.recipe(&wrench).unwrap();
    let takes: Vec<(ItemState, u32)> = (recipe.inputs.iter())
        .filter_map(|input| match input {
            RecipeInput::Item { items, count, .. } => Some((items[0], *count)),
            _ => None,
        })
        .collect();
    let named: Vec<String> = (takes.iter())
        .map(|&(item, count)| format!("{count} {}", of.item_name(item).unwrap()))
        .collect();
    let waiting = format!("Waiting for {}", named.join(", "));
    assert!(says(&mut app, &waiting), "{waiting}");
    let world = server(&mut app);
    let entity = world.resource::<BlockEntities>().get(pos).unwrap();
    let mut slots = world.get_mut::<Slots>(entity).unwrap();
    for (slot, &(item, count)) in takes.iter().enumerate() {
        slots.0[0].slots[slot] = Some(ItemStack::new(item, count));
    }
    run_more(&mut app, "wait 15");
    let makes = of.item_name(recipe.makes().unwrap()).unwrap();
    assert!(says(&mut app, &format!("Makes {makes}")), "{makes}");

    // Opened again, with the search empty, it's all there in the same order,
    // scrolled to the one it makes.
    run_more(
        &mut app,
        "press Escape\nwait 1\nrelease Escape\nwait 3\nhold MouseRight 1\nwait 8",
    );
    let again = rows(&mut app);
    assert_eq!(names(&again), names(&all));
    assert_eq!(marked(&again), [wrench]);
    let world = app.world_mut();
    let mut lists = world.query_filtered::<(&ComputedNode, &UiGlobalTransform), With<MakesList>>();
    let (node, list_at) = lists.single(world).unwrap();
    let (at, half) = (again[place].1, node.size().y / 2.0);
    assert!(
        (at.y - list_at.translation.y).abs() < half,
        "{at} of {node:?}"
    );
}
