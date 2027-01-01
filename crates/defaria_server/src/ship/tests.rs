use bevy::ecs::system::RunSystemOnce;

use bevy::time::TimeUpdateStrategy;
use std::time::Duration;

use defaria_core::{
    content::{BlockState, block, fixture},
    inventory::ItemStack,
    net::{ClientLink, link},
    player::{Look, player},
    ship::Problem,
    testing::test_content,
    use_action::{Use, UseActionPlugin},
    world::VoxelBlock,
};

use super::*;
use crate::{
    block_entity::BlockEntityPlugin, laid_item::LaidItem, machine::MachinePlugin,
    network::NetworkCorePlugin, server::PlayerInputs, testing::world_app,
};

/// The pad's lowest corner. The world's loaded around it.
const PAD: IVec3 = IVec3::new(4, 31, 4);
/// The pad's controls, beside it.
const CONTROLS: IVec3 = IVec3::new(2, 0, 5);
const SEAT: IVec3 = IVec3::new(2, 3, 2);
const TANK: IVec3 = IVec3::new(2, 1, 2);
const CRATE: IVec3 = IVec3::new(1, 3, 1);
/// How long a step takes in tests that go by time.
const STEP: Duration = Duration::from_millis(50);

/// A 5 by 5 pad with a ship on it: a sealed box of planks, 5 by 5 by 4,
/// with a seat, life support and a crate inside, on two iron thrusters and
/// a tank.
fn app() -> App {
    app_with(fixture())
}

fn app_with(content: &Content) -> App {
    let mut app = world_app(content.clone())
        .plugins((
            UseActionPlugin,
            BlockEntityPlugin,
            NetworkCorePlugin,
            MachinePlugin,
            ShipPlugin,
        ))
        .build();
    let mut blocks = Vec::new();
    let mut fill = |from: [i32; 3], to: [i32; 3], state: BlockState| {
        for x in from[0]..=to[0] {
            for y in from[1]..=to[1] {
                for z in from[2]..=to[2] {
                    blocks.push((IVec3::new(x, y, z), VoxelBlock::One(state)));
                }
            }
        }
    };
    fill([-1, 0, -1], [5, 7, 5], BlockState::AIR);
    fill([0, 0, 0], [4, 0, 4], block("launch_pad"));
    fill([0, 2, 0], [4, 5, 4], block("planks"));
    fill([1, 3, 1], [3, 4, 3], BlockState::AIR);
    for x in [1, 3] {
        fill([x, 1, 2], [x, 1, 2], block("thruster"));
    }
    blocks.push((TANK, VoxelBlock::One(block("tank"))));
    blocks.push((CONTROLS, VoxelBlock::One(block("launch_controller"))));
    blocks.push((SEAT, VoxelBlock::One(block("ship_seat"))));
    blocks.push((CRATE, VoxelBlock::One(block("crate"))));
    blocks.push((IVec3::new(3, 3, 3), VoxelBlock::One(block("life_support"))));
    set(&mut app, &blocks);
    app
}

/// Sets blocks, by where they are from the pad's corner.
fn set(app: &mut App, blocks: &[(IVec3, VoxelBlock)]) {
    let blocks = blocks.to_vec();
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            for &(pos, block) in &blocks {
                assert!(voxels.set_block(PAD + pos, block), "{pos} isn't loaded");
            }
        })
        .unwrap();
    app.update();
    app.update();
}

/// A player at `at` from the pad's corner, with an empty inventory.
fn spawn_player(app: &mut App, at: [f64; 3]) -> (Entity, ClientLink) {
    let (client, server) = link();
    let feet = PAD.as_dvec3() + bevy::math::DVec3::from(at);
    let player = app
        .world_mut()
        .spawn((
            player(feet, Look::default()),
            Inventory::new(),
            Connection::new(server),
            PlayerInputs::new(true),
        ))
        .id();
    (player, client)
}

fn report(app: &mut App, pilot: Entity) -> ShipReport {
    app.world_mut()
        .run_system_once(move |content: Res<Content>, ships: Ships| {
            ships.report(&content, PAD + CONTROLS, pilot)
        })
        .unwrap()
}

fn stats(app: &mut App, pilot: Entity) -> ShipStats {
    report(app, pilot).stats.unwrap()
}

