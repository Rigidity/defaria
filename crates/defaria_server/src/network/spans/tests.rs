//! Cables between poles: strung as they're placed, moved up a mast, taken
//! down with a wrench and with their poles.

use std::time::Duration;

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::{connections::ConnectionsPlugin, network::NetworkCorePlugin};
use defaria_core::world::Voxels;
use defaria_core::{
    content::{block, fixture},
    testing::{chunk_app, insert_chunk},
    world::Chunk,
};

fn v(x: i32, y: i32, z: i32) -> IVec3 {
    IVec3::new(x, y, z)
}

fn app() -> App {
    let mut app = chunk_app(fixture().clone(), Duration::from_millis(16));
    app.add_plugins((ConnectionsPlugin, NetworkCorePlugin));
    for x in 0..3 {
        insert_chunk(&mut app, v(x, 0, 0), Chunk::default());
    }
    app.update();
    app
}

fn set(app: &mut App, voxels: &[(IVec3, BlockState)]) {
    let voxels = voxels.to_vec();
    app.world_mut()
        .run_system_once(move |mut world: Voxels| {
            for &(pos, state) in &voxels {
                assert!(world.set(pos, state), "{pos} isn't loaded");
            }
        })
        .unwrap();
    for _ in 0..3 {
        app.update();
    }
}

fn pole() -> BlockState {
    block("power_pole")
}

fn networks(app: &App) -> &Networks {
    app.world().resource::<Networks>()
}

fn cables(app: &App) -> Vec<(IVec3, IVec3)> {
    let mut cables: Vec<_> = networks(app).cables().collect();
    cables.sort_by_key(|(a, b)| (a.to_array(), b.to_array()));
    cables
}

fn use_on(app: &mut App, picked: &mut Option<IVec3>, pos: IVec3) -> Used {
    let mut had = *picked;
    let (used, now) = app
        .world_mut()
        .run_system_once(
            move |mut networks: ResMut<Networks>, content: Res<Content>, voxels: Voxels| {
                let voxel = |pos| voxels.get(pos);
                let used = use_pole(&mut networks, &content, voxel, &mut had, pos);
                (used, had)
            },
        )
        .unwrap();
    *picked = now;
    app.update();
    used
}

/// Poles placed along a way are one line, each strung to the nearest, and
/// one taken out parts it.
#[test]
fn poles_placed_in_a_row_are_a_line() {
    let mut app = app();
    for x in [2, 12, 22, 32] {
        set(&mut app, &[(v(x, 4, 4), pole())]);
    }
    let row = [2, 12, 22, 32].map(|x| v(x, 4, 4));
    assert_eq!(
        cables(&app),
        [(row[0], row[1]), (row[1], row[2]), (row[2], row[3])]
    );
    let at = |app: &App, pos| networks(app).at(pos).unwrap();
    assert_eq!(at(&app, row[0]), at(&app, row[3]));
    // Wires on the ground at either end are on it too.
    set(
        &mut app,
        &[(v(2, 3, 4), block("stone")), (v(1, 4, 4), block("wire"))],
    );
    assert_eq!(at(&app, v(1, 4, 4)), at(&app, row[3]));
    set(&mut app, &[(row[1], BlockState::AIR)]);
    assert_eq!(cables(&app), [(row[2], row[3])]);
    assert_ne!(at(&app, row[0]), at(&app, row[3]));
    // Put back, it joins both again.
    set(&mut app, &[(row[1], pole())]);
    assert_eq!(at(&app, row[0]), at(&app, row[3]));
}

/// A pole joins each separate line in reach once, no more than it holds.
#[test]
fn a_pole_is_strung_to_each_line_once() {
    let mut app = app();
    // Two lines, 20 apart, each of two poles; and one in the middle.
    set(&mut app, &[(v(4, 4, 2), pole()), (v(4, 4, 6), pole())]);
    set(&mut app, &[(v(24, 4, 2), pole()), (v(24, 4, 6), pole())]);
    assert_eq!(cables(&app).len(), 2);
    set(&mut app, &[(v(14, 4, 4), pole())]);
    assert_eq!(networks(&app).spans(v(14, 4, 4)).len(), 2);
    assert_eq!(networks(&app).len(), 1);
}

