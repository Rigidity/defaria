use super::*;
use crate::notice::{
    MAX_NOTICES, NOTICE_TIME, Notice, forget_notices, show_notices, spawn_notices,
};
use defaria_core::content::fixture;

fn log(done: &[&str]) -> QuestLog {
    QuestLog {
        done: done.iter().map(|id| id.to_string()).collect(),
        ..default()
    }
}

fn index(id: &str) -> usize {
    fixture().quest_index(id).unwrap()
}

/// The HUD shows the tracked quest while it's open, or else the first
/// open one; nothing once none is open.
#[test]
fn the_hud_shows_the_tracked_or_first_open_quest() {
    let content = fixture();
    let none = TrackedQuest::default();
    assert_eq!(
        hud_quest(&log(&[]), content, &none),
        Some(index("fixture:waystone"))
    );
    let started = log(&["fixture:waystone"]);
    assert_eq!(
        hud_quest(&started, content, &none),
        Some(index("fixture:descend"))
    );
    let gather = TrackedQuest(Some("fixture:gather".into()));
    assert_eq!(
        hud_quest(&started, content, &gather),
        Some(index("fixture:gather"))
    );
    // Tracked but not open yet: the first open one.
    let tools = TrackedQuest(Some("fixture:tools".into()));
    assert_eq!(
        hud_quest(&started, content, &tools),
        Some(index("fixture:descend"))
    );
    let all: Vec<&str> = content.quests.iter().map(|q| q.id.as_str()).collect();
    assert_eq!(hud_quest(&log(&all), content, &none), None);
}

/// A goal of more than one says how far it is; the next goal is the
/// first not met.
#[test]
fn goals_read_with_their_progress() {
    let content = fixture();
    let gather = content.quest("fixture:gather").unwrap();
    let mut log = log(&["fixture:waystone"]);
    assert_eq!(
        goal_line(&log, gather, 0),
        "Have 2 ingots of any metal (0/2)"
    );
    assert_eq!(next_goal(&log, gather), Some(0));
    log.set(gather, 0, 2);
    log.set(gather, 1, 3);
    assert_eq!(goal_line(&log, gather, 1), "Place Oak Planks (3/4)");
    assert_eq!(next_goal(&log, gather), Some(1));
    let waystone = content.quest("fixture:waystone").unwrap();
    assert_eq!(goal_line(&log, waystone, 0), "Use a waystone");
    assert_eq!(next_goal(&log, waystone), None, "done");
}

#[test]
fn statuses_and_lines() {
    let content = fixture();
    let started = log(&["fixture:waystone"]);
    let status = |id| Status::of(&started, content, content.quest(id).unwrap());
    assert_eq!(status("fixture:waystone"), Status::Done);
    assert_eq!(status("fixture:gather"), Status::Open);
    assert_eq!(status("fixture:tools"), Status::Later);
    // Each line in the order its quests follow one another.
    let lines: Vec<(&str, Vec<&str>)> = (lines(content).into_iter())
        .map(|(line, quests)| {
            let ids = quests.into_iter().map(|i| content.quests[i].id.as_str());
            (line, ids.collect())
        })
        .collect();
    assert_eq!(
        lines,
        [
            (
                "First Steps",
                vec![
                    "fixture:waystone",
                    "fixture:descend",
                    "fixture:gather",
                    "fixture:tools"
                ]
            ),
            ("Machines", vec!["fixture:machines", "fixture:prospect"]),
        ]
    );
}

fn app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(100),
        ))
        .insert_resource(fixture().clone())
        .init_resource::<UiTheme>()
        .init_resource::<Quests>()
        .init_resource::<TrackedQuest>()
        .init_resource::<PickedQuest>()
        .init_resource::<NoticeQueue>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_message::<FromServer>()
        .add_systems(Startup, (spawn_hud, spawn_notices))
        .add_systems(
            Update,
            (
                take_quests,
                toggle_quest_screen,
                (show_rows, show_details, show_hud, show_notices),
            )
                .chain(),
        );
    app.world_mut().spawn((HudCorner, Node::default()));
    app.update();
    app
}

fn send(app: &mut App, log: QuestLog) {
    app.world_mut()
        .write_message(FromServer(ServerMessage::Quests(log)));
    app.update();
}

fn notices(app: &mut App) -> usize {
    let mut notices = app.world_mut().query::<&Notice>();
    notices.iter(app.world()).count()
}

fn hud(app: &mut App) -> (Display, Vec<String>) {
    let world = app.world_mut();
    let display = (world.query_filtered::<&Node, With<QuestHud>>())
        .single(world)
        .unwrap()
        .display;
    let mut texts: Vec<(HudText, String)> = (world.query::<(&HudText, &Text)>())
        .iter(world)
        .map(|(which, text)| (*which, text.0.clone()))
        .collect();
    texts.sort_by_key(|(which, _)| *which == HudText::Goal);
    (display, texts.into_iter().map(|(_, text)| text).collect())
}

