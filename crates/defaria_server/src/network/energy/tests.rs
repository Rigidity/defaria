//! The energy solver: [`balance`] on its own, and whole networks of the
//! fixture's generator, wires, lamps and batteries over chunks spawned by
//! hand.

use std::time::Duration;

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::{
    block_entity::{BlockEntities, BlockEntityPlugin},
    connections::ConnectionsPlugin,
    machine::MachinePlugin,
    network::{NetworkClock, NetworkCorePlugin},
};
use defaria_core::{
    content::{BlockState, block, fixture},
    testing::{chunk_app, insert_chunk, test_content, unload_chunk},
    world::{Chunk, Voxels},
};

fn producer(offer: u64) -> Member {
    Member {
        role: Role::Producer,
        offer,
        demand: 0,
        need: 0,
    }
}

/// A consumer that needs all it asks for.
fn consumer(demand: u64) -> Member {
    consumer_needing(demand, demand)
}

fn consumer_needing(demand: u64, need: u64) -> Member {
    Member {
        role: Role::Consumer,
        offer: 0,
        demand,
        need,
    }
}

fn storage(offer: u64, demand: u64) -> Member {
    Member {
        role: Role::Storage,
        offer,
        demand,
        need: 0,
    }
}

#[test]
fn sharing_out_is_exact_and_within_caps() {
    assert_eq!(share_out(10, &[5, 5]), [5, 5]);
    assert_eq!(share_out(3, &[10, 20]), [1, 2]);
    assert_eq!(share_out(5, &[1, 1, 1, 1, 1, 1]), [1, 1, 1, 1, 1, 0]);
    assert_eq!(share_out(0, &[3, 4]), [0, 0]);
    assert_eq!(share_out(7, &[0, 7]), [0, 7]);
    let mut seed = 1u64;
    let mut next = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        seed >> 33
    };
    for _ in 0..2000 {
        let caps: Vec<u64> = (0..1 + next() % 8).map(|_| next() % 50).collect();
        let sum: u64 = caps.iter().sum();
        let total = if sum == 0 { 0 } else { next() % (sum + 1) };
        let out = share_out(total, &caps);
        assert_eq!(out.iter().sum::<u64>(), total, "{total} {caps:?}");
        assert!(
            out.iter().zip(&caps).all(|(o, c)| o <= c),
            "{out:?} {caps:?}"
        );
    }
}

/// A machine that needed something on a tick, and got it all by the end of
/// the second, wasn't short; nor is one that ran on what it held.
#[test]
fn going_short_is_getting_less_than_it_needed_and_lacking_it() {
    let short = |got, unmet, too_fast| {
        let moved = MachineEnergy {
            got,
            needed: 500,
            unmet,
            too_fast,
            ..default()
        };
        (moved.is_short(), moved.is_too_slow())
    };
    assert_eq!(short(300, 200, 0), (true, false));
    assert_eq!(short(300, 200, 150), (true, true));
    assert_eq!(short(500, 25, 25), (false, false));
    assert_eq!(short(0, 0, 0), (false, false));
}

/// More supply than demand: every consumer gets what it asked for, and
/// producers give only that.
#[test]
fn supply_over_demand_serves_everyone() {
    let flow = balance(&[producer(100), consumer(10), consumer(30)], 1000);
    assert_eq!(flow.taken, [0, 10, 30]);
    assert_eq!(flow.given, [40, 0, 0]);
    assert_eq!((flow.produced, flow.consumed), (40, 40));
}

/// Less supply than demand: consumers are served whole, the smallest
/// first, until it runs out.
#[test]
fn demand_over_supply_serves_the_smallest_first() {
    let flow = balance(&[producer(30), consumer(40), consumer(20)], 1000);
    assert_eq!(flow.taken, [0, 10, 20]);
    assert_eq!(flow.consumed, 30);
    // Many small ones and a big one, short: the small ones run, whole.
    let mut members = vec![producer(20), consumer(25)];
    members.extend([consumer(1); 14]);
    let flow = balance(&members, 1000);
    assert_eq!(flow.taken[2..], [1; 14]);
    assert_eq!(flow.taken[1], 6);
    assert_eq!(serve_smallest_first(7, &[5, 3, 3]), [1, 3, 3]);
    assert_eq!(serve_smallest_first(0, &[5, 3]), [0, 0]);
    // Two producers give in proportion to what they offered.
    let flow = balance(&[producer(10), producer(30), consumer(20)], 1000);
    assert_eq!(flow.given, [5, 15, 0]);
}

/// What consumers need to run is served before buffers are topped up:
/// two furnaces each running a 25 J-a-tick recipe, each asking for 50 to
/// fill its buffer, on 50 a tick both run, rather than the first filling
/// up while the second waits. What's left over tops up in proportion.
#[test]
fn needs_come_before_top_ups() {
    let furnace = consumer_needing(50, 25);
    let flow = balance(&[producer(50), furnace, furnace], 1000);
    assert_eq!(flow.taken, [0, 25, 25]);
    let flow = balance(&[producer(62), furnace, consumer_needing(30, 10)], 1000);
    assert_eq!(flow.taken, [0, 25 + 15, 10 + 12]);
    // Short of even the needs: served whole, the smallest first.
    let flow = balance(&[producer(30), furnace, consumer_needing(50, 10)], 1000);
    assert_eq!(flow.taken, [0, 20, 10]);
    // Needing nothing, consumers share what there is by their room.
    let idle = consumer_needing(40, 0);
    let flow = balance(&[producer(30), idle, consumer_needing(20, 0)], 1000);
    assert_eq!(flow.taken, [0, 20, 10]);
}

