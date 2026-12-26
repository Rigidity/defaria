//! What the player looks at, named at the top of the screen, through the
//! whole game.

use bevy::prelude::*;
use defaria_client::{
    looked_at::{Line, LookedAtPanel, Panel, Shown},
    settings::PlayerSettings,
};

use crate::headless::{Script, run_more, settle, test_game};

fn shown(app: &mut App) -> Option<Panel> {
    let world = app.world_mut();
    let mut panels = world.query_filtered::<(&Shown, &Node), With<LookedAtPanel>>();
    let (shown, node) = panels.single(world).unwrap();
    assert_eq!(shown.0.is_none(), node.display == Display::None);
    shown.0.clone()
}

/// A furnace with no power is named and says so, its screen hides that
/// while it's open, a plain block is only named, the sky isn't, a dropped
/// item is, and the setting turns it off.
#[test]
fn what_the_player_looks_at_is_named() {
    let mut app = test_game(Script::parse("camera 64.5 70.5 92.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 60 66 84 68 74 92 air\n\
         fill 64 70 89 64 70 89 electric_furnace[facing=south]\n\
         fill 61 70 89 61 70 89 stone\n\
         wait 2\n\
         put 64 70 89 input 8 stone[ore=fixture:iron]\n\
         hold MouseLeft 1\n\
         wait 30",
    );
    let furnace = shown(&mut app).unwrap();
    assert_eq!(furnace.name, "Electric Furnace");
    assert!(furnace.icon.is_some());
    let says = |panel: &Panel, says: &str| {
        (panel.lines.iter()).any(|line| matches!(line, Line::Status(text, _) if text == says))
    };
    assert!(says(&furnace, "Not joined to any power"), "{furnace:?}");
    assert!(
        matches!(furnace.lines.last(), Some(Line::Items(items, 0)) if items[0].1 == 8),
        "{furnace:?}"
    );

    run_more(&mut app, "hold MouseRight 1\nwait 3");
    assert_eq!(shown(&mut app), None, "over the furnace's screen");
    run_more(&mut app, "hold KeyE 1\nwait 5");
    assert_eq!(shown(&mut app), Some(furnace));

    run_more(&mut app, "camera 61.5 70.5 92.5 0 0\nwait 5");
    let stone = shown(&mut app).unwrap();
    assert_eq!((stone.name.as_str(), stone.lines.len()), ("Stone", 0));
    run_more(&mut app, "camera 61.5 70.5 92.5 0 80\nwait 5");
    assert_eq!(shown(&mut app), None);

    run_more(&mut app, "camera 61.5 70.5 92.5 0 0\nwait 5");
    (app.world_mut().resource_mut::<PlayerSettings>().0).show_looked_at = false;
    run_more(&mut app, "wait 2");
    assert_eq!(shown(&mut app), None);
}