/// The first log is what the player had: no notice. A quest done in a
/// later one shows one, which goes after a few seconds.
#[test]
fn a_quest_done_shows_a_notice() {
    let mut app = app();
    assert_eq!(hud(&mut app).0, Display::None, "nothing until it's sent");
    send(&mut app, log(&["fixture:waystone"]));
    assert_eq!(notices(&mut app), 0);
    assert_eq!(
        hud(&mut app),
        (
            Display::Flex,
            vec!["Going Down".into(), "Go below height 0".into()]
        )
    );
    send(&mut app, log(&["fixture:waystone", "fixture:descend"]));
    assert_eq!(notices(&mut app), 1);
    let mut titles = app.world_mut().query::<&Text>();
    assert!(
        titles.iter(app.world()).any(|text| text.0 == "Going Down"),
        "the notice names it"
    );
    assert_eq!(hud(&mut app).1[0], "Gathering");
    // At most two at once; the rest (four more done) wait their turn.
    let all: Vec<&str> = fixture().quests.iter().map(|q| q.id.as_str()).collect();
    send(&mut app, log(&all));
    assert_eq!(notices(&mut app), MAX_NOTICES);
    assert_eq!(app.world().resource::<NoticeQueue>().0.len(), 3);
    assert_eq!(hud(&mut app).0, Display::None, "nothing open");
    // Each shows its time, two at a time: five take three turns.
    let mut frames = 0;
    while notices(&mut app) > 0 {
        assert!(notices(&mut app) <= MAX_NOTICES);
        app.update();
        frames += 1;
        assert!(frames < 200, "the notices never went");
    }
    let turns = frames as f32 / 10.0 / NOTICE_TIME;
    assert!((2.5..=3.5).contains(&turns), "{frames} frames");
    assert!(app.world().resource::<NoticeQueue>().0.is_empty());
}

fn press_j(app: &mut App) {
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.release(KeyCode::KeyJ);
    keys.clear();
    keys.press(KeyCode::KeyJ);
    app.update();
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.release(KeyCode::KeyJ);
    keys.clear();
}

fn screens(app: &mut App) -> usize {
    let mut screens = app.world_mut().query::<&QuestScreen>();
    screens.iter(app.world()).count()
}

/// Every text on screen, in no order.
fn texts(app: &mut App) -> Vec<String> {
    let mut texts = app.world_mut().query::<&Text>();
    texts.iter(app.world()).map(|text| text.0.clone()).collect()
}

/// J opens the screen, with a row for every quest and the HUD's quest
/// picked; picking another shows it, **Track** puts it on the HUD, and J
/// closes it.
#[test]
fn the_screen_lists_and_shows_quests() {
    let mut app = app();
    send(&mut app, log(&["fixture:waystone"]));
    press_j(&mut app);
    assert_eq!(screens(&mut app), 1);
    let rows = |app: &mut App| {
        let world = app.world_mut();
        let mut marks = world.query::<&Mark>();
        let mut rows = world.query::<(&QuestRow, &PickRow, &Children)>();
        let mut rows: Vec<_> = (rows.iter(world))
            .map(|(row, pick, children)| {
                let id = fixture().quests[row.0].id.as_str();
                (
                    id,
                    pick.picked,
                    *marks.query(world).get(children[0]).unwrap(),
                )
            })
            .collect();
        rows.sort_by_key(|&(id, ..)| id);
        rows
    };
    let listed = rows(&mut app);
    assert_eq!(listed.len(), fixture().quests.len());
    for row in [
        ("fixture:waystone", false, Mark::Done),
        ("fixture:descend", true, Mark::Open),
        ("fixture:tools", false, Mark::Later),
    ] {
        assert!(listed.contains(&row), "{row:?}: {listed:?}");
    }
    app.update();
    let shown = texts(&mut app);
    for text in [
        "First Steps",
        "Machines",
        "Going Down",
        "Go below height 0",
        "First Steps · open",
    ] {
        assert!(shown.iter().any(|t| t == text), "{text}: {shown:?}");
    }
    assert!(
        shown.iter().any(|t| t == "Shown under the minimap"),
        "{shown:?}"
    );

    // Another quest: its goals, with how far they are, and its rewards.
    app.world_mut().resource_mut::<PickedQuest>().0 = Some("fixture:gather".into());
    app.update();
    let shown = texts(&mut app);
    for text in ["Have 2 ingots of any metal", "0 of 2"] {
        assert!(shown.iter().any(|t| t == text), "{text}: {shown:?}");
    }
    let mut slots = app.world_mut().query::<&ItemSlot>();
    assert_eq!(slots.iter(app.world()).count(), 1, "four sticks");
    let mut buttons = app.world_mut().query::<&TrackButton>();
    assert_eq!(buttons.iter(app.world()).count(), 1);

    // Tracked: the HUD shows it.
    app.world_mut().resource_mut::<TrackedQuest>().0 = Some("fixture:gather".into());
    app.update();
    assert_eq!(hud(&mut app).1[0], "Gathering");

    // One that follows others says which aren't done.
    app.world_mut().resource_mut::<PickedQuest>().0 = Some("fixture:tools".into());
    app.update();
    let shown = texts(&mut app);
    assert!(
        shown.iter().any(|t| t == "After: Gathering, Going Down"),
        "{shown:?}"
    );

    press_j(&mut app);
    assert_eq!(screens(&mut app), 0);
}

/// J does nothing while another screen is open.
#[test]
fn j_waits_for_other_screens() {
    let mut app = app();
    app.world_mut().spawn(UiScreen);
    press_j(&mut app);
    assert_eq!(screens(&mut app), 0);
}

/// Leaving a world forgets its quests: the HUD hides, and (`notice`)
/// notices go.
#[test]
fn leaving_forgets_the_quests() {
    let mut app = app();
    app.add_systems(
        PostUpdate,
        (forget_quests, forget_notices).run_if(resource_exists::<Leave>),
    );
    send(&mut app, log(&["fixture:waystone"]));
    send(&mut app, log(&["fixture:waystone", "fixture:descend"]));
    assert_eq!(notices(&mut app), 1);
    app.world_mut().insert_resource(Leave);
    app.update();
    app.world_mut().remove_resource::<Leave>();
    app.update();
    assert_eq!(notices(&mut app), 0);
    assert_eq!(hud(&mut app).0, Display::None);
    assert_eq!(app.world().resource::<Quests>().0, None);
}

#[derive(Resource)]
struct Leave;
