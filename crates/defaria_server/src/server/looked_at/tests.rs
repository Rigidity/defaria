//! What a player's told of the block they look at: a wire on a line that
//! a weaker wire holds back, a starved machine, and what a crate holds.

use std::time::Duration;

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::{
    block_entity::BlockEntityPlugin,
    connections::ConnectionsPlugin,
    machine::MachinePlugin,
    network::{NetworkCorePlugin, energy::EnergyPlugin},
    recipe::RecipePlugin,
};
use defaria_core::{
    content::{BlockState, block, fixture},
    game_mode::item_for_block,
    inventory::ItemStack,
    machine::MachineActive,
    net::{ClientLink, link},
    player::{Look, eyes, player},
    testing::{chunk_app, insert_chunk, test_content, unload_chunk},
    world::Chunk,
};

fn v(x: i32, y: i32, z: i32) -> IVec3 {
    IVec3::new(x, y, z)
}

fn iron_wire() -> BlockState {
    fixture()
        .block_state("fixture:wire", &[("metal", "fixture:iron")])
        .unwrap()
}

/// A world with these blocks, and a player in it looking at nothing.
fn app(voxels: Vec<(IVec3, BlockState)>) -> (App, ClientLink) {
    app_in(fixture().clone(), voxels)
}

fn app_in(content: Content, voxels: Vec<(IVec3, BlockState)>) -> (App, ClientLink) {
    let mut app = chunk_app(content, Duration::from_millis(10));
    app.add_plugins((
        ConnectionsPlugin,
        NetworkCorePlugin,
        BlockEntityPlugin,
        MachinePlugin,
        EnergyPlugin,
        RecipePlugin,
        LookedAtPlugin,
    ));
    insert_chunk(&mut app, IVec3::ZERO, Chunk::default());
    app.update();
    app.world_mut()
        .run_system_once(move |mut world: Voxels| {
            for &(pos, state) in &voxels {
                assert!(world.set(pos, state), "{pos} isn't loaded");
            }
        })
        .unwrap();
    let (client, server) = link();
    let up = Look {
        yaw: 0.0,
        pitch: 1.5,
    };
    app.world_mut()
        .spawn((player(default(), up), Connection::new(server)));
    // Over a second, so every count is of a whole one.
    for _ in 0..150 {
        app.update();
    }
    (app, client)
}

/// Turns the player to look down at the floor of the voxel at `pos` from
/// the south, and says what they're told on the next frame.
fn look_at(app: &mut App, client: &mut ClientLink, pos: IVec3) -> Option<Option<LookedAt>> {
    let at = pos.as_vec3() + Vec3::new(0.5, 0.03, 0.5);
    let from = at + Vec3::new(0.0, 1.5, 2.0);
    let mut players = (app.world_mut())
        .query_filtered::<(&mut Transform, &mut Look, &defaria_core::player::Player), With<Connection>>();
    let (mut feet, mut look, player) = players.single_mut(app.world_mut()).unwrap();
    let height = eyes(&Transform::IDENTITY, player, &look).translation;
    feet.translation = from - height;
    *look = Look::from_rotation(
        Transform::from_translation(from)
            .looking_at(at, Vec3::Y)
            .rotation,
    );
    client.receive();
    app.update();
    told(client)
}

/// How the machine at `pos` is doing, by what the player's told of it.
fn machine(app: &mut App, client: &mut ClientLink, pos: IVec3) -> MachineDoing {
    match look_at(app, client, pos).unwrap().unwrap().doing {
        Doing::Machine(machine) => *machine,
        Doing::Line(line) => panic!("{line:?}"),
    }
}

/// How the line of the wire at `pos` is doing.
fn wire(app: &mut App, client: &mut ClientLink, pos: IVec3) -> PowerLine {
    let of = look_at(app, client, pos).unwrap().unwrap();
    assert_eq!(of.pos, pos);
    match of.doing {
        Doing::Line(line) => line,
        Doing::Machine(machine) => panic!("{machine:?}"),
    }
}

fn told(client: &mut ClientLink) -> Option<Option<LookedAt>> {
    (client.receive().into_iter())
        .filter_map(|message| match message {
            ServerMessage::LookedAt(of) => Some(of),
            _ => None,
        })
        .next_back()
}

