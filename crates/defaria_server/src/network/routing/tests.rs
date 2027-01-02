//! Sharing out energy along conduits that carry only so much.

use std::time::Duration;

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::{
    connections::ConnectionsPlugin,
    network::{NetworkCorePlugin, energy::balance},
};
use defaria_core::{
    content::{BlockState, Direction, block, fixture},
    testing::{chunk_app, insert_chunk},
    world::{Chunk, Voxels},
};

fn at(x: i32) -> IVec3 {
    IVec3::new(x, 0, 0)
}

/// Joints in a row at x 0, 1, 2..., passing on these.
fn row(throughputs: &[u64]) -> Layout {
    let joints = (throughputs.iter().enumerate())
        .map(|(x, &throughput)| Joint {
            pos: at(x as i32),
            throughput,
        })
        .collect();
    let runs = (1..throughputs.len())
        .map(|end| Run {
            ends: [end - 1, end],
            between: Vec::new(),
            throughput: u64::MAX,
            slowest: Vec::new(),
        })
        .collect();
    Layout {
        joints,
        runs,
        ..default()
    }
}

fn gives(offer: u64, joint: usize) -> Placed {
    Placed {
        member: Member {
            role: Role::Producer,
            offer,
            demand: 0,
            need: 0,
        },
        gives_at: vec![joint],
        takes_at: Vec::new(),
    }
}

fn takes(need: u64, joint: usize) -> Placed {
    Placed {
        member: Member {
            role: Role::Consumer,
            offer: 0,
            demand: need,
            need,
        },
        gives_at: Vec::new(),
        takes_at: vec![joint],
    }
}

fn stores(offer: u64, room: u64, joint: usize) -> Placed {
    Placed {
        member: Member {
            role: Role::Storage,
            offer,
            demand: room,
            need: 0,
        },
        gives_at: vec![joint],
        takes_at: vec![joint],
    }
}

fn all(throughput: u64) -> u64 {
    throughput
}

/// A thin conduit holds back only what's past it, and is what's to blame.
#[test]
fn a_thin_conduit_holds_back_only_what_is_past_it() {
    let layout = row(&[100, 100, 10, 100]);
    let machines = [gives(80, 0), takes(40, 1), takes(30, 3)];
    let routed = route(&layout, &machines, all);
    assert_eq!(routed.flow.taken, [0, 40, 10]);
    assert_eq!(routed.flow.given, [50, 0, 0]);
    assert_eq!(routed.held_back_at, [at(2)]);
    // Nothing to spare behind it: it isn't what's short.
    let machines = [gives(45, 0), takes(40, 1), takes(30, 3)];
    let routed = route(&layout, &machines, all);
    assert_eq!(routed.flow.consumed, 45);
    assert!(routed.held_back_at.is_empty());
}

/// Two ways round carry what neither would alone, and what went the short
/// way makes room for another that has only that.
#[test]
fn two_ways_round_add_up() {
    // 0 to 3 by 1 or by 2, each passing 10; 1 also leads to 4.
    let joint = |x, throughput| Joint {
        pos: at(x),
        throughput,
    };
    let run = |a, b| Run {
        ends: [a, b],
        between: Vec::new(),
        throughput: u64::MAX,
        slowest: Vec::new(),
    };
    let layout = Layout {
        joints: vec![
            joint(0, 99),
            joint(1, 10),
            joint(2, 10),
            joint(3, 99),
            joint(4, 99),
        ],
        runs: vec![run(0, 1), run(0, 2), run(1, 3), run(2, 3), run(1, 4)],
        ..default()
    };
    let routed = route(&layout, &[gives(50, 0), takes(20, 3)], all);
    assert_eq!(routed.flow.consumed, 20);
    // The one at 3 is served first (it needs less), and has to take the
    // way by 2 for there to be any left by 1.
    let routed = route(&layout, &[gives(50, 0), takes(9, 3), takes(10, 4)], all);
    assert_eq!(routed.flow.taken, [0, 9, 10]);
    assert!(routed.held_back_at.is_empty());
}

/// The smallest needs are met first, whole, as where every conduit
/// carries enough.
#[test]
fn a_shortage_runs_the_smallest_first() {
    let layout = row(&[15, 15]);
    let machines = [gives(100, 0), takes(20, 1), takes(5, 1), takes(10, 1)];
    let routed = route(&layout, &machines, all);
    assert_eq!(routed.flow.taken, [0, 0, 5, 10]);
    // The first full one it meets: widening it shows the next.
    assert_eq!(routed.held_back_at, [at(0)]);
}

/// Storage covers what producers can't, past a full conduit too, and is
/// charged only with what's left.
#[test]
fn storage_covers_what_cant_get_past() {
    let layout = row(&[100, 10, 100]);
    let machines = [gives(50, 0), stores(30, 100, 2), takes(25, 2)];
    let routed = route(&layout, &machines, all);
    assert_eq!(routed.flow.taken[2], 25);
    assert_eq!((routed.flow.produced, routed.flow.discharged), (10, 15));
    assert!(routed.held_back_at.is_empty());
    let routed = route(&layout, &[gives(50, 0), stores(30, 100, 2)], all);
    assert_eq!((routed.flow.charged, routed.flow.given[1]), (10, 0));
}