/// Oak planks' weight, which is their material's.
fn plank() -> f32 {
    fixture().state(block("planks")).weight
}

fn entity_at(app: &App, pos: IVec3) -> Entity {
    let index = app.world().resource::<BlockEntities>();
    index.get(PAD + pos).unwrap()
}

#[test]
fn the_pilot_needs_a_free_standing_place_even_in_a_sealed_cabin() {
    let mut app = app();
    let (pilot, _client) = spawn_player(&mut app, [-0.5, 1.0, -0.5]);
    // Fill the floor around the seat, leaving only one layer of air.
    let floor = (1..=3)
        .flat_map(|x| (1..=3).map(move |z| IVec3::new(x, 3, z)))
        .filter(|&p| p != SEAT && p != CRATE && p != IVec3::new(3, 3, 3))
        .map(|p| (p, VoxelBlock::One(block("planks"))))
        .collect::<Vec<_>>();
    set(&mut app, &floor);
    assert_eq!(report(&mut app, pilot).problems, [Problem::NoStandingRoom]);

    // A clear column beside the seat works too.
    set(
        &mut app,
        &[(SEAT + IVec3::X, VoxelBlock::One(BlockState::AIR))],
    );
    assert!(report(&mut app, pilot).problems.is_empty());
    let (passenger, _other) = spawn_player(&mut app, [3.5, 3.0, 2.5]);
    assert!(
        report(&mut app, pilot)
            .problems
            .contains(&Problem::NoStandingRoom)
    );
    assert!(
        !report(&mut app, passenger)
            .problems
            .contains(&Problem::NoStandingRoom)
    );
}

#[test]
fn a_built_ship_adds_up() {
    let mut app = app();
    let (pilot, _client) = spawn_player(&mut app, [-0.5, 1.0, -0.5]);
    let ShipReport {
        problems,
        stats,
        fuels,
    } = report(&mut app, pilot);
    let stats = stats.unwrap();
    assert_eq!(problems, []);
    // 100 of the box, less its 18 inside; the seat, the crate and life
    // support in it, and two thrusters and a tank under it.
    assert_eq!((stats.blocks, stats.loose), (82 + 6, 0));
    let parts = 4.0 * 5.0 + 3.0;
    assert!((stats.hull - (82.0 * plank() + parts)).abs() < 1e-3);
    assert_eq!((stats.cargo, stats.carried), (0.0, 0.0));
    assert_eq!((stats.lift, stats.burn), (300.0, 0.01));
    assert_eq!(fuels, ["fixture:water"]);
    assert_eq!((stats.fuel, stats.fuel_room), (0.0, 16.0));
    // What fuel would weigh, with none aboard.
    let water = fixture().state(block("water")).weight;
    assert_eq!(stats.fuel_weight, water);
    assert_eq!((stats.travellers, stats.life_support), (1, 2));

    // Over the roof where a corner of it's gone, so joined to nothing.
    let loose = VoxelBlock::One(block("stone"));
    let air = VoxelBlock::One(BlockState::AIR);
    set(
        &mut app,
        &[(IVec3::new(0, 5, 0), air), (IVec3::new(0, 6, 0), loose)],
    );
    let with = self::stats(&mut app, pilot);
    assert_eq!((with.blocks, with.loose), (stats.blocks - 1, 1));
    assert!((with.hull - (stats.hull - plank())).abs() < 1e-3);
}

