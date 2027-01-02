//! Things to wear through the real game: put on and taken off with the mouse,
//! what they do, and that they're kept, by whoever wears them.

use bevy::{prelude::*, ui::UiGlobalTransform};
use defaria_client::{
    dynamic_light::{DynamicLight, HeldItemLight, ReplicaHandLight},
    inventory_screen::{list::ItemList, page::view::Act, worn::WornSlot},
    ui::ItemSlot,
};
use defaria_core::{
    content::{ItemState, fixture},
    game_mode::GameMode,
    hotbar::Hotbar,
    identity::PlayerId,
    inventory::{Inventory, ItemStack},
    player::{LocalPlayer, Player},
    save::{DataFolder, WorldFolder},
    testing::{MAX_WEIGHT, temp_folder},
    worn::Worn,
};

use super::inventory_screen::{
    act_at, catalog_at, click, drag, hotbar_slot_at, mine_at, open_inventory, search_boxes,
};
use crate::headless::{
    Multiplayer, Script, finish_saving, run_more, server, settle, test_game, test_multiplayer,
    test_player_id,
};

const PACK: &str = "fixture:pack";
const SATCHEL: &str = "fixture:satchel";
const CAP: &str = "fixture:lamp_cap";
/// The light the cap gives off, and the lamp block.
const CAP_LIGHT: Vec3 = Vec3::new(4.0, 9.0, 6.0);
const LAMP_LIGHT: Vec3 = Vec3::new(15.0, 14.0, 12.0);

fn item(id: &str) -> ItemState {
    fixture().default_item(id).unwrap()
}

/// Gives the (only) player just these, on the server.
fn carry_only(app: &mut App, items: &[(&str, u32)]) {
    let world = server(app);
    let mut players = world.query_filtered::<(&mut Inventory, &mut Hotbar), With<Player>>();
    let (mut inventory, mut hotbar) = players.single_mut(world).unwrap();
    for stack in inventory.entries().to_vec() {
        assert!(inventory.remove_kind(&stack, stack.count));
    }
    for slot in 0..9 {
        hotbar.assign(slot, None);
    }
    for &(id, count) in items {
        assert_eq!(
            inventory.add(fixture(), ItemStack::new(item(id), count)),
            None
        );
    }
}

/// What the player wears by slot, and what they carry and can carry, on the
/// server, which their client has the same.
fn state(app: &mut App) -> (Worn, Inventory) {
    let world = server(app);
    let mut players = world.query_filtered::<(&Worn, &Inventory), With<Player>>();
    let (worn, inventory) = players.single(world).unwrap();
    let there = (worn.clone(), inventory.clone());
    let world = app.world_mut();
    let mut own = world.query_filtered::<(&Worn, &Inventory), With<LocalPlayer>>();
    let (worn, inventory) = own.single(world).unwrap();
    assert!(worn.identical(&there.0), "{worn:?} {:?}", there.0);
    assert_eq!(inventory.max_weight, there.1.max_weight);
    there
}

fn slot_at(app: &mut App, slot: &str) -> Vec2 {
    let world = app.world_mut();
    let mut slots = world.query::<(&WornSlot, &UiGlobalTransform)>();
    let mut slots = slots.iter(world);
    let (_, at) = slots.find(|(own, _)| own.0 == slot).expect("a slot");
    at.translation
}

fn at<C: Component>(app: &mut App) -> Vec2 {
    let world = app.world_mut();
    let mut nodes = world.query_filtered::<&UiGlobalTransform, With<C>>();
    nodes.iter(world).next().unwrap().translation
}

fn play(app: &mut App, script: String) {
    run_more(app, &format!("{script}\nwait 3"));
}

/// The light the player gives off, as their client draws it.
fn own_light(app: &mut App) -> Option<Vec3> {
    let world = app.world_mut();
    let mut lights = world.query_filtered::<&DynamicLight, With<HeldItemLight>>();
    let lights: Vec<Vec3> = lights.iter(world).map(|light| light.levels).collect();
    assert!(lights.len() <= 1, "{lights:?}");
    lights.first().copied()
}

