//! Sounds: which play for what the server shows of blocks, and footsteps.
//! There's no audio in tests, so they read the [`SoundLog`].

use std::time::Duration;

use bevy::state::app::StatesPlugin;

use super::*;
use crate::settings::SettingsPlugin;
use defaria_core::{
    content::{block, fixture},
    effect::BlockEffect,
    testing::{chunk_app, insert_chunk},
};

/// Sounds over a chunk of stone at the origin (y 0 to 15), air above.
fn app() -> App {
    let mut app = chunk_app(fixture().clone(), Duration::from_millis(50));
    app.add_plugins(StatesPlugin)
        .init_state::<GameState>()
        .add_message::<FromServer>()
        .add_plugins((SettingsPlugin, SoundPlugin));
    insert_chunk(&mut app, IVec3::ZERO, Chunk::filled(block("stone")));
    insert_chunk(&mut app, IVec3::Y, Chunk::default());
    app.update();
    app
}

fn log(app: &App) -> BTreeMap<String, usize> {
    app.world().resource::<SoundLog>().total().clone()
}

fn show(app: &mut App, state: BlockState, kind: BlockEffectKind) {
    app.world_mut()
        .write_message(FromServer(ServerMessage::BlockEffect(BlockEffect {
            pos: IVec3::new(3, 15, 3),
            state,
            kind,
        })));
    app.update();
}

/// Each thing the server shows happening to a block plays its sound:
/// the block's own (glass's break), or its material's (stone's).
#[test]
fn block_effects_play_the_blocks_sounds() {
    let mut app = app();
    show(&mut app, block("stone"), BlockEffectKind::Broken);
    show(&mut app, block("stone"), BlockEffectKind::Hit);
    show(&mut app, block("stone"), BlockEffectKind::Hit);
    assert_eq!(log(&app), BTreeMap::from([("fixture:stone".into(), 3)]));
    show(&mut app, block("glass"), BlockEffectKind::Broken);
    show(&mut app, block("glass"), BlockEffectKind::Placed);
    assert_eq!(app.world().resource::<SoundLog>().count("fixture:glass"), 1);
    assert_eq!(app.world().resource::<SoundLog>().count("fixture:stone"), 4);
    // A block with no sounds plays nothing.
    let before = log(&app);
    show(&mut app, block("tuft"), BlockEffectKind::Broken);
    assert_eq!(log(&app), before);
}

/// Spawns a walker with its feet at `feet`, a player if `flying` is
/// given (flying or not).
fn walker(app: &mut App, feet: Vec3, flying: Option<bool>) -> Entity {
    let mut entity = app
        .world_mut()
        .spawn((Transform::from_translation(feet), Strides::default()));
    if let Some(flying) = flying {
        entity.insert(Player {
            flying,
            ..default()
        });
    }
    entity.id()
}

/// Moves `walker` by `step` a frame for `frames` frames.
fn walk(app: &mut App, walker: Entity, step: Vec3, frames: usize) {
    for _ in 0..frames {
        app.world_mut()
            .get_mut::<Transform>(walker)
            .unwrap()
            .translation += step;
        app.update();
    }
}

fn steps(app: &App) -> usize {
    app.world().resource::<SoundLog>().count("fixture:stone")
}

/// Walking on stone steps every stride, sounding like stone; standing
/// still, nothing.
#[test]
fn walking_steps_every_stride() {
    let mut app = app();
    let feet = Vec3::new(2.5, 16.0, 2.5);
    let player = walker(&mut app, feet, Some(false));
    app.update();
    walk(&mut app, player, Vec3::ZERO, 10);
    assert_eq!(steps(&app), 0);
    // 40 frames of a tenth: four blocks, two strides.
    walk(&mut app, player, Vec3::X * 0.1, 40);
    assert_eq!(steps(&app), 2);
}

/// No footsteps in the air (over air, or flying over the ground), nor
/// for a jump to somewhere else.
#[test]
fn no_steps_off_the_ground() {
    let mut app = app();
    let high = walker(&mut app, Vec3::new(2.5, 20.0, 2.5), None);
    let flying = walker(&mut app, Vec3::new(8.5, 16.0, 2.5), Some(true));
    app.update();
    walk(&mut app, high, Vec3::X * 0.1, 40);
    walk(&mut app, flying, Vec3::X * 0.1, 40);
    assert_eq!(steps(&app), 0);
    let jumper = walker(&mut app, Vec3::new(2.5, 16.0, 8.5), None);
    app.update();
    walk(&mut app, jumper, Vec3::X * 5.0, 2);
    assert_eq!(steps(&app), 0);
}

/// Other players' replicas step too, from their feet, half their height
/// below where they're drawn.
#[test]
fn other_players_step() {
    let mut app = app();
    let replica = app
        .world_mut()
        .spawn((
            Replica {
                id: 7,
                kind: Kind::Player,
            },
            Transform::from_translation(Vec3::new(2.5, 16.9, 2.5)),
        ))
        .id();
    app.update();
    assert!(app.world().get::<Strides>(replica).is_some());
    walk(&mut app, replica, Vec3::Z * 0.1, 20);
    assert_eq!(steps(&app), 1);
}

/// The headless `sounds` report: what played since the last, and the
/// total.
#[test]
fn the_log_reports_what_played_since_last() {
    let mut log = SoundLog::default();
    assert_eq!(log.report(), "none (0 since the start)");
    log.note("fixture:stone");
    log.note("fixture:stone");
    log.note("fixture:wood");
    assert_eq!(
        log.report(),
        "fixture:stone 2, fixture:wood 1 (3, 3 since the start)"
    );
    log.note("fixture:wood");
    assert_eq!(log.report(), "fixture:wood 1 (1, 4 since the start)");
    assert_eq!(log.report(), "none (4 since the start)");
}