#[test]
fn what_tanks_and_crates_hold_and_travellers_carry_is_weight() {
    let mut app = app();
    let content = fixture();
    let (pilot, _client) = spawn_player(&mut app, [-0.5, 1.0, -0.5]);
    let tank = entity_at(&app, TANK);
    let mut tanks = app.world_mut().get_mut::<Tanks>(tank).unwrap();
    assert_eq!(tanks.0[0].fill("fixture:water", 12_500), 12_500);
    let water = content.state(block("water")).weight;
    let fuelled = stats(&mut app, pilot);
    assert!((fuelled.cargo - 12.5 * water).abs() < 1e-3);
    assert_eq!((fuelled.fuel, fuelled.fuel_room), (12.5, 3.5));
    assert_eq!(fuelled.fuel_weight, water);

    let stone = ItemStack::new(content.default_item("fixture:stone").unwrap(), 10);
    let load = stone.weight(content);
    assert!(load > 0.0);
    let crate_ = entity_at(&app, CRATE);
    let mut slots = app.world_mut().get_mut::<Slots>(crate_).unwrap();
    assert!(slots.0[0].insert(content, stone.clone()).is_none());
    let loaded = stats(&mut app, pilot);
    assert!((loaded.cargo - fuelled.cargo - load).abs() < 1e-3);

    // And what's put down aboard.
    let laid = LaidItem {
        stack: Some(stone.clone()),
        turn: 0,
    };
    app.world_mut().entity_mut(crate_).insert(laid);
    let strewn = stats(&mut app, pilot);
    assert!((strewn.cargo - loaded.cargo - load).abs() < 1e-3);

    // The pilot's pack, wherever they are; another player's in the cabin,
    // and not one's on the roof.
    let give = |app: &mut App, player: Entity| {
        let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
        assert!(inventory.add(content, stone.clone()).is_none());
    };
    give(&mut app, pilot);
    assert!((stats(&mut app, pilot).carried - load).abs() < 1e-3);
    let (inside, _inside) = spawn_player(&mut app, [3.5, 3.0, 1.5]);
    let (roof, _roof) = spawn_player(&mut app, [2.5, 6.0, 2.5]);
    give(&mut app, inside);
    give(&mut app, roof);
    let both = stats(&mut app, pilot);
    assert_eq!(both.travellers, 2);
    assert!((both.carried - 2.0 * load).abs() < 1e-3);
    // Supplies reserved in a crafting job come too.
    let mut queue = CraftingQueue::default();
    queue.jobs.push(crate::crafting::CraftJob {
        id: 0,
        item: stone.item,
        steps: default(),
        made: vec![(stone.item, 10)],
        ticks: 0,
        weight_to_free: None,
        repair: false,
    });
    app.world_mut().entity_mut(pilot).insert(queue);
    assert!((stats(&mut app, pilot).carried - 3. * load).abs() < 1e-3);
    // A pilot who's inside is counted once.
    let one = stats(&mut app, inside);
    assert_eq!(one.travellers, 1);
    assert!((one.carried - load).abs() < 1e-3);
    // What they wear weighs on the ship too.
    let pack = ItemStack::one(content.default_item("fixture:pack").unwrap());
    let more = pack.weight(content);
    let worn = Worn([("back".to_owned(), pack)].into());
    app.world_mut().entity_mut(inside).insert(worn);
    let dressed = stats(&mut app, inside);
    assert!((dressed.carried - load - more).abs() < 1e-3);
}

#[test]
fn both_halves_of_a_double_slab_weigh() {
    let mut app = app();
    let content = fixture();
    let (pilot, _client) = spawn_player(&mut app, [-0.5, 1.0, -0.5]);
    let before = stats(&mut app, pilot).hull;
    let slab = |of: &str, half: &str| {
        let id = format!("fixture:slab(fixture:{of})");
        content.block_state(&id, &[("half", half)]).unwrap()
    };
    let halves = [slab("planks", "bottom"), slab("stone_bricks", "top")];
    set(
        &mut app,
        &[(IVec3::new(2, 5, 2), VoxelBlock::Halves(halves))],
    );
    let after = report(&mut app, pilot);
    assert_eq!(after.problems, []);
    let weight: f32 = halves.iter().map(|&half| content.state(half).weight).sum();
    let hull = after.stats.unwrap().hull;
    assert!((hull - (before - plank() + weight)).abs() < 1e-3, "{hull}");
}

#[test]
fn what_is_wrong_is_reported_with_what_it_adds_up_to() {
    let mut app = app();
    let (pilot, _client) = spawn_player(&mut app, [-0.5, 1.0, -0.5]);
    let air = VoxelBlock::One(BlockState::AIR);
    // No thrusters, no life support, and a hole in the wall.
    set(
        &mut app,
        &[
            (IVec3::new(1, 1, 2), air),
            (IVec3::new(3, 1, 2), air),
            (IVec3::new(3, 3, 3), air),
            (IVec3::new(0, 4, 2), air),
        ],
    );
    let report = report(&mut app, pilot);
    let life_support = Problem::LifeSupport {
        travellers: 1,
        room: 0,
    };
    assert_eq!(
        report.problems,
        [Problem::Gaps(1), Problem::NoThruster, life_support]
    );
    assert_eq!(report.stats.unwrap().burn, 0.0);
}

