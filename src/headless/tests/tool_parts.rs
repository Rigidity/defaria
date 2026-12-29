//! Changing the parts of a tool through the real game, with the mouse: on
//! the client's inventory screen, and on the server that does it.

use bevy::{prelude::*, ui::UiGlobalTransform};
use defaria_client::inventory_screen::tool_parts::{ChangeButton, PartsButton};
use defaria_core::{
    content::{ItemState, fixture},
    durability::is_broken,
    hotbar::{ActiveSlot, Hotbar},
    inventory::Inventory,
    player::{LocalPlayer, Player},
    tool_parts::PartsChange,
};

use super::inventory_screen::{click, mine_at};
use crate::headless::{Script, run_more, server, settle, test_game};

fn item(id: &str, values: &[(&str, &str)]) -> ItemState {
    fixture().item(id).unwrap().state(values).unwrap()
}

/// Where the button is whose change `is` the one, if it's there.
fn change_at(app: &mut App, is: impl Fn(&PartsChange) -> bool) -> Option<Vec2> {
    let world = app.world_mut();
    let mut buttons = world.query::<(&ChangeButton, &UiGlobalTransform)>();
    let mut buttons = buttons.iter(world);
    let (_, at) = buttons.find(|(button, _)| is(&button.0))?;
    Some(at.translation)
}

/// What the player carries and has in hand, on the server, which the client
/// shows the same.
fn carried(app: &mut App) -> (Inventory, Option<u64>) {
    let world = server(app);
    let mut players = world.query_filtered::<(&Inventory, &Hotbar), With<Player>>();
    let (inventory, hotbar) = players.single(world).unwrap();
    let in_hand = hotbar.held(ActiveSlot(0), inventory);
    let carried = (inventory.clone(), in_hand.and_then(|stack| stack.data.copy));
    let world = app.world_mut();
    let mut own = world.query_filtered::<&Inventory, With<LocalPlayer>>();
    assert_eq!(own.single(world).unwrap().entries(), carried.0.entries());
    carried
}

/// How many of the player's hotbar slots name `item`.
fn on_bar(app: &mut App, item: ItemState) -> usize {
    let world = server(app);
    let mut hotbars = world.query_filtered::<&Hotbar, With<Player>>();
    let hotbar = hotbars.single(world).unwrap();
    hotbar.0.iter().filter(|&&slot| slot == Some(item)).count()
}

/// A chainsaw with a broken chain is picked, another chain fitted, which
/// has it work again in the same slot, and then it's taken apart: nothing's
/// lost, and the old chain's still broken.
#[test]
fn a_broken_chain_is_changed_in_the_pack() {
    let mut app = test_game(Script::parse("camera 40.5 122.56 41.5 0 0\nsettle").unwrap());
    settle(&mut app);
    // The kit's blocks would push the tools down the list, out of sight, and
    // take up the bar, which has room for what shouldn't go there.
    let world = server(&mut app);
    let mut players = world.query_filtered::<(&mut Inventory, &mut Hotbar), With<Player>>();
    let (mut inventory, mut hotbar) = players.single_mut(world).unwrap();
    for stack in inventory.entries().to_vec() {
        assert!(inventory.remove_kind(&stack, stack.count));
    }
    for slot in 0..9 {
        hotbar.assign(slot, None);
    }
    run_more(
        &mut app,
        "wait 2\ngive chainsaw 1\nhotbar 1 chainsaw\ngive saw_chain[metal=copper] 1\nwait 2\n\
         hotbar 2 none\nhotbar 1 chainsaw\nwait 2\nwear 1000000\nhold MouseLeft 1\nwait 1\nhold KeyC 1\nwait 2\nhold KeyE 1\nwait 3",
    );
    let iron = item("fixture:chainsaw", &[("chain", "fixture:iron")]);
    let copper = item("fixture:chainsaw", &[("chain", "fixture:copper")]);
    let chain = |metal| item("fixture:saw_chain", &[("metal", metal)]);
    let (before, tool) = carried(&mut app);
    let tool = tool.expect("it's in hand");
    assert!(is_broken(fixture(), before.copy(tool).unwrap()));

    let at = mine_at(&mut app, iron);
    run_more(&mut app, &format!("{}\nwait 2", click("MouseLeft", at)));
    let world = app.world_mut();
    let mut opens = world.query_filtered::<&UiGlobalTransform, With<PartsButton>>();
    let at = opens.single(world).unwrap().translation;
    run_more(&mut app, &format!("{}\nwait 3", click("MouseLeft", at)));
    let fits = |change: &PartsChange| match change {
        PartsChange::Swap { with, .. } => with.item == chain("fixture:copper"),
        _ => false,
    };
    let at = change_at(&mut app, fits).expect("the other chain's offered");
    // A double click fits it once: the second would be on the old one,
    // offered where it was.
    let twice = click("MouseLeft", at);
    run_more(&mut app, &format!("{twice}\nwait 8\n{twice}\nwait 40"));

    let (after, in_hand) = carried(&mut app);
    assert_eq!(in_hand, Some(tool), "it's the same tool, in the same slot");
    assert_eq!(on_bar(&mut app, copper), 1, "and in no other");
    let old = on_bar(&mut app, chain("fixture:iron"));
    assert_eq!(old, 0, "the old one's in the pack");
    let saw = after.copy(tool).unwrap();
    assert_eq!((saw.item, saw.data.wear), (copper, 0));
    let old = after.latest(chain("fixture:iron")).unwrap();
    assert!(is_broken(fixture(), old));
    assert_eq!(after.count(chain("fixture:copper")), 0);
    assert_eq!(after.entries().len(), before.entries().len());

    // It's still what's picked, with the old chain now offered.
    let apart = |change: &PartsChange| matches!(change, PartsChange::TakeApart { .. });
    let at = change_at(&mut app, apart).expect("it comes apart");
    run_more(&mut app, &format!("{}\nwait 5", click("MouseLeft", at)));
    let (parts, in_hand) = carried(&mut app);
    assert_eq!((parts.copy(tool), in_hand), (None, None));
    for part in [
        chain("fixture:copper"),
        chain("fixture:iron"),
        item("fixture:chainsaw_body", &[]),
    ] {
        assert_eq!(parts.count(part), 1, "{part:?}");
        assert_eq!(on_bar(&mut app, part), 0, "{part:?}");
    }
    assert!(is_broken(
        fixture(),
        parts.latest(chain("fixture:iron")).unwrap()
    ));
    assert_eq!(change_at(&mut app, |_| true), None, "nothing's picked");
}