/// With the mouse: worn by its button or dragged to its slot, taken off by a
/// click or dragged back, and kept on while what they carry needs it.
#[test]
fn a_pack_is_put_on_and_off_with_the_mouse() {
    let mut app = test_game(Script::parse("camera 40.5 122.56 41.5 0 0\nsettle").unwrap());
    settle(&mut app);
    run_more(&mut app, "hold MouseLeft 1\nwait 1\nhold KeyC 1\nwait 2");
    carry_only(
        &mut app,
        &[(PACK, 2), (SATCHEL, 1), (CAP, 1), ("fixture:stone", 3)],
    );
    run_more(&mut app, "wait 2\nhold KeyE 1\nwait 4");

    let pack = mine_at(&mut app, item(PACK));
    play(&mut app, click("MouseLeft", pack));
    let wear = act_at(&mut app, |act| matches!(act, Act::Wear(_)));
    play(&mut app, click("MouseLeft", wear));
    let (worn, inventory) = state(&mut app);
    assert_eq!(worn.0.keys().collect::<Vec<_>>(), ["back"]);
    assert_eq!(inventory.count(item(PACK)), 1);
    assert_eq!(inventory.max_weight, Some(MAX_WEIGHT + 100.0));

    // A satchel takes its place, and a pack its again, dragged there; neither
    // goes on the head.
    for (id, slot, wears, more) in [
        (SATCHEL, "back", SATCHEL, 40.0),
        (PACK, "head", SATCHEL, 40.0),
        (PACK, "back", PACK, 100.0),
    ] {
        let (from, to) = (mine_at(&mut app, item(id)), slot_at(&mut app, slot));
        play(&mut app, drag("MouseLeft", from, to));
        let (worn, inventory) = state(&mut app);
        assert_eq!((worn.0.len(), worn.0["back"].item), (1, item(wears)));
        assert_eq!(inventory.max_weight, Some(MAX_WEIGHT + more));
    }
    // From the hotbar, which keeps its shortcut.
    run_more(&mut app, "hotbar 5 lamp_cap\nwait 3");
    let (from, to) = (hotbar_slot_at(&mut app, 4), slot_at(&mut app, "head"));
    play(&mut app, drag("MouseLeft", from, to));
    let (worn, _) = state(&mut app);
    let world = app.world_mut();
    let mut bars = world.query_filtered::<&Hotbar, With<LocalPlayer>>();
    assert_eq!(bars.single(world).unwrap().0[4], Some(item(CAP)));
    assert_eq!(worn.0.keys().collect::<Vec<_>>(), ["back", "head"]);
    let (from, to) = (slot_at(&mut app, "head"), at::<ItemList>(&mut app));
    play(&mut app, drag("MouseLeft", from, to));
    let (worn, inventory) = state(&mut app);
    assert_eq!((worn.0.len(), inventory.count(item(CAP))), (1, 1));

    // Onto a hotbar slot, it's put there too; out of the screen, it comes
    // off. Where it wouldn't go fades while it's dragged.
    let bar = |app: &mut App| {
        let world = app.world_mut();
        let mut bars = world.query_filtered::<&Hotbar, With<LocalPlayer>>();
        bars.single(world).unwrap().clone()
    };
    let (head, out) = (slot_at(&mut app, "head"), Vec2::new(100.0, 400.0));
    let [fifth, seventh] = [4, 6].map(|slot| hotbar_slot_at(&mut app, slot));
    play(&mut app, drag("MouseLeft", fifth, head));
    play(&mut app, drag("MouseLeft", head, seventh));
    let (worn, inventory) = state(&mut app);
    assert_eq!((worn.0.len(), inventory.count(item(CAP))), (1, 1));
    assert_eq!(
        (bar(&mut app).0[4], bar(&mut app).0[6]),
        (None, Some(item(CAP)))
    );
    play(&mut app, drag("MouseLeft", seventh, head));
    play(&mut app, drag("MouseLeft", head, out));
    let (worn, inventory) = state(&mut app);
    assert_eq!((worn.0.len(), inventory.count(item(CAP))), (1, 1));
    let faded = |app: &mut App| -> Vec<String> {
        let world = app.world_mut();
        let mut slots = world.query::<(&WornSlot, &ItemSlot)>();
        (slots.iter(world))
            .filter(|(_, shown)| shown.refuses)
            .map(|(slot, _)| slot.0.clone())
            .collect()
    };
    let cap = mine_at(&mut app, item(CAP));
    let (x, y, to) = (cap.x, cap.y, cap - Vec2::new(0.0, 30.0));
    let hold = format!(
        "cursor {x} {y}\nwait 2\npress MouseLeft\nwait 1\ncursor {} {}\nwait 2",
        to.x, to.y
    );
    run_more(&mut app, &hold);
    assert_eq!(faded(&mut app), ["back"]);
    run_more(
        &mut app,
        &format!("cursor {x} {y}\nwait 1\nrelease MouseLeft\nwait 2"),
    );
    assert!(faded(&mut app).is_empty());

    // Dragged as the screen closes, it stays on, though the button's let go
    // outside it once it's open again.
    let back = slot_at(&mut app, "back");
    let script = format!(
        "cursor {} {}\nwait 2\npress MouseLeft\nwait 1\ncursor {} {}\nwait 2\n\
         hold KeyE 1\nwait 4\nhold KeyE 1\nwait 4\nrelease MouseLeft",
        back.x, back.y, out.x, out.y
    );
    play(&mut app, script);
    let (worn, _) = state(&mut app);
    assert_eq!(worn.0.keys().collect::<Vec<_>>(), ["back"]);

    // Full, it stays on; with room, it comes off.
    let each = ItemStack::one(item("fixture:stone")).weight(fixture());
    let full = ((MAX_WEIGHT + 90.0) / each) as u32;
    carry_only(&mut app, &[("fixture:stone", full)]);
    run_more(&mut app, "wait 2");
    let back = slot_at(&mut app, "back");
    for script in [
        click("MouseLeft", back),
        drag("MouseLeft", back, seventh),
        drag("MouseLeft", back, out),
    ] {
        play(&mut app, script);
        let (worn, inventory) = state(&mut app);
        assert_eq!(
            (worn.0.len(), inventory.count(item("fixture:stone"))),
            (1, full)
        );
        assert_eq!(bar(&mut app).0[6], None);
    }
    carry_only(&mut app, &[("fixture:stone", 5)]);
    run_more(&mut app, "wait 2");
    play(&mut app, click("MouseLeft", back));
    let (worn, inventory) = state(&mut app);
    assert_eq!((worn, inventory.count(item(PACK))), (Worn::default(), 1));
    assert_eq!(inventory.max_weight, Some(MAX_WEIGHT));
}

