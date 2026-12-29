//! What the player looks at, named at the top of the screen, through the
//! whole game.

use bevy::{prelude::*, ui::UiGlobalTransform};
use defaria_client::{
    looked_at::{Line, LookedAtPanel, Panel},
    notice::{HudTop, Notices},
    settings::PlayerSettings,
};
use defaria_core::content::Content;
use defaria_server::command::Operators;

use crate::headless::{
    Conditions, Script, run_more, settle, test_game, test_multiplayer_over, test_player_id,
};

fn shown(app: &mut App) -> Option<Panel> {
    let world = app.world_mut();
    let mut panels = world.query::<(&LookedAtPanel, &Node)>();
    let (panel, node) = panels.single(world).unwrap();
    assert_eq!(panel.shows.is_none(), node.display == Display::None);
    panel.shows.clone()
}

/// A furnace with no power is named and says so, its screen hides that
/// while it's open, a plain block is only named, as a dropped item is, the
/// sky isn't, and the setting turns it off.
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
    run_more(
        &mut app,
        "fill 61 69 90 61 69 91 stone\nwait 1\n\
         drop 61.5 70.1 91.5 pickaxe\ncamera 61.5 71.5 93 0 -45\nwait 30",
    );
    let pickaxe = shown(&mut app).unwrap();
    assert_eq!(
        (pickaxe.name.as_str(), pickaxe.lines.len()),
        ("Iron Pickaxe", 0)
    );
    run_more(&mut app, "camera 61.5 70.5 92.5 0 80\nwait 5");
    assert_eq!(shown(&mut app), None);

    run_more(&mut app, "camera 61.5 70.5 92.5 0 0\nwait 5");
    (app.world_mut().resource_mut::<PlayerSettings>().0).show_looked_at = false;
    run_more(&mut app, "wait 2");
    assert_eq!(shown(&mut app), None);
}

