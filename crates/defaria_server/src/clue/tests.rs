//! Players finding the fixture's clues through the server's systems:
//! reading a plaque, analysing a fragment, a script's `find_clue` and
//! the commands, and the log sent to their client.

use std::time::Duration;

use bevy::{math::DVec3, time::TimeUpdateStrategy};

use super::*;
use defaria_core::{
    block_edit::Hit,
    content::{BlockState, fixture},
    inventory::ItemStack,
    net::{ClientLink, link},
    player::{Look, player},
    testing::{chunk_app, insert_chunk},
    use_action::{Use, UseActionPlugin},
    world::CHUNK_SIZE,
};

/// Where the plaque is: in the one chunk, of air.
const PLAQUE: IVec3 = IVec3::new(3, 4, 5);

fn app() -> (App, Entity, ClientLink) {
    app_with(fixture())
}

fn app_with(content: &Content) -> (App, Entity, ClientLink) {
    let mut app = chunk_app(content.clone(), Duration::from_millis(50));
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        50,
    )))
    .add_plugins((UseActionPlugin, CluePlugin));
    // Analysing teaches recipes too, in the same step.
    app.add_systems(
        Update,
        crate::recipe_knowledge::analyse_items.in_set(UseStep::Item),
    );
    let mut chunk = Chunk::filled(BlockState::AIR);
    let plaque = content.default_state("fixture:plaque").unwrap();
    chunk.set(
        PLAQUE.x as usize,
        PLAQUE.y as usize,
        PLAQUE.z as usize,
        plaque,
    );
    assert!(PLAQUE.max_element() < CHUNK_SIZE as i32);
    insert_chunk(&mut app, IVec3::ZERO, chunk);
    let (client, server) = link();
    let player = app
        .world_mut()
        .spawn((
            player(DVec3::new(0.5, 50.0, 0.5), Look::default()),
            Inventory::new(),
            Hotbar::default(),
            ActiveSlot(0),
            GameMode::Survival,
            defaria_core::recipe_knowledge::RecipeKnowledge::default(),
            Connection::new(server),
        ))
        .id();
    app.update();
    (app, player, client)
}

fn log(app: &App, player: Entity) -> &ClueLog {
    app.world().get::<ClueLog>(player).unwrap()
}

fn use_at(app: &mut App, player: Entity, target: Option<IVec3>, sneak: bool) {
    app.world_mut()
        .entity_mut(player)
        .insert(UseAction(Some(Use {
            eyes: Transform::default().into(),
            target: target.map(|block| Hit {
                block,
                normal: IVec3::Y,
                shape_box: 0,
                at: Vec3::new(0.5, 1.0, 0.5),
            }),
            sneak,
            on_item: false,
        })));
    app.update();
}

fn claimed(app: &App, player: Entity) -> bool {
    app.world()
        .get::<UseAction>(player)
        .unwrap()
        .pending()
        .is_none()
}

fn sent(client: &mut ClientLink) -> Vec<ServerMessage> {
    client.receive()
}

/// Every player has a journal, empty at first, sent as they join.
#[test]
fn a_player_starts_with_no_clues() {
    let (app, ada, mut client) = app();
    assert!(log(&app, ada).is_empty());
    assert!(
        (sent(&mut client).iter())
            .any(|m| matches!(m, ServerMessage::Clues(log) if log.is_empty()))
    );
}

/// Reading a plaque finds its clue, once, and opens the journal at it
/// each time; Shift sneaks past it, and another block reads nothing.
#[test]
fn reading_a_plaque_finds_its_clue() {
    let (mut app, ada, mut client) = app();
    sent(&mut client);
    use_at(&mut app, ada, Some(PLAQUE), true);
    assert!(log(&app, ada).is_empty(), "sneaking past");
    assert!(!claimed(&app, ada), "left to place");
    use_at(&mut app, ada, Some(PLAQUE + IVec3::X), false);
    assert!(log(&app, ada).is_empty(), "air holds nothing");
    assert!(!claimed(&app, ada));
    use_at(&mut app, ada, Some(PLAQUE), false);
    assert!(claimed(&app, ada), "nothing placed against it");
    assert!(log(&app, ada).knows("fixture:plaque"));
    let messages = sent(&mut client);
    assert!(messages.contains(&ServerMessage::ReadClue("fixture:plaque".into())));
    assert!(messages.contains(&ServerMessage::Clues(log(&app, ada).clone())));
    let found = app.world().resource::<Messages<ClueFound>>();
    assert_eq!(found.len(), 1);
    // Read again: the journal opens, but nothing's new.
    app.update();
    app.update();
    use_at(&mut app, ada, Some(PLAQUE), false);
    let messages = sent(&mut client);
    assert!(messages.contains(&ServerMessage::ReadClue("fixture:plaque".into())));
    assert!(!(messages.iter()).any(|m| matches!(m, ServerMessage::Clues(_))));
    assert!(app.world().resource::<Messages<ClueFound>>().is_empty());
}

