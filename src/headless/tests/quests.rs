//! Quests through the whole game: a waystone's script completes the
//! first quest's goal, which opens the next; placing and going below
//! height 0 count towards those, on the server, and the client is sent
//! the log.

use bevy::prelude::*;
use defaria_core::{content::Content, player::Player, quest::QuestLog};

use crate::headless::{Script, run_more, server, test_game};

/// The server's player's quest log.
fn log(app: &mut App) -> QuestLog {
    let world = server(app);
    let mut players = world.query_filtered::<&QuestLog, With<Player>>();
    players.single(world).unwrap().clone()
}

/// `scenarios/quests.txt`, run through.
#[test]
fn the_quests_scenario_plays_through() {
    let text = std::fs::read_to_string("scenarios/quests.txt").unwrap();
    let mut app = test_game(Script::parse(&text).unwrap());
    // Runs the scenario through, then waits a little more.
    run_more(&mut app, "wait 2");
    let log = log(&mut app);
    let content = server(&mut app).resource::<Content>().clone();
    assert!(log.done.contains("fixture:waystone"), "{log:?}");
    assert!(log.done.contains("fixture:descend"), "{log:?}");
    let gather = content.quest("fixture:gather").unwrap();
    assert_eq!(log.progress(gather, 1), 1, "one plank placed: {log:?}");
    assert_eq!(log.progress(gather, 0), 0);
    // The client has what the server has, and its HUD shows the first
    // open quest.
    let client = app
        .world()
        .resource::<defaria_client::quest_screen::Quests>();
    assert_eq!(client.0.as_ref(), Some(&log));
}

/// Where on screen the first entity with `T` matching `pick` is.
fn at<T: Component>(app: &mut App, pick: impl Fn(&T) -> bool) -> Vec2 {
    let mut found = app
        .world_mut()
        .query::<(&T, &bevy::ui::UiGlobalTransform)>();
    found
        .iter(app.world())
        .find(|(it, _)| pick(it))
        .expect("not on screen")
        .1
        .translation
}

/// J opens the quest screen; clicking a quest's row picks it, and
/// **Track** puts it on the HUD; J closes it.
#[test]
fn rows_and_track_are_clicked() {
    use defaria_client::quest_screen::{
        PickedQuest, QuestRow, QuestScreen, TrackButton, TrackedQuest,
    };
    let mut app = test_game(Script::parse("mods test-mods\nwait 1").unwrap());
    crate::headless::settle(&mut app);
    run_more(
        &mut app,
        "quest fixture:waystone\nwait 3\nhold MouseLeft 1\nwait 1\nhold KeyJ 1\nwait 3",
    );
    let mut screens = app.world_mut().query::<&QuestScreen>();
    assert_eq!(screens.iter(app.world()).count(), 1);
    let content = app.world().resource::<Content>().clone();
    let gather = content.quest_index("fixture:gather").unwrap();
    let row = at::<QuestRow>(&mut app, |row| row.0 == gather);
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 1\nhold MouseLeft 1\nwait 3",
            row.x, row.y
        ),
    );
    assert_eq!(
        app.world().resource::<PickedQuest>().0.as_deref(),
        Some("fixture:gather")
    );
    let track = at::<TrackButton>(&mut app, |_| true);
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 1\nhold MouseLeft 1\nwait 3",
            track.x, track.y
        ),
    );
    assert_eq!(
        app.world().resource::<TrackedQuest>().0.as_deref(),
        Some("fixture:gather")
    );
    run_more(&mut app, "hold KeyJ 1\nwait 3");
    assert_eq!(screens.iter(app.world()).count(), 0);
}

#[test]
fn optional_milestones_are_independent() {
    let script = include_str!("../../../scenarios/milestones.txt");
    let mut steps = script.split("\nquests");
    let mut app = test_game(Script::parse(steps.next().unwrap()).unwrap());
    run_more(&mut app, "");
    let done = |app: &mut App, name: &str| log(app).done.contains(&format!("milestones:{name}"));
    assert!(!done(&mut app, "harvest"));
    run_more(&mut app, steps.next().unwrap());
    assert!(done(&mut app, "harvest"));
    assert!(!done(&mut app, "workshop"));
    let world = server(&mut app);
    let content = world.resource::<Content>();
    // Each farm crop needs its own trial patch to observe picks.
    for crop in content
        .blocks
        .iter()
        .filter(|b| b.id.starts_with("defaria:crop_"))
    {
        assert_eq!(
            crop.script.as_deref(),
            Some("milestones:pick"),
            "{}",
            crop.id
        );
    }
    let honeybell = content.default_item("defaria:honeybell").unwrap();
    let pack = world
        .query::<&defaria_core::inventory::Inventory>()
        .single(world)
        .unwrap();
    assert_eq!(pack.count(honeybell), 2);
    run_more(&mut app, steps.next().unwrap());
    assert!(done(&mut app, "workshop"));
    let partial = log(&mut app);
    let cargo = server(&mut app)
        .resource::<Content>()
        .quest("milestones:silven")
        .unwrap();
    assert!(!partial.is_met(cargo, 0));
    assert!(partial.is_met(cargo, 1));
    run_more(&mut app, steps.next().unwrap());
    assert!(done(&mut app, "silven"));
}