/// Ten lamps on a copper wire with two iron pieces in it: the line is
/// short, and says by how much and where the nearest iron is; the last lamp
/// is short too, and the first isn't.
#[test]
fn a_line_says_what_holds_it_back() {
    let mut voxels = vec![(v(2, 4, 4), block("creative_generator"))];
    voxels.extend((3..13).map(|x| (v(x, 4, 4), block("wire"))));
    voxels.extend([(v(7, 4, 4), iron_wire()), (v(11, 4, 4), iron_wire())]);
    voxels.extend((3..13).map(|x| (v(x, 5, 4), block("powered_lamp"))));
    let (mut app, mut client) = app(voxels);

    let line = wire(&mut app, &mut client, v(3, 4, 4));
    assert_eq!((line.carried, line.limit), (170, 170));
    assert_eq!((line.made, line.needed), (170, 200));
    assert_eq!(line.state, LineState::HeldBack);
    let (at, weakest) = line.weakest.unwrap();
    assert_eq!(at, v(7, 4, 4));
    assert_eq!(fixture().state(weakest).name, "Iron Wire");
    let line = wire(&mut app, &mut client, v(12, 4, 4));
    assert_eq!(line.weakest.unwrap().0, v(11, 4, 4));

    let last = machine(&mut app, &mut client, v(12, 5, 4));
    assert!(last.line.is_some());
    let power = last.power.unwrap();
    assert_eq!(power.needed, 20);
    assert_eq!(power.supply, Supply::Short);
    assert!(power.got < 20);
    let first = machine(&mut app, &mut client, v(3, 5, 4));
    assert_eq!(first.power.unwrap().supply, Supply::Enough);

    // Mended, it's not said to be held back for what it did before.
    app.world_mut()
        .run_system_once(|mut world: Voxels| {
            for x in [7, 11] {
                assert!(world.set(v(x, 4, 4), block("wire")));
            }
        })
        .unwrap();
    for _ in 0..20 {
        app.update();
    }
    let line = wire(&mut app, &mut client, v(3, 4, 4));
    assert_eq!((line.state, line.limit), (LineState::Fine, 1000));
}

/// A line that's short, with a generator too far from any player to run,
/// says that's why.
#[test]
fn a_line_with_a_machine_too_far_away_says_so() {
    let generator = v(3, 4, 4);
    let mut voxels = vec![
        (generator, block("creative_generator")),
        (v(8, 5, 4), block("powered_lamp")),
    ];
    voxels.extend((4..10).map(|x| (v(x, 4, 4), block("wire"))));
    let (mut app, mut client) = app(voxels);
    let line = wire(&mut app, &mut client, v(5, 4, 4));
    assert_eq!(line.state, LineState::Fine);
    let entity = (app.world().resource::<BlockEntities>().get(generator)).unwrap();
    app.world_mut()
        .entity_mut(entity)
        .insert(Frozen { since: 0 });
    for _ in 0..200 {
        app.update();
    }
    let line = wire(&mut app, &mut client, v(6, 4, 4));
    assert_eq!((line.state, line.made), (LineState::TooFar, 0));
    let lamp = machine(&mut app, &mut client, v(8, 5, 4));
    assert_eq!(lamp.line.unwrap().state, LineState::TooFar);
}