/// Poles on one another are a mast: cables hang from the top, and go up
/// and down with it.
#[test]
fn a_masts_cables_hang_from_its_top() {
    let mut app = app();
    let (foot, far) = (v(4, 4, 4), v(12, 4, 4));
    set(&mut app, &[(foot, pole())]);
    set(&mut app, &[(far, pole())]);
    assert_eq!(cables(&app), [(foot, far)]);
    set(&mut app, &[(foot + IVec3::Y, pole())]);
    assert_eq!(cables(&app), [(foot + IVec3::Y, far)]);
    set(&mut app, &[(foot + IVec3::Y * 2, pole())]);
    assert_eq!(cables(&app), [(foot + IVec3::Y * 2, far)]);
    set(&mut app, &[(foot + IVec3::Y * 2, BlockState::AIR)]);
    assert_eq!(cables(&app), [(foot + IVec3::Y, far)]);
    assert_eq!(networks(&app).len(), 1);
}

/// Cables that wouldn't reach the lower one without going through the
/// land go with the top of the mast.
#[test]
fn a_lowered_cable_goes_through_nothing() {
    let mut app = app();
    let (foot, far) = (v(4, 4, 4), v(12, 4, 4));
    set(&mut app, &[(foot, pole()), (far, pole())]);
    let tops = [foot, far].map(|pos| pos + IVec3::Y * 2);
    for pos in [foot, far] {
        set(&mut app, &[(pos + IVec3::Y, pole())]);
        set(&mut app, &[(pos + IVec3::Y * 2, pole())]);
    }
    assert_eq!(cables(&app), [(tops[0], tops[1])]);
    let wall: Vec<_> = (0..6).map(|y| (v(8, y, 4), block("stone"))).collect();
    set(&mut app, &wall);
    set(&mut app, &[(tops[1], BlockState::AIR)]);
    // (From 7 above the ground to 6: still over it.)
    assert_eq!(cables(&app), [(tops[0], tops[1] - IVec3::Y)]);
    set(&mut app, &[(tops[0], BlockState::AIR)]);
    set(&mut app, &[(tops[1] - IVec3::Y, BlockState::AIR)]);
    assert_eq!(cables(&app), []);
}

/// A mast that goes up, or comes down, several poles at once keeps its
/// cables, and a full one all of them.
#[test]
fn a_mast_grows_and_shrinks_several_poles_at_once() {
    let mut app = app();
    let (foot, far) = (v(4, 4, 4), v(12, 4, 4));
    set(&mut app, &[(foot, pole()), (far, pole())]);
    let [one, two] = [1, 2].map(|up| foot + IVec3::Y * up);
    set(&mut app, &[(one, pole()), (two, pole())]);
    assert_eq!(cables(&app), [(two, far)]);
    set(&mut app, &[(two, BlockState::AIR), (one, BlockState::AIR)]);
    assert_eq!(cables(&app), [(foot, far)]);
}

/// A cable that wouldn't reach the top of a mast that grew stays lower
/// down, and a wrench takes it down by the tops all the same.
#[test]
fn a_wrench_takes_down_a_cable_left_on_a_lower_pole() {
    let mut app = app();
    let (foot, far) = (v(2, 4, 4), v(14, 4, 4));
    set(&mut app, &[(foot, pole()), (far, pole())]);
    set(&mut app, &[(foot + IVec3::Y, pole())]);
    assert_eq!(cables(&app), [(foot, far)]);
    let mut picked = None;
    assert_eq!(use_on(&mut app, &mut picked, foot + IVec3::Y), Used::Picked);
    assert_eq!(use_on(&mut app, &mut picked, far), Used::TakenDown);
    assert_eq!(cables(&app), []);
}

