//! Cables between poles: strung as they're placed, moved up a mast, taken
//! down with a wrench and with their poles.

use std::time::Duration;

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::{connections::ConnectionsPlugin, network::NetworkCorePlugin};
use defaria_core::world::Voxels;
use defaria_core::{
    content::{block, fixture},
    testing::{chunk_app, insert_chunk, unload_chunk},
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
            move |networks: Res<Networks>,
                  mut edits: ResMut<SpanEdits>,
                  content: Res<Content>,
                  voxels: Voxels| {
                let voxel = |pos| voxels.get(pos);
                let used = use_pole(&networks, &mut edits, &content, voxel, &mut had, pos);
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

/// A pole in land that isn't loaded can be strung to, and keeps its cable as
/// the mast at the other end comes down.
#[test]
fn a_pole_thats_not_loaded_is_strung_to() {
    let mut app = app();
    let (here, far) = (v(12, 4, 4), v(18, 4, 4));
    set(&mut app, &[(far, pole())]);
    unload_chunk(&mut app, IVec3::X);
    app.update();
    set(&mut app, &[(here, pole())]);
    assert_eq!(cables(&app), [(here, far)]);
    let top = here + IVec3::Y;
    set(&mut app, &[(top, pole())]);
    assert_eq!(cables(&app), [(top, far)]);
    set(&mut app, &[(top, BlockState::AIR)]);
    assert_eq!(cables(&app), [(here, far)]);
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

/// A new pole beside a mast that stands is strung to its top, though its
/// foot is nearer.
#[test]
fn a_new_pole_is_strung_to_the_top_of_a_mast() {
    let mut app = app();
    let (foot, new) = (v(2, 4, 4), v(10, 4, 4));
    for up in 0..3 {
        set(&mut app, &[(foot + IVec3::Y * up, pole())]);
    }
    set(&mut app, &[(new, pole())]);
    assert_eq!(cables(&app), [(foot + IVec3::Y * 2, new)]);
}

/// A pole that's made into a wire loses its cables, and one that's gone
/// isn't picked any more.
#[test]
fn a_pole_thats_replaced_has_no_cables() {
    let mut app = app();
    let (a, b) = (v(2, 4, 4), v(10, 4, 4));
    set(&mut app, &[(a - IVec3::Y, block("stone"))]);
    set(&mut app, &[(a, pole()), (b, pole())]);
    assert_eq!(cables(&app), [(a, b)]);
    set(&mut app, &[(a, block("wire"))]);
    assert_eq!(cables(&app), []);
    let mut picked = Some(a);
    assert_eq!(use_on(&mut app, &mut picked, b), Used::Picked);
    assert_eq!(picked, Some(b));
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
        .run_system_once(move |mut edits: ResMut<SpanEdits>| {
            for &(a, b) in &strung {
                edits.take_down(a, b);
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

/// Masts at both ends of a cable that change at once keep the one cable
/// between them, top to top, over a chunk's edge too.
#[test]
fn both_masts_of_a_cable_change_at_once() {
    let (a, b) = (v(4, 15, 4), v(12, 15, 4));
    let up = IVec3::Y;
    let mut app = app();
    insert_chunk(&mut app, v(0, 1, 0), Chunk::default());
    set(&mut app, &[(a, pole()), (b, pole())]);
    assert_eq!(cables(&app), [(a, b)]);
    set(&mut app, &[(a + up, pole()), (b + up, pole())]);
    assert_eq!(cables(&app), [(a + up, b + up)]);
    let tops = [a + up, b + up].map(|pos| (pos, BlockState::AIR));
    set(&mut app, &tops);
    assert_eq!(cables(&app), [(a, b)]);
    assert_eq!(networks(&app).len(), 1);

    // Masts the land grew with, whose lower part loads first.
    let [mut low, mut high] = [Chunk::default(), Chunk::default()];
    for (x, y) in [4, 12]
        .into_iter()
        .flat_map(|x| (0..3).map(move |y| (x, y)))
    {
        low.set(x, y + 13, 4, pole());
        high.set(x, y, 4, pole());
    }
    for (y, chunk) in [(0, low), (1, high)] {
        insert_chunk(&mut app, v(0, y, 9), chunk);
        for _ in 0..3 {
            app.update();
        }
    }
    let z = 9 * 16 + 4;
    assert_eq!(cables(&app), [(a, b), (v(4, 18, z), v(12, 18, z))]);
}

/// Poles that come at once are strung in a row, each to the next, in
/// whichever order they come.
#[test]
fn a_row_put_down_at_once_is_strung_one_to_the_next() {
    let row = [0, 8, 15].map(|x| v(x, 4, 4));
    for order in [[0, 1, 2], [2, 0, 1]] {
        let mut app = app();
        set(&mut app, &order.map(|i| (row[i], pole())));
        assert_eq!(cables(&app), [(row[0], row[1]), (row[1], row[2])]);
    }
}

/// Changes made before the networks are next updated go by each other: a
/// pole with room for one more takes one of two.
#[test]
fn cables_strung_at_once_dont_overfill_a_pole() {
    let mut app = app();
    let middle = v(8, 4, 8);
    let round = [v(2, 4, 8), v(14, 4, 8), v(8, 4, 2), v(8, 4, 14)];
    set(&mut app, &round.map(|pos| (pos, pole())));
    set(&mut app, &[(middle, pole())]);
    let strung = cables(&app);
    app.world_mut()
        .run_system_once(move |mut edits: ResMut<SpanEdits>| {
            for &(a, b) in &strung {
                edits.take_down(a, b);
            }
        })
        .unwrap();
    app.update();
    let used = app
        .world_mut()
        .run_system_once(
            move |networks: Res<Networks>,
                  mut edits: ResMut<SpanEdits>,
                  content: Res<Content>,
                  voxels: Voxels| {
                let voxel = |pos| voxels.get(pos);
                (round.iter())
                    .map(|&pos| {
                        let mut picked = Some(pos);
                        use_pole(&networks, &mut edits, &content, voxel, &mut picked, middle)
                    })
                    .collect::<Vec<Used>>()
            },
        )
        .unwrap();
    app.update();
    assert_eq!(used[..3], [Used::Strung, Used::Strung, Used::Strung]);
    assert!(matches!(used[3], Used::Refused(Refused::Full { .. })));
    assert_eq!(networks(&app).spans(middle).len(), 3);
}

/// A cable taken down between poles that grew with the land stays down when
/// their chunk loads again, unedited.
#[test]
fn poles_the_land_grew_with_are_strung_once() {
    let (a, b) = (v(2, 4, 2), v(10, 4, 2));
    let mut app = app();
    let mut land = Chunk::default();
    for pos in [a, b] {
        land.set(pos.x as usize, pos.y as usize, pos.z as usize, pole());
    }
    let (coord, low) = (v(0, 0, 9), IVec3::Z * 9 * 16);
    insert_chunk(&mut app, coord, land.clone());
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(cables(&app), [(a + low, b + low)]);
    let mut picked = Some(a + low);
    assert_eq!(use_on(&mut app, &mut picked, b + low), Used::TakenDown);
    unload_chunk(&mut app, coord);
    insert_chunk(&mut app, coord, land);
    for _ in 0..3 {
        app.update();
    }
    assert!(networks(&app).has(b + low));
    assert_eq!(cables(&app), []);
}

/// Many poles on their own that come at once are strung into one line, with
/// no cable that only joins what's joined already.
#[test]
fn many_poles_at_once_are_strung_into_one_line() {
    let mut app = app();
    let poles: Vec<IVec3> = (0..24)
        .flat_map(|x| (0..8).map(move |z| v(x * 2, 4, z * 2)))
        .collect();
    let all: Vec<_> = poles.iter().map(|&pos| (pos, pole())).collect();
    set(&mut app, &all);
    for _ in 0..3 {
        app.update();
    }
    let line = networks(&app).at(poles[0]);
    assert!(line.is_some());
    assert!(poles.iter().all(|&pos| networks(&app).at(pos) == line));
    assert_eq!(cables(&app).len(), poles.len() - 1);
}

/// Changes that weren't made yet count as if they were, and one taken back
/// leaves those before and after it as they are.
#[test]
fn a_change_taken_back_counts_for_nothing() {
    let networks = Networks::default();
    let (a, b, c) = (v(0, 0, 0), v(5, 0, 0), v(9, 0, 0));
    let mut edits = SpanEdits::default();
    let ends = |edits: &SpanEdits| [a, b, c].map(|pos| edits.cables_at(&networks, pos));
    edits.string(a, b);
    edits.take_down(a, b);
    assert_eq!(ends(&edits), [vec![], vec![], vec![]]);
    edits.undo();
    assert_eq!(ends(&edits), [vec![b], vec![a], vec![]]);
    edits.string(b, c);
    assert_eq!(ends(&edits), [vec![b], vec![a, c], vec![b]]);
    assert_eq!(
        edits.take(),
        [SpanEdit::String(a, b), SpanEdit::String(b, c)]
    );
    assert_eq!(ends(&edits), [vec![], vec![], vec![]]);
}

/// Of very many poles in reach, each looks at only so many, the nearest.
#[test]
fn a_pole_looks_at_the_nearest_others() {
    let far = MOST_LOOKED_AT as i32 + 10;
    let others = (1..=far)
        .rev()
        .map(|x| (f64::from(x), IVec3::ZERO, v(x, 0, 0)));
    let apart: Vec<i32> = nearest(others.collect()).iter().map(|at| at.2.x).collect();
    assert_eq!(apart, (1..=MOST_LOOKED_AT as i32).collect::<Vec<_>>());
}

/// Very many poles at once are strung over several updates, every one of
/// them.
#[test]
fn very_many_poles_are_strung_a_few_at_a_time() {
    let mut app = app();
    let apart = |x: i32, y: i32, z: i32| (x + z) % 2 == 0 && y % 2 == 0;
    let poles: Vec<IVec3> = (0..48)
        .flat_map(|x| (0..8).flat_map(move |y| (0..16).map(move |z| v(x, y, z))))
        .filter(|at| apart(at.x, at.y, at.z))
        .collect();
    assert!(poles.len() > MOST_AT_ONCE);
    let all = poles.clone();
    app.world_mut()
        .run_system_once(move |mut world: Voxels| {
            for &pos in &all {
                assert!(world.set(pos, pole()));
            }
        })
        .unwrap();
    let waiting: Vec<usize> = (0..6)
        .map(|_| {
            app.update();
            app.world().resource::<NewPoles>().0.len()
        })
        .collect();
    let most = waiting.iter().copied().max();
    assert_eq!(most, Some(poles.len() - MOST_AT_ONCE), "{waiting:?}");
    assert_eq!(waiting.last(), Some(&0));
    let left = (poles.iter()).filter(|&&pos| networks(&app).spans(pos).is_empty());
    assert_eq!(left.count(), 0);
}