/// A block only an axe keeps says so in survival, until one the player has,
/// and isn't broken, is in hand.
#[test]
fn a_block_says_which_tool_keeps_it() {
    let mut app = test_game(Script::parse("camera 64.5 70.7 92.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 60 69 84 68 74 94 air\n\
         fill 60 68 84 68 68 94 stone\n\
         fill 64 69 89 64 69 89 soil[soil=sand]\n\
         fill 64 70 89 64 70 89 dead_bush\n\
         hotbar 1 none\nhotbar 2 axe\nhotbar 3 axe[head=stone]\n\
         hold MouseLeft 1\n\
         hold Digit1 1\nwait 10",
    );
    let lines = |app: &mut App| {
        let bush = shown(app).unwrap();
        assert_eq!(bush.name, "Dead Bush");
        let lines = bush.lines.into_iter();
        lines
            .map(|line| match line {
                Line::Status(text, _) => text,
                line => panic!("{line:?}"),
            })
            .collect::<Vec<_>>()
    };
    let hint = ["Only kept with an axe"];
    assert_eq!(lines(&mut app), [""; 0], "in creative");
    run_more(&mut app, "hold KeyC 1\nwait 5");
    assert_eq!(lines(&mut app), hint);
    run_more(&mut app, "hold Digit2 1\nwait 5");
    assert_eq!(lines(&mut app), hint, "with an axe they've run out of");
    run_more(&mut app, "give axe 1\nwait 5");
    assert_eq!(lines(&mut app), [""; 0]);
    // (The test mods' axe doesn't wear, but their chainsaw does.)
    run_more(&mut app, "give chainsaw 1\nhotbar 4 chainsaw\nwait 5");
    assert_eq!(lines(&mut app), [""; 0]);
    run_more(&mut app, "wear 1000000\nwait 5");
    assert_eq!(lines(&mut app), hint, "with a broken one");
    run_more(&mut app, "give axe[head=stone] 1\nhold Digit3 1\nwait 5");
    assert_eq!(lines(&mut app), ["Only kept with a better axe"]);
    run_more(&mut app, "hold Digit1 1\nwait 5");
    assert_eq!(lines(&mut app), hint);
}

/// Keep looking at the same machine while the selected wrench becomes
/// unavailable and then usable again.
#[test]
fn the_side_shortcut_needs_a_usable_wrench() {
    let mut app = test_game(Script::parse("camera 64.5 70.7 92.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 60 69 84 68 74 94 air\n\
         fill 60 68 84 68 68 94 stone\n\
         fill 64 70 89 64 70 89 crate\n\
         hotbar 1 wrench\nhold MouseLeft 1\nwait 20",
    );
    let shortcut = |app: &mut App| {
        let panel = shown(app).unwrap();
        assert_eq!(panel.name, "Crate");
        matches!(panel.lines.first(), Some(Line::Number(name, _)) if name == "Set sides")
    };
    assert!(shortcut(&mut app));
    run_more(&mut app, "hold KeyC 1\nwait 5");
    assert!(!shortcut(&mut app));
    run_more(&mut app, "give wrench 1\nwait 5");
    assert!(shortcut(&mut app));
}

/// The panel is under the notices, so one coming doesn't cover it.
#[test]
fn the_panel_is_under_the_notices() {
    let mut app = test_game(Script::parse("wait 1").unwrap());
    app.update();
    let world = app.world_mut();
    let mut tops = world.query_filtered::<&Children, With<HudTop>>();
    let under: Vec<Entity> = tops.single(world).unwrap().to_vec();
    assert_eq!(under.len(), 2);
    assert!(world.get::<Notices>(under[0]).is_some());
    assert!(world.get::<LookedAtPanel>(under[1]).is_some());
}

/// However much there is to say of a wire, the panel keeps clear of the
/// crosshair, under two notices too, and says it all again once they're
/// gone.
#[test]
fn the_panel_keeps_clear_of_the_crosshair() {
    let mut app = test_game(Script::parse("camera 64.5 70.5 92.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 60 66 84 68 69 92 stone\n\
         fill 60 70 84 68 74 92 air\n\
         fill 62 70 89 62 70 89 creative_generator[facing=south]\n\
         fill 64 70 89 64 70 89 battery[facing=south]\n\
         fill 66 70 89 66 70 89 electric_furnace[facing=south]\n\
         fill 62 70 88 66 70 88 wire\n\
         fill 63 70 88 63 70 88 wire[metal=fixture:iron]\n\
         wait 2\n\
         put 66 70 89 input 30 stone[ore=fixture:iron]\n\
         camera 63.5 72.5 90.5 0 -51\n\
         wait 90",
    );
    let wire = shown(&mut app).unwrap();
    assert!(wire.lines.len() >= 5, "{wire:?}");
    // In the UI's pixels, from the top of the window, which is as small as
    // it gets.
    let bottom = |app: &mut App| {
        let world = app.world_mut();
        let mut panels =
            world.query_filtered::<(&ComputedNode, &UiGlobalTransform), With<LookedAtPanel>>();
        let (node, at) = panels.single(world).unwrap();
        (at.translation.y + node.size().y / 2.0) * node.inverse_scale_factor()
    };
    let alone = bottom(&mut app);
    assert!((200.0..340.0).contains(&alone), "{alone}");

    run_more(
        &mut app,
        "clue fixture:fragment\nclue fixture:plaque\nwait 20",
    );
    let (under, least) = (shown(&mut app).unwrap(), bottom(&mut app));
    assert!((alone..340.0).contains(&least), "{least}");
    let count = under.lines.len();
    assert!((2..wire.lines.len()).contains(&count), "{under:?}");
    assert_eq!(under.lines[0], wire.lines[0]);

    run_more(&mut app, "wait 300");
    assert_eq!(shown(&mut app).unwrap().lines.len(), wire.lines.len());
    assert_eq!(bottom(&mut app), alone);

    // A furnace, with what it holds and the mod it's from, as when there
    // are several.
    let mut content = app.world_mut().resource_mut::<Content>();
    let another = content.mods[0].clone();
    content.mods.push(another);
    run_more(&mut app, "camera 66.5 70.5 92.5 0 0\nwait 90");
    let furnace = shown(&mut app).unwrap();
    assert!(furnace.from.is_some());
    assert!(matches!(furnace.lines.last(), Some(Line::Items(..))));
    let whole = bottom(&mut app);
    assert!((200.0..340.0).contains(&whole), "{whole}");

    // And one whose name takes many lines, which nothing makes room for.
    let mut content = app.world_mut().resource_mut::<Content>();
    for state in &mut content.states {
        state.name = "A furnace with a very long name ".repeat(8);
    }
    run_more(&mut app, "wait 5");
    assert!(shown(&mut app).unwrap().name.len() > 200);
    let cut = bottom(&mut app);
    assert!((whole..352.0).contains(&cut), "{cut}");
    let world = app.world_mut();
    let mut panels = world.query_filtered::<&Node, With<LookedAtPanel>>();
    assert_eq!(panels.single(world).unwrap().overflow, Overflow::clip_y());
}

/// Far from the server, the panel stays as it was for a moment on turning
/// to a machine, then names it, and says how it's doing once the server
/// has.
#[test]
fn a_far_servers_answer_is_waited_for_a_moment() {
    let far = Conditions {
        delay: 10,
        loss: 0.0,
    };
    let mut game = test_multiplayer_over(1, far);
    game.server
        .insert_resource(Operators([test_player_id(0)].into()));
    game.settle();
    game.run(
        0,
        "fill 60 66 84 68 74 92 air\n\
         fill 61 70 89 61 70 89 stone\n\
         fill 64 70 89 64 70 89 powered_lamp\n\
         camera 61.5 70.5 92.5 0 0\n\
         wait 60",
    );
    let mut after = |script: &str| {
        game.run(0, script);
        let panel = shown(&mut game.clients[0]).unwrap();
        (panel.name, panel.lines.len())
    };
    assert_eq!(after("wait 1"), ("Stone".into(), 0));
    // A quarter of a second is 15 frames.
    assert_eq!(
        after("camera 64.5 70.5 92.5 0 0\nwait 8"),
        ("Stone".into(), 0)
    );
    assert_eq!(after("wait 10"), ("Powered Lamp".into(), 0));
    let (name, lines) = after("wait 20");
    assert_eq!(name, "Powered Lamp");
    assert!(lines > 0);
    // And again, for as long, the next time.
    assert_eq!(
        after("camera 61.5 70.5 92.5 0 0\nwait 30").0,
        "Stone".to_owned()
    );
    assert_eq!(after("camera 64.5 70.5 92.5 0 0\nwait 8").0, "Stone");
}