/// With a wrench: picked, strung, taken down; and why not.
#[test]
fn a_wrench_strings_and_takes_down() {
    let mut app = app();
    let (near, far, beyond) = (v(2, 4, 4), v(12, 4, 4), v(24, 4, 4));
    // Nothing's strung through a wall as it's placed.
    let wall: Vec<_> = (0..16).map(|y| (v(7, y, 4), block("stone"))).collect();
    set(&mut app, &wall);
    set(&mut app, &[(near, pole()), (far, pole()), (beyond, pole())]);
    assert_eq!(cables(&app), [(far, beyond)]);
    let mut picked = None;
    assert_eq!(use_on(&mut app, &mut picked, near), Used::Picked);
    let refused = use_on(&mut app, &mut picked, far);
    assert!(
        matches!(refused, Used::Refused(Refused::InTheWay(pos, _)) if pos.x == 7),
        "{refused:?}"
    );
    assert_eq!(picked, Some(near));
    // One that's too far is picked instead.
    let used = use_on(&mut app, &mut picked, beyond);
    assert!(
        matches!(used, Used::PickedInstead { reach: 12, .. }),
        "{used:?}"
    );
    assert_eq!(picked, Some(beyond));
    picked = Some(near);
    let gap: Vec<_> = wall
        .iter()
        .map(|&(pos, _)| (pos, BlockState::AIR))
        .collect();
    set(&mut app, &gap);
    assert_eq!(use_on(&mut app, &mut picked, far), Used::Strung);
    assert_eq!((picked, cables(&app).len()), (None, 2));
    // The same two again take it down; twice on one lets go of it.
    assert_eq!(use_on(&mut app, &mut picked, far), Used::Picked);
    assert_eq!(use_on(&mut app, &mut picked, near), Used::TakenDown);
    assert_eq!(cables(&app), [(far, beyond)]);
    assert_eq!(use_on(&mut app, &mut picked, near), Used::Picked);
    assert_eq!(use_on(&mut app, &mut picked, near), Used::Dropped);
}

/// A pole holds so many, and says so.
#[test]
fn a_full_pole_takes_no_more() {
    let mut app = app();
    let middle = v(8, 4, 8);
    let round = [v(2, 4, 8), v(14, 4, 8), v(8, 4, 2), v(8, 4, 14)];
    for &pos in &round {
        set(&mut app, &[(pos, pole())]);
    }
    // They're strung to each other by now; taken down, they're four lines.
    let strung = cables(&app);
    app.world_mut()
        .run_system_once(move |mut networks: ResMut<Networks>| {
            for &(a, b) in &strung {
                networks.unstring(a, b);
            }
        })
        .unwrap();
    app.update();
    assert!(cables(&app).is_empty());
    set(&mut app, &[(middle, pole())]);
    assert_eq!(networks(&app).spans(middle).len(), 3);
    let left = (round.into_iter()).find(|&pos| networks(&app).spans(pos).is_empty());
    let mut picked = Some(middle);
    assert_eq!(
        use_on(&mut app, &mut picked, left.unwrap()),
        Used::Refused(Refused::Full {
            pos: middle,
            most: 3
        })
    );
}

/// A mast that grows keeps the cable to a pole that's full: it's the same
/// cable, moved up. With something in its new way, it stays where it was.
#[test]
fn a_mast_grows_towards_a_full_pole() {
    for blocked in [false, true] {
        let mut app = app();
        let (foot, full) = (v(4, 4, 4), v(12, 4, 4));
        for pos in [foot, full, v(20, 4, 4), v(12, 4, 12)] {
            set(&mut app, &[(pos, pole())]);
        }
        assert_eq!(networks(&app).spans(full).len(), 3);
        if blocked {
            set(&mut app, &[(v(6, 5, 4), block("stone"))]);
        }
        set(&mut app, &[(foot + IVec3::Y, pole())]);
        let end = if blocked { foot } else { foot + IVec3::Y };
        assert!(cables(&app).contains(&(end, full)), "{:?}", cables(&app));
        assert_eq!(networks(&app).spans(full).len(), 3);
        assert_eq!(networks(&app).len(), 1);
    }
}
