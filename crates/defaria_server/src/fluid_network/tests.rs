use std::{path::Path, time::Duration};

use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};

use super::{solver::Step, *};
use crate::{
    block_entity::{BlockEntities, BlockEntityPlugin},
    connections::ConnectionsPlugin,
    fluid::FluidPlugin,
    machine::MachinePlugin,
    network::{
        NetworkChanged, NetworkClock, NetworkCorePlugin, NetworkId, NetworkLimits, NetworkMap,
        NetworkState, Networks, RememberedConduits, Share, energy::EnergyPlugin,
    },
    streaming::ChunkLoader,
    testing::{HOME, settle, world_app},
};
use defaria_core::{
    content::{BlockState, Content, Direction, FULL_FLUID, PortRole, fixture},
    fluid::FluidAmount,
    machine::{Tank, Tanks},
    network::TICKS_PER_SECOND,
    streaming::StreamingSettings,
    testing::{temp_folder, test_content},
    world::Voxels,
};

const WATER: &str = "fixture:water";
const LAVA: &str = "fixture:lava";

fn water(amount: u64) -> FluidAmount {
    FluidAmount {
        fluid: WATER.into(),
        amount,
    }
}

fn tank(capacity: u64) -> Tank {
    Tank {
        name: "fluid".into(),
        fluid: None,
        amount: 0,
        capacity,
        accepts: Vec::new(),
    }
}

fn share(conduits: u32, capacity: f64) -> Share {
    Share { conduits, capacity }
}

/// Joining networks adds what they hold; one holding two fluids takes
/// neither in.
#[test]
fn networks_hold_one_fluid_and_merge_by_adding() {
    let mut a = FluidNet::default();
    a.add(WATER, 300);
    let mut b = FluidNet::default();
    b.add(WATER, 200);
    a.merge(b);
    assert_eq!(a.held, [water(500)]);
    assert!(a.takes(WATER) && !a.takes(LAVA));
    let mut c = FluidNet::default();
    c.add(LAVA, 100);
    a.merge(c);
    assert!(a.is_mixed());
    assert!(!a.takes(WATER) && !a.takes(LAVA), "mixed takes nothing");
    assert_eq!(a.total(), 600);
    assert_eq!(a.take(LAVA, 1000), 100);
    assert_eq!(a.fluid(), Some(WATER), "one fluid again once drained");
}

/// A split shares each fluid between the parts by volume, keeping every
/// unit; the conduits lost get nothing (theirs was spilled or saved).
#[test]
fn a_split_shares_fluid_by_volume() {
    let mut net = FluidNet::default();
    net.add(WATER, 1001);
    let parts = net.split(&[share(3, 1.5), share(1, 0.5)], share(2, 1.0));
    assert_eq!(parts[0].amount(WATER), 751);
    assert_eq!(parts[1].amount(WATER), 250);
    // A pipe's share, taken out exactly.
    let mut net = FluidNet::default();
    net.add(WATER, 1000);
    let shares = net.take_shares(&[0.5, 0.5], 1.0);
    assert_eq!(shares, [vec![water(250)], vec![water(250)]]);
    assert_eq!(net.amount(WATER), 500);
}

/// One step of a network with these ports and tanks, its throughput
/// `budget` a step.
fn step(
    net: &mut FluidNet,
    capacity: u64,
    budget: u64,
    ports: &[(PortRole, usize)],
    tanks: &mut [Tank],
    carries: &dyn Fn(&str) -> bool,
) {
    step_in_turn(net, &mut 0, capacity, budget, ports, tanks, carries);
}

/// [`step`], with the inputs' `turn` kept from one step to the next.
fn step_in_turn(
    net: &mut FluidNet,
    turn: &mut usize,
    capacity: u64,
    budget: u64,
    ports: &[(PortRole, usize)],
    tanks: &mut [Tank],
    carries: &dyn Fn(&str) -> bool,
) {
    let mut step = Step {
        net,
        turn,
        capacity,
        budget_in: budget,
        budget_out: budget,
        carries,
    };
    let mut refs: Vec<&mut Tank> = tanks.iter_mut().collect();
    step.run(fixture(), ports, &mut refs);
}

/// Inputs that want more than the pipes give in a tick get the same, to
/// within a unit at any time, however little there is: from what's in the
/// pipes, and from a store behind them.
#[test]
fn inputs_share_what_there_isnt_enough_of() {
    let any = |_: &str| true;
    for budget in [1, 2, 3, 7, 100] {
        for stored in [false, true] {
            let mut net = FluidNet::default();
            let mut tanks = [tank(100_000), tank(100_000), tank(100_000), tank(100_000)];
            let source = if stored {
                PortRole::Store
            } else {
                PortRole::Output
            };
            tanks[3].fill(WATER, 50_000);
            let ports = [
                (PortRole::Input, 0),
                (PortRole::Input, 1),
                (PortRole::Input, 2),
                (source, 3),
            ];
            let mut turn = 0;
            for tick in 0..50 {
                step_in_turn(&mut net, &mut turn, 1000, budget, &ports, &mut tanks, &any);
                let got = [0, 1, 2].map(|i| tanks[i].amount);
                let (least, most) = (got.iter().min().unwrap(), got.iter().max().unwrap());
                assert!(most - least <= 1, "budget {budget}, tick {tick}: {got:?}");
                let all: u64 = tanks.iter().map(|tank| tank.amount).sum();
                assert_eq!(all + net.total(), 50_000);
            }
            assert_eq!(
                tanks[..3].iter().map(|t| t.amount).sum::<u64>(),
                budget * 50
            );
        }
    }
}

/// An input that comes and goes, as one that's full does, doesn't put the
/// others out of turn: they still get the same.
#[test]
fn an_input_that_comes_and_goes_doesnt_cost_another_its_turn() {
    let any = |_: &str| true;
    let mut net = FluidNet::default();
    let mut turn = 0;
    // The first is full, but for a unit every other tick.
    let mut tanks = [tank(1), tank(100_000), tank(100_000)];
    tanks[0].fill(WATER, 1);
    let ports = [0, 1, 2].map(|i| (PortRole::Input, i));
    for tick in 0..300 {
        if tick % 2 == 1 {
            tanks[0].amount = 0;
        }
        net.add(WATER, 1);
        step_in_turn(&mut net, &mut turn, 1000, 1, &ports, &mut tanks, &any);
        let (one, other) = (tanks[1].amount, tanks[2].amount);
        assert!(one.abs_diff(other) <= 1, "tick {tick}: {one} and {other}");
    }
}

/// Three blocked outlets on a pipe fill evenly from the tank behind it,
/// wherever they stand, though the pipe's rate doesn't divide by three.
#[test]
fn outlets_on_a_pipe_fill_evenly() {
    let mut app = app(None);
    fill(
        &mut app,
        IVec3::new(-3, Y - 1, -3),
        IVec3::new(6, Y + 4, 6),
        BlockState::AIR,
    );
    let outlets = [0, 1, 2].map(|z| IVec3::new(0, Y, z));
    let store = IVec3::new(-1, Y + 1, 1);
    let mut blocks = vec![(store, block("fixture:tank"))];
    for outlet in outlets {
        blocks.push((outlet, state("fixture:outlet", &[("facing", "east")])));
        blocks.push((outlet + IVec3::X, block("fixture:stone")));
        blocks.push((outlet - IVec3::X, block("fixture:pipe")));
    }
    set(&mut app, &blocks);
    edit_tank(&mut app, store, |tank| {
        assert_eq!(tank.fill(WATER, 3500), 3500);
    });
    for _ in 0..8 {
        run(&mut app, 0.1);
        let got = outlets.map(|pos| tanks_at(&app, pos).0[0].amount);
        let (least, most) = (got.iter().min().unwrap(), got.iter().max().unwrap());
        assert!(most - least <= 1, "{got:?}");
        assert_eq!(sum(totals(&mut app)), 3500);
    }
    let got = outlets.map(|pos| tanks_at(&app, pos).0[0].amount);
    assert!(got[0] > 100 && got[0] < 1000, "part way: {got:?}");
}

/// What a nearly full tank leaves of its share goes to the others, so the
/// pipes still give all they can; and one that doesn't take the fluid
/// gets none, and costs the others nothing.
#[test]
fn what_an_input_leaves_goes_to_the_others() {
    let any = |_: &str| true;
    let mut net = FluidNet::default();
    net.add(WATER, 100);
    let mut tanks = [tank(1000), tank(1000), tank(10), tank(1000)];
    tanks[3].fill(LAVA, 1);
    let ports = [0, 1, 2, 3].map(|i| (PortRole::Input, i));
    step(&mut net, 500, 100, &ports, &mut tanks, &any);
    assert_eq!([0, 1, 2, 3].map(|i| tanks[i].amount), [45, 45, 10, 1]);
    assert_eq!(net.total(), 0);
}

