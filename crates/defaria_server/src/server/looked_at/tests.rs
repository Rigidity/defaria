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
};
use defaria_core::{
    content::{BlockState, block, fixture},
    inventory::ItemStack,
    net::{ClientLink, link},
    player::{Look, eyes, player},
    testing::{chunk_app, insert_chunk},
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
    let mut app = chunk_app(fixture().clone(), Duration::from_millis(10));
    app.add_plugins((
        ConnectionsPlugin,
        NetworkCorePlugin,
        BlockEntityPlugin,
        MachinePlugin,
        EnergyPlugin,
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

fn told(client: &mut ClientLink) -> Option<Option<LookedAt>> {
    (client.receive().into_iter())
        .filter_map(|message| match message {
            ServerMessage::LookedAt(of) => Some(of),
            _ => None,
        })
        .next_back()
}

/// Ten lamps on a copper wire with an iron piece in it: the line is short,
/// and says by how much and where the iron is; the last lamp is short too,
/// and the first isn't.
#[test]
fn a_line_says_what_holds_it_back() {
    let mut voxels = vec![(v(2, 4, 4), block("creative_generator"))];
    voxels.extend((3..13).map(|x| (v(x, 4, 4), block("wire"))));
    voxels.push((v(7, 4, 4), iron_wire()));
    voxels.extend((3..13).map(|x| (v(x, 5, 4), block("powered_lamp"))));
    let (mut app, mut client) = app(voxels);

    let wire = look_at(&mut app, &mut client, v(3, 4, 4)).unwrap().unwrap();
    assert_eq!(wire.pos, v(3, 4, 4));
    assert_eq!(wire.energy, None);
    let line = wire.line.unwrap();
    assert_eq!((line.carried, line.limit), (170, 170));
    assert_eq!((line.made, line.needed), (170, 200));
    assert!(line.short && line.is_full() && !line.frozen);
    let (at, weakest) = line.weakest.unwrap();
    assert_eq!(at, v(7, 4, 4));
    assert_eq!(fixture().state(weakest).name, "Iron Wire");

    let lamp = |of: Option<Option<LookedAt>>| of.unwrap().unwrap().energy.unwrap();
    let last = lamp(look_at(&mut app, &mut client, v(12, 5, 4)));
    assert_eq!((last.does, last.needed), (PowerRole::Uses, 20));
    assert!(last.short && last.got < 20);
    let first = lamp(look_at(&mut app, &mut client, v(3, 5, 4)));
    assert!(!first.short);
}

/// A machine on no line is told of without one, and a block with nothing
/// to say isn't told of.
#[test]
fn a_machine_on_no_line_says_so() {
    let (mut app, mut client) = app(vec![
        (v(4, 4, 4), block("powered_lamp")),
        (v(9, 4, 4), block("stone")),
    ]);
    let lamp = look_at(&mut app, &mut client, v(4, 4, 4)).unwrap().unwrap();
    assert_eq!(
        (lamp.energy.unwrap().does, lamp.line),
        (PowerRole::Uses, None)
    );
    assert_eq!(look_at(&mut app, &mut client, v(9, 4, 4)), Some(None));
}

/// What's in a crate is told by kind, and again as it changes, but not
/// more than every [`BETWEEN`].
#[test]
fn a_crate_says_what_it_holds_a_few_times_a_second() {
    let at = v(4, 4, 4);
    let (mut app, mut client) = app(vec![(at, block("crate"))]);
    let empty = look_at(&mut app, &mut client, at).unwrap().unwrap();
    assert_eq!((empty.items.len(), empty.more_kinds), (0, 0));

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
    assert_eq!(of.items, [(item("stone"), 15), (item("planks"), 3)]);
    assert_eq!(of.machine.slots, None);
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
    assert_eq!(
        (named.len(), more as usize),
        (MOST_KINDS, held - MOST_KINDS)
    );
}