/// Only what the thrusters burn is fuel: anything else is cargo, and takes
/// up the tank.
#[test]
fn a_tank_of_something_else_is_no_fuel() {
    let mut app = app();
    let (pilot, _client) = spawn_player(&mut app, [-0.5, 1.0, -0.5]);
    let tank = entity_at(&app, TANK);
    let mut tanks = app.world_mut().get_mut::<Tanks>(tank).unwrap();
    assert_eq!(tanks.0[0].fill("fixture:lava", 2000), 2000);
    let stats = stats(&mut app, pilot);
    let lava = fixture().state(block("lava")).weight;
    assert!((stats.cargo - 2.0 * lava).abs() < 1e-3);
    assert_eq!((stats.fuel, stats.fuel_room), (0.0, 0.0));
}

/// Every thruster, tank and life support counts, and thrusters of two kinds
/// burn their average, by lift.
#[test]
fn several_of_each_part_add_up() {
    let content = test_content(&[(
        "blocks/burner.json5",
        r#"{
            model: "fixture:cube",
            textures: { all: "fixture:machine_side" },
            weight: 1,
            ship: { thruster: { lift: 100, burn: 0.05, fuel: "fixture:lava" }, life_support: 3 },
        }"#,
    )]);
    let of = |id: &str| VoxelBlock::One(content.default_state(id).unwrap());
    let mut app = app_with(&content);
    let second = TANK + IVec3::Z;
    set(
        &mut app,
        &[
            (second, of("fixture:tank")),
            (IVec3::new(1, 1, 3), of("test:burner")),
        ],
    );
    for (at, fluid, amount) in [(TANK, "water", 4000), (second, "lava", 2000)] {
        let tank = entity_at(&app, at);
        let mut tanks = app.world_mut().get_mut::<Tanks>(tank).unwrap();
        let fluid = format!("fixture:{fluid}");
        assert_eq!(tanks.0[0].fill(&fluid, amount), amount);
    }
    let (pilot, _client) = spawn_player(&mut app, [-0.5, 1.0, -0.5]);
    let stats = stats(&mut app, pilot);
    assert_eq!((stats.lift, stats.life_support), (400.0, 5));
    // (300 × 0.01 + 100 × 0.05) ÷ 400.
    assert!((stats.burn - 0.02).abs() < 1e-6, "{}", stats.burn);
    assert_eq!((stats.fuel, stats.fuel_room), (6.0, 12.0 + 14.0));
    let weight = |id: &str| content.fluid_weight(&format!("fixture:{id}"));
    let average = (4.0 * weight("water") + 2.0 * weight("lava")) / 6.0;
    assert!((stats.fuel_weight - average).abs() < 1e-3);
}

/// The same ship is too heavy at home and lifts where gravity is weaker.
#[test]
fn the_planets_gravity_decides_what_lifts() {
    let mut app = app();
    let (pilot, _client) = spawn_player(&mut app, [-0.5, 1.0, -0.5]);
    let stone = fixture().default_item("fixture:stone").unwrap();
    let one = ItemStack::new(stone, 1).weight(fixture());
    let count = ((330.0 - stats(&mut app, pilot).weight()) / one) as u32;
    let mut inventory = app.world_mut().get_mut::<Inventory>(pilot).unwrap();
    inventory.add(fixture(), ItemStack::new(stone, count));
    let problems = report(&mut app, pilot).problems;
    assert!(
        matches!(problems[..], [Problem::TooHeavy(_)]),
        "{problems:?}"
    );
    let mut content = app.world_mut().resource_mut::<Content>();
    content.set_planet("fixture:rocks").unwrap();
    assert_eq!(report(&mut app, pilot).problems, []);
}

fn use_block(app: &mut App, player: Entity, pos: IVec3, sneak: bool) {
    app.world_mut()
        .entity_mut(player)
        .insert(UseAction(Some(Use {
            eyes: Transform::default().into(),
            target: Some(defaria_core::block_edit::Hit {
                block: PAD + pos,
                normal: IVec3::Y,
                shape_box: 0,
                at: Vec3::new(0.5, 1.0, 0.5),
            }),
            sneak,
            on_item: false,
        })));
    app.update();
}