/// In creative, what's worn is dragged there from the catalog, or from a
/// shortcut to something that isn't carried.
#[test]
fn creative_wears_what_it_doesnt_carry() {
    let mut app = open_inventory();
    carry_only(&mut app, &[]);
    let [_, search] = search_boxes(&mut app);
    let search = click("MouseLeft", search);
    play(
        &mut app,
        format!("hotbar 9 lamp_cap\n{search}\ntype satchel"),
    );
    let shortcut = hotbar_slot_at(&mut app, 8);
    for (from, slot) in [
        (catalog_at(&mut app, item(SATCHEL)), "back"),
        (shortcut, "head"),
    ] {
        let to = slot_at(&mut app, slot);
        play(&mut app, drag("MouseLeft", from, to));
    }
    let (worn, inventory) = state(&mut app);
    let worn: Vec<_> = (worn.0.iter())
        .map(|(slot, stack)| (slot.as_str(), stack.item))
        .collect();
    assert_eq!(worn, [("back", item(SATCHEL)), ("head", item(CAP))]);
    assert!(inventory.is_empty());
}

/// A light on the head stays on whatever's in hand, is no brighter for a
/// light there too, is there when the world's played again, and goes when
/// it's taken off.
#[test]
fn a_light_worn_stays_on_through_tools_and_saves() {
    let folder = temp_folder("worn-light");
    let data = temp_folder("worn-light-data");
    let game = || {
        let mut app = test_game(Script::parse("wait 1").unwrap());
        app.insert_resource(WorldFolder(folder.clone()))
            .insert_resource(DataFolder(data.clone()));
        settle(&mut app);
        app
    };
    let mut app = game();
    run_more(&mut app, "hold MouseLeft 1\nwait 1\nhold KeyC 1\nwait 2");
    carry_only(
        &mut app,
        &[
            (CAP, 1),
            ("fixture:pickaxe", 1),
            ("fixture:lamp", 1),
            (PACK, 1),
        ],
    );
    run_more(
        &mut app,
        "hotbar 1 lamp_cap\nhotbar 2 pickaxe\nhotbar 3 lamp\nhotbar 4 pack\nwait 3\n\
         hold Digit1 1\nwait 2",
    );
    assert_eq!(own_light(&mut app), None);
    // Put on with a right click, from the hand.
    run_more(&mut app, "hold MouseRight 1\nwait 4");
    assert_eq!(state(&mut app).0.0["head"].item, item(CAP));
    for (key, light) in [("2", CAP_LIGHT), ("3", LAMP_LIGHT), ("9", CAP_LIGHT)] {
        run_more(&mut app, &format!("hold Digit{key} 1\nwait 3"));
        assert_eq!(own_light(&mut app), Some(light), "slot {key}");
    }
    run_more(
        &mut app,
        "hold Digit4 1\nwait 2\nhold MouseRight 1\nwait 4\nhold Digit2 1\nwait 2",
    );
    run_more(&mut app, "command save\nwait 2");
    finish_saving(&mut app);
    let before = state(&mut app);
    assert_eq!(before.0.0.len(), 2);
    drop(app);

    let mut app = game();
    run_more(&mut app, "wait 3");
    let (worn, inventory) = state(&mut app);
    assert_eq!(worn, before.0);
    assert_eq!(inventory.max_weight, Some(MAX_WEIGHT + 100.0));
    assert_eq!(own_light(&mut app), Some(CAP_LIGHT));
    // To another planet and back: it comes along.
    for planet in ["fixture:masses", "fixture:home"] {
        run_more(&mut app, &format!("command planet {planet}\nwait 10"));
        settle(&mut app);
        assert_eq!(state(&mut app).0, worn, "on {planet}");
    }
    run_more(&mut app, "hold MouseLeft 1\nwait 1\nhold KeyE 1\nwait 4");
    let head = slot_at(&mut app, "head");
    play(&mut app, click("MouseLeft", head));
    assert_eq!(own_light(&mut app), None);
}