/// The last of one fluid in pipes that hold two goes to one input, not a
/// drop to each, which would leave none able to take the other.
#[test]
fn a_last_drop_of_another_fluid_doesnt_block_every_input() {
    let any = |_: &str| true;
    let mut net = FluidNet::default();
    net.add(LAVA, 2);
    net.add(WATER, 1000);
    let mut tanks = [tank(1000), tank(1000), tank(1000)];
    let ports = [0, 1, 2].map(|i| (PortRole::Input, i));
    step(&mut net, 2000, 50, &ports, &mut tanks, &any);
    let held = |tank: &Tank| (tank.fluid.clone().unwrap_or_default(), tank.amount);
    assert_eq!(held(&tanks[0]), (LAVA.to_string(), 2));
    assert_eq!(held(&tanks[1]), (WATER.to_string(), 48));
    // With the lava gone, the others share the water.
    step(&mut net, 2000, 50, &ports, &mut tanks, &any);
    assert_eq!([0, 1, 2].map(|i| tanks[i].amount), [2, 73, 25]);
}

/// However inputs share, they get as much between them as they have room
/// for, the pipes hold and the throughput allows, and none is made or
/// lost.
#[test]
fn sharing_gives_all_it_can_and_keeps_the_total() {
    use defaria_core::perlin::splitmix64;
    let any = |_: &str| true;
    let mut dice = 3;
    let mut pick = |n: u64| splitmix64(&mut dice) % n;
    for round in 0..2000 {
        let mut net = FluidNet::default();
        net.add(WATER, pick(200));
        let mut tanks: Vec<Tank> = (0..1 + pick(6))
            .map(|_| {
                let mut tank = tank(1 + pick(60));
                tank.fill(WATER, pick(60));
                tank
            })
            .collect();
        let ports: Vec<_> = (0..tanks.len()).map(|i| (PortRole::Input, i)).collect();
        let budget = pick(150);
        let before = tanks.clone();
        let held = net.total();
        let mut turn = pick(6) as usize;
        step_in_turn(&mut net, &mut turn, 500, budget, &ports, &mut tanks, &any);
        let gave = held - net.total();
        let room: u64 = before.iter().map(Tank::room).sum();
        assert_eq!(gave, budget.min(held).min(room), "round {round}");
        let got: Vec<u64> = (tanks.iter().zip(&before))
            .map(|(now, was)| now.amount - was.amount)
            .collect();
        assert_eq!(got.iter().sum::<u64>(), gave, "round {round}");
        // Only a full tank gets less than another, by more than a unit.
        let most = *got.iter().max().unwrap();
        for (tank, got) in tanks.iter().zip(&got) {
            assert!(tank.room() == 0 || got + 1 >= most, "round {round}");
        }
    }
}

/// A pump's tank fills the network, an outlet's drains it, and a store
/// takes what's left, then gives it back when an outlet wants it, all
/// within the pipes' throughput and room.
#[test]
fn the_solver_moves_fluid_by_role() {
    let any = |_: &str| true;
    let mut net = FluidNet::default();
    let mut tanks = [tank(1000), tank(16000)];
    tanks[0].fill(WATER, 1000);
    let ports = [(PortRole::Output, 0), (PortRole::Store, 1)];
    step(&mut net, 500, 100, &ports, &mut tanks, &any);
    assert_eq!(tanks[0].amount, 900, "throughput-limited");
    assert_eq!(tanks[1].amount, 100, "the store takes what's in the pipes");
    assert_eq!(net.total(), 0);
    // Room: a network of 50 takes only 50 in.
    step(&mut net, 50, 1000, &ports[..1], &mut tanks, &any);
    assert_eq!((tanks[0].amount, net.total()), (850, 50));
    // An outlet empties the network, then the store.
    let mut tanks = [tanks[1].clone(), tank(1000)];
    let ports = [(PortRole::Store, 0), (PortRole::Input, 1)];
    step(&mut net, 500, 120, &ports, &mut tanks, &any);
    assert_eq!(
        tanks[1].amount, 120,
        "the pipes' 50, then 70 from the store"
    );
    assert_eq!((tanks[0].amount, net.total()), (0, 30));
}

/// A network holding water takes no lava, and one whose pipes can't take
/// a fluid's heat doesn't take it in.
#[test]
fn a_network_refuses_a_second_fluid_and_heat() {
    let any = |_: &str| true;
    let mut net = FluidNet::default();
    net.add(WATER, 100);
    let mut tanks = [tank(1000)];
    tanks[0].fill(LAVA, 1000);
    let ports = [(PortRole::Output, 0)];
    step(&mut net, 5000, 1000, &ports, &mut tanks, &any);
    assert_eq!((tanks[0].amount, net.total()), (1000, 100));
    // Copper melts below lava's heat; iron doesn't.
    let content = fixture();
    let lava = solver::temperature(content, LAVA).unwrap();
    let melts = |metal: &str| {
        let pipe = content
            .block_state("fixture:pipe", &[("metal", &format!("fixture:{metal}"))])
            .unwrap();
        content.conduit(pipe).unwrap().max_temperature.unwrap()
    };
    assert!(melts("copper") < lava && melts("iron") > lava);
    assert!(solver::temperature(content, WATER).unwrap() < melts("copper"));
    let copper = |fluid: &str| solver::temperature(fixture(), fluid).unwrap() <= melts("copper");
    let mut empty = FluidNet::default();
    step(&mut empty, 5000, 1000, &ports, &mut tanks, &copper);
    assert_eq!((tanks[0].amount, empty.total()), (1000, 0));
}

/// A second's network ticks add up to the rate exactly, in fluid units.
#[test]
fn rates_add_up_over_ticks() {
    let total = |blocks_per_second: f64| -> u64 {
        let mut clock = NetworkClock::default();
        (0..TICKS_PER_SECOND)
            .map(|_| {
                clock.ticks += 1;
                solver::units_this_tick(&clock, blocks_per_second)
            })
            .sum()
    };
    assert_eq!(total(1.0), FULL_FLUID as u64);
    assert_eq!(total(0.37), 370);
    assert_eq!(total(0.0), 0);
}

/// A tank's state shows how full it is and what it holds.
#[test]
fn tanks_show_their_level() {
    let content = fixture();
    let empty = content.default_state("fixture:tank").unwrap();
    let mut held = tank(16000);
    assert_eq!(
        gauge::showing(content, empty, std::slice::from_ref(&held)),
        empty
    );
    held.fill(LAVA, 1);
    let shown = gauge::showing(content, empty, std::slice::from_ref(&held));
    assert_eq!(
        shown,
        content
            .block_state("fixture:tank", &[("level", "1"), ("fluid", LAVA)])
            .unwrap()
    );
    held.fill(LAVA, 16000);
    let full = gauge::showing(content, shown, std::slice::from_ref(&held));
    assert!(
        content
            .state(full)
            .values
            .contains(&("level".into(), "4".into()))
    );
    assert!(
        content.machine(full).is_some(),
        "every level is the machine"
    );
}

// The game: terrain, streaming, block entities, networks, machines, flow
// and fluid networks, on a world of a few chunks.

fn app(folder: Option<&Path>) -> App {
    app_with(fixture().clone(), folder)
}

/// `content` with nothing evaporating: these tests count every drop the
/// pipes and outlets move, and pits poured from outlets are open to the
/// sky. Evaporation is tested on its own (`fluid::evaporation`).
fn without_evaporation(mut content: Content) -> Content {
    for state in &mut content.states {
        if let Some(fluid) = &mut state.fluid {
            fluid.evaporation = 0.0;
        }
    }
    content
}

fn app_with(content: Content, folder: Option<&Path>) -> App {
    world_app(without_evaporation(content))
        .resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            50,
        )))
        .plugins((
            BlockEntityPlugin,
            ConnectionsPlugin,
            NetworkCorePlugin,
            MachinePlugin,
            EnergyPlugin,
            FluidPlugin,
            FluidNetworkPlugin,
        ))
        .resource(StreamingSettings {
            radius: 2,
            above: 1,
            below: 1,
            surface: 0,
            unload_margin: 0,
            ..default()
        })
        .folder(folder)
        .build()
}

fn state(id: &str, values: &[(&str, &str)]) -> BlockState {
    fixture().block_state(id, values).unwrap()
}

fn block(id: &str) -> BlockState {
    fixture().default_state(id).unwrap()
}

/// Sets voxels, in order, and lets a frame or two pass.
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

/// Fills a box (inclusive) with `state`.
fn fill(app: &mut App, from: IVec3, to: IVec3, state: BlockState) {
    let mut voxels = Vec::new();
    for x in from.x..=to.x {
        for y in from.y..=to.y {
            for z in from.z..=to.z {
                voxels.push((IVec3::new(x, y, z), state));
            }
        }
    }
    set(app, &voxels);
}

fn run(app: &mut App, seconds: f32) {
    for _ in 0..(seconds / 0.05) as usize {
        app.update();
    }
}

fn tanks_at(app: &App, pos: IVec3) -> Tanks {
    let entity = app.world().resource::<BlockEntities>().get(pos).unwrap();
    app.world().get::<Tanks>(entity).unwrap().clone()
}

/// Whether the machine at `pos` is working.
fn active_at(app: &App, pos: IVec3) -> bool {
    let entity = app.world().resource::<BlockEntities>().get(pos).unwrap();
    (app.world()
        .get::<defaria_core::machine::MachineActive>(entity))
    .unwrap()
    .0
}