/// Surplus charges storage; a shortage draws on it; the limit caps both.
#[test]
fn storage_takes_surplus_and_covers_shortage() {
    let flow = balance(&[producer(100), consumer(30), storage(500, 50)], 1000);
    assert_eq!(flow.taken, [0, 30, 50]);
    assert_eq!(flow.given, [80, 0, 0]);
    assert_eq!((flow.charged, flow.discharged), (50, 0));

    let flow = balance(&[producer(10), consumer(30), storage(500, 50)], 1000);
    assert_eq!(flow.taken, [0, 30, 0]);
    assert_eq!(flow.given, [10, 0, 20]);
    assert_eq!((flow.charged, flow.discharged), (0, 20));

    // A throughput of 25: consumers first, then what's left charges.
    let flow = balance(&[producer(100), consumer(20), storage(0, 50)], 25);
    assert_eq!(flow.taken, [0, 20, 5]);
    assert_eq!(flow.given, [25, 0, 0]);
    let flow = balance(&[producer(100), consumer(40), consumer(10)], 25);
    assert_eq!(flow.taken, [0, 15, 10]);
}

/// Whatever the members, everything given is taken, nobody gives more
/// than it offered or takes more than it asked, and storage doesn't
/// both charge and discharge.
#[test]
fn balancing_never_makes_or_loses_energy() {
    let mut seed = 7u64;
    let mut next = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        seed >> 33
    };
    for _ in 0..5000 {
        let members: Vec<Member> = (0..next() % 7)
            .map(|_| match next() % 3 {
                0 => producer(next() % 100),
                1 => {
                    let demand = next() % 100;
                    consumer_needing(demand, next() % (demand + 1))
                }
                _ => storage(next() % 100, next() % 100),
            })
            .collect();
        let limit = next() % 300;
        let flow = balance(&members, limit);
        let given: u64 = flow.given.iter().sum();
        let taken: u64 = flow.taken.iter().sum();
        assert_eq!(given, taken);
        assert_eq!(given, flow.produced + flow.discharged);
        assert_eq!(taken, flow.consumed + flow.charged);
        assert!(given <= limit);
        assert!(flow.charged == 0 || flow.discharged == 0);
        let needed: u64 = members
            .iter()
            .filter(|m| m.role == Role::Consumer)
            .map(|m| m.need)
            .sum();
        for (i, m) in members.iter().enumerate() {
            assert!(flow.given[i] <= m.offer && flow.taken[i] <= m.demand);
            // Every need is met before any buffer is topped up.
            if m.role == Role::Consumer && flow.consumed >= needed {
                assert!(flow.taken[i] >= m.need, "{members:?} {flow:?}");
            }
        }
    }
}

// Whole networks.

fn app() -> App {
    app_with(fixture().clone())
}

fn app_with(content: Content) -> App {
    let mut app = chunk_app(content, Duration::from_millis(10));
    app.add_plugins((
        ConnectionsPlugin,
        NetworkCorePlugin,
        BlockEntityPlugin,
        MachinePlugin,
        EnergyPlugin,
    ));
    insert_chunk(&mut app, IVec3::ZERO, Chunk::default());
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
    app.update();
    app.update();
}

fn line(from: IVec3, to: IVec3, state: BlockState) -> Vec<(IVec3, BlockState)> {
    let step = (to - from).signum();
    let mut pos = from;
    let mut out = vec![(pos, state)];
    while pos != to {
        pos += step;
        out.push((pos, state));
    }
    out
}

fn v(x: i32, y: i32, z: i32) -> IVec3 {
    IVec3::new(x, y, z)
}

/// Runs frames until `n` more network ticks have run.
fn ticks(app: &mut App, n: u64) {
    let until = app.world().resource::<NetworkClock>().ticks + n;
    while app.world().resource::<NetworkClock>().ticks < until {
        app.update();
    }
    // Let the active states reach the voxels.
    app.update();
}

fn buffer(app: &App, pos: IVec3) -> EnergyBuffer {
    let entity = app
        .world()
        .resource::<BlockEntities>()
        .get(pos)
        .unwrap_or_else(|| panic!("no block entity at {pos}"));
    *app.world().get::<EnergyBuffer>(entity).unwrap()
}

/// What the machine at `pos` gave, got and needed in the last second.
fn moved(app: &App, pos: IVec3) -> MachineEnergy {
    let entity = app.world().resource::<BlockEntities>().get(pos).unwrap();
    let now = app.world().resource::<NetworkClock>().ticks;
    (app.world().get::<EnergyMoved>(entity).unwrap())
        .0
        .total(now)
}

fn charge(app: &mut App, pos: IVec3, stored: u64) {
    let entity = app.world().resource::<BlockEntities>().get(pos).unwrap();
    app.world_mut()
        .get_mut::<EnergyBuffer>(entity)
        .unwrap()
        .stored = stored;
}