/// Someone who dies with a full pack on has it all back in one go from their
/// gravestone, the pack on their back.
#[test]
fn a_full_pack_comes_back_from_the_grave() {
    let mut app = test_game(Script::parse("camera 41.5 102.56 41.5 0 -89\nwait 2").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 36 100 36 46 100 46 stone\nfill 36 101 36 46 110 46 air\nwait 2\n\
         hold MouseLeft 1\nwait 1\nhold KeyC 1\nwait 30",
    );
    carry_only(&mut app, &[(PACK, 1), (CAP, 1)]);
    run_more(
        &mut app,
        "hotbar 1 pack\nhotbar 2 lamp_cap\nwait 3\n\
         hold Digit1 1\nwait 2\nhold MouseRight 1\nwait 3\n\
         hold Digit2 1\nwait 2\nhold MouseRight 1\nwait 3",
    );
    let each = ItemStack::one(item("fixture:stone")).weight(fixture());
    let full = ((MAX_WEIGHT + 90.0) / each) as u32;
    carry_only(&mut app, &[("fixture:stone", full)]);
    run_more(&mut app, "wait 2");
    let (worn, inventory) = state(&mut app);
    assert_eq!(worn.0.len(), 2);
    run_more(&mut app, "health 0\nwait 5");
    let (bare, nothing) = state(&mut app);
    assert_eq!((bare, nothing.entries().len()), (Worn::default(), 0));
    let respawn = at::<defaria_client::death::RespawnButton>(&mut app);
    run_more(
        &mut app,
        &format!("{}\nwait 60", click("MouseLeft", respawn)),
    );
    run_more(
        &mut app,
        "camera 41.5 103.56 41.5 0 -89\nwait 60\nhold MouseRight 1\nwait 10",
    );
    let (again, back) = state(&mut app);
    assert_eq!(again, worn);
    assert_eq!(back.entries(), inventory.entries());
    assert_eq!(back.max_weight, Some(MAX_WEIGHT + 100.0));
}