/// Whatever the line, nothing's made or lost, no conduit passes on more
/// than it can, and with room everywhere it's shared out as [`balance`]
/// does.
#[test]
fn routing_never_makes_energy_or_overfills_a_conduit() {
    let mut rng = 7u64;
    let mut dice = move |below: u64| {
        rng = rng
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (rng >> 33) % below
    };
    for round in 0..300 {
        let size = 2 + dice(7) as usize;
        let mut layout = row(&(0..size).map(|_| 1 + dice(40)).collect::<Vec<_>>());
        // Some shortcuts.
        for _ in 0..dice(4) {
            let (a, b) = (dice(size as u64) as usize, dice(size as u64) as usize);
            if a != b {
                layout.runs.push(Run {
                    ends: [a.min(b), a.max(b)],
                    between: Vec::new(),
                    throughput: 1 + dice(20),
                    slowest: Vec::new(),
                });
            }
        }
        let mut machines: Vec<Placed> = (0..1 + dice(7))
            .map(|_| {
                let joint = dice(size as u64) as usize;
                match dice(3) {
                    0 => gives(dice(60), joint),
                    1 => takes(dice(30), joint),
                    _ => stores(dice(30), dice(30), joint),
                }
            })
            .collect();
        for placed in &mut machines {
            placed.member.demand += dice(5) * u64::from(placed.member.role == Role::Consumer);
        }
        let Routed { flow, .. } = route(&layout, &machines, all);
        assert_eq!(
            flow.given.iter().sum::<u64>(),
            flow.taken.iter().sum::<u64>(),
            "round {round}"
        );
        assert_eq!(
            flow.produced + flow.discharged,
            flow.consumed + flow.charged
        );
        for (i, Placed { member, .. }) in machines.iter().enumerate() {
            assert!(flow.given[i] <= member.offer && flow.taken[i] <= member.demand);
        }
        // What it moved fits along some way: pushed again with the limits
        // on, all of it gets there.
        let ends = |of: &[u64], at: fn(&Placed) -> &Vec<usize>| -> Vec<(Vec<usize>, u64)> {
            (machines.iter().zip(of))
                .map(|(placed, &amount)| (at(placed).clone(), amount))
                .collect()
        };
        let gave = ends(&flow.given, |placed| &placed.gives_at);
        let took = ends(&flow.taken, |placed| &placed.takes_at);
        let again: Vec<Placed> = (gave.iter())
            .map(|(at, amount)| gives(*amount, at.first().copied().unwrap_or(0)))
            .chain(
                (took.iter()).map(|(at, amount)| takes(*amount, at.first().copied().unwrap_or(0))),
            )
            .collect();
        let refit = route(&layout, &again, all).flow;
        assert_eq!(
            refit.consumed,
            flow.taken.iter().sum::<u64>(),
            "round {round}"
        );

        let members: Vec<Member> = machines.iter().map(|placed| placed.member).collect();
        let free = route(&layout, &machines, |_| u64::MAX).flow;
        let balanced = balance(&members, u64::MAX);
        assert_eq!(
            (free.consumed, free.produced, free.charged, free.discharged),
            (
                balanced.consumed,
                balanced.produced,
                balanced.charged,
                balanced.discharged
            ),
            "round {round}: {members:?}"
        );
    }
}

/// What moved is shown going the way it must have.
#[test]
fn flows_say_what_went_through_each_conduit() {
    let layout = row(&[100, 100, 100, 100]);
    let joint = |at: usize| vec![at];
    let flows = flows(
        &layout,
        &[(joint(0), 30), (joint(3), 5)],
        &[(joint(1), 20), (joint(2), 15)],
    );
    assert_eq!(flows.runs, [30, 10, -5]);
    assert_eq!(flows.joints, [30, 30, 15, 5]);
}

/// A network's conduits come down to where lines meet, end or have a
/// machine on them, with the rest in runs between.
#[test]
fn a_network_is_laid_out_by_its_joints() {
    let mut app = chunk_app(fixture().clone(), Duration::from_millis(16));
    app.add_plugins((ConnectionsPlugin, NetworkCorePlugin));
    insert_chunk(&mut app, IVec3::ZERO, Chunk::default());
    app.update();
    let iron = fixture()
        .block_state("fixture:wire", &[("metal", "fixture:iron")])
        .unwrap();
    let v = IVec3::new;
    let mut built: Vec<(IVec3, BlockState)> =
        (2..=8).map(|x| (v(x, 4, 4), block("wire"))).collect();
    // A thin one in the first run, a branch at 5 and a lamp at the end.
    built.push((v(3, 4, 4), iron));
    built.extend((5..=7).map(|z| (v(5, 4, z), block("wire"))));
    built.push((v(9, 4, 4), block("powered_lamp")));
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            for &(pos, state) in &built {
                assert!(voxels.set(pos, state));
            }
        })
        .unwrap();
    app.update();
    app.update();
    let networks = app.world().resource::<Networks>();
    let id = networks.at(v(5, 4, 4)).unwrap();
    let layouts = Layouts::default();
    let layout = layouts.get(networks, fixture(), id).unwrap();
    let joints: Vec<IVec3> = layout.joints.iter().map(|joint| joint.pos).collect();
    assert_eq!(joints, [v(2, 4, 4), v(5, 4, 4), v(5, 4, 7), v(8, 4, 4)]);
    let mut runs: Vec<(Vec<IVec3>, u64)> = (layout.runs.iter())
        .map(|run| (run.slowest.clone(), run.throughput))
        .collect();
    runs.sort_by_key(|(slowest, _)| slowest.first().map(|pos| pos.to_array()));
    assert_eq!(
        runs,
        [
            (vec![v(3, 4, 4)], 170),
            (vec![v(5, 4, 5), v(5, 4, 6)], 1000),
            (vec![v(6, 4, 4), v(7, 4, 4)], 1000),
        ]
    );
    let lamp = Port {
        pos: v(9, 4, 4),
        face: Direction::West,
    };
    assert_eq!(layout.joint(lamp), Some(3));
}