fn lit(app: &App, pos: IVec3) -> bool {
    let entity = app.world().resource::<BlockEntities>().get(pos).unwrap();
    app.world().get::<MachineActive>(entity).unwrap().0
}

/// Every buffer's energy, generated energy taken away and used energy
/// added back: what should never change.
fn balance_sheet(app: &mut App) -> i128 {
    let stored: u64 = app
        .world_mut()
        .query::<&EnergyBuffer>()
        .iter(app.world())
        .map(|b| b.stored)
        .sum();
    let report = app.world().resource::<EnergyReport>();
    stored as i128 - report.generated as i128 + report.used as i128
}

fn wire() -> BlockState {
    block("wire")
}

fn lamp() -> BlockState {
    block("powered_lamp")
}

fn report(app: &App, pos: IVec3) -> NetworkEnergy {
    let id = app.world().resource::<Networks>().at(pos).unwrap();
    app.world().resource::<EnergyReport>().networks[&id].clone()
}

const GENERATOR: IVec3 = IVec3::new(2, 4, 4);
const BATTERY: IVec3 = IVec3::new(4, 4, 5);

/// A generator (facing north, so its right is east), a copper wire east
/// along z = 4 to x = `end`, lamps above it at `lamps`, and a battery
/// (facing north) joined to it at x = 4.
fn build(app: &mut App, end: i32, lamps: &[i32]) {
    let mut voxels = vec![
        (GENERATOR, block("creative_generator")),
        (BATTERY, block("battery")),
    ];
    voxels.extend(line(v(3, 4, 4), v(end, 4, 4), wire()));
    voxels.extend(lamps.iter().map(|&x| (v(x, 5, 4), lamp())));
    set(app, &voxels);
}

/// A new powered lamp is lit on the first tick it's paid for, and short of
/// power it's steady rather than blinking: lit on three quarters of what
/// it uses, dark on a quarter. With no power it goes out.
#[test]
fn a_lamp_short_of_power_doesnt_blink() {
    let at = v(5, 5, 4);
    for (watts, settled) in [(20, true), (15, true), (5, false), (0, false)] {
        let mut app = app();
        set(&mut app, &[(at, lamp())]);
        ticks(&mut app, 3);
        assert!(!lit(&app, at));
        charge(&mut app, at, 1);
        ticks(&mut app, 1);
        assert!(lit(&app, at), "at once");
        let mut looks = vec![true];
        for tick in 0..200 {
            let stored = buffer(&app, at).stored;
            charge(
                &mut app,
                at,
                stored + watts * (tick + 1) / 20 - watts * tick / 20,
            );
            ticks(&mut app, 1);
            looks.push(lit(&app, at));
        }
        let changes = looks.windows(2).filter(|two| two[0] != two[1]).count();
        assert_eq!(changes, usize::from(!settled), "{watts} W");
        assert_eq!(looks[100], settled, "{watts} W");
    }
}

/// A lamp that uses less than a joule a tick is steady too: a 1 W one pays
/// once a second, and lights with the first.
#[test]
fn a_slow_lamp_doesnt_blink() {
    let content = test_content(&[(
        "blocks/ember.json5",
        r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" },
             properties: { lit: ["false", "true"] },
             machine: { ports: [{ faces: ["up"], network: "fixture:electric", role: "consume" }],
                        energy: { capacity: 1, max_in: 1, use: 1 },
                        active_state: { lit: "true" } } }"#,
    )]);
    let at = v(5, 5, 4);
    let ember = content.default_state("test:ember").unwrap();
    let mut app = app_with(content);
    set(&mut app, &[(at, ember)]);
    charge(&mut app, at, 1);
    ticks(&mut app, 20);
    assert!(lit(&app, at));
    // Paid every other second.
    for second in 0..30 {
        charge(&mut app, at, second % 2);
        ticks(&mut app, 20);
        assert!(lit(&app, at), "after {second} seconds");
    }
}

/// A generator over a copper wire lights every lamp and charges the
/// battery with the rest of what the wire carries.
#[test]
fn a_generator_lights_lamps_and_charges_a_battery() {
    let mut app = app();
    build(&mut app, 10, &[5, 8]);
    let before = balance_sheet(&mut app);
    ticks(&mut app, 40);
    assert!(lit(&app, v(5, 5, 4)) && lit(&app, v(8, 5, 4)));
    let state = app
        .world_mut()
        .run_system_once(|voxels: Voxels| voxels.get(v(5, 5, 4)).unwrap())
        .unwrap();
    assert_eq!(state, block_lit());
    let energy = report(&app, v(6, 4, 4));
    // Copper carries 1 kW: 40 W to the lamps, the rest to the battery.
    assert_eq!(energy.limit, 1000);
    assert_eq!(energy.produced(), 1000);
    assert_eq!(energy.consumed(), 40);
    assert_eq!((energy.carried(), energy.needed()), (1000, 40));
    assert!(!energy.is_short());
    // Its wires are all alike, so none of them is the weakest.
    let id = app.world().resource::<Networks>().at(v(6, 4, 4)).unwrap();
    assert!(
        app.world().resource::<NetworkLimits>().0[&id]
            .slowest
            .is_empty()
    );
    assert_eq!(
        (moved(&app, GENERATOR).given, moved(&app, BATTERY).got),
        (1000, 960)
    );
    let lamp = moved(&app, v(5, 5, 4));
    assert_eq!((lamp.got, lamp.needed, lamp.unmet), (20, 20, 0));
    assert!(
        buffer(&app, BATTERY).stored >= 1800,
        "{:?}",
        buffer(&app, BATTERY)
    );
    assert_eq!(energy.stored, buffer(&app, BATTERY).stored);
    assert_eq!(balance_sheet(&mut app), before);
}

