//! Crates limited by weight alone (`max_weight`), through the real game: the
//! fixture's bin, holding more kinds than fit on screen.

use bevy::{
    ecs::system::RunSystemOnce, picking::hover::Hovered, prelude::*, ui::UiGlobalTransform,
};
use defaria_client::machine_screen::{
    MachineSlot,
    by_weight::{WeightSlots, arrange_by_weight},
    moving::TakeButton,
};
use defaria_core::{
    content::{Content, ItemState, block, fixture},
    game_mode::GameMode,
    hotbar::Hotbar,
    inventory::{Inventory, ItemStack, model::is_unique},
    machine::{SlotGroup, Slots},
    player::{LocalPlayer, Player},
    world::Voxels,
};
use defaria_server::block_entity::BlockEntities;

use super::inventory_screen::{click, drag, hotbar_slot_at};
use crate::headless::{
    Script, run_more, server, server_world, settle, test_game, test_multiplayer,
};

/// Where the bin goes: three blocks in front of the camera.
const BIN: IVec3 = IVec3::new(64, 70, 89);
const SCENE: &str = "camera 64.5 70.7 92.5 0 0\nfill 60 66 84 68 74 94 air\nfill 60 68 84 68 68 94 stone\n\
    fill 64 70 89 64 70 89 bin\nwait 2\nhold MouseLeft 1\nwait 1";

/// The first `count` kinds of item that count together.
fn kinds(content: &Content, count: usize) -> Vec<ItemState> {
    (0..content.item_states.len() as u32)
        .map(ItemState)
        .filter(|&item| !is_unique(content, item))
        .take(count)
        .collect()
}

/// Puts one of each of `kinds` in the bin.
fn fill(server: &mut World, kinds: &[ItemState]) {
    let entity = server.resource::<BlockEntities>().get(BIN).unwrap();
    let mut slots = server.get_mut::<Slots>(entity).unwrap();
    for &kind in kinds {
        assert_eq!(slots.0[0].insert(fixture(), ItemStack::one(kind)), None);
    }
}

fn in_bin(server: &World) -> SlotGroup {
    let entity = server.resource::<BlockEntities>().get(BIN).unwrap();
    server.get::<Slots>(entity).unwrap().0[0].clone()
}

fn own(client: &mut App) -> Inventory {
    let mut players = (client.world_mut()).query_filtered::<&Inventory, With<LocalPlayer>>();
    players.single(client.world()).unwrap().clone()
}

/// How many slots the open bin shows, and how far it's scrolled.
fn shown(client: &mut App) -> (usize, f32) {
    let world = client.world_mut();
    let mut grids = world.query::<(&WeightSlots, &Children, &ScrollPosition)>();
    let (_, slots, scroll) = grids.single(world).unwrap();
    (slots.len(), scroll.y)
}

/// Where the slot showing `item` is, or the first empty one.
fn slot_of(client: &mut App, item: Option<ItemState>) -> Vec2 {
    let world = client.world_mut();
    let mut machines = world.query::<&Slots>();
    let group = machines.iter(world).next().unwrap().0[0].clone();
    let holds = |slot: &MachineSlot| {
        let stack = group.slots.get(slot.index).and_then(Option::as_ref);
        stack.map(|stack| stack.item)
    };
    let mut grids = world.query::<(&WeightSlots, &Children)>();
    let slots = grids.single(world).unwrap().1.to_vec();
    let slot = (slots.into_iter())
        .find(|&slot| holds(world.get(slot).unwrap()) == item)
        .expect("a slot shows it");
    world.get::<UiGlobalTransform>(slot).unwrap().translation
}

