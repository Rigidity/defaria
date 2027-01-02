//! What a player's told of the block they look at: a wire on a line that
//! a weaker wire holds back, a starved machine, and what a crate holds.

use std::time::Duration;

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::{
    block_entity::BlockEntityPlugin,
    connections::ConnectionsPlugin,
    fluid_network::FluidNetworkPlugin,
    machine::MachinePlugin,
    network::{ItemNetworkPlugin, NetworkCorePlugin, energy::EnergyPlugin},
    recipe::RecipePlugin,
    streaming::{ChunkUnloaded, ChunksSaving},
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

pub(in crate::server) fn v(x: i32, y: i32, z: i32) -> IVec3 {
    IVec3::new(x, y, z)
}

pub(in crate::server) fn iron_wire() -> BlockState {
    fixture()
        .block_state("fixture:wire", &[("metal", "fixture:iron")])
        .unwrap()
}

/// A world with these blocks, and a player in it looking at nothing.
pub(in crate::server) fn app(voxels: Vec<(IVec3, BlockState)>) -> (App, ClientLink) {
    app_in(fixture().clone(), voxels)
}

pub(in crate::server) fn app_in(
    content: Content,
    voxels: Vec<(IVec3, BlockState)>,
) -> (App, ClientLink) {
    let mut app = chunk_app(content, Duration::from_millis(10));
    // What streaming gives the solvers, which save what they hold.
    app.init_resource::<ChunksSaving>()
        .add_message::<ChunkUnloaded>();
    app.add_plugins((
        ConnectionsPlugin,
        NetworkCorePlugin,
        BlockEntityPlugin,
        MachinePlugin,
        EnergyPlugin,
        FluidNetworkPlugin,
        ItemNetworkPlugin,
        RecipePlugin,
        LookedAtPlugin,
        crate::server::line_view::LineViewPlugin,
        crate::server::cables::CablesPlugin,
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
pub(in crate::server) fn look_at(
    app: &mut App,
    client: &mut ClientLink,
    pos: IVec3,
) -> Option<Option<LookedAt>> {
    look_at_height(app, client, pos, 0.03)
}

/// [`look_at`], but this far above the floor.
pub(in crate::server) fn look_at_height(
    app: &mut App,
    client: &mut ClientLink,
    pos: IVec3,
    height: f32,
) -> Option<Option<LookedAt>> {
    let at = pos.as_vec3() + Vec3::new(0.5, height, 0.5);
    let from = at + Vec3::new(0.0, 1.5, 2.0);
    let mut players = (app.world_mut()).query_filtered::<(
        &mut defaria_core::physics::Body,
        &mut Look,
        &defaria_core::player::Player,
    ), With<Connection>>();
    let (mut feet, mut look, player) = players.single_mut(app.world_mut()).unwrap();
    let height = eyes(&Transform::IDENTITY, player, &look).translation;
    feet.teleport((from - height).as_dvec3());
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
        other => panic!("{other:?}"),
    }
}

/// A pole that joins nothing yet says how far a cable can go from it; one
/// that's strung, or joins two things by its sides, doesn't.
#[test]
fn a_pole_that_does_nothing_says_so() {
    let pole = block("power_pole");
    let (at, top) = (v(4, 4, 4), v(4, 5, 4));
    let reach = fixture().spans(pole).map(|spans| spans.reach);
    let generator = (v(3, 4, 4), block("creative_generator"));
    for (others, expected) in [
        (vec![], reach),
        (vec![generator], reach),
        (vec![generator, (v(5, 4, 4), block("assembler"))], None),
        (
            vec![(v(3, 4, 4), iron_wire()), (v(5, 4, 4), iron_wire())],
            None,
        ),
        (vec![(v(12, 4, 4), pole)], None),
        // A mast, looked at by its foot: what its poles join is what counts,
        // and not that they join each other.
        (vec![(top, pole)], reach),
        (vec![(top, pole), generator], reach),
        (
            vec![(top, pole), generator, (v(5, 5, 4), block("assembler"))],
            None,
        ),
        (vec![(top, pole), (v(12, 4, 4), pole)], None),
    ] {
        let voxels = [vec![(at, pole)], others.clone()].concat();
        let (mut app, mut client) = app(voxels);
        let line = wire(&mut app, &mut client, at);
        assert_eq!(line.no_cables, expected, "{others:?}");
    }
}

/// How the line of the wire at `pos` is doing.
fn wire(app: &mut App, client: &mut ClientLink, pos: IVec3) -> PowerLine {
    let of = look_at(app, client, pos).unwrap().unwrap();
    assert_eq!(of.pos, pos);
    match of.doing {
        Doing::Wire(line) => line,
        other => panic!("{other:?}"),
    }
}

/// How the pipes joined to the one at `pos` are doing.
fn pipe(app: &mut App, client: &mut ClientLink, pos: IVec3) -> FluidLine {
    // Away and back, to hear of them as they are now.
    look_at(app, client, v(1, 1, 1));
    let of = look_at_height(app, client, pos, 0.5).unwrap().unwrap();
    match of.doing {
        Doing::Pipe(line) => line,
        other => panic!("{other:?}"),
    }
}

/// How the tubes joined to the one at `pos` are doing.
fn tube(app: &mut App, client: &mut ClientLink, pos: IVec3) -> ItemLine {
    look_at(app, client, v(1, 1, 1));
    let of = look_at_height(app, client, pos, 0.5).unwrap().unwrap();
    match of.doing {
        Doing::Tube(line) => line,
        other => panic!("{other:?}"),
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

/// Ten lamps past two iron pieces in a copper wire, and one before them:
/// the line is short, and says by how much and which iron is the nearest;
/// the last lamp is short too, and the one before them isn't. Each wire
/// says what goes through it.
#[test]
fn a_line_says_what_holds_it_back() {
    let mut voxels = vec![(v(2, 4, 4), block("creative_generator"))];
    voxels.extend((3..13).map(|x| (v(x, 4, 4), block("wire"))));
    voxels.extend([(v(5, 4, 4), iron_wire()), (v(7, 4, 4), iron_wire())]);
    voxels.push((v(3, 5, 4), block("powered_lamp")));
    voxels.extend(
        [5, 3]
            .into_iter()
            .flat_map(|y| (8..13).map(move |x| v(x, y, 4)))
            .map(|at| (at, block("powered_lamp"))),
    );
    let (mut app, mut client) = app(voxels);

    let line = wire(&mut app, &mut client, v(3, 4, 4));
    assert_eq!((line.carried, line.limit), (190, 1000));
    assert_eq!((line.made, line.needed), (190, 220));
    assert_eq!(line.state, LineState::HeldBack);
    let (at, weakest) = line.weakest.unwrap();
    assert_eq!(at, v(5, 4, 4));
    assert_eq!(fixture().state(weakest).name, "Iron Wire");
    let line = wire(&mut app, &mut client, v(7, 4, 4));
    assert_eq!((line.carried, line.limit), (170, 170));
    let line = wire(&mut app, &mut client, v(12, 4, 4));
    assert!(line.carried < 40, "only the last lamps'");
    assert_eq!(line.weakest.unwrap().0, v(7, 4, 4));

    let last = machine(&mut app, &mut client, v(12, 3, 4));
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
            for x in [5, 7] {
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

/// Two weak wires side by side both say what they carry: as much as they
/// can, where one wouldn't do.
#[test]
fn wires_side_by_side_each_say_what_they_carry() {
    let mut voxels = vec![(v(2, 4, 4), block("creative_generator"))];
    voxels.extend((3..14).map(|x| (v(x, 4, 4), block("wire"))));
    // Another way from 5 to 7.
    let round = [v(5, 4, 5), v(5, 4, 6), v(7, 4, 6), v(7, 4, 5)];
    voxels.extend(round.map(|pos| (pos, block("wire"))));
    let weak = [v(6, 4, 4), v(6, 4, 6)];
    voxels.extend(weak.map(|pos| (pos, iron_wire())));
    for (y, z) in [(5, 4), (3, 4), (4, 3), (4, 5)] {
        voxels.extend((8..14).map(|x| (v(x, y, z), block("powered_lamp"))));
    }
    let (mut app, mut client) = app(voxels);
    for pos in weak {
        let line = wire(&mut app, &mut client, pos);
        assert_eq!((line.carried, line.limit), (170, 170), "{pos}");
        assert_eq!(line.weakest.unwrap().0, pos);
    }
    let line = wire(&mut app, &mut client, v(4, 4, 4));
    assert_eq!((line.carried, line.needed), (340, 480));
}

/// Stops the machine at `pos`, as when no player's near enough for it to
/// run, and runs the rest for a while.
fn freeze(app: &mut App, pos: IVec3) {
    let entity = app.world().resource::<BlockEntities>().get(pos).unwrap();
    app.world_mut()
        .entity_mut(entity)
        .insert(Frozen { since: 0 });
    for _ in 0..200 {
        app.update();
    }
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
    freeze(&mut app, generator);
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
    assert_eq!(
        (power.given, power.got),
        (1000, 0),
        "the battery's before the thin wire"
    );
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

/// Joins more of `conduit` in the chunk to the east, which is loaded for
/// it, to the line at z = 4, and runs it for over a second.
pub(in crate::server) fn reach_east(app: &mut App, conduit: BlockState) {
    insert_chunk(app, IVec3::X, Chunk::default());
    app.update();
    app.world_mut()
        .run_system_once(move |mut world: Voxels| {
            for x in 14..20 {
                assert!(world.set(v(x, 4, 4), conduit));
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
    reach_east(&mut app, block("wire"));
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
        reach_east(&mut app, block("wire"));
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

/// A crate says what it's been told to keep, kinds of mods that are gone
/// counted.
#[test]
fn a_crate_says_what_its_told_to_keep() {
    use defaria_core::{looked_at::Keeps, machine::Keep};
    let at = v(4, 4, 4);
    let (mut app, mut client) = app(vec![(at, block("store"))]);
    assert_eq!(machine(&mut app, &mut client, at).keeps, None);
    let kinds: Vec<ItemState> = (0..MOST_KINDS as u32 + 2).map(ItemState).collect();
    let keep = Keep {
        only: Some(kinds.clone()),
        most: Some(10),
        missing: vec!["gone:gem".into()],
    };
    let entity = app.world().resource::<BlockEntities>().get(at).unwrap();
    let mut orders = app.world_mut().get_mut::<Orders>(entity).unwrap();
    orders.keep.insert("items".into(), keep);
    for _ in 0..30 {
        app.update();
    }
    let Some(Some(of)) = told(&mut client) else {
        panic!("never told");
    };
    let Doing::Machine(holds) = of.doing else {
        panic!("{of:?}");
    };
    let only = Some((kinds[..MOST_KINDS].to_vec(), 3));
    let most = Some(10);
    assert_eq!(holds.keeps, Some(Keeps { only, most }));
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
    let stacks = slots.0[0].slots.iter().flatten();
    let (named, more) = kinds(stacks.map(|stack| (stack.item, stack.count)));
    let first: Vec<_> = (0..MOST_KINDS as u32).map(|i| (ItemState(i), 1)).collect();
    assert_eq!((named, more as usize), (first, held - MOST_KINDS));
}

const WATER: &str = "fixture:water";
const LAVA: &str = "fixture:lava";

fn made_of(name: &str, part: &str, material: &str) -> BlockState {
    let material = format!("fixture:{material}");
    fixture()
        .block_state(&format!("fixture:{name}"), &[(part, &material)])
        .unwrap()
}

/// Runs for `frames` of 10 ms, keeping the tank of each machine at one of
/// these voxels full of a fluid.
fn run_full(app: &mut App, full: &[(IVec3, &str)], frames: u32) {
    for _ in 0..frames {
        for &(at, fluid) in full {
            let entity = app.world().resource::<BlockEntities>().get(at).unwrap();
            let mut tanks = app.world_mut().get_mut::<Tanks>(entity).unwrap();
            tanks.0[0].fill(fluid, 1000);
        }
        app.update();
    }
}

/// Pipes from a pump to an outlet, one of them slower, say what they hold,
/// how fast it flows and which is the slowest.
#[test]
fn pipes_say_how_fast_they_flow() {
    let (pump, slow) = (v(2, 4, 4), v(5, 4, 4));
    let mut voxels = vec![
        (pump, block("pump")),
        (
            v(9, 4, 4),
            fixture()
                .block_state("fixture:outlet", &[("facing", "east")])
                .unwrap(),
        ),
    ];
    voxels.extend((3..9).map(|x| (v(x, 4, 4), made_of("pipe", "metal", "copper"))));
    voxels.push((slow, made_of("pipe", "metal", "iron")));
    let (mut app, mut client) = app(voxels);

    let idle = pipe(&mut app, &mut client, v(3, 4, 4));
    assert_eq!((idle.state, idle.moved), (FluidState::Fine, 0));
    assert_eq!((idle.held.len(), idle.capacity), (0, 3000));
    run_full(&mut app, &[(pump, WATER)], 130);
    let line = pipe(&mut app, &mut client, v(3, 4, 4));
    assert_eq!((line.moved, line.limit), (1000, 1000));
    assert_eq!(line.state, FluidState::Fine);
    assert_eq!(line.slowest.unwrap().0, slow);
    let through = FluidAmount {
        fluid: WATER.into(),
        amount: 0,
    };
    assert_eq!(line.held, [through], "the outlet takes it all");
    // And once nothing's pumped, that nothing flows.
    run_full(&mut app, &[], 400);
    assert_eq!(pipe(&mut app, &mut client, v(3, 4, 4)).moved, 0);
}

/// Pipes say why they don't take what a machine on them holds: they're
/// full, hold another fluid, or two, or can't stand the heat.
#[test]
fn pipes_say_what_stops_them() {
    let (west, east) = (v(2, 4, 4), v(5, 4, 4));
    let pumps = |metal: &str| {
        let pipe = made_of("pipe", "metal", metal);
        app(vec![
            (west, block("pump")),
            (v(3, 4, 4), pipe),
            (v(4, 4, 4), pipe),
            (east, block("pump")),
        ])
    };
    let (mut app, mut client) = pumps("iron");
    run_full(&mut app, &[(west, WATER)], 300);
    let line = pipe(&mut app, &mut client, v(3, 4, 4));
    assert_eq!((line.state, line.moved), (FluidState::Full, 0));
    assert_eq!(line.held[0].amount, line.capacity);
    assert_eq!(line.slowest, None, "they're alike");
    run_full(&mut app, &[(east, LAVA)], 5);
    let line = pipe(&mut app, &mut client, v(3, 4, 4));
    assert_eq!(
        line.state,
        FluidState::Refuses {
            fluid: LAVA.into(),
            holds: WATER.into(),
        }
    );
    let id = app.world().resource::<Networks>().at(v(3, 4, 4)).unwrap();
    (app.world_mut().resource_mut::<NetworkMap<FluidNet>>())
        .get_mut(id)
        .add(LAVA, 10);
    let line = pipe(&mut app, &mut client, v(3, 4, 4));
    assert_eq!((line.state, line.held.len()), (FluidState::Mixed, 2));

    let (mut app, mut client) = pumps("copper");
    run_full(&mut app, &[(east, LAVA)], 5);
    let line = pipe(&mut app, &mut client, v(3, 4, 4));
    assert_eq!(line.state, FluidState::TooHot(LAVA.into()));
    assert!(line.held.is_empty());
}

/// Tubes from a machine that gives planks to a crate, one of them slower,
/// say what's on its way, how fast and which is the slowest; and when the
/// crate's gone, what's stuck, and then what's not sent.
#[test]
fn tubes_say_what_they_carry_and_what_is_stuck() {
    let (slow, crate_at) = (v(6, 5, 4), v(9, 4, 4));
    let gold = made_of("tube", "frame", "gold");
    let mut voxels = vec![
        (v(4, 6, 4), block("item_source")),
        (crate_at, block("crate")),
    ];
    voxels.extend((4..10).map(|x| (v(x, 5, 4), gold)));
    voxels.push((slow, made_of("tube", "frame", "iron")));
    let (mut app, mut client) = app(voxels);
    let planks = fixture().default_item("fixture:planks").unwrap();
    for _ in 0..150 {
        app.update();
    }
    let line = tube(&mut app, &mut client, v(8, 5, 4));
    assert_eq!((line.sent, line.limit), (4.0, 4.0));
    assert_eq!(line.state, ItemLineState::Fine);
    assert_eq!(line.slowest.unwrap().0, slow);
    assert!(matches!(line.items[..], [(item, n)] if item == planks && n > 1));

    let set = |app: &mut App, pos, state| {
        app.world_mut()
            .run_system_once(move |mut world: Voxels| assert!(world.set(pos, state)))
            .unwrap();
        for _ in 0..150 {
            app.update();
        }
    };
    set(&mut app, crate_at, BlockState::AIR);
    let line = tube(&mut app, &mut client, v(8, 5, 4));
    let ItemLineState::Stuck(item, at) = line.state else {
        panic!("{line:?}");
    };
    assert_eq!((item, line.sent), (planks, 0.0));
    // The nearest: none is nearer the one looked at.
    let mut carried = app.world_mut().query::<&Carried>();
    let from = |tube: IVec3| tube.distance_squared(v(8, 5, 4));
    let nearest = (carried.iter(app.world())).map(|item| from(item.tube));
    assert_eq!(nearest.min(), Some(from(at)));
    // The tubes built again, with nothing in them.
    for x in 4..10 {
        let at = v(x, 5, 4);
        app.world_mut()
            .run_system_once(move |mut world: Voxels| assert!(world.set(at, BlockState::AIR)))
            .unwrap();
    }
    app.update();
    for x in 4..10 {
        set(&mut app, v(x, 5, 4), gold);
    }
    let line = tube(&mut app, &mut client, v(8, 5, 4));
    assert_eq!(line.state, ItemLineState::Unwanted(planks));
    assert!(line.items.is_empty());
}

/// Pipes and tubes that reach into land that isn't loaded say they're
/// stopped, and that nothing moves in them.
#[test]
fn stopped_pipes_and_tubes_say_so() {
    let conduit = made_of("pipe", "metal", "copper");
    let mut voxels = vec![(v(3, 4, 4), block("pump"))];
    voxels.extend((4..14).map(|x| (v(x, 4, 4), conduit)));
    let (mut app, mut client) = app(voxels);
    reach_east(&mut app, conduit);
    lose_east(&mut app);
    run_full(&mut app, &[(v(3, 4, 4), WATER)], 150);
    let line = pipe(&mut app, &mut client, v(5, 4, 4));
    assert_eq!((line.state, line.moved), (FluidState::Stopped, 0));

    let conduit = made_of("tube", "frame", "gold");
    let mut voxels = vec![
        (v(5, 5, 4), block("item_source")),
        (v(8, 3, 4), block("crate")),
    ];
    voxels.extend((4..14).map(|x| (v(x, 4, 4), conduit)));
    let (mut app, mut client) = self::app(voxels);
    reach_east(&mut app, conduit);
    lose_east(&mut app);
    let line = tube(&mut app, &mut client, v(10, 4, 4));
    assert_eq!((line.state, line.sent), (ItemLineState::Stopped, 0.0));
}

/// Pipes and tubes with a machine at either end too far away to run say
/// that, rather than that nothing takes what they'd carry.
#[test]
fn pipes_and_tubes_with_a_machine_too_far_away_say_so() {
    let (pump, outlet) = (v(2, 4, 4), v(6, 4, 4));
    let (source, crate_at) = (v(3, 6, 9), v(7, 4, 9));
    for (still, runs) in [((pump, source), None), ((outlet, crate_at), Some(pump))] {
        let mut voxels = vec![
            (pump, block("pump")),
            (outlet, block("outlet")),
            (source, block("item_source")),
            (crate_at, block("crate")),
        ];
        voxels.extend((3..6).map(|x| (v(x, 4, 4), made_of("pipe", "metal", "copper"))));
        voxels.extend((3..8).map(|x| (v(x, 5, 9), made_of("tube", "frame", "gold"))));
        let (mut app, mut client) = app(voxels);
        let line = tube(&mut app, &mut client, v(5, 5, 9));
        assert_eq!(line.state, ItemLineState::Fine);
        freeze(&mut app, still.0);
        freeze(&mut app, still.1);
        let full: Vec<_> = runs.map(|at| (at, WATER)).into_iter().collect();
        run_full(&mut app, &full, 400);
        let line = pipe(&mut app, &mut client, v(4, 4, 4));
        assert_eq!(
            (line.state, line.moved),
            (FluidState::TooFar, 0),
            "{runs:?}"
        );
        let line = tube(&mut app, &mut client, v(5, 5, 9));
        assert_eq!(
            (line.state, line.sent),
            (ItemLineState::TooFar, 0.0),
            "{runs:?}"
        );
    }
}

/// One machine that's too far away to run doesn't stop the others, so pipes
/// and tubes that carry something don't speak of it.
#[test]
fn a_machine_too_far_away_is_no_matter_while_others_run() {
    let (pump, outlet) = (v(2, 4, 4), v(6, 4, 4));
    let crate_at = v(7, 4, 9);
    let mut voxels = vec![
        (pump, block("pump")),
        (outlet, block("outlet")),
        (v(4, 5, 4), block("outlet")),
        (v(3, 6, 9), block("item_source")),
        (crate_at, block("crate")),
        (v(5, 4, 9), block("crate")),
    ];
    voxels.extend((3..6).map(|x| (v(x, 4, 4), made_of("pipe", "metal", "iron"))));
    voxels.extend((3..8).map(|x| (v(x, 5, 9), made_of("tube", "frame", "gold"))));
    let (mut app, mut client) = app(voxels);
    freeze(&mut app, outlet);
    freeze(&mut app, crate_at);
    run_full(&mut app, &[(pump, WATER)], 60);
    let line = pipe(&mut app, &mut client, v(4, 4, 4));
    assert_eq!(line.state, FluidState::Fine);
    assert!(line.moved > 0);
    let line = tube(&mut app, &mut client, v(5, 5, 9));
    assert_eq!(line.state, ItemLineState::Fine);
    assert!(line.sent > 0.0);
}

/// Pipes from a tank to something that uses less than they carry say how
/// much it uses, though the tank lends them more and takes it back; and
/// always of what.
#[test]
fn pipes_from_a_tank_say_how_much_is_used() {
    let (tank, outlet) = (v(3, 5, 4), v(6, 4, 4));
    let mut voxels = vec![(tank, block("tank")), (outlet, block("outlet"))];
    voxels.extend((3..6).map(|x| (v(x, 4, 4), made_of("pipe", "metal", "iron"))));
    let (mut app, mut client) = app(voxels);
    let entity = |app: &App, pos| app.world().resource::<BlockEntities>().get(pos).unwrap();
    let (tank, outlet) = (entity(&app, tank), entity(&app, outlet));
    let mut tanks = app.world_mut().get_mut::<Tanks>(tank).unwrap();
    tanks.0[0].fill(WATER, 8000);
    // Until the outlet has poured all it can, and is full.
    for _ in 0..400 {
        app.update();
    }
    let mut ticks = 0;
    let mut use_some = |app: &mut App| {
        let now = app.world().resource::<NetworkClock>().ticks;
        if now != ticks {
            ticks = now;
            let mut tanks = app.world_mut().get_mut::<Tanks>(outlet).unwrap();
            tanks.0[0].drain(1);
        }
        app.update();
    };
    for _ in 0..150 {
        use_some(&mut app);
    }
    for _ in 0..30 {
        use_some(&mut app);
        let line = pipe(&mut app, &mut client, v(4, 4, 4));
        assert!((15..=21).contains(&line.moved), "{line:?}");
        assert!(matches!(&line.held[..], [held] if held.fluid == WATER));
        assert_eq!(line.state, FluidState::Fine);
    }
}

/// Two pumps on pipes that an outlet empties as they fill: the one whose
/// fluid never gets in is named, though they're empty when looked at.
#[test]
fn a_fluid_kept_out_of_pipes_that_flow_is_named() {
    let (west, east) = (v(2, 4, 4), v(5, 4, 4));
    let pipe_state = made_of("pipe", "metal", "iron");
    let (mut app, mut client) = app(vec![
        (west, block("pump")),
        (v(3, 4, 4), pipe_state),
        (v(4, 4, 4), pipe_state),
        (east, block("pump")),
        (v(4, 5, 4), block("outlet")),
    ]);
    let full = [(west, WATER), (east, LAVA)];
    for _ in 0..4 {
        run_full(&mut app, &full, 20);
        let line = pipe(&mut app, &mut client, v(3, 4, 4));
        assert!(line.moved > 0);
        let refuses = FluidState::Refuses {
            fluid: LAVA.into(),
            holds: WATER.into(),
        };
        assert_eq!((line.state, line.held[0].amount), (refuses, 0));
    }
}

/// Tubes with an item on its way say nothing's wrong, though there's no
/// room for the next.
#[test]
fn tubes_with_an_item_on_its_way_are_fine() {
    let content = item_ends();
    let state = |id: &str| content.default_state(id).unwrap();
    let planks = content.default_item("fixture:planks").unwrap();
    let iron = content.block_state("fixture:tube", &[("frame", "fixture:iron")]);
    let (from, to) = (v(1, 4, 4), v(14, 4, 4));
    let mut voxels = vec![(from, state("test:giver")), (to, state("test:taker"))];
    voxels.extend((2..14).map(|x| (v(x, 4, 4), iron.unwrap())));
    let (mut app, mut client) = app_in(content.clone(), voxels);
    let taker = app.world().resource::<BlockEntities>().get(to).unwrap();
    let mut slots = app.world_mut().get_mut::<Slots>(taker).unwrap();
    let most = slots.0[0].size;
    for slot in &mut slots.0[0].slots {
        *slot = Some(ItemStack::new(planks, most));
    }
    slots.0[0].slots[8] = Some(ItemStack::new(planks, most - 1));
    put(&mut app, from, planks, 8);
    // Sent over a second ago, and not there yet.
    for _ in 0..200 {
        app.update();
    }
    let line = tube(&mut app, &mut client, v(6, 4, 4));
    assert_eq!((line.sent, &line.items[..]), (0.0, &[(planks, 1)][..]));
    assert_eq!(line.state, ItemLineState::Fine);
    for _ in 0..400 {
        app.update();
    }
    let line = tube(&mut app, &mut client, v(6, 4, 4));
    assert!(line.items.is_empty());
    assert_eq!(line.state, ItemLineState::NoRoom(planks));
}

/// Pipes that are full as something takes from them now and then don't say
/// that nothing does.
#[test]
fn full_pipes_that_flow_are_fine() {
    let (pump, below) = (v(2, 4, 4), v(5, 3, 4));
    let mut voxels = vec![(pump, block("pump")), (below, block("tank"))];
    voxels.extend((3..6).map(|x| (v(x, 4, 4), made_of("pipe", "metal", "copper"))));
    let (mut app, mut client) = app(voxels);
    let tank = app.world().resource::<BlockEntities>().get(below).unwrap();
    let mut tanks = app.world_mut().get_mut::<Tanks>(tank).unwrap();
    tanks.0[0].fill(WATER, u64::MAX);
    run_full(&mut app, &[(pump, WATER)], 300);
    for _ in 0..4 {
        let mut tanks = app.world_mut().get_mut::<Tanks>(tank).unwrap();
        tanks.0[0].drain(100);
        run_full(&mut app, &[(pump, WATER)], 50);
    }
    let line = pipe(&mut app, &mut client, v(4, 4, 4));
    assert_eq!(line.held[0].amount, line.capacity);
    assert!(line.moved > 0);
    assert_eq!(line.state, FluidState::Fine);
    // The tank's full, but it would take more.
    run_full(&mut app, &[(pump, WATER)], 200);
    let line = pipe(&mut app, &mut client, v(4, 4, 4));
    assert_eq!((line.state, line.moved), (FluidState::Fine, 0));
}

/// Pipes that have run dry aren't said to wait for a tank that's too far
/// away, which would only take from them.
#[test]
fn a_tank_too_far_away_isnt_blamed_for_dry_pipes() {
    let (pump, near, far) = (v(2, 4, 4), v(3, 3, 4), v(5, 3, 4));
    let mut voxels = vec![
        (pump, block("pump")),
        (near, block("tank")),
        (far, block("tank")),
    ];
    voxels.extend((3..6).map(|x| (v(x, 4, 4), made_of("pipe", "metal", "iron"))));
    let (mut app, mut client) = app(voxels);
    freeze(&mut app, far);
    run_full(&mut app, &[(pump, WATER)], 30);
    run_full(&mut app, &[], 300);
    let line = pipe(&mut app, &mut client, v(4, 4, 4));
    assert_eq!((line.state, line.moved), (FluidState::Fine, 0));
}

/// Empty pipes between a tank and an outlet, one of them too far away to
/// run, say so: whichever it is, but not once the outlet has all it holds.
#[test]
fn pipes_wait_for_a_tank_or_outlet_too_far_away() {
    let (tank, outlet) = (v(3, 5, 4), v(6, 4, 4));
    for far in [tank, outlet] {
        let mut voxels = vec![(tank, block("tank")), (outlet, block("outlet"))];
        voxels.extend((3..6).map(|x| (v(x, 4, 4), made_of("pipe", "metal", "iron"))));
        let (mut app, mut client) = app(voxels);
        freeze(&mut app, far);
        run_full(&mut app, &[(tank, WATER)], 1);
        let line = pipe(&mut app, &mut client, v(4, 4, 4));
        assert_eq!((line.state, line.held.len()), (FluidState::TooFar, 0));
        if far == tank {
            // Until it has poured all it can, and is full.
            run_full(&mut app, &[(outlet, WATER)], 300);
            let line = pipe(&mut app, &mut client, v(4, 4, 4));
            assert_eq!((line.state, line.held.len()), (FluidState::Fine, 0));
        }
    }
}

/// An outlet too far away that was full when it stopped would pour if it
/// ran, so pipes wait for it all the same.
#[test]
fn pipes_wait_for_a_full_outlet_too_far_away() {
    let (tank, outlet) = (v(3, 5, 4), v(6, 4, 4));
    let mut voxels = vec![(tank, block("tank")), (outlet, block("outlet"))];
    voxels.extend((3..6).map(|x| (v(x, 4, 4), made_of("pipe", "metal", "copper"))));
    let (mut app, mut client) = app(voxels);
    freeze(&mut app, outlet);
    run_full(&mut app, &[(tank, WATER), (outlet, WATER)], 120);
    let line = pipe(&mut app, &mut client, v(4, 4, 4));
    assert_eq!((line.state, line.moved), (FluidState::TooFar, 0));
}

/// Both ends of a line too far away to run wait for each other, as in the
/// middle of a long one.
#[test]
fn pipes_wait_for_both_ends_too_far_away() {
    let outlet = v(6, 4, 4);
    for (from, id, holds) in [
        (v(2, 4, 4), "pump", None),
        (v(3, 5, 4), "tank", Some(WATER)),
    ] {
        let mut voxels = vec![(from, block(id)), (outlet, block("outlet"))];
        voxels.extend((3..6).map(|x| (v(x, 4, 4), made_of("pipe", "metal", "iron"))));
        let (mut app, mut client) = app(voxels);
        freeze(&mut app, from);
        freeze(&mut app, outlet);
        let full: Vec<_> = holds.map(|fluid| (from, fluid)).into_iter().collect();
        run_full(&mut app, &full, 60);
        let line = pipe(&mut app, &mut client, v(4, 4, 4));
        assert_eq!((line.state, line.moved), (FluidState::TooFar, 0), "{id}");
    }
}

/// Pipes that hold some, though they aren't full, wait for a machine too
/// far away that would take it, unless it has no room.
#[test]
fn pipes_with_some_in_wait_for_what_would_take_it() {
    let (pump, tank) = (v(2, 4, 4), v(5, 3, 4));
    for (has_room, state) in [(true, FluidState::TooFar), (false, FluidState::Fine)] {
        let mut voxels = vec![(pump, block("pump")), (tank, block("tank"))];
        voxels.extend((3..6).map(|x| (v(x, 4, 4), made_of("pipe", "metal", "iron"))));
        let (mut app, mut client) = app(voxels);
        if !has_room {
            run_full(&mut app, &[(tank, WATER)], 20);
        }
        freeze(&mut app, tank);
        run_full(&mut app, &[(pump, WATER)], 3);
        run_full(&mut app, &[], 200);
        let line = pipe(&mut app, &mut client, v(4, 4, 4));
        let held: u64 = line.held.iter().map(|held| held.amount).sum();
        assert!((1..line.capacity).contains(&held), "{line:?}");
        assert_eq!((line.state, line.moved), (state, 0));
    }
}

/// Tubes to a machine with more than enough, which takes one more every few
/// seconds, say so steadily: how often, and of what, and that nothing's
/// wrong.
#[test]
fn tubes_that_carry_little_say_so_steadily() {
    let content = item_ends();
    let state = |id: &str| content.default_state(id).unwrap();
    let planks = content.default_item("fixture:planks").unwrap();
    let iron = content.block_state("fixture:tube", &[("frame", "fixture:iron")]);
    let (from, to) = (v(3, 4, 4), v(7, 4, 4));
    let mut voxels = vec![(from, state("test:giver")), (to, state("test:taker"))];
    voxels.extend((4..7).map(|x| (v(x, 4, 4), iron.unwrap())));
    let (mut app, mut client) = app_in(content.clone(), voxels);
    let taker = app.world().resource::<BlockEntities>().get(to).unwrap();
    let mut slots = app.world_mut().get_mut::<Slots>(taker).unwrap();
    let most = slots.0[0].size;
    for slot in &mut slots.0[0].slots {
        *slot = Some(ItemStack::new(planks, most));
    }
    put(&mut app, from, planks, 60);
    for frame in 0..2000 {
        // One used every 4 seconds.
        if frame % 400 == 0 {
            let mut slots = app.world_mut().get_mut::<Slots>(taker).unwrap();
            slots.0[0].take(0, 1).unwrap();
        }
        if frame > 900 && frame % 25 == 0 {
            let line = tube(&mut app, &mut client, v(5, 4, 4));
            assert_eq!(line.state, ItemLineState::Fine, "{frame}");
            assert!((0.2..0.3).contains(&line.sent), "{frame}: {}", line.sent);
            assert!(matches!(line.items[..], [(item, _)] if item == planks));
        }
        app.update();
    }
    // Until it uses no more.
    for _ in 0..1000 {
        app.update();
    }
    let line = tube(&mut app, &mut client, v(5, 4, 4));
    assert_eq!(
        (line.state, line.sent, line.items.len()),
        (ItemLineState::NoRoom(planks), 0.0, 0)
    );
}

/// A world of the test mods with machines that take or give items on every
/// side: `giver`, `taker`, `store`, and `picky`, which gives only planks.
fn item_ends() -> Content {
    let ends = |role: &str, filter: &str| {
        format!(
            r#"{{ model: "fixture:cube", textures: {{ all: "fixture:crate_side" }},
                 machine: {{
                   ports: [{{ faces: ["up", "down", "north", "south", "east", "west"],
                              network: "fixture:item", role: "{role}" {filter} }}],
                   slots: {{ items: 9 }} }} }}"#
        )
    };
    test_content(&[
        ("blocks/giver.json5", &ends("output", "")),
        ("blocks/taker.json5", &ends("input", "")),
        ("blocks/store.json5", &ends("store", "")),
        (
            "blocks/picky.json5",
            &ends("output", r#", filter: "fixture:planks""#),
        ),
    ])
}

/// Puts items in the first slot of the machine at `pos`.
fn put(app: &mut App, pos: IVec3, item: ItemState, count: u32) {
    let entity = app.world().resource::<BlockEntities>().get(pos).unwrap();
    let mut slots = app.world_mut().get_mut::<Slots>(entity).unwrap();
    slots.0[0].slots[0] = Some(ItemStack::new(item, count));
}

/// Tubes say there's nowhere to put an item only once they've looked: not
/// of one just put in the machine they take from, nor of what's in a store
/// or what a machine's filter keeps.
#[test]
fn tubes_only_blame_what_has_nowhere_to_go() {
    let content = item_ends();
    let state = |id: &str| content.default_state(id).unwrap();
    let (planks, stone) = ["fixture:planks", "fixture:stone"]
        .map(|id| content.default_item(id).unwrap())
        .into();
    let (from, to) = (v(3, 4, 4), v(9, 4, 4));
    let tube_of = |frame: &str| {
        let tube = content.block_state("fixture:tube", &[("frame", frame)]);
        tube.unwrap()
    };
    let line = |giver: &str, taker: &str| {
        let mut voxels = vec![(from, state(giver)), (to, state(taker))];
        voxels.extend((4..9).map(|x| (v(x, 4, 4), tube_of("fixture:gold"))));
        voxels.push((v(6, 4, 4), tube_of("fixture:iron")));
        app_in(content.clone(), voxels)
    };

    // Just after a network tick, and later before the next.
    for later in 0..4 {
        let (mut app, mut client) = line("test:giver", "test:taker");
        let ticks = |app: &App| app.world().resource::<NetworkClock>().ticks;
        let before = ticks(&app);
        while ticks(&app) == before {
            app.update();
        }
        for _ in 0..later {
            app.update();
        }
        put(&mut app, from, planks, 1);
        let at = tube(&mut app, &mut client, v(7, 4, 4));
        assert_eq!(at.state, ItemLineState::Fine, "{later}");
    }
    // Nor do they ever send more than they say they can.
    let (mut app, mut client) = line("test:giver", "test:taker");
    put(&mut app, from, planks, 64);
    let sent = (0..100).map(|_| tube(&mut app, &mut client, v(7, 4, 4)).sent);
    assert_eq!(sent.fold(0.0, f32::max), 4.0);

    for (giver, taker, item, state) in [
        ("test:store", "test:store", planks, ItemLineState::Fine),
        ("test:picky", "test:taker", stone, ItemLineState::Fine),
        (
            "test:giver",
            "test:giver",
            stone,
            ItemLineState::Unwanted(stone),
        ),
    ] {
        let (mut app, mut client) = line(giver, taker);
        put(&mut app, from, item, 8);
        for _ in 0..150 {
            app.update();
        }
        let at = tube(&mut app, &mut client, v(7, 4, 4));
        assert_eq!((at.state, at.sent), (state, 0.0), "{giver}");
    }
}

#[test]
fn a_client_looking_at_a_seedling_receives_its_plots_status() {
    let bed = v(3, 3, 3);
    let plant = bed + IVec3::Y;
    let (mut app, mut client) = app(vec![
        (bed, block("test_plot")),
        (plant, block("test_seedling")),
    ]);
    let id = app
        .world()
        .resource::<crate::block_entity::BlockEntities>()
        .get(bed)
        .unwrap();
    let status = defaria_core::machine::MachineStatus::of("Needs water");
    app.world_mut().entity_mut(id).insert(status.clone());
    let said = look_at_height(&mut app, &mut client, plant, 0.5)
        .unwrap()
        .unwrap();
    assert_eq!(said.pos, bed);
    let Doing::Machine(doing) = said.doing else {
        panic!("missing soil readout")
    };
    assert_eq!(doing.status, Some(status));
}