fn block_lit() -> BlockState {
    fixture()
        .block_state("fixture:powered_lamp", &[("lit", "true")])
        .unwrap()
}

/// Five lamps over the wire from x = 8 to 12, and five under it.
fn ten_lamps() -> impl Iterator<Item = IVec3> {
    [5, 3]
        .into_iter()
        .flat_map(|y| (8..13).map(move |x| v(x, y, 4)))
}

/// An iron wire carries 170 W, less than the 200 W the ten lamps past it
/// need: they get exactly what it carries, and those before it go without
/// nothing.
#[test]
fn a_thin_wire_limits_what_is_past_it() {
    let mut app = app();
    let iron = fixture()
        .block_state("fixture:wire", &[("metal", "fixture:iron")])
        .unwrap();
    let mut voxels = vec![(GENERATOR, block("creative_generator"))];
    voxels.extend(line(v(3, 4, 4), v(12, 4, 4), wire()));
    voxels.push((v(7, 4, 4), iron));
    let before = [v(3, 5, 4), v(4, 5, 4), v(5, 5, 4)];
    voxels.extend(before.map(|at| (at, lamp())));
    voxels.extend(ten_lamps().map(|at| (at, lamp())));
    set(&mut app, &voxels);
    ticks(&mut app, 40);
    let energy = report(&app, v(3, 4, 4));
    assert_eq!(energy.limit, 170);
    assert_eq!(energy.consumed(), 60 + 170);
    // It says so: the ten needed more, and which wire's to blame.
    assert_eq!((energy.carried(), energy.needed()), (230, 260));
    assert!(energy.is_short() && energy.is_held_back());
    assert_eq!(energy.held_back_at(), [v(7, 4, 4)]);
    let id = app.world().resource::<Networks>().at(v(3, 4, 4)).unwrap();
    let limits = app.world().resource::<NetworkLimits>();
    assert_eq!(limits.0[&id].slowest, [v(7, 4, 4)]);
    assert!(!moved(&app, v(3, 5, 4)).is_short());
    let short: Vec<_> = ten_lamps()
        .filter(|&at| moved(&app, at).is_short())
        .collect();
    assert!(!short.is_empty());
    for &at in &short {
        let last = moved(&app, at);
        assert!(last.got < 20, "{last:?}");
        assert_eq!((last.needed, last.given), (20, 0));
    }
    // Short of power, the lamps it can light stay lit, tick after tick
    // (8 J a tick, 160 W), and the last ones wait, dark.
    let dark = |app: &App| -> Vec<_> { ten_lamps().filter(|&at| !lit(app, at)).collect() };
    let first = dark(&app);
    assert!((1..=2).contains(&first.len()), "{first:?}");
    for _ in 0..10 {
        ticks(&mut app, 1);
        assert!(before.iter().all(|&at| lit(&app, at)));
        assert_eq!(dark(&app), first);
    }
}

/// A thin wire's to blame from the first ticks, before it's carried a
/// second's worth: more generators wouldn't help.
#[test]
fn a_thin_wire_is_to_blame_at_once() {
    let mut app = app();
    let iron = fixture()
        .block_state("fixture:wire", &[("metal", "fixture:iron")])
        .unwrap();
    let mut voxels = vec![(GENERATOR, block("creative_generator"))];
    voxels.extend(line(v(3, 4, 4), v(12, 4, 4), wire()));
    voxels.push((v(7, 4, 4), iron));
    voxels.extend(ten_lamps().map(|at| (at, lamp())));
    set(&mut app, &voxels);
    ticks(&mut app, 4);
    let energy = report(&app, v(3, 4, 4));
    assert!(energy.carried() < energy.limit);
    assert!(energy.is_short() && energy.is_held_back());
}

/// A lamp on a dead line isn't short while it holds what it needs, and is
/// once that's gone, for want of energy: the wire could carry more.
#[test]
fn a_lamp_running_on_what_it_holds_isnt_short() {
    let mut app = app();
    let at = v(5, 5, 4);
    let mut voxels = line(v(3, 4, 4), v(10, 4, 4), wire());
    voxels.push((at, lamp()));
    set(&mut app, &voxels);
    ticks(&mut app, 21);
    for _ in 0..25 {
        charge(&mut app, at, 20);
        ticks(&mut app, 1);
    }
    let held = moved(&app, at);
    assert_eq!((held.got, held.needed), (0, 20));
    let energy = report(&app, v(4, 4, 4));
    assert!(!held.is_short() && !energy.is_short());
    ticks(&mut app, 40);
    let energy = report(&app, v(4, 4, 4));
    assert!(moved(&app, at).is_short() && energy.is_short());
    assert!(!moved(&app, at).is_too_slow() && !energy.is_held_back());
}