fn edit_tank(app: &mut App, pos: IVec3, change: impl FnOnce(&mut Tank)) {
    let entity = app.world().resource::<BlockEntities>().get(pos).unwrap();
    change(&mut app.world_mut().get_mut::<Tanks>(entity).unwrap().0[0]);
    app.update();
}

/// How much water there is in the world in a box around the test's
/// builds, in the pipes and in every machine's tanks.
fn totals(app: &mut App) -> (u64, u64, u64) {
    let world = app
        .world_mut()
        .run_system_once(|voxels: Voxels| {
            let mut total = 0;
            for x in -12..=12 {
                for y in 44..=63 {
                    for z in -12..=12 {
                        total += voxels.fluid_amount(IVec3::new(x, y, z)) as u64;
                    }
                }
            }
            total
        })
        .unwrap();
    let pipes = held_in_pipes(app.world_mut())
        .get(WATER)
        .copied()
        .unwrap_or_default();
    let mut query = app.world_mut().query::<&Tanks>();
    let tanks = query
        .iter(app.world())
        .map(|tanks| tanks.total(WATER))
        .sum();
    (world, pipes, tanks)
}

fn sum((world, pipes, tanks): (u64, u64, u64)) -> u64 {
    world + pipes + tanks
}

const Y: i32 = 52;

/// A stone basin holding a 3×3 pond at `Y`, x and z 1 to 3, with a pump
/// in its west wall facing in, a pipe up from the pump's back and a tank
/// on top. Returns the pump's and tank's positions.
fn pond_and_pump(app: &mut App) -> (IVec3, IVec3) {
    let stone = block("fixture:stone");
    // The air above the basin is clear, whatever the terrain made.
    fill(
        app,
        IVec3::new(-3, Y - 1, -1),
        IVec3::new(5, Y + 4, 5),
        BlockState::AIR,
    );
    fill(app, IVec3::new(0, Y - 1, 0), IVec3::new(4, Y, 4), stone);
    fill(
        app,
        IVec3::new(1, Y, 1),
        IVec3::new(3, Y, 3),
        block("fixture:water"),
    );
    let pump = IVec3::new(0, Y, 2);
    let east = state("fixture:pump", &[("facing", "east")]);
    assert_eq!(
        fixture().machine(east).unwrap().front,
        Some(Direction::East)
    );
    let tank = IVec3::new(-1, Y + 2, 2);
    set(
        app,
        &[
            (pump, east),
            (IVec3::new(-1, Y, 2), block("fixture:pipe")),
            (IVec3::new(-1, Y + 1, 2), block("fixture:pipe")),
            (tank, block("fixture:tank")),
        ],
    );
    (pump, tank)
}

/// A pump draws a pond dry into a tank, and the water in the world, the
/// pipes and the tank adds up to the pond's all the while. It's active
/// while it draws, and stops once the pond is dry.
#[test]
fn a_pump_draws_a_pond_into_a_tank() {
    let mut app = app(None);
    let (pump, tank) = pond_and_pump(&mut app);
    let start = sum(totals(&mut app));
    assert_eq!(start, 9 * FULL_FLUID as u64);
    let pipe = IVec3::new(-1, Y, 2);
    let id = app.world().resource::<Networks>().at(pipe).unwrap();
    let ports = app.world().resource::<crate::machine::MachinePorts>();
    let mut roles: Vec<PortRole> = ports.on(id).iter().map(|port| port.role).collect();
    roles.sort_by_key(|role| role.name());
    assert_eq!(roles, [PortRole::Output, PortRole::Store]);
    for i in 0..30 {
        run(&mut app, 0.5);
        let now = totals(&mut app);
        assert_eq!(sum(now), start, "{now:?}");
        if i == 0 {
            assert!(active_at(&app, pump), "drawing");
        }
    }
    let (world, pipes, tanks) = totals(&mut app);
    assert_eq!((world, pipes), (0, 0), "pumped dry");
    assert!(!active_at(&app, pump), "stopped");
    assert_eq!(tanks, start);
    assert_eq!(tanks_at(&app, tank).total(WATER), start);
    // The tank shows it's over half full.
    let shown = app
        .world_mut()
        .run_system_once(move |voxels: Voxels| voxels.get(tank).unwrap())
        .unwrap();
    assert_eq!(
        shown,
        state("fixture:tank", &[("level", "3"), ("fluid", WATER)])
    );
}

/// A pump draws from as far as its `reach` says and no further, looking
/// through more voxels the further it does.
#[test]
fn a_pump_reaches_as_far_as_it_says() {
    // A channel 20 long, in stone.
    let drawn = |reach: u32| {
        let mut app = app(None);
        let stone = block("fixture:stone");
        let (from, to) = (IVec3::new(-10, Y - 1, -1), IVec3::new(11, Y + 1, 1));
        fill(&mut app, from, to, stone);
        let front = IVec3::new(-9, Y, 0);
        fill(
            &mut app,
            front,
            IVec3::new(10, Y, 0),
            block("fixture:water"),
        );
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                let mut tank = tank(1_000_000);
                world::draw(&mut voxels, fixture(), front, 1_000_000, reach, &mut tank)
            })
            .unwrap()
    };
    for (reach, voxels) in [(0, 1), (3, 4), (8, 9), (32, 20)] {
        assert_eq!(drawn(reach), voxels * FULL_FLUID as u64, "{reach}");
    }
}

/// In a wide pond it looks through eight voxels for each block of its
/// reach and no more: 64 for a pump that doesn't say.
#[test]
fn a_pump_looks_through_so_many_voxels() {
    for (reach, voxels) in [(2, 13), (3, 24), (8, 64)] {
        let mut app = app(None);
        let stone = block("fixture:stone");
        let (from, to) = (IVec3::new(-12, Y - 1, -12), IVec3::new(12, Y, 12));
        fill(&mut app, from, to, stone);
        let water = block("fixture:water");
        fill(
            &mut app,
            from + IVec3::new(1, 1, 1),
            to - IVec3::new(1, 0, 1),
            water,
        );
        let front = IVec3::new(0, Y, 0);
        let drawn = app
            .world_mut()
            .run_system_once(move |mut world: Voxels| {
                let mut tank = tank(1_000_000);
                world::draw(&mut world, fixture(), front, 1_000_000, reach, &mut tank)
            })
            .unwrap();
        assert_eq!(drawn, voxels * FULL_FLUID as u64, "{reach}");
    }
}

/// A pump placed in the world reaches as far as its own block says.
#[test]
fn a_placed_pump_uses_its_own_reach() {
    let content = test_content(&[(
        "blocks/sipper.json5",
        r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" },
             properties: { facing: ["east", "west"] },
             machine: { facing: "facing", pump: { rate: 1000, reach: 2 },
                        tanks: { fluid: { capacity: 100 } } } }"#,
    )]);
    let sipper = content.default_state("test:sipper").unwrap();
    let mut app = app_with(content, None);
    let stone = block("fixture:stone");
    let (from, to) = (IVec3::new(-10, Y - 1, -1), IVec3::new(11, Y + 1, 1));
    fill(&mut app, from, to, stone);
    let front = IVec3::new(-8, Y, 0);
    fill(
        &mut app,
        front,
        front + IVec3::X * 6,
        block("fixture:water"),
    );
    let pump = front - IVec3::X;
    set(&mut app, &[(pump, sipper)]);
    // Within the first ticks it draws, before much more flows to it: with
    // the usual reach it'd have all seven voxels.
    let drawn = (0..20).find_map(|_| {
        app.update();
        Some(tanks_at(&app, pump).total(WATER)).filter(|&drawn| drawn > 0)
    });
    let voxel = FULL_FLUID as u64;
    assert!(
        drawn.is_some_and(|drawn| (3 * voxel..5 * voxel).contains(&drawn)),
        "{drawn:?}"
    );
}

/// A pump that burns fuel is active as it burns, whatever it pumps: slowed
/// by its script, with nothing to pump, it stays lit on every tick rather
/// than going dark on those it doesn't burn.
#[test]
fn a_slow_burning_pump_doesnt_blink() {
    use defaria_core::{
        inventory::ItemStack,
        machine::{MachineSpeed, Slots},
    };
    let content = test_content(&[
        (
            "blocks/steam_pump.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" },
                 properties: { facing: ["north", "south", "east", "west"] },
                 machine: { facing: "facing", pump: { rate: 3, reach: 8 },
                            tanks: { fluid: { capacity: 1 } }, slots: { fuel: 1 },
                            energy: { capacity: 10000 }, burns: { stat: "fuel", power: 100 } } }"#,
        ),
        (
            "items/kindling.json5",
            r#"{ name: "Kindling", texture: "fixture:glass", stats: { fuel: 60 } }"#,
        ),
    ]);
    let mut app = app_with(content.clone(), None);
    app.add_plugins(crate::burner::BurnerPlugin);
    settle(&mut app);
    let at = IVec3::new(0, 60, 0);
    set(
        &mut app,
        &[(at, content.default_state("test:steam_pump").unwrap())],
    );
    let entity = app.world().resource::<BlockEntities>().get(at).unwrap();
    app.world_mut()
        .entity_mut(entity)
        .insert(MachineSpeed::of(0.25).unwrap());
    let kindling = content.default_item("test:kindling").unwrap();
    let mut slots = app.world_mut().get_mut::<Slots>(entity).unwrap();
    slots.0[0].insert(&content, ItemStack::new(kindling, 1));
    run(&mut app, 1.0);
    // Two seconds: some of the ticks it tries to pump on aren't ones it
    // burns on.
    for tick in 0..40 {
        app.update();
        assert!(active_at(&app, at), "tick {tick}");
    }
}