/// A generator, a battery it charges and a furnace starved by an iron
/// wire: each says what it gives, gets and needs, and the furnace what
/// it's working on.
#[test]
fn machines_say_what_they_give_and_get() {
    let furnace = fixture()
        .block_state("fixture:electric_furnace", &[("facing", "south")])
        .unwrap();
    let mut voxels = vec![(v(2, 4, 4), block("creative_generator"))];
    voxels.extend((3..13).map(|x| (v(x, 4, 4), block("wire"))));
    voxels.push((v(7, 4, 4), iron_wire()));
    voxels.extend([(v(4, 4, 5), block("battery")), (v(12, 4, 5), furnace)]);
    let (mut app, mut client) = app(voxels);

    // Nothing to smelt, so all that's asked for is what fills buffers.
    let generator = machine(&mut app, &mut client, v(2, 4, 4));
    let power = generator.power.unwrap();
    assert_eq!((power.given, power.got), (170, 0));
    let battery = machine(&mut app, &mut client, v(4, 4, 5));
    assert_eq!(battery.power.unwrap().given, 0);
    assert_eq!(battery.energy.unwrap().capacity, 100_000);

    let at = v(12, 4, 5);
    let ore = fixture().block_state("fixture:stone", &[("ore", "fixture:iron")]);
    let ore = item_for_block(fixture(), ore.unwrap()).unwrap();
    let entity = app.world().resource::<BlockEntities>().get(at).unwrap();
    let mut slots = app.world_mut().get_mut::<Slots>(entity).unwrap();
    slots.0[0].slots[0] = Some(ItemStack::new(ore, 8));
    let mut buffer = app.world_mut().get_mut::<EnergyBuffer>(entity).unwrap();
    buffer.stored = 0;
    for _ in 0..150 {
        app.update();
    }
    // Away and back, to hear of it as it is now.
    look_at(&mut app, &mut client, v(3, 4, 4));
    let furnace = machine(&mut app, &mut client, at);
    let power = furnace.power.unwrap();
    assert_eq!((power.given, power.needed), (0, 500));
    assert_eq!(power.supply, Supply::Short);
    assert!((160..=170).contains(&power.got), "{power:?}");
    assert_eq!(furnace.line.unwrap().state, LineState::HeldBack);
    // Part way through, whether or not it can pay for this very tick.
    assert!(furnace.progress.unwrap().recipe.is_some());
}

/// Joins wires in the chunk to the east, which is loaded for it, to the
/// line at z = 4, and runs it for over a second.
fn reach_east(app: &mut App) {
    insert_chunk(app, IVec3::X, Chunk::default());
    app.update();
    app.world_mut()
        .run_system_once(|mut world: Voxels| {
            for x in 14..20 {
                assert!(world.set(v(x, 4, 4), block("wire")));
            }
        })
        .unwrap();
    for _ in 0..150 {
        app.update();
    }
}

/// Unloads that chunk, so the line stops, and runs for over a second.
fn lose_east(app: &mut App) {
    unload_chunk(app, IVec3::X);
    crate::network::remembered::forget_unloaded(app.world_mut(), IVec3::X);
    for _ in 0..150 {
        app.update();
    }
}

/// A line that reaches into land that isn't loaded says it's stopped, and
/// that nothing moves on it.
#[test]
fn a_stopped_line_says_so() {
    let mut voxels = vec![
        (v(3, 4, 4), block("creative_generator")),
        (v(8, 5, 4), block("powered_lamp")),
    ];
    voxels.extend((4..14).map(|x| (v(x, 4, 4), block("wire"))));
    let (mut app, mut client) = app(voxels);
    reach_east(&mut app);
    let line = wire(&mut app, &mut client, v(4, 4, 4));
    assert_eq!((line.state, line.carried), (LineState::Fine, 20));
    lose_east(&mut app);
    let line = wire(&mut app, &mut client, v(5, 4, 4));
    assert_eq!(line.state, LineState::Stopped);
    assert_eq!((line.carried, line.made, line.needed), (0, 0, 0));
}

/// A lamp on two lines, one stopped and one that feeds it, tells of the
/// one that does, whichever side each is on.
#[test]
fn a_machine_on_a_stopped_line_and_a_live_one_tells_of_the_live_one() {
    for live in [3, 5] {
        let lamp = v(10, 4, live);
        let beyond = 2 * live - 4;
        let mut voxels = vec![
            (lamp, block("powered_lamp")),
            (v(8, 4, beyond), block("creative_generator")),
            (v(9, 4, beyond), block("wire")),
            (v(10, 4, beyond), block("wire")),
        ];
        voxels.extend((10..14).map(|x| (v(x, 4, 4), block("wire"))));
        let (mut app, mut client) = app(voxels);
        reach_east(&mut app);
        lose_east(&mut app);
        let stub = wire(&mut app, &mut client, v(12, 4, 4));
        assert_eq!(stub.state, LineState::Stopped);
        let doing = machine(&mut app, &mut client, lamp);
        assert_eq!(doing.power.unwrap().supply, Supply::Enough);
        assert_eq!(doing.line.unwrap().state, LineState::Fine, "{live}");
    }
}