/// A machine that needs more than it can take in is short by its own
/// doing: its line has plenty, and isn't.
#[test]
fn a_machine_that_takes_too_little_is_to_blame_itself() {
    let content = test_content(&[(
        "blocks/slow_lamp.json5",
        r#"{
            name: "Slow lamp",
            model: "fixture:cube",
            textures: { all: "fixture:powered_lamp" },
            machine: {
                ports: [{ faces: ["down"], network: "fixture:electric", role: "consume" }],
                energy: { capacity: 20, max_in: 10, use: 20 },
            },
        }"#,
    )]);
    let state = |id| content.default_state(id).unwrap();
    let (at, along) = (v(5, 5, 4), v(6, 4, 4));
    let mut voxels = line(v(3, 4, 4), v(10, 4, 4), state("fixture:wire"));
    voxels.push((GENERATOR, state("fixture:creative_generator")));
    voxels.push((at, state("test:slow_lamp")));
    let mut app = app_with(content.clone());
    set(&mut app, &voxels);
    ticks(&mut app, 60);
    let lamp = moved(&app, at);
    assert_eq!((lamp.got, lamp.needed), (10, 20));
    assert!(lamp.is_short() && lamp.is_too_slow());
    let energy = report(&app, along);
    assert!(!energy.is_short() && !energy.is_held_back());
}

/// A lamp between a live line and a dead one needs its energy once, and
/// isn't short, whichever of them is served first.
#[test]
fn a_lamp_on_two_lines_needs_its_energy_once() {
    for (live, dead) in [(4, 6), (6, 4)] {
        let mut app = app();
        let at = v(5, 5, 4);
        // The first line joined is the first served.
        for y in [4, 6] {
            set(&mut app, &line(v(3, y, 4), v(6, y, 4), wire()));
        }
        set(
            &mut app,
            &[(v(2, live, 4), block("creative_generator")), (at, lamp())],
        );
        let networks = app.world().resource::<Networks>();
        assert_ne!(networks.at(v(5, live, 4)), networks.at(v(5, dead, 4)));
        ticks(&mut app, 60);
        let moved = moved(&app, at);
        assert_eq!((moved.got, moved.needed), (20, 20), "live at {live}");
        assert!(!moved.is_short());
    }
}

/// A lamp that holds enough for its tick isn't served first: with a
/// battery giving one lamp's tick, the empty lamp gets it and the other
/// runs on what it holds, whichever of them that is.
#[test]
fn a_machine_that_holds_its_tick_is_served_last() {
    for (full, empty) in [(v(5, 5, 4), v(8, 5, 4)), (v(8, 5, 4), v(5, 5, 4))] {
        let mut app = app();
        build(&mut app, 10, &[5, 8]);
        set(&mut app, &[(GENERATOR, BlockState::AIR)]);
        charge(&mut app, empty, 0);
        charge(&mut app, full, 10);
        charge(&mut app, BATTERY, 0);
        for tick in 0..5 {
            // A lamp's tick: 1 J.
            charge(&mut app, BATTERY, 1);
            ticks(&mut app, 1);
            assert!(lit(&app, full) && lit(&app, empty), "tick {tick}");
            assert_eq!(buffer(&app, empty).stored, 0);
            assert_eq!(buffer(&app, full).stored, 9 - tick);
        }
    }
}

/// With the generator gone, the battery lights the lamps until it runs
/// out, then they go dark.
#[test]
fn a_battery_discharges_into_lamps_then_runs_out() {
    let mut app = app();
    build(&mut app, 10, &[5, 8]);
    set(&mut app, &[(GENERATOR, BlockState::AIR)]);
    charge(&mut app, BATTERY, 100);
    let before = balance_sheet(&mut app);
    ticks(&mut app, 20);
    assert!(lit(&app, v(5, 5, 4)) && lit(&app, v(8, 5, 4)));
    // Two lamps at 20 W each, for a second.
    assert_eq!(buffer(&app, BATTERY).stored, 60);
    assert_eq!(report(&app, v(6, 4, 4)).consumed(), 40);
    ticks(&mut app, 40);
    assert_eq!(buffer(&app, BATTERY).stored, 0);
    assert!(!lit(&app, v(5, 5, 4)) && !lit(&app, v(8, 5, 4)));
    assert_eq!(balance_sheet(&mut app), before);
}

/// Breaking the wire leaves the far lamps unpowered and dark, while the
/// near one stays lit.
#[test]
fn a_split_leaves_one_half_unpowered() {
    let mut app = app();
    build(&mut app, 12, &[5, 9, 11]);
    ticks(&mut app, 10);
    assert!(lit(&app, v(11, 5, 4)));
    set(&mut app, &[(v(7, 4, 4), BlockState::AIR)]);
    ticks(&mut app, 20);
    assert!(lit(&app, v(5, 5, 4)));
    assert!(!lit(&app, v(9, 5, 4)) && !lit(&app, v(11, 5, 4)));
    assert_eq!(report(&app, v(10, 4, 4)).produced(), 0);
    // Mending it powers them again, and they're lit half a second later.
    set(&mut app, &[(v(7, 4, 4), wire())]);
    ticks(&mut app, 12);
    assert!(lit(&app, v(9, 5, 4)) && lit(&app, v(11, 5, 4)));
}