/// A bin with a hundred kinds in it shows them all, in rows that scroll; what's
/// clicked, wherever it's scrolled to, is what comes out; what's dropped on it
/// goes in, a new kind too; and one button takes the lot.
#[test]
fn a_bin_shows_all_it_holds() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    settle(&mut app);
    run_more(&mut app, SCENE);
    let kinds = kinds(fixture(), 101);
    let (&new, kinds) = kinds.split_last().unwrap();
    fill(server(&mut app), kinds);
    run_more(&mut app, "wait 2\nhold MouseRight 1\nwait 5");
    // A hundred, and what's left of the row.
    assert_eq!(shown(&mut app), (104, 0.0));

    // The last is off the bottom until it's scrolled to.
    let last = *kinds.last().unwrap();
    let first = slot_of(&mut app, Some(kinds[0]));
    let below = slot_of(&mut app, Some(last));
    assert!(below.y > first.y + 400.0, "{first} {below}");
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 1\nscroll -40\nwait 40",
            first.x, first.y
        ),
    );
    assert!(shown(&mut app).1 > 100.0);
    let had = own(&mut app).count(last);
    let at = slot_of(&mut app, Some(last));
    run_more(&mut app, &click("MouseLeft", at));
    run_more(&mut app, "wait 2");
    assert_eq!(own(&mut app).count(last), had + 1);
    let left = in_bin(server_world(&app));
    assert_eq!(left.total(), 99);
    assert!(left.slots.iter().flatten().all(|stack| stack.item != last));

    // A new kind, dragged from the player's list to an empty slot. (The bin
    // held one of each of the kinds a new player has already.)
    let mut players = server(&mut app).query_filtered::<&mut Inventory, With<Player>>();
    let world = server(&mut app);
    let mut inventory = players.single_mut(world).unwrap();
    *inventory = Inventory::new();
    inventory.add(fixture(), ItemStack::new(new, 7));
    run_more(&mut app, "cursor 5 5\nwait 3");
    let mut entries = (app.world_mut()).query::<(
        &defaria_client::inventory_screen::list::ListEntry,
        &UiGlobalTransform,
    )>();
    let (_, from) = (entries.iter(app.world()))
        .find(|(entry, _)| entry.stack.item == new)
        .unwrap();
    let (from, to) = (from.translation, slot_of(&mut app, None));
    run_more(&mut app, &drag("MouseLeft", from, to));
    run_more(&mut app, "wait 2");
    let now = in_bin(server_world(&app));
    assert_eq!((now.total(), own(&mut app).count(new)), (106, 0));

    let world = app.world_mut();
    let mut buttons = world.query_filtered::<&UiGlobalTransform, With<TakeButton>>();
    let take = buttons.single(world).unwrap().translation;
    run_more(&mut app, &click("MouseLeft", take));
    run_more(&mut app, "cursor 5 5\nwait 3");
    assert!(in_bin(server_world(&app)).slots.is_empty());
    let inventory = own(&mut app);
    let all: u32 = inventory.entries().iter().map(|stack| stack.count).sum();
    assert_eq!(all, 106);
    assert_eq!(shown(&mut app).0, 8);
}

/// Broken in survival, a bin comes along with every kind in it, over the
/// network too, and has them all once it's put down.
#[test]
fn a_bin_with_many_kinds_is_carried() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    settle(&mut app);
    run_more(&mut app, SCENE);
    let kinds = kinds(fixture(), 100);
    let world = server(&mut app);
    fill(world, &kinds);
    let held = in_bin(world);
    // Room to carry it.
    let mut players = world.query_filtered::<&mut Inventory, With<Player>>();
    *players.single_mut(world).unwrap() = Inventory::new();
    run_more(&mut app, "hold KeyC 1\nwait 2\nhold MouseLeft 240\nwait 5");
    let voxel = |app: &mut App| {
        app.world_mut()
            .run_system_cached(|voxels: Voxels| voxels.get(BIN).unwrap())
            .unwrap()
    };
    assert!(voxel(&mut app).is_air(), "it was broken");
    let carried = own(&mut app);
    let [bin] = carried.entries() else {
        panic!("only the bin: {carried:?}");
    };
    let about = &bin.data.packed.as_ref().unwrap().about;
    assert_eq!((about.count(), about.items.len()), (100, 100));
    // On the first slot, as dragging it there does: the kit fills the bar.
    let mut bars = (server(&mut app)).query_filtered::<(&Inventory, &mut Hotbar), With<Player>>();
    let (inventory, mut hotbar) = bars.single_mut(server(&mut app)).unwrap();
    hotbar.bind(0, &inventory.entries()[0]);
    run_more(
        &mut app,
        "camera 64.5 70.7 92.5 0 0\nfill 64 70 88 64 70 88 stone\nwait 2\nhold Digit1 1\nwait 1\n\
         hold MouseRight 1\nwait 5",
    );
    assert_eq!(voxel(&mut app), block("bin"));
    assert_eq!(in_bin(server_world(&app)), held);
    assert!(own(&mut app).entries().is_empty());
}

