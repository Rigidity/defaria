//! The fixture's quest line played through the server's systems: a
//! player whose goals are counted from what they carry, make, place and
//! where they go.

use std::time::Duration;

use bevy::{math::DVec3, time::TimeUpdateStrategy};

use super::*;
use defaria_core::{
    content::{BlockState, ItemState, fixture},
    inventory::ItemStack,
    net::{ClientLink, link},
    player::{Look, player},
};

fn app() -> (App, Entity, ClientLink) {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            50,
        )))
        .insert_resource(fixture().clone())
        .add_message::<Placed>()
        .add_message::<Crafted>()
        .add_plugins(QuestPlugin);
    let (client, server) = link();
    let player = app
        .world_mut()
        .spawn((
            player(DVec3::new(0.5, 50.0, 0.5), Look::default()),
            Inventory::new(),
            Connection::new(server),
        ))
        .id();
    app.update();
    (app, player, client)
}

fn log(app: &App, player: Entity) -> &QuestLog {
    app.world().get::<QuestLog>(player).unwrap()
}

fn done(app: &App, player: Entity, id: &str) -> bool {
    log(app, player).done.contains(id)
}

fn item(name: &str) -> ItemState {
    let item = fixture().saved_item(name).unwrap();
    assert_eq!(fixture().saved_item_name(item).as_deref(), Some(name));
    item
}

fn block(name: &str) -> BlockState {
    crate::command::scene::fill_state(fixture(), name).unwrap()
}

fn place(app: &mut App, player: Entity, name: &str) {
    app.world_mut().write_message(Placed {
        pos: IVec3::ZERO,
        player,
        block: block(name),
    });
}

fn give(app: &mut App, player: Entity, name: &str, count: u32) {
    let content = fixture();
    app.world_mut()
        .get_mut::<Inventory>(player)
        .unwrap()
        .add(content, ItemStack::new(item(name), count));
}

fn complete_waystone(app: &mut App, player: Entity) {
    let mut entity = app.world_mut().entity_mut(player);
    let mut log = entity.get_mut::<QuestLog>().unwrap();
    complete_script_goal(&mut log, fixture(), "fixture:waystone", "touched").unwrap();
    app.update();
}

/// Every player has a log, empty at first, with only the first quest
/// open; goals of quests not open yet don't count.
#[test]
fn only_open_quests_count() {
    let (mut app, ada, _client) = app();
    assert!(log(&app, ada).is_empty());
    give(&mut app, ada, "fixture:ingot[metal=fixture:iron]", 2);
    for _ in 0..4 {
        place(&mut app, ada, "fixture:planks[wood=fixture:oak]");
    }
    app.world_mut()
        .get_mut::<defaria_core::physics::Body>(ada)
        .unwrap()
        .position
        .y = -10.0;
    app.update();
    app.update();
    assert!(log(&app, ada).is_empty(), "{:?}", log(&app, ada));
}

/// The quest line played through: a script goal, `have` (counted as
/// soon as the quest opens, for what's already carried), `place` (only
/// the blocks it names), `reach` and `make`, each quest giving its
/// rewards and telling the player.
#[test]
fn the_quest_line_plays_through() {
    let (mut app, ada, mut client) = app();
    let content = fixture();
    // Carried before the quest opens: counted once it does.
    give(&mut app, ada, "fixture:ingot[metal=fixture:copper]", 1);
    complete_waystone(&mut app, ada);
    assert!(done(&app, ada, "fixture:waystone"));
    app.update();
    let gather = content.quest("fixture:gather").unwrap();
    assert_eq!(log(&app, ada).progress(gather, 0), 1);
    give(&mut app, ada, "fixture:ingot[metal=fixture:iron]", 1);
    app.update();
    assert!(log(&app, ada).is_met(gather, 0));
    // Birch planks aren't the oak ones it asks for.
    place(&mut app, ada, "fixture:planks[wood=fixture:birch]");
    for _ in 0..3 {
        place(&mut app, ada, "fixture:planks[wood=fixture:oak]");
    }
    app.update();
    assert_eq!(log(&app, ada).progress(gather, 1), 3);
    assert!(!done(&app, ada, "fixture:gather"));
    place(&mut app, ada, "fixture:planks[wood=fixture:oak]");
    app.update();
    assert!(done(&app, ada, "fixture:gather"));
    let inventory = app.world().get::<Inventory>(ada).unwrap();
    assert_eq!(inventory.count(item("fixture:stick[wood=fixture:oak]")), 4);
    // Down, below height 0.
    app.world_mut()
        .get_mut::<defaria_core::physics::Body>(ada)
        .unwrap()
        .position
        .y = -0.5;
    app.update();
    assert!(done(&app, ada, "fixture:descend"));
    // Made by hand: only a wrench counts.
    let wrench = content.default_item("fixture:wrench").unwrap();
    for made in [item("fixture:stick[wood=fixture:oak]"), wrench] {
        app.world_mut().write_message(Crafted {
            player: ada,
            item: made,
            count: 1,
        });
        app.update();
    }
    assert!(done(&app, ada, "fixture:tools"));
    let pickaxe = item("fixture:pickaxe[handle=fixture:oak,head=fixture:stone]");
    assert_eq!(app.world().get::<Inventory>(ada).unwrap().count(pickaxe), 1);
    // The client was sent the log as it changed: the last it has is the
    // player's.
    let sent: Vec<QuestLog> = (client.receive().into_iter())
        .filter_map(|message| match message {
            ServerMessage::Quests(log) => Some(log),
            _ => None,
        })
        .collect();
    assert!(sent.len() > 1, "{sent:?}");
    assert_eq!(sent.last(), Some(log(&app, ada)));
    assert!(log(&app, ada).progress.is_empty());
}