/// A network reaching into a chunk that unloads keeps running between its
/// loaded parts: its battery goes on lighting the lamp beside it, though
/// the far lamp, unloaded, takes no part.
#[test]
fn a_network_runs_on_while_part_of_it_is_unloaded() {
    let mut app = app();
    insert_chunk(&mut app, IVec3::X, Chunk::default());
    app.update();
    let mut voxels = vec![(BATTERY, block("battery"))];
    voxels.extend(line(v(3, 4, 4), v(20, 4, 4), wire()));
    voxels.extend([(v(6, 5, 4), lamp()), (v(18, 5, 4), lamp())]);
    set(&mut app, &voxels);
    charge(&mut app, BATTERY, 1000);
    ticks(&mut app, 2);
    unload_chunk(&mut app, IVec3::X);
    ticks(&mut app, 2);
    let before = buffer(&app, BATTERY).stored;
    ticks(&mut app, 10);
    assert!(!report(&app, v(5, 4, 4)).frozen);
    assert!(lit(&app, v(6, 5, 4)));
    assert!(report(&app, v(5, 4, 4)).consumed() > 0);
    assert!(buffer(&app, BATTERY).stored < before);
    // The far lamp's port isn't on the network while it's unloaded.
    let id = app.world().resource::<Networks>().at(v(5, 4, 4)).unwrap();
    let ports = app.world().resource::<crate::machine::MachinePorts>();
    assert!(ports.on(id).iter().all(|port| port.pos.x < 16));
}

/// A network reaching into a chunk whose conduits aren't known is frozen:
/// its battery keeps its charge, though its lamps could use it, until the
/// chunk loads again.
#[test]
fn a_frozen_network_keeps_its_batterys_charge() {
    let mut app = app();
    insert_chunk(&mut app, IVec3::X, Chunk::default());
    app.update();
    let mut voxels = vec![(BATTERY, block("battery"))];
    voxels.extend(line(v(3, 4, 4), v(20, 4, 4), wire()));
    voxels.extend([(v(6, 5, 4), lamp()), (v(18, 5, 4), lamp())]);
    set(&mut app, &voxels);
    charge(&mut app, BATTERY, 1000);
    ticks(&mut app, 2);
    let saved = unload_chunk(&mut app, IVec3::X);
    crate::network::remembered::forget_unloaded(app.world_mut(), IVec3::X);
    app.update();
    let frozen = buffer(&app, BATTERY).stored;
    assert!(
        app.world()
            .resource::<Networks>()
            .get(app.world().resource::<Networks>().at(v(5, 4, 4)).unwrap())
            .unwrap()
            .is_frozen()
    );
    ticks(&mut app, 60);
    assert_eq!(buffer(&app, BATTERY).stored, frozen);
    assert!(report(&app, v(5, 4, 4)).frozen);
    // Its lamp used up what it had, and is dark.
    assert!(!lit(&app, v(6, 5, 4)));

    insert_chunk(&mut app, IVec3::X, saved);
    app.update();
    ticks(&mut app, 20);
    assert!(buffer(&app, BATTERY).stored < frozen);
    assert!(lit(&app, v(6, 5, 4)));
}

/// Energy enters only at the generator and leaves only at lamps, tick
/// after tick, as the wire is broken and mended, merging and splitting the
/// network.
#[test]
fn energy_is_conserved_through_merges_and_splits() {
    let mut app = app();
    build(&mut app, 14, &[5, 7, 9, 11, 13]);
    // A second battery at the far end, facing north, on the wire.
    set(&mut app, &[(v(14, 4, 5), block("battery"))]);
    charge(&mut app, v(14, 4, 5), 500);
    let before = balance_sheet(&mut app);
    let mut seed = 3u64;
    for round in 0..40 {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let x = 3 + (seed >> 33) as i32 % 12;
        let state = if round % 2 == 0 {
            BlockState::AIR
        } else {
            wire()
        };
        set(&mut app, &[(v(x, 4, 4), state)]);
        ticks(&mut app, 1 + (seed >> 40) % 5);
        assert_eq!(balance_sheet(&mut app), before, "round {round}");
    }
    assert!(app.world().resource::<EnergyReport>().generated > 0);
    assert!(app.world().resource::<EnergyReport>().used > 0);
}

/// A battery joined to two networks keeps to its rate over both: two
/// generators, each on its own wire to one of its sockets, charge it at
/// 1 kW in all, not 1 kW each.
#[test]
fn a_machine_on_two_networks_keeps_its_rates() {
    let mut app = app();
    let battery = v(8, 4, 8);
    let mut voxels = vec![
        (battery, block("battery")),
        (v(2, 4, 7), block("creative_generator")),
        (v(2, 4, 9), block("creative_generator")),
    ];
    voxels.extend(line(v(3, 4, 7), v(8, 4, 7), wire()));
    voxels.extend(line(v(3, 4, 9), v(8, 4, 9), wire()));
    set(&mut app, &voxels);
    let networks = app.world().resource::<Networks>();
    assert_ne!(networks.at(v(8, 4, 7)), networks.at(v(8, 4, 9)));
    ticks(&mut app, 1);
    let start = buffer(&app, battery).stored;
    ticks(&mut app, 20);
    assert_eq!(buffer(&app, battery).stored - start, 1000);
}