/// Two players with one bin open each take what they click, though the
/// other's just taken something before it; and both taking all at once
/// makes and loses nothing.
#[test]
fn two_players_empty_one_bin() {
    let mut game = test_multiplayer(2);
    game.settle();
    let world = game.server.world_mut();
    world
        .run_system_cached(|mut voxels: Voxels| {
            for (z, y) in (84..=94).flat_map(|z| (66..=74).map(move |y| (z, y))) {
                for x in 60..=68 {
                    let state = if y == 68 { "stone" } else { "air" };
                    let state = match state {
                        "air" => defaria_core::content::BlockState::AIR,
                        id => block(id),
                    };
                    voxels.set(IVec3::new(x, y, z), state);
                }
            }
            voxels.set(BIN, block("bin"));
        })
        .unwrap();
    for client in 0..2 {
        let x = 64.2 + 0.6 * client as f32;
        game.run(client, &format!("camera {x} 70.7 91.5 0 0\nwait 2"));
    }
    game.settle();
    let kinds = kinds(fixture(), 40);
    let world = game.server.world_mut();
    fill(world, &kinds);
    let mut players = world.query_filtered::<(&mut Inventory, &mut GameMode), With<Player>>();
    for (mut inventory, mut mode) in players.iter_mut(world) {
        *inventory = Inventory::new();
        *mode = GameMode::Survival;
    }
    for client in 0..2 {
        game.run(
            client,
            "hold MouseLeft 1\nwait 1\nhold MouseRight 1\nwait 8",
        );
        assert_eq!(shown(&mut game.clients[client]).0, 48);
    }
    // In one frame, different ones, and then the same one.
    for (picks, taken) in [([2, 3], 2), ([9, 9], 1)] {
        for (client, pick) in picks.into_iter().enumerate() {
            let at = slot_of(&mut game.clients[client], Some(kinds[pick]));
            let script = Script::parse(&click("MouseLeft", at)).unwrap();
            let mut runner = (game.clients[client].world_mut())
                .resource_mut::<crate::headless::runner::ScriptRunner>();
            runner.commands.extend(script.commands);
        }
        let before = in_bin(game.server.world()).total();
        for _ in 0..12 {
            game.update();
        }
        assert_eq!(before - in_bin(game.server.world()).total(), taken);
    }
    let mut had = [2, 3].map(|_| 0);
    for (client, had) in had.iter_mut().enumerate() {
        let own = own(&mut game.clients[client]);
        assert_eq!(own.count(kinds[2 + client]), 1, "what it clicked");
        *had = own.entries().iter().map(|stack| stack.count).sum::<u32>();
    }
    assert_eq!(had.iter().sum::<u32>(), 3);

    for client in &mut game.clients {
        let world = client.world_mut();
        let mut buttons = world.query_filtered::<&UiGlobalTransform, With<TakeButton>>();
        let at = buttons.single(world).unwrap().translation;
        let script = Script::parse(&click("MouseLeft", at)).unwrap();
        let mut runner = world.resource_mut::<crate::headless::runner::ScriptRunner>();
        runner.commands.extend(script.commands);
    }
    for _ in 0..12 {
        game.update();
    }
    assert_eq!(in_bin(game.server.world()).total(), 0);
    let world = game.server.world_mut();
    let mut players = world.query_filtered::<&Inventory, With<Player>>();
    for &kind in &kinds {
        let count: u32 = players.iter(world).map(|own| own.count(kind)).sum();
        assert_eq!(count, 1);
    }
}

/// What happens to a bin while the mouse button is down on a slot of it.
#[derive(Clone, Copy, PartialEq)]
enum Meanwhile {
    /// Something that sorts first goes in, and the slots change places.
    Reordered,
    /// What was pressed is taken by someone else.
    Removed,
    /// It's taken, and something else goes in the slot it left.
    Replaced,
}