/// The light on one player's head shows for the other, whatever's in their
/// hand, until it's off.
#[test]
fn another_player_sees_the_light_worn() {
    let mut game = test_multiplayer(2);
    game.settle();
    let wear = |game: &mut Multiplayer, cap: bool| {
        let world = game.server.world_mut();
        let mut players = world.query::<(&PlayerId, &mut Worn, &mut GameMode)>();
        let mut players = players.iter_mut(world);
        let (_, mut worn, mut mode) = players.find(|(id, ..)| **id == test_player_id(0)).unwrap();
        *mode = GameMode::Survival;
        let on = ("head".to_owned(), ItemStack::one(item(CAP)));
        worn.0 = cap.then_some(on).into_iter().collect();
    };
    let seen = |game: &mut Multiplayer| -> Vec<Vec3> {
        let world = game.clients[1].world_mut();
        let mut lights = world.query_filtered::<&DynamicLight, With<ReplicaHandLight>>();
        lights.iter(world).map(|light| light.levels).collect()
    };
    assert_eq!(seen(&mut game), []);
    wear(&mut game, true);
    for key in [1, 5, 9] {
        game.run(0, &format!("hold Digit{key} 1\nwait 4"));
        let lights = seen(&mut game);
        assert_eq!(lights.len(), 1, "slot {key}");
        // The kit's own lamp may be the brighter in hand.
        assert!(lights[0].cmpge(CAP_LIGHT).all(), "slot {key}: {lights:?}");
    }
    // The observer needs both ranges even when one lamp is brighter
    // in every channel. Taking the cap off changes no channel maximum.
    let sources = |game: &mut Multiplayer| {
        let world = game.clients[1].world_mut();
        let mut lights =
            world.query_filtered::<&defaria_core::replication::HandLight, With<ReplicaHandLight>>();
        lights.single(world).unwrap().sources().collect::<Vec<_>>()
    };
    super::multiplayer::first_player_holds(&mut game, "fixture:lamp");
    game.run(0, "wait 5");
    assert_eq!(sources(&mut game), [[4, 9, 6], [15, 14, 12]]);
    super::multiplayer::first_player_holds(&mut game, "fixture:long_lamp");
    game.run(0, "wait 5");
    let world = game.clients[1].world_mut();
    let mut lights =
        world.query_filtered::<&defaria_core::replication::HandLight, With<ReplicaHandLight>>();
    assert_eq!(
        lights
            .single(world)
            .unwrap()
            .visual_sources()
            .collect::<Vec<_>>(),
        [([4, 9, 6], false), ([15, 14, 12], true)]
    );
    wear(&mut game, false);
    super::multiplayer::first_player_holds(&mut game, "fixture:lamp");
    game.run(0, "wait 5");
    assert_eq!(sources(&mut game), [[15, 14, 12]]);
    let world = game.server.world_mut();
    for mut hotbar in world.query::<&mut Hotbar>().iter_mut(world) {
        *hotbar = Hotbar::default();
    }
    game.run(0, "wait 4");
    assert_eq!(seen(&mut game), []);
}