/// Goals for mining (only the blocks named), finding a clue (before the
/// quest opened, too) and a script's that counts, which a script moves on
/// by some at a time or meets at once.
#[test]
fn mining_clues_and_scripts_count() {
    let content = fixture();
    let quest = content.quest("fixture:prospect").unwrap();
    let (ore, plain) = (
        block("fixture:stone[ore=fixture:iron]"),
        block("fixture:stone"),
    );
    let mine = |app: &mut App, player, old| {
        app.world_mut().write_message(BlockMined {
            player,
            pos: IVec3::ZERO,
            old,
        });
        app.update();
    };
    let script = |app: &mut App, player, count| {
        let mut log = app.world_mut().get_mut::<QuestLog>(player).unwrap();
        progress_script_goal(&mut log, content, &quest.id, "surveyed", count).unwrap();
        app.update();
    };
    let (mut app, ada, _client) = app();
    let mut clues = ClueLog::default();
    clues.find("fixture:plaque");
    app.world_mut().entity_mut(ada).insert(clues);
    // Not open yet: nothing counts.
    mine(&mut app, ada, ore);
    script(&mut app, ada, 2);
    assert!(log(&app, ada).is_empty(), "{:?}", log(&app, ada));

    let before = ["waystone", "gather", "descend", "tools"].map(|id| format!("fixture:{id}"));
    app.world_mut().get_mut::<QuestLog>(ada).unwrap().done = before.into();
    app.update();
    let far = |app: &App| [0, 1, 2].map(|goal| log(app, ada).progress(quest, goal));
    assert_eq!(far(&app), [0, 1, 0], "found already");
    mine(&mut app, ada, plain);
    mine(&mut app, ada, ore);
    script(&mut app, ada, 2);
    assert_eq!(far(&app), [1, 1, 2]);
    mine(&mut app, ada, ore);
    mine(&mut app, ada, ore);
    mine(&mut app, ada, ore);
    assert_eq!(far(&app), [3, 1, 2]);
    script(&mut app, ada, u32::MAX);
    assert!(done(&app, ada, "fixture:prospect"));

    // Found while it's open, and completed at once.
    let mut entity = app.world_mut().entity_mut(ada);
    entity.insert(ClueLog::default());
    let mut quests = entity.get_mut::<QuestLog>().unwrap();
    quests.done.remove("fixture:prospect");
    app.update();
    assert_eq!(far(&app), [0, 0, 0]);
    let mut entity = app.world_mut().entity_mut(ada);
    entity.get_mut::<ClueLog>().unwrap().find("fixture:plaque");
    app.update();
    assert_eq!(far(&app), [0, 1, 0]);
    let mut quests = app.world_mut().get_mut::<QuestLog>(ada).unwrap();
    complete_script_goal(&mut quests, content, "fixture:prospect", "surveyed").unwrap();
    assert_eq!(far(&app), [0, 1, 5]);
}

/// A `have` goal met stays met when its items go, so the quest still
/// finishes.
#[test]
fn a_have_goal_stays_met() {
    let (mut app, ada, _client) = app();
    complete_waystone(&mut app, ada);
    let iron = "fixture:ingot[metal=fixture:iron]";
    give(&mut app, ada, iron, 2);
    app.update();
    app.world_mut()
        .get_mut::<Inventory>(ada)
        .unwrap()
        .remove(item(iron), 2);
    app.update();
    let gather = fixture().quest("fixture:gather").unwrap();
    assert!(log(&app, ada).is_met(gather, 0));
}

/// A script goal's quest and name are checked; one of a quest that
/// isn't open does nothing.
#[test]
fn script_goals_are_checked() {
    let content = fixture();
    let mut log = QuestLog::default();
    assert_eq!(
        complete_script_goal(&mut log, content, "fixture:nope", "touched"),
        Err("there's no quest `fixture:nope`".into())
    );
    assert_eq!(
        complete_script_goal(&mut log, content, "fixture:waystone", "nope"),
        Err("quest `fixture:waystone` has no script goal `nope`".into())
    );
    assert_eq!(
        complete_script_goal(&mut log, content, "fixture:gather", "touched"),
        Err("quest `fixture:gather` has no script goal `touched`".into())
    );
    assert!(log.is_empty());
}

/// The `quests` command's report, and the `quest` command finishing one.
#[test]
fn commands_report_and_complete() {
    let content = fixture();
    let mut log = QuestLog::default();
    assert_eq!(
        report(&log, content),
        "The Waystone (fixture:waystone): Use a waystone 0/1; 0 of 6 quests done"
    );
    assert_eq!(
        complete(&mut log, content, "fixture:gather"),
        Err("`fixture:gather` isn't open yet".into())
    );
    assert_eq!(
        complete(&mut log, content, "fixture:waystone"),
        Ok("completed The Waystone".into())
    );
    log.finish(content);
    assert_eq!(
        complete(&mut log, content, "fixture:waystone"),
        Err("`fixture:waystone` is done already".into())
    );
    assert_eq!(
        report(&log, content),
        "Going Down (fixture:descend): Go below height 0 0/1; \
         Gathering (fixture:gather): Have 2 ingots of any metal 0/2, Place Oak Planks 0/4; \
         1 of 6 quests done"
    );
}
