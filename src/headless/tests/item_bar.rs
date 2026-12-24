//! An item's `bar` through the real game: its number, as the item's script
//! changes it on the server, reaches the client's slots.

use bevy::prelude::*;
use defaria_client::{hotbar_ui::HotbarSlot, ui::ItemSlot};
use defaria_core::content::fixture;

use crate::headless::{Script, run_more, settle, test_game};

#[test]
fn a_scripts_changes_show_on_the_slot() {
    let mut app = test_game(Script::parse("camera 40.5 122.56 41.5 0 0\nsettle").unwrap());
    settle(&mut app);
    let lamp = fixture().default_item("fixture:hand_lamp");
    // Those on the hotbar, or in the inventory screen.
    let numbers = |app: &mut App, hotbar: bool| -> Vec<Option<f32>> {
        let mut slots = app.world_mut().query::<(&ItemSlot, Has<HotbarSlot>)>();
        (slots.iter(app.world()))
            .filter(|(slot, on_hotbar)| slot.item == lamp && *on_hotbar == hotbar)
            .map(|(slot, _)| slot.number)
            .collect()
    };
    run_more(
        &mut app,
        "give hand_lamp 1\nhotbar 1 hand_lamp\nwait 2\nhold MouseLeft 1\nwait 1\n\
         hold KeyC 1\nwait 2",
    );
    assert_eq!(numbers(&mut app, true), [Some(40.0)], "as it starts");
    run_more(&mut app, "hold MouseRight 1\nwait 3");
    assert_eq!(numbers(&mut app, true), [Some(25.0)], "used");
    run_more(&mut app, "hold KeyE 1\nwait 5");
    assert_eq!(numbers(&mut app, false), [Some(25.0)], "in the inventory");
}