/// An outlet pours a tank out into a pit, all of it, and the network
/// refuses lava while it holds water.
#[test]
fn an_outlet_pours_a_tank_into_a_pit() {
    let mut app = app(None);
    let stone = block("fixture:stone");
    fill(
        &mut app,
        IVec3::new(-3, Y - 1, -3),
        IVec3::new(6, Y + 4, 6),
        BlockState::AIR,
    );
    // A pit 3×3, two deep, at x and z 1 to 3.
    fill(
        &mut app,
        IVec3::new(0, Y - 2, 0),
        IVec3::new(4, Y, 4),
        stone,
    );
    fill(
        &mut app,
        IVec3::new(1, Y - 1, 1),
        IVec3::new(3, Y, 3),
        BlockState::AIR,
    );
    let outlet = IVec3::new(0, Y, 2);
    let tank = IVec3::new(-1, Y + 2, 2);
    set(
        &mut app,
        &[
            (outlet, state("fixture:outlet", &[("facing", "east")])),
            (IVec3::new(-1, Y, 2), block("fixture:pipe")),
            (IVec3::new(-1, Y + 1, 2), block("fixture:pipe")),
            (tank, block("fixture:tank")),
        ],
    );
    edit_tank(&mut app, tank, |tank| {
        assert_eq!(tank.fill(WATER, 3500), 3500);
    });
    let start = sum(totals(&mut app));
    assert_eq!(start, 3500);
    for i in 0..16 {
        run(&mut app, 0.5);
        let now = totals(&mut app);
        assert_eq!(sum(now), start, "{now:?}");
        if i == 0 {
            assert!(active_at(&app, outlet), "pouring");
        }
    }
    let (world, pipes, tanks) = totals(&mut app);
    assert_eq!((world, pipes, tanks), (start, 0, 0));
    assert!(!active_at(&app, outlet), "poured out");
    // All in the pit.
    let pit = app
        .world_mut()
        .run_system_once(|voxels: Voxels| {
            let mut total = 0;
            for x in 1..=3 {
                for z in 1..=3 {
                    for y in Y - 1..=Y {
                        total += voxels.fluid_amount(IVec3::new(x, y, z)) as u64;
                    }
                }
            }
            total
        })
        .unwrap();
    assert_eq!(pit, start);
}

/// Breaking a pipe spills its share where it was, and splits the rest
/// between the two halves by volume.
#[test]
fn breaking_a_pipe_spills_its_share_and_splits_the_rest() {
    let mut app = app(None);
    fill(
        &mut app,
        IVec3::new(-2, Y - 1, -2),
        IVec3::new(8, Y + 2, 2),
        BlockState::AIR,
    );
    // A stone shelf under the line, so the spill stays put and is easy to
    // count.
    fill(
        &mut app,
        IVec3::new(-1, Y - 1, -1),
        IVec3::new(7, Y - 1, 1),
        block("fixture:stone"),
    );
    fill(
        &mut app,
        IVec3::new(0, Y, 0),
        IVec3::new(5, Y, 0),
        block("fixture:pipe"),
    );
    let id = app
        .world()
        .resource::<Networks>()
        .at(IVec3::new(0, Y, 0))
        .unwrap();
    app.world_mut()
        .resource_mut::<NetworkMap<FluidNet>>()
        .get_mut(id)
        .add(WATER, 2400);
    // Break the second pipe: 1 pipe one side, 4 the other.
    set(&mut app, &[(IVec3::new(1, Y, 0), BlockState::AIR)]);
    let networks = app.world().resource::<Networks>();
    let (a, b) = (
        networks.at(IVec3::new(0, Y, 0)).unwrap(),
        networks.at(IVec3::new(2, Y, 0)).unwrap(),
    );
    assert_ne!(a, b);
    let nets = app.world().resource::<NetworkMap<FluidNet>>();
    assert_eq!(nets.get(a).unwrap().amount(WATER), 400);
    assert_eq!(nets.get(b).unwrap().amount(WATER), 1600);
    let stats = app.world().resource::<FluidNetworkStats>();
    assert_eq!((stats.spilled, stats.lost), (400, 0));
    let (world, pipes, _) = totals(&mut app);
    assert_eq!((world, pipes), (400, 2000));
}

/// A pipe broken before it's given back what it was loaded with (its
/// network hasn't had a tick since its chunk loaded) spills that too.
#[test]
fn a_pipe_broken_before_it_gives_back_its_fluid_spills_it() {
    let mut app = app(None);
    fill(
        &mut app,
        IVec3::new(-1, Y - 1, -1),
        IVec3::new(1, Y + 1, 1),
        BlockState::AIR,
    );
    set(
        &mut app,
        &[(IVec3::new(0, Y - 1, 0), block("fixture:stone"))],
    );
    let pos = IVec3::new(0, Y, 0);
    set(&mut app, &[(pos, block("fixture:pipe"))]);
    // As a chunk loading would leave it, and no fixed step to reclaim it.
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    let entity = app.world().resource::<BlockEntities>().get(pos).unwrap();
    app.world_mut()
        .entity_mut(entity)
        .insert(PipeFluid(vec![water(300)]));
    app.world_mut()
        .resource_mut::<pipes::Reclaim>()
        .0
        .insert(entity);
    assert_eq!(held_in_pipes(app.world_mut()).get(WATER), Some(&300));
    set(&mut app, &[(pos, BlockState::AIR)]);
    let stats = app.world().resource::<FluidNetworkStats>();
    assert_eq!((stats.spilled, stats.lost), (300, 0));
    let (world, pipes, _) = totals(&mut app);
    assert_eq!((world, pipes), (300, 0));
}

/// Two pipes of one network broken in the same frame each spill their
/// own share: nothing is left in a network with no pipes.
#[test]
fn pipes_broken_together_each_spill_their_share() {
    let mut app = app(None);
    fill(
        &mut app,
        IVec3::new(-2, Y - 1, -2),
        IVec3::new(4, Y + 2, 2),
        BlockState::AIR,
    );
    fill(
        &mut app,
        IVec3::new(-1, Y - 1, -1),
        IVec3::new(3, Y - 1, 1),
        block("fixture:stone"),
    );
    fill(
        &mut app,
        IVec3::new(0, Y, 0),
        IVec3::new(1, Y, 0),
        block("fixture:pipe"),
    );
    let id = app
        .world()
        .resource::<Networks>()
        .at(IVec3::new(0, Y, 0))
        .unwrap();
    app.world_mut()
        .resource_mut::<NetworkMap<FluidNet>>()
        .get_mut(id)
        .add(WATER, 800);
    set(
        &mut app,
        &[
            (IVec3::new(0, Y, 0), BlockState::AIR),
            (IVec3::new(1, Y, 0), BlockState::AIR),
        ],
    );
    let stats = app.world().resource::<FluidNetworkStats>();
    assert_eq!((stats.spilled, stats.lost), (800, 0));
    let (world, pipes, _) = totals(&mut app);
    assert_eq!((world, pipes), (800, 0));
}

/// A network that ends with fluid still in it (its pipes replaced by
/// fluid conduits that didn't join it) has nowhere to put it: it's
/// counted as lost, not dropped unseen.
#[test]
fn a_network_ending_with_fluid_in_it_counts_it_as_lost() {
    let mut app = App::new();
    app.add_message::<NetworkChanged>()
        .init_resource::<NetworkMap<FluidNet>>()
        .init_resource::<FluidNetworkStats>();
    let (ended, split) = (NetworkId(1), NetworkId(2));
    let mut nets = app.world_mut().resource_mut::<NetworkMap<FluidNet>>();
    nets.get_mut(ended).add(WATER, 400);
    nets.get_mut(split).add(WATER, 300);
    let share = Share {
        conduits: 1,
        capacity: 1.0,
    };
    app.world_mut().write_message(NetworkChanged::Split {
        from: ended,
        parts: Vec::new(),
        removed: share,
    });
    app.world_mut().write_message(NetworkChanged::Split {
        from: split,
        parts: vec![(split, share), (NetworkId(3), share)],
        removed: share,
    });
    app.world_mut()
        .run_system_once(pipes::count_ended_networks)
        .unwrap();
    assert_eq!(app.world().resource::<FluidNetworkStats>().lost, 400);
}