fn join_trial(app: &mut App, index: usize) -> defaria_core::net::ClientLink {
    use defaria_server::server::{Incoming, Joining};

    let (client, link) = defaria_core::net::link();
    app.world_mut().resource_mut::<Incoming>().0.push(Joining {
        id: crate::headless::test_player_id(index),
        name: format!("Player {index}"),
        link,
        in_process: false,
    });
    client
}

#[test]
fn late_joiner_earns_their_own_milestones() {
    use crate::headless::{test_player_id, test_server_with};
    use defaria_core::{
        clue::ClueLog,
        content::TRIAL_MODS_DIR,
        identity::PlayerId,
        net::{ClientLink, ServerMessage},
    };

    let mut app = test_server_with(None, Some(Content::load(TRIAL_MODS_DIR)));
    let next_log = |app: &mut App, client: &mut ClientLink| {
        for _ in 0..600 {
            app.update();
            for message in client.receive() {
                if let ServerMessage::Quests(log) = message {
                    return log;
                }
            }
        }
        panic!("no quest update");
    };
    let discover = |app: &mut App, index| {
        let world = app.world_mut();
        let mut players = world.query::<(&PlayerId, &mut ClueLog)>();
        let (_, mut clues) = players
            .iter_mut(world)
            .find(|(id, _)| **id == test_player_id(index))
            .unwrap();
        assert!(clues.find("defaria:smelter"));
    };
    let mut first = join_trial(&mut app, 0);
    let id = "milestones:workshop";
    assert!(!next_log(&mut app, &mut first).done.contains(id));
    discover(&mut app, 0);
    assert!(next_log(&mut app, &mut first).done.contains(id));
    let mut late = join_trial(&mut app, 1);
    assert!(!next_log(&mut app, &mut late).done.contains(id));
    discover(&mut app, 1);
    assert!(next_log(&mut app, &mut late).done.contains(id));
}

#[test]
fn breaking_a_mature_crop_earns_first_harvest() {
    let script = include_str!("../../../scenarios/milestones.txt");
    let (setup, _) = script.split_once("\nquests").unwrap();
    let mut app = test_game(Script::parse(setup).unwrap());
    run_more(&mut app, "");
    assert!(!log(&mut app).done.contains("milestones:harvest"));
    run_more(
        &mut app,
        "fill 48 81 44 48 81 44 crop_ribbon_grass[stage=prime]\nwait 6\nhold MouseLeft 5\nwait 6",
    );
    assert!(log(&mut app).done.contains("milestones:harvest"));
}

#[test]
fn only_the_first_picker_gets_credit_even_when_the_whole_harvest_drops() {
    use crate::headless::{test_player_id, test_server_with};
    use bevy::ecs::system::RunSystemOnce;
    use defaria_core::{
        content::TRIAL_MODS_DIR, identity::PlayerId, inventory::Inventory, world::Voxels,
    };
    use defaria_server::{
        dropped_item::DroppedItem,
        script::{api::PlayerView, hooks::BlockUsed},
    };

    let mut app = test_server_with(None, Some(Content::load(TRIAL_MODS_DIR)));
    let _clients = [join_trial(&mut app, 0), join_trial(&mut app, 1)];
    defaria_server::testing::settle(&mut app);
    let pos = defaria_core::player::start_pose().0.floor().as_ivec3() + IVec3::Y * 6;
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels, content: Res<Content>| {
            let bed = content.default_state("defaria:growing_bed").unwrap();
            let crop = content
                .block_state(
                    "defaria:crop_cinderbloom",
                    &[("stage", "prime"), ("color", "defaria:pink")],
                )
                .unwrap();
            assert!(voxels.set(pos - IVec3::Y, bed));
            assert!(voxels.set(pos, crop));
        })
        .unwrap();
    for _ in 0..6 {
        app.update();
    }
    let world = app.world_mut();
    let mut packs = world.query_filtered::<&mut Inventory, With<Player>>();
    for mut pack in packs.iter_mut(world) {
        pack.max_weight = Some(0.);
    }
    // Two clicks on the same plant in one tick. Only the first can reset it.
    for index in [0, 1] {
        world.write_message(BlockUsed {
            pos,
            player: Some(PlayerView::of(Some(&test_player_id(index)), None, None)),
        });
    }
    for _ in 0..6 {
        app.update();
    }
    let world = app.world_mut();
    let mut players = world.query::<(&PlayerId, &QuestLog)>();
    assert_eq!(players.iter(world).count(), 2);
    for (id, log) in players.iter(world) {
        assert_eq!(
            log.done.contains("milestones:harvest"),
            *id == test_player_id(0)
        );
    }
    let pink = defaria_server::command::scene::item_state(
        world.resource::<Content>(),
        "cinderbloom[color=pink]",
    )
    .unwrap();
    let drop = world.query::<&DroppedItem>().single(world).unwrap();
    assert_eq!(drop.stack.item, pink);
    assert_eq!(drop.stack.count, 4);
}