/// A press on a slot of a bin is of what it showed then, though the slots
/// are sorted and what's in them changes before the button's let go: the
/// same item's taken wherever its slot has gone, and never another.
fn press_while(dragging: bool, meanwhile: Meanwhile) {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    settle(&mut app);
    run_more(&mut app, SCENE);
    let items = kinds(fixture(), 4);
    let [first, pressed, other, replacement] = items[..] else {
        panic!("four kinds")
    };
    fill(server(&mut app), &[pressed, pressed, pressed, other]);
    run_more(&mut app, "wait 2\nhold MouseRight 1\nwait 5");
    let before = own(&mut app);
    let at = slot_of(&mut app, Some(pressed));
    let to = hotbar_slot_at(&mut app, 8);
    let press = format!("cursor {} {}\nwait 2\npress MouseLeft\nwait 2", at.x, at.y);
    run_more(&mut app, &press);
    let world = app.world_mut();
    let mut grids = world.query_filtered::<(Entity, &Children), With<WeightSlots>>();
    let (grid, slots) = grids.single(world).unwrap();
    let button = slots[0];
    assert_eq!(world.get::<MachineSlot>(button).unwrap().index, 0);

    let world = server(&mut app);
    if meanwhile == Meanwhile::Reordered {
        fill(world, &[first]);
    } else {
        let entity = world.resource::<BlockEntities>().get(BIN).unwrap();
        let mut slots = world.get_mut::<Slots>(entity).unwrap();
        assert_eq!(slots.0[0].take(0, 3).unwrap().item, pressed);
    }
    if meanwhile == Meanwhile::Replaced {
        fill(world, &[replacement]);
        assert_eq!(in_bin(world).slots[0].as_ref().unwrap().item, replacement);
    }
    run_more(&mut app, "wait 4");
    if meanwhile == Meanwhile::Reordered {
        // They keep their places under the pointer, so sort them once as if
        // it weren't there, with the button still down.
        let world = app.world_mut();
        world.entity_mut(grid).insert(Hovered(false));
        world.run_system_once(arrange_by_weight).unwrap();
        assert_eq!(world.get::<MachineSlot>(button).unwrap().index, 2);
        assert_eq!(slot_of(&mut app, Some(first)), at);
    }
    if dragging {
        let mid = (at + to) * 0.5;
        let drag = format!(
            "cursor {} {}\nwait 2\ncursor {} {}\nwait 2",
            mid.x, mid.y, to.x, to.y
        );
        run_more(&mut app, &drag);
    }
    run_more(&mut app, "release MouseLeft\nwait 5");

    let taken = match meanwhile {
        Meanwhile::Reordered if dragging => 3,
        Meanwhile::Reordered => 1,
        _ => 0,
    };
    let now = own(&mut app);
    for item in items {
        let more = if item == pressed { taken } else { 0 };
        assert_eq!(now.count(item), before.count(item) + more, "{item:?}");
    }
    let left = match meanwhile {
        Meanwhile::Reordered => 5 - u64::from(taken),
        Meanwhile::Removed => 1,
        Meanwhile::Replaced => 2,
    };
    assert_eq!(in_bin(server_world(&app)).total(), left);
}

#[test]
fn a_click_takes_what_was_pressed_after_a_reorder() {
    press_while(false, Meanwhile::Reordered);
}

#[test]
fn a_drag_takes_what_was_pressed_after_a_reorder() {
    press_while(true, Meanwhile::Reordered);
}

#[test]
fn a_click_on_what_is_taken_first_does_nothing() {
    press_while(false, Meanwhile::Removed);
}

#[test]
fn a_drag_of_what_is_taken_first_does_nothing() {
    press_while(true, Meanwhile::Removed);
}

#[test]
fn a_click_never_takes_what_replaced_it() {
    press_while(false, Meanwhile::Replaced);
}

#[test]
fn a_drag_never_takes_what_replaced_it() {
    press_while(true, Meanwhile::Replaced);
}

/// The last of a bin's rows stays while something's dragged out of it, though
/// what's left would fit without it: the drag goes on, and the rows close up
/// once it's over.
#[test]
fn a_drag_out_of_the_last_row_goes_on() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    settle(&mut app);
    run_more(&mut app, SCENE);
    let kinds = kinds(fixture(), 9);
    fill(server(&mut app), &kinds);
    run_more(&mut app, "wait 2\nhold MouseRight 1\nwait 5");
    assert_eq!(shown(&mut app).0, 16);
    // Two come out, and leave their places while the pointer's over the rest.
    for &kind in &kinds[..2] {
        let at = slot_of(&mut app, Some(kind));
        run_more(&mut app, &click("MouseLeft", at));
        run_more(&mut app, "wait 3");
    }
    assert_eq!(shown(&mut app).0, 16);
    let last = kinds[8];
    let had = own(&mut app).count(last);
    let from = slot_of(&mut app, Some(last));
    let to = hotbar_slot_at(&mut app, 8);
    let start = format!(
        "cursor {} {}\nwait 2\npress MouseLeft\nwait 2",
        from.x, from.y
    );
    run_more(&mut app, &start);
    run_more(&mut app, &format!("cursor {} {}\nwait 5", to.x, to.y));
    assert_eq!(shown(&mut app).0, 16, "outside the grid, still dragging");
    run_more(&mut app, "release MouseLeft\nwait 5");
    assert_eq!(own(&mut app).count(last), had + 1);
    assert_eq!(in_bin(server_world(&app)).total(), 6);
    let world = app.world_mut();
    let mut bars = world.query_filtered::<&Hotbar, With<LocalPlayer>>();
    assert_eq!(bars.single(world).unwrap().0[8], Some(last));
    assert_eq!(shown(&mut app).0, 8);
}