/// A machine goes dark ([`Lit`](crate::machine::lit::Lit)) only when it's
/// short of power, and is lit whenever it has enough: heaters that an iron
/// wire brings 170 W, a third of what they use, most of it, and all.
#[test]
fn a_dark_machine_is_short_of_power() {
    let at = v(8, 4, 8);
    for (uses, lit, supply) in [
        (500, false, Supply::Short),
        (240, true, Supply::Short),
        (100, true, Supply::Enough),
    ] {
        let heater = format!(
            r#"{{ model: "fixture:cube", textures: {{ all: "fixture:machine_side" }},
                 properties: {{ lit: ["false", "true"] }},
                 machine: {{
                     ports: [{{ faces: ["west"], network: "fixture:electric", role: "consume" }}],
                     energy: {{ capacity: 1000, max_in: 1000, use: {uses} }},
                     active_state: {{ lit: "true" }} }} }}"#
        );
        let content = test_content(&[("blocks/heater.json5", &heater)]);
        let state = |id| content.default_state(id).unwrap();
        let iron = content.block_state("fixture:wire", &[("metal", "fixture:iron")]);
        let voxels = vec![
            (v(5, 4, 8), state("fixture:creative_generator")),
            (v(6, 4, 8), iron.unwrap()),
            (v(7, 4, 8), state("fixture:wire")),
            (at, state("test:heater")),
        ];
        let (mut app, mut client) = app_in(content, voxels);
        for _ in 0..150 {
            app.update();
        }
        let power = machine(&mut app, &mut client, at).power.unwrap();
        let entity = app.world().resource::<BlockEntities>().get(at).unwrap();
        let active = app.world().get::<MachineActive>(entity).unwrap().0;
        assert_eq!((active, power.supply), (lit, supply), "{uses}: {power:?}");
    }
}

/// A machine on no line is told of without one, and a block with nothing
/// to say isn't told of.
#[test]
fn a_machine_on_no_line_says_so() {
    let (mut app, mut client) = app(vec![
        (v(4, 4, 4), block("powered_lamp")),
        (v(9, 4, 4), block("stone")),
    ]);
    let lamp = machine(&mut app, &mut client, v(4, 4, 4));
    assert!(lamp.power.is_some() && lamp.line.is_none());
    assert_eq!(look_at(&mut app, &mut client, v(9, 4, 4)), Some(None));
}

/// What's in a crate is told by kind, and again as it changes, but not
/// more than every [`BETWEEN`].
#[test]
fn a_crate_says_what_it_holds_a_few_times_a_second() {
    let at = v(4, 4, 4);
    let (mut app, mut client) = app(vec![(at, block("crate"))]);
    let empty = machine(&mut app, &mut client, at);
    assert_eq!((empty.items.len(), empty.more_kinds), (0, 0));
    assert_eq!((empty.power, empty.line), (None, None));

    let item = |name: &str| fixture().default_item(&format!("fixture:{name}")).unwrap();
    let mut put = |name: &str, slot: usize, count: u32| {
        let entity = app.world().resource::<BlockEntities>().get(at).unwrap();
        let mut slots = app.world_mut().get_mut::<Slots>(entity).unwrap();
        slots.0[0].slots[slot] = Some(ItemStack::new(item(name), count));
    };
    put("stone", 0, 10);
    put("planks", 1, 3);
    put("stone", 2, 5);
    let mut frames = 0;
    let of = loop {
        app.update();
        frames += 1;
        assert!(frames < 100, "never told");
        if let Some(of) = told(&mut client) {
            break of.unwrap();
        }
    };
    // 10 ms a frame.
    assert!((20..=26).contains(&frames), "{frames}");
    let Doing::Machine(holds) = of.doing else {
        panic!("{of:?}");
    };
    assert_eq!(holds.items, [(item("stone"), 15), (item("planks"), 3)]);
    // Nothing changed, so nothing's sent.
    for _ in 0..100 {
        app.update();
    }
    assert_eq!(told(&mut client), None);
}

/// Only the first few kinds are named; the rest are counted.
#[test]
fn many_kinds_are_cut_short() {
    let mut slots = defaria_core::block_entity::BlockEntityPart::new(block("crate"), fixture())
        .map(|slots: Slots| slots)
        .unwrap();
    for (i, slot) in slots.0[0].slots.iter_mut().enumerate() {
        *slot = Some(ItemStack::new(ItemState(i as u32), 1));
    }
    let held = slots.0[0].slots.len();
    let (named, more) = kinds(&slots);
    let first: Vec<_> = (0..MOST_KINDS as u32).map(|i| (ItemState(i), 1)).collect();
    assert_eq!((named, more as usize), (first, held - MOST_KINDS));
}