/// The fixture and a hose: a fluid conduit of its own group, so it
/// doesn't join pipes.
fn with_hose() -> Content {
    test_content(&[(
        "blocks/hose.json5",
        r#"{
            model: "fixture:cube", textures: { all: "fixture:machine_side" },
            properties: { connect: { connections: true } },
            conduit: { network: "fixture:fluid", group: "hose", capacity: 1, throughput: 1 },
        }"#,
    )])
}

/// A one-pipe network with water in it, its pipe replaced by a hose that
/// doesn't join it, ends: what it held is counted as lost, which needs
/// the count to run before the network states follow the split.
#[test]
fn a_pipe_replaced_by_a_hose_counts_its_water_as_lost() {
    let content = with_hose();
    let hose = content.default_state("test:hose").unwrap();
    let mut app = app_with(content, None);
    let pos = IVec3::new(0, Y, 0);
    set(&mut app, &[(pos, block("fixture:pipe"))]);
    let id = app.world().resource::<Networks>().at(pos).unwrap();
    app.world_mut()
        .resource_mut::<NetworkMap<FluidNet>>()
        .get_mut(id)
        .add(WATER, 300);
    set(&mut app, &[(pos, hose)]);
    assert_ne!(app.world().resource::<Networks>().at(pos), Some(id));
    let stats = app.world().resource::<FluidNetworkStats>();
    assert_eq!((stats.lost, stats.spilled), (300, 0));
    assert_eq!(held_in_pipes(app.world_mut()).get(WATER), None);
}

/// A pipe still waiting to give back what it was loaded with, replaced by
/// a hose: its network takes it back first, so it's counted with the rest
/// when the network ends, rather than disappearing.
#[test]
fn a_waiting_pipe_replaced_by_a_hose_counts_its_water() {
    let content = with_hose();
    let hose = content.default_state("test:hose").unwrap();
    let mut app = app_with(content, None);
    let pos = IVec3::new(0, Y, 0);
    set(&mut app, &[(pos, block("fixture:pipe"))]);
    // As a chunk loading would leave it, and no fixed step to reclaim it.
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    let entity = app.world().resource::<BlockEntities>().get(pos).unwrap();
    app.world_mut()
        .entity_mut(entity)
        .insert(PipeFluid(vec![water(300)]));
    app.world_mut()
        .resource_mut::<pipes::Reclaim>()
        .0
        .insert(entity);
    set(&mut app, &[(pos, hose)]);
    let stats = app.world().resource::<FluidNetworkStats>();
    assert_eq!((stats.lost, stats.spilled), (300, 0));
    assert_eq!(held_in_pipes(app.world_mut()).get(WATER), None);
}

/// What pipes hold stays with their network when their chunk unloads, as
/// they stay on it, remembered; on exit it's saved with the networks, and
/// back in the network after a restart.
#[test]
fn pipes_keep_their_fluid_through_unloading_and_restarts() {
    let folder = temp_folder("fluid-networks");
    // A line of pipes across a chunk border, well away from home's chunk.
    let line = |x: i32| IVec3::new(x, Y, 24);
    {
        let mut app = app(Some(&folder));
        fill(&mut app, line(10), line(21), block("fixture:pipe"));
        let id = app.world().resource::<Networks>().at(line(10)).unwrap();
        app.world_mut()
            .resource_mut::<NetworkMap<FluidNet>>()
            .get_mut(id)
            .add(WATER, 5999);
        // Walk away so the line's chunks unload, then come back.
        let loader = app
            .world_mut()
            .query_filtered::<Entity, With<ChunkLoader>>()
            .single(app.world())
            .unwrap();
        app.world_mut()
            .get_mut::<Transform>(loader)
            .unwrap()
            .translation = HOME - Vec3::new(0.0, 0.0, 200.0);
        settle(&mut app);
        assert!(app.world().resource::<RememberedConduits>().has(line(10)));
        let away = held_in_pipes(app.world_mut()).get(WATER).copied();
        assert_eq!(away, Some(5999), "the network keeps it all");
        app.world_mut()
            .get_mut::<Transform>(loader)
            .unwrap()
            .translation = HOME;
        settle(&mut app);
        run(&mut app, 0.2);
        let id = app.world().resource::<Networks>().at(line(10)).unwrap();
        assert_eq!(
            app.world().resource::<Networks>().at(line(21)),
            Some(id),
            "one network again"
        );
        let nets = app.world().resource::<NetworkMap<FluidNet>>();
        assert_eq!(nets.get(id).unwrap().amount(WATER), 5999);
        app.world_mut().write_message(AppExit::Success);
        app.update();
    }
    let mut app = app(Some(&folder));
    run(&mut app, 0.2);
    let id = app.world().resource::<Networks>().at(line(10)).unwrap();
    let nets = app.world().resource::<NetworkMap<FluidNet>>();
    assert_eq!(nets.get(id).unwrap().amount(WATER), 5999);
    assert_eq!(held_in_pipes(app.world_mut()).get(WATER), Some(&5999));
}

/// A tank of lava piped to the combustion generator's left side (its fuel
/// input, #115) fills the generator's `fuel` tank, and no lava is made or
/// lost.
#[test]
fn pipes_fill_the_combustion_generators_fuel_tank() {
    let mut app = app(None);
    fill(
        &mut app,
        IVec3::new(-2, Y - 1, -2),
        IVec3::new(2, Y + 3, 2),
        BlockState::AIR,
    );
    // Facing north, so its left (west, −X) takes fluid.
    let generator = IVec3::new(0, Y, 0);
    let tank = IVec3::new(-1, Y + 1, 0);
    set(
        &mut app,
        &[
            (generator, block("fixture:combustion_generator")),
            (IVec3::new(-1, Y, 0), block("fixture:pipe")),
            (tank, block("fixture:tank")),
        ],
    );
    let fuel = |app: &App| {
        let tanks = tanks_at(app, generator);
        tanks.get("fuel").map(|tank| tank.amount).unwrap()
    };
    edit_tank(&mut app, tank, |held| {
        held.fill(LAVA, 6 * FULL_FLUID as u64);
    });
    run(&mut app, 5.0);
    let capacity = 4 * FULL_FLUID as u64;
    assert_eq!(fuel(&app), capacity, "the generator's fuel tank is full");
    assert_eq!(
        tanks_at(&app, tank).total(LAVA) + held_lava(&mut app) + capacity,
        6 * FULL_FLUID as u64,
        "no lava made or lost"
    );
}

/// Lava piped into an empty combustion generator starts burning on the
/// network tick its fuel tank first gets some: fluid moves before recipe
/// machines run.
#[test]
fn a_piped_generator_starts_on_the_tick_the_lava_arrives() {
    let mut app = app_with(fixture().clone(), None);
    app.add_plugins(crate::recipe::RecipePlugin);
    fill(
        &mut app,
        IVec3::new(-2, Y - 1, -2),
        IVec3::new(2, Y + 3, 2),
        BlockState::AIR,
    );
    let generator = IVec3::new(0, Y, 0);
    let tank = IVec3::new(-1, Y + 1, 0);
    set(
        &mut app,
        &[
            (generator, block("fixture:combustion_generator")),
            (IVec3::new(-1, Y, 0), block("fixture:pipe")),
            (tank, block("fixture:tank")),
        ],
    );
    let entity = app
        .world()
        .resource::<BlockEntities>()
        .get(generator)
        .unwrap();
    edit_tank(&mut app, tank, |held| {
        held.fill(LAVA, FULL_FLUID as u64);
    });
    // Short frames, so no frame runs two network ticks.
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        10,
    )));
    // The recipe burns a tenth of a block.
    let burns = FULL_FLUID as u64 / 10;
    for _ in 0..400 {
        app.update();
        let fuel = tanks_at(&app, generator).get("fuel").unwrap().amount;
        let progress = app
            .world()
            .get::<defaria_core::recipe::RecipeProgress>(entity);
        if progress.unwrap().recipe.is_some() {
            return;
        }
        assert!(
            fuel < burns,
            "{fuel} lava in the tank, and no recipe started"
        );
    }
    panic!("the generator never started");
}

fn held_lava(app: &mut App) -> u64 {
    held_in_pipes(app.world_mut())
        .get(LAVA)
        .copied()
        .unwrap_or_default()
}

/// Moves the chunk loader (the player) to `to`.
fn walk_to(app: &mut App, to: Vec3) {
    let loader = app
        .world_mut()
        .query_filtered::<Entity, With<ChunkLoader>>()
        .single(app.world())
        .unwrap();
    app.world_mut()
        .get_mut::<Transform>(loader)
        .unwrap()
        .translation = to;
}

/// The water in the network the pipe at `pos` is on.
fn water_on(app: &App, pos: IVec3) -> u64 {
    let id = app.world().resource::<Networks>().at(pos).unwrap();
    app.world()
        .resource::<NetworkMap<FluidNet>>()
        .get(id)
        .map_or(0, |net| net.amount(WATER))
}