/// Analysing a fragment in hand finds its clue and keeps it, only with
/// one in the inventory in survival.
#[test]
fn analysing_a_fragment_finds_its_clue() {
    let (mut app, ada, _client) = app();
    let content = fixture();
    let fragment = content.default_item("fixture:fragment").unwrap();
    app.world_mut()
        .get_mut::<Hotbar>(ada)
        .unwrap()
        .assign(0, Some(fragment));
    use_at(&mut app, ada, None, false);
    assert!(log(&app, ada).is_empty(), "none carried");
    assert!(!claimed(&app, ada));
    app.world_mut()
        .get_mut::<Inventory>(ada)
        .unwrap()
        .add(content, ItemStack::new(fragment, 1));
    use_at(&mut app, ada, None, false);
    assert!(claimed(&app, ada));
    assert!(log(&app, ada).knows("fixture:fragment"));
    assert_eq!(
        app.world().get::<Inventory>(ada).unwrap().count(fragment),
        1,
        "kept"
    );
}

/// The commands find and report clues; one found already, or none
/// such, fails.
#[test]
fn commands_find_and_report_clues() {
    let (mut app, ada, _client) = app();
    let world = app.world_mut();
    assert_eq!(
        report_player(world, ada).unwrap(),
        "no clues found; 0 of 4 clues found"
    );
    assert_eq!(
        find_player(world, ada, "fixture:unread").unwrap(),
        "found The Unread Clue"
    );
    app.update();
    let world = app.world_mut();
    assert!(find_player(world, ada, "fixture:unread").is_err());
    assert!(find_player(world, ada, "fixture:nope").is_err());
    assert_eq!(
        report_player(world, ada).unwrap(),
        "The Unread Clue (fixture:unread); 1 of 4 clues found"
    );
}

/// A clue no mod defines any more stays in the log, unseen.
#[test]
fn unknown_clues_are_kept() {
    let (mut app, ada, _client) = app();
    let mut gone = ClueLog::default();
    gone.find("other:gone");
    app.world_mut().entity_mut(ada).insert(gone.clone());
    app.update();
    assert_eq!(log(&app, ada), &gone);
    assert_eq!(
        report(&gone, fixture()),
        "no clues found; 0 of 4 clues found"
    );
}

/// An item that teaches recipes and holds a clue does both when
/// analysed: the clue's step leaves the use to the recipes' step.
#[test]
fn analysing_teaches_and_finds_at_once() {
    let content = defaria_core::testing::test_content(&[(
        "clues/notes.json5",
        r#"{ title: "Notes", analyse: "fixture:carpenters_notes" }"#,
    )]);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let (mut app, ada, mut client) = app_with(&content);
    let notes = content.default_item("fixture:carpenters_notes").unwrap();
    app.world_mut()
        .get_mut::<Hotbar>(ada)
        .unwrap()
        .assign(0, Some(notes));
    app.world_mut()
        .get_mut::<Inventory>(ada)
        .unwrap()
        .add(&content, ItemStack::new(notes, 1));
    sent(&mut client);
    use_at(&mut app, ada, None, false);
    assert!(claimed(&app, ada));
    assert!(log(&app, ada).knows("test:notes"));
    let knowledge = app
        .world()
        .get::<defaria_core::recipe_knowledge::RecipeKnowledge>(ada)
        .unwrap();
    assert!(!knowledge.learned.is_empty(), "taught too");
}