/// A machine that one network touches on several sides is on it once: a
/// lamp with wire round three of its sides takes a lamp's power.
#[test]
fn a_machine_touched_on_several_sides_counts_once() {
    let mut app = app();
    let at = v(5, 4, 5);
    let mut voxels = vec![(GENERATOR, block("creative_generator")), (at, lamp())];
    voxels.extend(line(v(3, 4, 4), v(6, 4, 4), wire()));
    voxels.extend([v(6, 4, 5), v(6, 4, 6), v(5, 4, 6)].map(|pos| (pos, wire())));
    set(&mut app, &voxels);
    let networks = app.world().resource::<Networks>();
    let id = networks.at(v(5, 4, 4)).unwrap();
    assert_eq!(networks.at(v(5, 4, 6)), Some(id));
    let ports = networks.get(id).unwrap().ports().iter();
    assert_eq!(ports.filter(|port| port.pos == at).count(), 3);
    ticks(&mut app, 40);
    assert!(lit(&app, at));
    let energy = report(&app, v(5, 4, 4));
    assert_eq!((energy.produced(), energy.consumed()), (20, 20));
}

/// Networks that touch the same machine aren't joined through it: a lamp
/// passes nothing on, and a battery only what it stores.
#[test]
fn networks_dont_join_through_a_machine() {
    for (between, passes_on) in [("powered_lamp", false), ("battery", true)] {
        let mut app = app();
        let (at, end) = (v(6, 4, 5), v(6, 4, 9));
        let mut voxels = vec![
            (GENERATOR, block("creative_generator")),
            (at, block(between)),
            (end, lamp()),
        ];
        voxels.extend(line(v(3, 4, 4), v(6, 4, 4), wire()));
        voxels.extend(line(v(6, 4, 6), v(6, 4, 8), wire()));
        set(&mut app, &voxels);
        let networks = app.world().resource::<Networks>();
        let (near, far) = (networks.at(v(6, 4, 4)), networks.at(v(6, 4, 6)));
        assert!(near.is_some() && far.is_some() && near != far);
        let before = balance_sheet(&mut app);
        ticks(&mut app, 40);
        assert_eq!(lit(&app, end), passes_on, "{between}");
        assert_eq!(balance_sheet(&mut app), before);
    }
}

/// A network the solver hasn't run yet, as one just split off, still has
/// an energy line, with nothing moved; and one split off a powered line
/// says so from the frame it splits.
#[test]
fn fresh_networks_describe_nothing_moved() {
    assert_eq!(
        describe(&EnergyReport::default(), NetworkId(7)),
        "energy: stored 0 of 0 J, produced 0 J and consumed 0 J in the last second, throughput 0 W"
    );
    let mut app = app();
    build(&mut app, 12, &[5, 11]);
    ticks(&mut app, 10);
    set(&mut app, &[(v(8, 4, 4), BlockState::AIR)]);
    let far = app.world().resource::<Networks>().at(v(10, 4, 4)).unwrap();
    let line = describe(app.world().resource::<EnergyReport>(), far);
    assert!(line.starts_with("energy: stored 0 of 0 J"), "{line}");
}

/// A patch kept loaded by a chunk loader of its own, far from the
/// player's, runs as any loaded chunk does: its generator lights its lamp
/// down a wire, with nobody near.
#[test]
fn a_network_in_a_far_patch_runs() {
    use crate::{streaming::ChunkLoader, testing::world_app};
    use defaria_core::{
        streaming::{Reach, SETTLE_TIMEOUT_FRAMES},
        world::{ChunkCoord, ChunkMap},
    };

    let mut app = world_app(fixture().clone())
        .plugins((
            BlockEntityPlugin,
            ConnectionsPlugin,
            NetworkCorePlugin,
            MachinePlugin,
            EnergyPlugin,
        ))
        .build();
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_millis(50),
    ));
    // 100 chunks east of the player's world.
    let center = IVec3::new(100 * 16 + 8, 40, 8);
    let at = center.as_vec3();
    app.world_mut().spawn((
        ChunkLoader::patch(Reach::round(1)),
        Transform::from_translation(at),
        GlobalTransform::from_translation(at),
    ));
    let generator = center + IVec3::new(-3, 0, 0);
    let loaded = |app: &App, pos: IVec3| {
        let map = app.world().resource::<ChunkMap>();
        map.get(ChunkCoord::split(pos).0).is_some()
    };
    let mut frames = 0;
    while !(loaded(&app, generator) && loaded(&app, center + IVec3::X * 3)) {
        crate::streaming::finish_loads(app.world_mut());
        app.update();
        frames += 1;
        assert!(frames < SETTLE_TIMEOUT_FRAMES, "the patch never loaded");
    }
    // Its neighbours' light too, a frame later.
    app.update();
    let lamp = center + IVec3::new(3, 1, 0);
    let mut voxels = vec![(generator, block("creative_generator"))];
    voxels.extend(line(generator + IVec3::X, center + IVec3::X * 3, wire()));
    voxels.push((lamp, self::lamp()));
    set(&mut app, &voxels);
    ticks(&mut app, 20);
    assert!(lit(&app, lamp));
    assert_eq!(report(&app, center).consumed(), 20);
}