/// The pipes' fluid comes through an autosave that falls on the frame
/// their chunk unloads, whichever frame that is.
#[test]
fn pipes_keep_their_fluid_when_an_autosave_falls_on_an_unload() {
    for offset in 0..4 {
        let folder = temp_folder("fluid-autosave-unload");
        let line = |x: i32| IVec3::new(x, Y, 24);
        let mut app = app(Some(&folder));
        fill(&mut app, line(10), line(21), block("fixture:pipe"));
        let id = app.world().resource::<Networks>().at(line(10)).unwrap();
        app.world_mut()
            .resource_mut::<NetworkMap<FluidNet>>()
            .get_mut(id)
            .add(WATER, 5999);
        // Autosaves every frame, while walking away and back.
        app.world_mut()
            .resource_mut::<StreamingSettings>()
            .autosave_seconds = 0.0;
        for _ in 0..offset {
            std::thread::sleep(Duration::from_millis(30));
            app.update();
        }
        std::thread::sleep(Duration::from_millis(30));
        walk_to(&mut app, HOME - Vec3::new(0.0, 0.0, 200.0));
        settle(&mut app);
        app.world_mut()
            .resource_mut::<StreamingSettings>()
            .autosave_seconds = 1000.0;
        walk_to(&mut app, HOME);
        settle(&mut app);
        run(&mut app, 0.2);
        assert_eq!(water_on(&app, line(10)), 5999, "offset {offset}");
    }
}

/// The game exiting on the frame half a network's chunks unload saves
/// the loaded half's share in full: nothing is lost over a restart.
#[test]
fn pipes_keep_their_fluid_when_the_game_exits_as_chunks_unload() {
    let folder = temp_folder("fluid-exit-unload");
    let line = |x: i32| IVec3::new(x, Y, 24);
    {
        let mut app = app(Some(&folder));
        fill(&mut app, line(10), line(21), block("fixture:pipe"));
        let id = app.world().resource::<Networks>().at(line(10)).unwrap();
        app.world_mut()
            .resource_mut::<NetworkMap<FluidNet>>()
            .get_mut(id)
            .add(WATER, 5999);
        // A chunk west: the line's east chunk unloads, its west one stays,
        // on the frame the game exits (the frame after the move, once the
        // loader's transform is propagated).
        walk_to(&mut app, HOME - Vec3::new(16.0, 0.0, 0.0));
        app.update();
        app.world_mut().write_message(AppExit::Success);
        app.update();
        assert!(
            app.world().resource::<Networks>().at(line(10)).is_some()
                && !app
                    .world()
                    .resource::<defaria_core::world::ChunkMap>()
                    .get(defaria_core::world::ChunkCoord(IVec3::new(1, 3, 1)))
                    .is_some(),
            "the east chunk unloaded, the west one didn't"
        );
    }
    let mut app = app(Some(&folder));
    run(&mut app, 0.2);
    assert_eq!(water_on(&app, line(10)), 5999);
}

/// A network whose pipes' chunk has just unloaded, before the networks
/// see it, runs on: it keeps its whole pool, the gone pipes' share too.
#[test]
fn a_network_runs_while_its_chunk_unloads() {
    let mut app = app(None);
    fill(
        &mut app,
        IVec3::new(-4, Y - 1, 0),
        IVec3::new(3, Y + 1, 4),
        BlockState::AIR,
    );
    // A pump in chunk 0, its pipe running west into chunk −1.
    let pump = IVec3::new(1, Y, 2);
    set(
        &mut app,
        &[
            (pump, state("fixture:pump", &[("facing", "east")])),
            (IVec3::new(0, Y, 2), block("fixture:pipe")),
            (IVec3::new(-1, Y, 2), block("fixture:pipe")),
            (IVec3::new(-2, Y, 2), block("fixture:pipe")),
        ],
    );
    edit_tank(&mut app, pump, |tank| {
        tank.fill(WATER, 1000);
    });
    let pipe = IVec3::new(0, Y, 2);
    let held = |app: &mut App| (tanks_at(app, pump).total(WATER), water_on(app, pipe));
    let step = |app: &mut App| {
        app.world_mut()
            .run_system_once(solver::run_networks)
            .unwrap();
    };
    let before = held(&mut app);
    step(&mut app);
    assert_ne!(held(&mut app), before, "it runs while it's whole");
    // The west chunk is gone from the map, as unloading does.
    let west = defaria_core::world::ChunkCoord(IVec3::new(-1, 3, 0));
    let entity = app
        .world_mut()
        .resource_mut::<defaria_core::world::ChunkMap>()
        .remove(west)
        .unwrap();
    let before = held(&mut app);
    step(&mut app);
    assert_ne!(held(&mut app), before);
    app.world_mut()
        .resource_mut::<defaria_core::world::ChunkMap>()
        .insert(west, entity);
}

/// A pipe broken just after part of its network's chunks unloaded (before
/// the networks see it) spills its share of what the network holds,
/// counting the unloaded pipes, which keep theirs.
#[test]
fn a_pipe_broken_as_its_networks_chunk_unloads_spills_its_share() {
    let mut app = app(None);
    fill(
        &mut app,
        IVec3::new(-4, Y - 1, 0),
        IVec3::new(3, Y + 1, 4),
        BlockState::AIR,
    );
    // Two pipes in chunk 0, two in chunk −1.
    fill(
        &mut app,
        IVec3::new(-2, Y, 2),
        IVec3::new(1, Y, 2),
        block("fixture:pipe"),
    );
    let pipe = IVec3::new(1, Y, 2);
    let id = app.world().resource::<Networks>().at(pipe).unwrap();
    app.world_mut()
        .resource_mut::<NetworkMap<FluidNet>>()
        .get_mut(id)
        .add(WATER, 400);
    let west = defaria_core::world::ChunkCoord(IVec3::new(-1, 3, 0));
    app.world_mut()
        .resource_mut::<defaria_core::world::ChunkMap>()
        .remove(west)
        .unwrap();
    // Broken, and spilled before the networks see either.
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| assert!(voxels.set(pipe, BlockState::AIR)))
        .unwrap();
    app.world_mut()
        .run_system_once(pipes::spill_broken_pipes)
        .unwrap();
    app.world_mut().run_system_once(pipes::pour_spills).unwrap();
    let stats = app.world().resource::<FluidNetworkStats>();
    assert_eq!((stats.spilled, stats.lost), (100, 0));
}

/// A network's limits follow its pipes changing in place (another metal,
/// as a script's `set_state` makes), and go with the network.
#[test]
fn fluid_limits_follow_the_networks() {
    let mut app = app(None);
    fill(
        &mut app,
        IVec3::new(-4, Y - 1, 0),
        IVec3::new(3, Y + 1, 4),
        BlockState::AIR,
    );
    let pump = IVec3::new(1, Y, 2);
    let pipes = [IVec3::new(0, Y, 2), IVec3::new(-1, Y, 2)];
    set(
        &mut app,
        &[
            (pump, state("fixture:pump", &[("facing", "east")])),
            (pipes[0], block("fixture:pipe")),
            (pipes[1], block("fixture:pipe")),
        ],
    );
    edit_tank(&mut app, pump, |tank| {
        tank.fill(WATER, 1000);
    });
    run(&mut app, 0.2);
    let id = app.world().resource::<Networks>().at(pipes[0]).unwrap();
    let throughput = |metal: &str| {
        let pipe = state("fixture:pipe", &[("metal", metal)]);
        fixture().conduit(pipe).unwrap().throughput
    };
    let known = |app: &App| {
        app.world()
            .resource::<NetworkLimits>()
            .0
            .get(&id)
            .map(|limits| limits.throughput)
    };
    assert_eq!(known(&app), Some(throughput("fixture:iron")));
    // Copper, keeping the sides they join.
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            for pos in pipes {
                let now = voxels.get(pos).unwrap();
                let mut values = fixture().state(now).values.clone();
                for (name, value) in &mut values {
                    if name == "metal" {
                        *value = "fixture:copper".into();
                    }
                }
                let values: Vec<(&str, &str)> = values
                    .iter()
                    .map(|(name, value)| (name.as_str(), value.as_str()))
                    .collect();
                let copper = fixture().block_state("fixture:pipe", &values).unwrap();
                assert!(voxels.update(pos, copper));
            }
        })
        .unwrap();
    run(&mut app, 0.2);
    assert_eq!(app.world().resource::<Networks>().at(pipes[0]), Some(id));
    assert_eq!(known(&app), Some(throughput("fixture:copper")));
    // Broken: the network and its limits go.
    set(
        &mut app,
        &[(pipes[0], BlockState::AIR), (pipes[1], BlockState::AIR)],
    );
    run(&mut app, 0.2);
    assert_eq!(known(&app), None);
}

/// The fixture and two test pipes alike but for how hot a fluid they
/// carry.
fn with_warm_and_cool_pipes() -> Content {
    let pipe = |max: u32| {
        format!(
            r#"{{
                model: "fixture:cube", textures: {{ all: "fixture:machine_side" }},
                properties: {{ connect: {{ connections: true }} }},
                conduit: {{ network: "fixture:fluid", capacity: 0.5, throughput: 1, max_temperature: {max} }},
            }}"#
        )
    };
    let (warm, cool) = (pipe(2000), pipe(300));
    test_content(&[("blocks/warm.json5", &warm), ("blocks/cool.json5", &cool)])
}