/// What the client's been sent of ship screens since it was last asked.
fn screens(client: &mut ClientLink) -> Vec<ServerMessage> {
    (client.receive().into_iter())
        .filter(|message| {
            matches!(
                message,
                ServerMessage::OpenScreen { .. }
                    | ServerMessage::Ship(_)
                    | ServerMessage::CloseScreen
            )
        })
        .collect()
}

#[test]
fn using_a_pads_controls_opens_its_report() {
    let mut app = app();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(STEP));
    let claimed = |app: &App, player| {
        let action = app.world().get::<UseAction>(player).unwrap();
        action.pending().is_none()
    };
    let (pilot, mut client) = spawn_player(&mut app, [-0.5, 1.0, -0.5]);
    // Blocks are placed against the pad and the seat, and with Shift
    // against the controls.
    for (pos, sneak) in [(IVec3::ZERO, false), (SEAT, false), (CONTROLS, true)] {
        use_block(&mut app, pilot, pos, sneak);
        assert_eq!(screens(&mut client), [], "{pos}");
        assert!(!claimed(&app, pilot), "{pos}");
    }
    let ship = report(&mut app, pilot);
    use_block(&mut app, pilot, CONTROLS, false);
    assert!(claimed(&app, pilot), "or what's in hand is placed too");
    let open = ServerMessage::OpenScreen {
        side: None,
        pos: PAD + CONTROLS,
        state: block("launch_controller"),
    };
    let first = [open, ServerMessage::Ship(ship.clone())];
    assert_eq!(screens(&mut client), first);
    // Nothing changes, nothing's sent; something does, and it's sent once.
    let wait = |app: &mut App| (0..30).for_each(|_| app.update());
    wait(&mut app);
    assert_eq!(screens(&mut client), []);
    let crate_ = entity_at(&app, CRATE);
    let stone = ItemStack::new(fixture().default_item("fixture:stone").unwrap(), 1);
    let mut slots = app.world_mut().get_mut::<Slots>(crate_).unwrap();
    assert!(slots.0[0].insert(fixture(), stone).is_none());
    wait(&mut app);
    let loaded = report(&mut app, pilot);
    assert_ne!(loaded, ship);
    assert_eq!(screens(&mut client), [ServerMessage::Ship(loaded)]);
    // The controls go.
    set(&mut app, &[(CONTROLS, VoxelBlock::One(BlockState::AIR))]);
    wait(&mut app);
    assert_eq!(screens(&mut client), [ServerMessage::CloseScreen]);
    let connection = app.world().get::<Connection>(pilot).unwrap();
    assert!(connection.ship.is_none());
}

/// A client that closes its screen and opens it again every frame has the
/// ship looked at no more often than one that leaves it open.
#[test]
fn reopening_the_screen_looks_at_the_ship_no_more_often() {
    let mut app = app();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(STEP));
    let (pilot, mut client) = spawn_player(&mut app, [-0.5, 1.0, -0.5]);
    let mut reports = 0;
    let frames = 20;
    for _ in 0..frames {
        use_block(&mut app, pilot, CONTROLS, false);
        let sent = screens(&mut client);
        assert!(matches!(sent[0], ServerMessage::OpenScreen { .. }));
        let of_ship = |message: &&ServerMessage| matches!(message, ServerMessage::Ship(_));
        reports += sent.iter().filter(of_ship).count();
        let mut connection = app.world_mut().get_mut::<Connection>(pilot).unwrap();
        connection.ship = None;
    }
    let seconds = f64::from(frames) * STEP.as_secs_f64();
    let most = (seconds / EVERY).ceil() as usize;
    assert!((1..=most).contains(&reports), "{reports} in {seconds} s");
}

/// Pads, their controls and seats keep nothing of their own: only what
/// holds something does.
#[test]
fn a_pad_is_no_block_entity() {
    let app = app();
    let index = app.world().resource::<BlockEntities>();
    for pos in [IVec3::ZERO, CONTROLS, SEAT] {
        assert!(index.get(PAD + pos).is_none(), "{pos}");
    }
    assert!(index.get(PAD + TANK).is_some());
}