/// A line that's too much to route shares out what its weakest conduits
/// carry, and says it's them when something goes without.
#[test]
fn a_line_too_big_to_route_goes_by_its_weakest_conduits() {
    use crate::network::routing::{Joint, Layout};
    let joint = |x, throughput| Joint {
        pos: IVec3::new(x, 0, 0),
        throughput,
    };
    let mut layout = Layout::default();
    layout.joints = vec![joint(0, 99), joint(1, 20), joint(2, 99)];
    let routed = as_one(&[producer(50), consumer(15), consumer(30)], 20, &layout);
    assert_eq!(routed.flow.taken, [0, 15, 5]);
    assert_eq!(routed.held_back_at[..], [IVec3::new(1, 0, 0)]);
    // Short of energy, not of a way there.
    let routed = as_one(&[producer(10), consumer(15)], 20, &layout);
    assert_eq!(routed.flow.taken, [0, 10]);
    assert!(routed.held_back_at.is_empty());
}

/// Ten lamps past one iron wire, which carries 170 W of their 200.
fn held_back() -> Vec<(IVec3, BlockState)> {
    let mut voxels = vec![(GENERATOR, block("creative_generator"))];
    voxels.extend(line(v(3, 4, 4), v(12, 4, 4), wire()));
    voxels.push((v(7, 4, 4), iron()));
    voxels.extend(ten_lamps().map(|at| (at, lamp())));
    voxels
}

fn iron() -> BlockState {
    let iron = [("metal", "fixture:iron")];
    fixture().block_state("fixture:wire", &iron).unwrap()
}

/// A second thin wire beside a full one is a second way round, while the
/// line's working.
#[test]
fn a_second_way_round_helps_at_once() {
    let mut app = app();
    set(&mut app, &held_back());
    ticks(&mut app, 40);
    assert_eq!(report(&app, v(3, 4, 4)).consumed(), 170);
    let round = [(6, wire()), (7, iron()), (8, wire())];
    set(&mut app, &round.map(|(x, state)| (v(x, 4, 5), state)));
    ticks(&mut app, 60);
    assert_eq!(report(&app, v(3, 4, 4)).consumed(), 200);
}

/// A line that's too much to route leaves the others enough: it goes by its
/// weakest wire, and they still find their ways round.
#[test]
fn a_line_past_the_budget_leaves_the_others_theirs() {
    let mut app = app();
    app.insert_resource(routing::Budget(2000));
    // A floor of iron wires with lamps all along the far side.
    let mut floor = vec![(v(1, 10, 7), block("creative_generator"))];
    for z in 2..14 {
        floor.extend(line(v(2, 10, z), v(13, 10, z), iron()));
        floor.extend([9, 11].map(|y| (v(12, y, z), lamp())));
    }
    set(&mut app, &floor);
    ticks(&mut app, 60);
    set(&mut app, &held_back());
    let round = [(6, wire()), (7, iron()), (8, wire())];
    set(&mut app, &round.map(|(x, state)| (v(x, 4, 5), state)));
    ticks(&mut app, 60);
    let [floor, small] = [v(2, 10, 2), v(3, 4, 4)].map(|at| report(&app, at));
    assert_eq!((floor.consumed(), floor.is_short()), (170, true));
    assert_eq!(small.consumed(), 200);
}

/// The lines share one budget: with just enough for the first to be
/// routed, the second goes by its weakest wire.
#[test]
fn lines_share_the_budget() {
    let consumed = |budget: f64| {
        let mut app = app();
        app.insert_resource(routing::Budget(budget as u64));
        let round = [(6, wire()), (7, iron()), (8, wire())];
        for up in [0, 6] {
            let line = (held_back().into_iter())
                .chain(round.map(|(x, state)| (v(x, 4, 5), state)))
                .map(|(pos, state)| (pos + IVec3::Y * up, state));
            set(&mut app, &line.collect::<Vec<_>>());
        }
        ticks(&mut app, 60);
        [4, 10].map(|y| report(&app, v(3, y, 4)).consumed())
    };
    let budgets = std::iter::successors(Some(50.0), |budget| Some(budget * 1.2));
    let first = (budgets.take(40).map(consumed))
        .find(|lines| lines.contains(&200))
        .unwrap();
    assert!(first.contains(&170), "{first:?}");
    assert_eq!(consumed(routing::WORK as f64), [200, 200]);
}

/// With no time to route it, a line still carries what its weakest wire
/// does.
#[test]
fn a_line_past_the_budget_still_carries_power() {
    let mut app = app();
    app.insert_resource(routing::Budget(1));
    set(&mut app, &held_back());
    let round = [(6, wire()), (7, iron()), (8, wire())];
    set(&mut app, &round.map(|(x, state)| (v(x, 4, 5), state)));
    ticks(&mut app, 60);
    assert_eq!(report(&app, v(3, 4, 4)).consumed(), 170);
}