/// Pipes changed for ones with the same throughput but a lower
/// `max_temperature` lower the network's limit.
#[test]
fn fluid_limits_follow_a_change_of_max_temperature() {
    let content = with_warm_and_cool_pipes();
    let warm = content.default_state("test:warm").unwrap();
    let cool = content.default_state("test:cool").unwrap();
    let mut app = app_with(content, None);
    fill(
        &mut app,
        IVec3::new(-4, Y - 1, 0),
        IVec3::new(3, Y + 1, 4),
        BlockState::AIR,
    );
    let pump = IVec3::new(1, Y, 2);
    let pipes = [IVec3::new(0, Y, 2), IVec3::new(-1, Y, 2)];
    set(
        &mut app,
        &[
            (pump, state("fixture:pump", &[("facing", "east")])),
            (pipes[0], warm),
            (pipes[1], warm),
        ],
    );
    edit_tank(&mut app, pump, |tank| {
        tank.fill(WATER, 1000);
    });
    run(&mut app, 0.2);
    let id = app.world().resource::<Networks>().at(pipes[0]).unwrap();
    let known = |app: &App| {
        app.world()
            .resource::<NetworkLimits>()
            .0
            .get(&id)
            .map(|limits| (limits.throughput, limits.max_temperature))
    };
    assert_eq!(known(&app), Some((1.0, Some(2000.0))));
    set(&mut app, &[(pipes[0], cool), (pipes[1], cool)]);
    run(&mut app, 0.2);
    assert_eq!(app.world().resource::<Networks>().at(pipes[0]), Some(id));
    assert_eq!(known(&app), Some((1.0, Some(300.0))));
}

/// A lone pipe replaced by a pipe of another metal keeps what it holds:
/// it's the same network, not one emptied and a new one.
#[test]
fn a_pipe_changed_to_another_metal_keeps_its_fluid() {
    let mut app = app(None);
    fill(
        &mut app,
        IVec3::new(-1, Y - 1, -1),
        IVec3::new(1, Y + 1, 1),
        BlockState::AIR,
    );
    let pipe = IVec3::new(0, Y, 0);
    set(&mut app, &[(pipe, block("fixture:pipe"))]);
    let id = app.world().resource::<Networks>().at(pipe).unwrap();
    app.world_mut()
        .resource_mut::<NetworkMap<FluidNet>>()
        .get_mut(id)
        .add(WATER, 300);
    set(
        &mut app,
        &[(pipe, state("fixture:pipe", &[("metal", "fixture:copper")]))],
    );
    assert_eq!(app.world().resource::<Networks>().at(pipe), Some(id));
    assert_eq!(water_on(&app, pipe), 300);
    let stats = app.world().resource::<FluidNetworkStats>();
    assert_eq!((stats.spilled, stats.lost), (0, 0));
}

/// The water in the world in a box, inclusive.
fn water_in(app: &mut App, from: IVec3, to: IVec3) -> u64 {
    app.world_mut()
        .run_system_once(move |voxels: Voxels, content: Res<Content>| {
            let mut total = 0;
            for x in from.x..=to.x {
                for y in from.y..=to.y {
                    for z in from.z..=to.z {
                        let (_, fluid) = voxels.get_with_fluid(IVec3::new(x, y, z)).unwrap();
                        if let Some(fluid) = fluid
                            && content.block_of(fluid.kind).id == WATER
                        {
                            total += fluid.amount as u64;
                        }
                    }
                }
            }
            total
        })
        .unwrap()
}

/// Pipes broken (one to three at once) and placed at random, the chunks they're in unloading
/// (half or all of them, on autosave frames or not) and the game
/// restarting, never make or lose water: what's in the world, in the
/// pipes and lost (counted) adds up to what there was.
#[test]
fn random_edits_unloads_saves_and_restarts_keep_every_drop() {
    let folder = temp_folder("fluid-fuzz");
    // A stone basin across the border of chunks x 0 and 1, south of home,
    // with a line of pipes along it.
    let (low, high) = (IVec3::new(7, Y - 1, 21), IVec3::new(24, Y + 3, 27));
    let line = |x: i32| IVec3::new(x, Y, 24);
    let mut app = app(Some(&folder));
    let stone = block("fixture:stone");
    fill(&mut app, low, high, BlockState::AIR);
    fill(&mut app, low, IVec3::new(high.x, Y - 1, high.z), stone);
    fill(&mut app, low, IVec3::new(low.x, Y + 1, high.z), stone);
    fill(
        &mut app,
        IVec3::new(high.x, Y - 1, low.z),
        IVec3::new(high.x, Y + 1, high.z),
        stone,
    );
    fill(&mut app, low, IVec3::new(high.x, Y + 1, low.z), stone);
    fill(
        &mut app,
        IVec3::new(low.x, Y - 1, high.z),
        IVec3::new(high.x, Y + 1, high.z),
        stone,
    );
    fill(&mut app, line(10), line(21), block("fixture:pipe"));
    let id = app.world().resource::<Networks>().at(line(10)).unwrap();
    app.world_mut()
        .resource_mut::<NetworkMap<FluidNet>>()
        .get_mut(id)
        .add(WATER, 5999);
    let start = 5999;
    let mut lost_before = 0;
    let check = |app: &mut App, lost_before: u64, step: usize, what: &str| {
        let world = water_in(app, low, high);
        let pipes = held_in_pipes(app.world_mut())
            .get(WATER)
            .copied()
            .unwrap_or_default();
        let lost = lost_before + app.world().resource::<FluidNetworkStats>().lost;
        assert_eq!(
            world + pipes + lost,
            start,
            "step {step} ({what}): world {world}, pipes {pipes}, lost {lost}"
        );
    };
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let away = |app: &mut App, to: Vec3, autosave: bool| {
        if autosave {
            app.world_mut()
                .resource_mut::<StreamingSettings>()
                .autosave_seconds = 0.0;
        }
        walk_to(app, to);
        settle(app);
        app.world_mut()
            .resource_mut::<StreamingSettings>()
            .autosave_seconds = 1000.0;
        walk_to(app, HOME);
        settle(app);
    };
    for step in 0..40 {
        let what = match next(7) {
            0 => {
                // One to three pipes, broken in the same frame.
                let mut broken = Vec::new();
                for _ in 0..=next(3) {
                    let pos = line(10 + next(12) as i32);
                    if app.world().resource::<Networks>().at(pos).is_some() {
                        broken.push((pos, BlockState::AIR));
                    }
                }
                set(&mut app, &broken);
                "break"
            }
            1 => {
                let pos = line(10 + next(12) as i32);
                // Into dry air: a pipe placed into spilt water would
                // delete it.
                let here = app
                    .world_mut()
                    .run_system_once(move |voxels: Voxels| voxels.get_with_fluid(pos).unwrap())
                    .unwrap();
                if here == (BlockState::AIR, None) {
                    set(&mut app, &[(pos, block("fixture:pipe"))]);
                }
                "place"
            }
            2 => {
                away(&mut app, HOME - Vec3::new(16.0, 0.0, 0.0), next(2) == 0);
                "half unloads"
            }
            3 => {
                away(&mut app, HOME - Vec3::new(0.0, 0.0, 200.0), next(2) == 0);
                "all unload"
            }
            4 => {
                // The game exits, sometimes as half the chunks unload.
                if next(2) == 0 {
                    walk_to(&mut app, HOME - Vec3::new(16.0, 0.0, 0.0));
                    app.update();
                }
                app.world_mut().write_message(AppExit::Success);
                app.update();
                lost_before += app.world().resource::<FluidNetworkStats>().lost;
                drop(app);
                app = self::app(Some(&folder));
                "restart"
            }
            _ => {
                run(&mut app, 0.3);
                "run"
            }
        };
        run(&mut app, 0.1);
        check(&mut app, lost_before, step, what);
    }
}

/// Another mod's fluid joins a tank by its tag, and is told from one of
/// the same name.
#[test]
fn a_mods_fluid_joins_a_tank_by_its_tag() {
    use defaria_core::block_entity::BlockEntityPart;
    const ACID: &str = "test:water";
    let content = defaria_core::testing::test_content(&[
        (
            "blocks/water.json5",
            r##"{ name: "Acid", textures: { all: "fixture:water" }, tags: ["tankable"],
                 fluid: { rate: 4, speed: 4, fall: 1, film: 0.25, ripple: 0.01, move_speed: 0.5,
                          view: { color: "#00ff00", distance: 4 } } }"##,
        ),
        (
            "materials/water.json5",
            r##"{ palette: ["#103010", "#208020", "#40c040", "#80ff80"], hardness: 0, weight: 1 }"##,
        ),
        (
            "blocks/slime.json5",
            r##"{ textures: { all: "fixture:water" },
                 fluid: { rate: 4, speed: 4, fall: 1, film: 0.25, ripple: 0.01, move_speed: 0.5,
                          view: { color: "#00ff00", distance: 4 } } }"##,
        ),
    ]);
    let empty = content.default_state("fixture:tank").unwrap();
    let new_tanks = || Tanks::new(empty, &content).unwrap().0;
    assert_eq!(new_tanks()[0].accepts, [LAVA, WATER, ACID]);
    for fluid in [LAVA, WATER, ACID] {
        let mut tanks = new_tanks();
        assert_eq!(tanks[0].fill(fluid, 16000), 16000);
        let shown = gauge::showing(&content, empty, &tanks);
        let values = [("level", "4"), ("fluid", fluid)];
        assert_eq!(content.block_state("fixture:tank", &values), Some(shown));
    }
    let mut tanks = new_tanks();
    assert_eq!(tanks[0].fill("test:slime", 1000), 0, "it has no such tag");
}

/// A fluid the gauge's property doesn't list shows as an empty tank, not
/// as the fluid shown before.
#[test]
fn a_fluid_with_no_look_isnt_shown_as_another() {
    let content = defaria_core::testing::test_content(&[(
        "blocks/jar.json5",
        r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
             properties: { fill: ["0", "1"], of: { fluids: "fixture:water" } },
             machine: { tanks: { a: { capacity: 4 } }, gauge: { level: "fill", fluid: "of" } } }"#,
    )]);
    let empty = content.default_state("test:jar").unwrap();
    let full = content.block_state("test:jar", &[("fill", "1")]).unwrap();
    let mut held = tank(4000);
    held.fill(WATER, 4000);
    assert_eq!(gauge::showing(&content, empty, &[held]), full);
    let mut held = tank(4000);
    held.fill(LAVA, 4000);
    assert_eq!(gauge::showing(&content, full, &[held]), empty);
}

/// A saved tank whose look no longer has a name (its fluid's value was
/// written otherwise) loads empty-looking, and shows what it holds.
#[test]
fn a_loaded_tank_shows_what_it_holds() {
    let folder = temp_folder("tank-look");
    let pos = IVec3::new(4, Y, 4);
    let empty = block("fixture:tank");
    let look = |app: &mut App| {
        app.world_mut()
            .run_system_once(move |voxels: Voxels| voxels.get(pos).unwrap())
            .unwrap()
    };
    {
        let mut app = app(Some(&folder));
        set(&mut app, &[(pos, empty)]);
        let entity = app.world().resource::<BlockEntities>().get(pos).unwrap();
        let mut tanks = app.world_mut().get_mut::<Tanks>(entity).unwrap();
        assert_eq!(tanks.0[0].fill(LAVA, 16000), 16000);
        run(&mut app, 0.2);
        // Saved as the default state, which an unknown one loads as.
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                voxels.update(pos, empty);
            })
            .unwrap();
        app.world_mut().write_message(AppExit::Success);
        app.update();
        assert_eq!(look(&mut app), empty);
    }
    let mut app = app(Some(&folder));
    run(&mut app, 0.2);
    let full = state("fixture:tank", &[("level", "4"), ("fluid", LAVA)]);
    assert_eq!(look(&mut app), full);
}

/// A pipe keeps a fluid no loaded mod defines, by its name, and saves it
/// again.
#[test]
fn a_pipe_keeps_a_fluid_no_mod_defines() {
    use defaria_core::block_entity::BlockEntityPart;
    let held = PipeFluid(vec![FluidAmount {
        fluid: "gone:slime".into(),
        amount: 70,
    }]);
    let saved = held.save(fixture());
    let loaded = PipeFluid::load(&saved, PipeFluid::VERSION, block("fixture:pipe"), fixture());
    assert_eq!(loaded, Some(held));
}

/// A gauge shows the tank it names, not the machine's first.
#[test]
fn a_gauge_shows_the_tank_it_names() {
    let content = defaria_core::testing::test_content(&[(
        "blocks/vat.json5",
        r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
             properties: { fill: ["0", "1", "2"] },
             machine: { tanks: { a: { capacity: 4 }, b: { capacity: 4 } }, gauge: { tank: "b", level: "fill" } } }"#,
    )]);
    let empty = content.default_state("test:vat").unwrap();
    let mut first = tank(4000);
    first.fill(LAVA, 4000);
    let mut second = tank(4000);
    // The first tank full shows nothing: the gauge is on the second.
    assert_eq!(
        gauge::showing(&content, empty, &[first.clone(), second.clone()]),
        empty
    );
    second.fill(LAVA, 1000);
    let shown = gauge::showing(&content, empty, &[first, second]);
    assert_eq!(
        shown,
        content.block_state("test:vat", &[("fill", "1")]).unwrap()
    );
}

#[test]
fn tanks_can_send_and_take_by_side_without_losing_water() {
    use defaria_core::machine::sides::{Side, Sides};
    let mut app = app(None);
    let a = IVec3::new(3, 50, -5);
    let b = a + 2 * IVec3::X;
    let tank = block("fixture:tank");
    let machine = fixture().machine(tank).unwrap();
    let kind = fixture().network("fixture:fluid").unwrap();
    set(
        &mut app,
        &[(a, tank), (b, tank), (a + IVec3::X, block("fixture:pipe"))],
    );
    edit_tank(&mut app, a, |t| {
        assert_eq!(t.fill(WATER, 1000), 1000);
    });
    let change = |app: &mut App, pos, face, role| {
        let e = app.world().resource::<BlockEntities>().get(pos).unwrap();
        let mut sides = app.world_mut().get_mut::<Sides>(e).unwrap();
        assert!(sides.set(
            machine,
            Side {
                kind,
                face,
                source: Some((Direction::Up, role))
            }
        ));
    };
    change(&mut app, a, Direction::East, PortRole::Input);
    change(&mut app, b, Direction::West, PortRole::Input);
    run(&mut app, 1.0);
    assert_eq!(tanks_at(&app, a).total(WATER), 1000);
    change(&mut app, a, Direction::East, PortRole::Output);
    run(&mut app, 5.0);
    assert_eq!(tanks_at(&app, b).total(WATER), 1000);
    assert_eq!(sum(totals(&mut app)), 1000);

    // Loop the pipe up to a second face of b. Its inlet must not hide
    // the outlet on that same network as we reverse the flow.
    change(&mut app, a, Direction::East, PortRole::Input);
    change(&mut app, b, Direction::Up, PortRole::Input);
    set(
        &mut app,
        &[
            (b + IVec3::Y, block("fixture:pipe")),
            (b + IVec3::Y - IVec3::X, block("fixture:pipe")),
        ],
    );
    change(&mut app, b, Direction::West, PortRole::Output);
    run(&mut app, 5.0);
    assert_eq!(tanks_at(&app, a).total(WATER), 1000);
    assert_eq!(sum(totals(&mut app)), 1000);
    change(&mut app, a, Direction::East, PortRole::Output);
    run(&mut app, 5.0);
    assert_eq!(tanks_at(&app, b).total(WATER), 1000);
    assert_eq!(sum(totals(&mut app)), 1000);

    // The next solve after resetting b may precede the index rebuild.
    // It must see the previous layout as a whole (including its store role).
    change(&mut app, a, Direction::East, PortRole::Input);
    app.update();
    let before = tanks_at(&app, a).total(WATER);
    let e = app.world().resource::<BlockEntities>().get(b).unwrap();
    *app.world_mut().get_mut::<Sides>(e).unwrap() = Sides::default();
    app.world_mut()
        .run_system_once(solver::run_networks)
        .unwrap();
    assert!(tanks_at(&app, a).total(WATER) > before);
}

#[test]
fn wrench_settings_on_an_unconnected_face_leave_a_pipe_loop_alone() {
    use defaria_core::machine::sides::{Side, Sides};
    let content = test_content(&[(
        "blocks/loop.json5",
        r#"{
        model: "fixture:cube", textures: { all: "fixture:machine_side" },
        machine: {
            ports: [
                { faces: ["up"], network: "fixture:fluid", role: "output" },
                { faces: ["east"], network: "fixture:fluid", role: "input" }
            ],
            tanks: { pool: { capacity: 4, accepts: ["fixture:water"] } }
        }
    }"#,
    )]);
    let mut app = app_with(content.clone(), None);
    let at = IVec3::new(3, 50, -5);
    let outlet = content.default_state("test:loop").unwrap();
    let pipe = content.default_state("fixture:pipe").unwrap();
    let other = at + IVec3::X + 2 * IVec3::Y;
    set(
        &mut app,
        &[
            (at, outlet),
            (at + IVec3::X, pipe),
            (at + IVec3::Y, pipe),
            (at + IVec3::X + IVec3::Y, pipe),
            (other, content.default_state("fixture:tank").unwrap()),
        ],
    );
    let e = app.world().resource::<BlockEntities>().get(at).unwrap();
    let mut sides = app.world_mut().get_mut::<Sides>(e).unwrap();
    assert!(sides.set(
        content.machine(outlet).unwrap(),
        Side {
            kind: content.network("fixture:fluid").unwrap(),
            face: Direction::West,
            source: Some((Direction::Up, PortRole::Output)),
        }
    ));
    app.update();
    // With only declared faces on this network, the original upper
    // outlet still feeds the other store.
    edit_tank(&mut app, at, |t| {
        assert_eq!(t.fill(WATER, 1000), 1000);
    });
    run(&mut app, 5.0);
    assert_eq!(tanks_at(&app, other).total(WATER), 1000);
}
