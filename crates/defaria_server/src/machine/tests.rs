use std::{path::Path, sync::OnceLock};

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::{
    block_entity::BlockEntityPlugin,
    connections::ConnectionsPlugin,
    network::{NetworkCorePlugin, Networks},
    testing::world_app,
};
use defaria_core::{
    block_entity::{BlockEntityPart, Value},
    content::{BlockState, Direction, PortRole},
    inventory::ItemStack,
    machine::{MAX_KINDS, SLOT_SIZE, SlotGroup, Tank},
    testing::{temp_folder, test_content},
};

/// The fixture, and mod `test` with an `oven`: a machine facing a way,
/// lit while it works, with power at its back, a tank and slots.
fn content() -> &'static Content {
    static CONTENT: OnceLock<Content> = OnceLock::new();
    CONTENT.get_or_init(|| {
        test_content(&[(
            "blocks/oven.json5",
            r#"{
                properties: {
                    lit: ["false", "true"],
                    facing: { values: ["north", "south", "east", "west"], place: "look" },
                },
                model: "fixture:cube",
                textures: { all: "fixture:machine_side" },
                variants: [{ when: { lit: "true" }, light: [10, 6, 2] }],
                machine: {
                    facing: "facing",
                    ports: [
                        { faces: ["back"], network: "fixture:electric", role: "consume" },
                        { faces: ["left"], network: "fixture:fluid", role: "input" },
                        { faces: ["right"], network: "fixture:item", role: "input", slots: "input" },
                    ],
                    energy: { capacity: 500, max_in: 50 },
                    tanks: { water: { capacity: 2, accepts: ["fixture:water"] } },
                    slots: { input: 2, output: 1 },
                    active_state: { lit: "true" },
                },
            }"#,
        )])
    })
}

fn state(id: &str, values: &[(&str, &str)]) -> BlockState {
    content().block_state(id, values).unwrap()
}

fn oven(facing: &str) -> BlockState {
    state("test:oven", &[("facing", facing)])
}

fn app(folder: Option<&Path>) -> App {
    world_app(content().clone())
        .plugins((
            BlockEntityPlugin,
            ConnectionsPlugin,
            NetworkCorePlugin,
            MachinePlugin,
        ))
        .folder(folder)
        .build()
}

const POS: IVec3 = IVec3::new(3, 50, -5);

fn set(app: &mut App, pos: IVec3, state: BlockState) {
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| assert!(voxels.set(pos, state)))
        .unwrap();
    app.update();
    app.update();
}

fn get(app: &mut App, pos: IVec3) -> BlockState {
    app.world_mut()
        .run_system_once(move |voxels: Voxels| voxels.get(pos).unwrap())
        .unwrap()
}

fn part<P: Component + Clone>(app: &App, pos: IVec3) -> Option<P> {
    let entity = app.world().resource::<BlockEntities>().get(pos)?;
    app.world().get::<P>(entity).cloned()
}

fn edit<P: Component<Mutability = bevy::ecs::component::Mutable>>(
    app: &mut App,
    pos: IVec3,
    change: impl FnOnce(&mut P),
) {
    let entity = app.world().resource::<BlockEntities>().get(pos).unwrap();
    change(&mut app.world_mut().get_mut::<P>(entity).unwrap());
    app.update();
    app.update();
}

fn item(id: &str) -> defaria_core::content::ItemState {
    content().default_item(id).unwrap()
}

/// Placing a machine gives its block entity its parts, from its block.
#[test]
fn placing_a_machine_gives_it_its_parts() {
    let mut app = app(None);
    set(&mut app, POS, oven("north"));
    assert_eq!(
        part::<EnergyBuffer>(&app, POS),
        Some(EnergyBuffer {
            stored: 0,
            capacity: 500,
            max_in: 50,
            max_out: 0,
            generate: 0,
            max_generate: 0,
            uses: 0,
        })
    );
    let tanks = part::<Tanks>(&app, POS).unwrap();
    assert_eq!(tanks.0.len(), 1);
    assert_eq!(tanks.0[0].capacity, 2000);
    let slots = part::<Slots>(&app, POS).unwrap();
    let groups: Vec<(&str, usize)> = slots
        .0
        .iter()
        .map(|g| (g.name.as_str(), g.slots.len()))
        .collect();
    assert_eq!(groups, [("input", 2), ("output", 1)]);
    let ports = part::<Ports>(&app, POS).unwrap();
    let faces: Vec<(Direction, &str, PortRole)> = ports
        .0
        .iter()
        .map(|p| (p.face, p.kind.as_str(), p.role))
        .collect();
    assert_eq!(
        faces,
        [
            (Direction::South, "fixture:electric", PortRole::Consume),
            (Direction::West, "fixture:fluid", PortRole::Input),
            (Direction::East, "fixture:item", PortRole::Input),
        ]
    );
    assert_eq!(part::<MachineActive>(&app, POS), Some(MachineActive(false)));
    // A battery has a buffer but no tanks or slots.
    let battery = IVec3::new(6, 50, -5);
    set(&mut app, battery, state("fixture:battery", &[]));
    assert!(part::<EnergyBuffer>(&app, battery).is_some());
    assert!(part::<Tanks>(&app, battery).is_none());
    assert!(part::<Slots>(&app, battery).is_none());
}

/// What a machine holds survives a restart; its ports are worked out
/// again.
#[test]
fn machines_keep_what_they_hold_through_a_restart() {
    let folder = temp_folder("machines");
    let stone = item("fixture:stone");
    let pickaxe = item("fixture:pickaxe");
    {
        let mut app = app(Some(&folder));
        set(&mut app, POS, oven("east"));
        edit::<EnergyBuffer>(&mut app, POS, |buffer| {
            assert_eq!(buffer.fill(320), 320);
        });
        edit::<Tanks>(&mut app, POS, |tanks| {
            assert_eq!(tanks.0[0].fill("fixture:water", 1500), 1500);
        });
        edit::<Slots>(&mut app, POS, |slots| {
            let input = slots.group_mut("input").unwrap();
            assert_eq!(input.insert(content(), ItemStack::new(stone, 70)), None);
            let output = slots.group_mut("output").unwrap();
            assert_eq!(output.insert(content(), ItemStack::one(pickaxe)), None);
        });
        app.world_mut().write_message(AppExit::Success);
        app.update();
    }
    let app = app(Some(&folder));
    assert_eq!(part::<EnergyBuffer>(&app, POS).unwrap().stored, 320);
    let tanks = part::<Tanks>(&app, POS).unwrap();
    assert_eq!(tanks.total("fixture:water"), 1500);
    let slots = part::<Slots>(&app, POS).unwrap();
    assert_eq!(
        slots.group("input").unwrap().slots,
        [
            Some(ItemStack::new(stone, 50)),
            Some(ItemStack::new(stone, 20))
        ]
    );
    assert_eq!(
        slots.group("output").unwrap().slots,
        [Some(ItemStack::one(pickaxe))]
    );
    assert_eq!(part::<Ports>(&app, POS).unwrap().0[0].face, Direction::West);
}

/// A machine that's working is in its block's `active_state`, and back
/// in the defaults when it stops, keeping its other properties and what
/// it holds.
#[test]
fn working_machines_take_their_active_state() {
    let mut app = app(None);
    set(&mut app, POS, oven("west"));
    edit::<EnergyBuffer>(&mut app, POS, |buffer| {
        buffer.fill(7);
    });
    edit::<MachineActive>(&mut app, POS, |active| active.0 = true);
    assert_eq!(
        get(&mut app, POS),
        state("test:oven", &[("facing", "west"), ("lit", "true")])
    );
    assert_eq!(part::<EnergyBuffer>(&app, POS).unwrap().stored, 7);
    edit::<MachineActive>(&mut app, POS, |active| active.0 = false);
    assert_eq!(get(&mut app, POS), oven("west"));
    // Placed lit, it starts out working.
    let lit = IVec3::new(6, 50, -5);
    set(
        &mut app,
        lit,
        state("test:oven", &[("facing", "west"), ("lit", "true")]),
    );
    assert_eq!(part::<MachineActive>(&app, lit), Some(MachineActive(true)));
}

/// Turning a machine turns its ports, and keeps what it holds.
#[test]
fn ports_turn_with_the_machine() {
    let mut app = app(None);
    set(&mut app, POS, oven("north"));
    edit::<EnergyBuffer>(&mut app, POS, |buffer| {
        buffer.fill(9);
    });
    set(&mut app, POS, oven("south"));
    let ports = part::<Ports>(&app, POS).unwrap();
    assert_eq!(ports.0[0].face, Direction::North, "its back");
    assert_eq!(ports.0[1].face, Direction::East, "its left");
    assert_eq!(part::<EnergyBuffer>(&app, POS).unwrap().stored, 9);
}

/// The fixture's machines that face a way face whoever places them:
/// the opposite of the way they look.
#[test]
fn machines_face_you_as_you_place_them() {
    let content = content();
    let mut checked = 0;
    for block in content
        .blocks
        .iter()
        .filter(|block| block.id.starts_with("fixture:"))
    {
        let Some(placed) = content.default_state(&block.id) else {
            continue;
        };
        let has_facing = content
            .state(placed)
            .values
            .iter()
            .any(|(name, _)| name == "facing");
        if content.machine(placed).is_none() || !has_facing {
            continue;
        }
        for look in [
            Direction::North,
            Direction::South,
            Direction::East,
            Direction::West,
        ] {
            let state = content.placed(placed, Direction::Up, look.normal().as_vec3());
            let facing = content
                .state(state)
                .values
                .iter()
                .find(|(name, _)| name == "facing");
            assert_eq!(
                facing.map(|(_, value)| value.as_str()),
                Some(look.opposite().name()),
                "{} placed looking {}",
                block.id,
                look.name()
            );
        }
        checked += 1;
    }
    assert!(checked > 0);
}

/// Each network lists the machine ports joined to it, with their roles
/// and block entities, and each machine knows the networks on its ports.
#[test]
fn networks_list_their_machine_ports() {
    let mut app = app(None);
    let wire = state("fixture:wire", &[]);
    let pipe = state("fixture:pipe", &[]);
    set(&mut app, POS, oven("north"));
    // A wire to its back, one to its front (no port), a pipe to its left.
    let back = POS + IVec3::Z;
    set(&mut app, back, wire);
    set(&mut app, back + IVec3::Z, wire);
    set(&mut app, POS - IVec3::Z, wire);
    set(&mut app, POS - IVec3::X, pipe);
    let networks = app.world().resource::<Networks>();
    let power = networks.at(back).unwrap();
    let front = networks.at(POS - IVec3::Z).unwrap();
    let fluid = networks.at(POS - IVec3::X).unwrap();
    let entity = app.world().resource::<BlockEntities>().get(POS);
    let index = app.world().resource::<MachinePorts>();
    assert_eq!(
        index.on(power),
        [MachinePortRef {
            pos: POS,
            face: Direction::South,
            role: PortRole::Consume,
            customized: false,
            tank: None,
            slots: None,
            filter: None,
            state: oven("north"),
            entity,
        }]
    );
    assert!(index.on(front).is_empty());
    assert_eq!(index.on(fluid)[0].role, PortRole::Input);
    assert_eq!(index.on(fluid)[0].tank, Some(0));
    let ports = part::<Ports>(&app, POS).unwrap();
    let on: Vec<_> = ports.0.iter().map(|p| p.network).collect();
    assert_eq!(on, [Some(power), Some(fluid), None]);
    // Headless `network` names each port's role.
    let remembered = app.world().resource::<crate::network::RememberedConduits>();
    let line = crate::network::describe(networks, remembered, content(), back, |id, port| {
        index.role(id, port)
    });
    assert!(line.ends_with("ports: 3 50 -5 south (consume)"), "{line}");
    // Breaking the wire takes the port off the network.
    set(&mut app, back, BlockState::AIR);
    let index = app.world().resource::<MachinePorts>();
    let networks = app.world().resource::<Networks>();
    let rest = networks.at(back + IVec3::Z).unwrap();
    assert!(index.on(rest).is_empty());
    assert_eq!(part::<Ports>(&app, POS).unwrap().0[0].network, None);
}

/// How many frames changed the machine ports index.
#[derive(Resource, Default)]
struct IndexChanges(u32);

/// The machine ports index is marked changed when a network's ports are,
/// not for every voxel, or conduit, that changes: item networks look for
/// something to do again whenever it is.
#[test]
fn the_port_index_changes_only_when_the_ports_do() {
    let mut app = app(None);
    app.init_resource::<IndexChanges>().add_systems(
        Update,
        (|index: Res<MachinePorts>, mut changes: ResMut<IndexChanges>| {
            changes.0 += index.is_changed() as u32;
        })
        .after(super::ports::index_ports),
    );
    let changes = |app: &App| app.world().resource::<IndexChanges>().0;
    set(&mut app, POS, oven("north"));
    set(&mut app, POS + IVec3::Z, state("fixture:wire", &[]));
    let before = changes(&app);
    set(
        &mut app,
        POS + IVec3::new(4, 0, 0),
        state("fixture:stone", &[]),
    );
    set(
        &mut app,
        POS + IVec3::new(0, 1, 0),
        state("fixture:stone", &[]),
    );
    // A second wire, which joins the network to nothing more.
    set(&mut app, POS + IVec3::Z * 2, state("fixture:wire", &[]));
    assert_eq!(changes(&app), before);
    // The wire at the machine goes, and its port with it.
    set(&mut app, POS + IVec3::Z, BlockState::AIR);
    assert!(changes(&app) > before);
}

#[test]
fn machine_parts_are_reflected() {
    let mut app = app(None);
    set(&mut app, POS, oven("north"));
    let registry = app.world().resource::<AppTypeRegistry>().read();
    for name in ["EnergyBuffer", "Tanks", "Slots", "Ports", "MachineActive"] {
        let registration = registry
            .get_with_short_type_path(name)
            .unwrap_or_else(|| panic!("{name}"));
        assert!(registration.data::<ReflectComponent>().is_some(), "{name}");
    }
}

#[test]
fn buffers_never_make_or_lose_energy() {
    let mut buffer = EnergyBuffer {
        capacity: 100,
        ..default()
    };
    let mut outside: u64 = 1000;
    for amount in [30, 90, 5, 200, 0] {
        let taken = buffer.fill(amount.min(outside));
        outside -= taken;
        assert_eq!(outside + buffer.stored, 1000);
        let given = buffer.drain(amount / 3);
        outside += given;
        assert_eq!(outside + buffer.stored, 1000);
        assert!(buffer.stored <= buffer.capacity);
    }
    let left = buffer.stored;
    assert_eq!(buffer.drain(1000), left);
    assert_eq!(buffer.stored, 0);
}

#[test]
fn tanks_hold_one_fluid_they_accept() {
    let mut tank = Tank {
        name: "t".into(),
        capacity: 1000,
        accepts: vec!["fixture:water".into(), "fixture:lava".into()],
        ..default()
    };
    assert_eq!(tank.fill("fixture:honey", 10), 0);
    assert_eq!(tank.fill("fixture:water", 700), 700);
    assert_eq!(tank.fill("fixture:lava", 10), 0, "it holds water");
    assert_eq!(tank.fill("fixture:water", 700), 300);
    assert_eq!(tank.drain(400), 400);
    assert_eq!(tank.fluid.as_deref(), Some("fixture:water"));
    assert_eq!(tank.drain(1000), 600);
    assert_eq!(tank.fluid, None);
    assert_eq!(tank.fill("fixture:lava", 10), 10, "empty, it takes lava");
}

/// A group's slots hold as many as its `size`, a unique item still one to
/// a slot; and a machine saved with more in a slot than it now takes keeps
/// it all, taking no more until there's room.
#[test]
fn a_groups_size_is_what_its_slots_hold() {
    let bin = |size: u32| {
        test_content(&[(
            "blocks/bin.json5",
            &format!(
                r#"{{ model: "fixture:cube", textures: {{ all: "fixture:machine_side" }},
                     machine: {{ slots: {{ items: {{ count: 2, size: {size} }} }} }} }}"#
            ),
        )])
    };
    let content = bin(1000);
    let state = content.default_state("test:bin").unwrap();
    let item = |id: &str| content.default_item(id).unwrap();
    let (stone, pickaxe) = (item("fixture:stone"), item("fixture:pickaxe"));
    let mut slots = Slots::new(state, &content).unwrap();
    let group = &mut slots.0[0];
    assert_eq!(group.room_for(&content, &ItemStack::one(stone)), 1000);
    assert_eq!(group.room_for(&content, &ItemStack::one(pickaxe)), 2);
    assert_eq!(group.insert(&content, ItemStack::new(stone, 700)), None);
    let counts = |slots: &Slots| -> Vec<u32> {
        (slots.0[0].slots.iter().flatten())
            .map(|stack| stack.count)
            .collect()
    };
    assert_eq!(counts(&slots), [500, 200]);

    let saved = slots.save(&content);
    let small = bin(20);
    let state = small.default_state("test:bin").unwrap();
    let mut slots = Slots::load(&saved, Slots::VERSION, state, &small).unwrap();
    assert_eq!(counts(&slots), [500, 200]);
    let one = ItemStack::one(stone);
    assert_eq!(slots.0[0].room_for(&small, &one), 0);
    assert_eq!(slots.0[0].insert(&small, one.clone()), Some(one.clone()));
    slots.0[0].take(1, 191);
    assert_eq!(slots.0[0].room_for(&small, &one), 1);
    assert_eq!(slots.0[0].insert(&small, one), None);
    assert_eq!(counts(&slots), [500, 10]);
}

#[test]
fn slots_hold_items_without_losing_any() {
    let content = content();
    let stone = item("fixture:stone");
    let dirt = defaria_core::content::dirt_item();
    let pickaxe = item("fixture:pickaxe");
    let mut group = SlotGroup {
        name: "g".into(),
        slots: vec![None; 3],
        size: SLOT_SIZE,
        ..default()
    };
    assert_eq!(group.room_for(content, &ItemStack::one(stone)), 3 * 50);
    assert_eq!(group.insert(content, ItemStack::new(stone, 72)), None);
    assert_eq!(
        group.insert(content, ItemStack::new(dirt, 50)),
        None,
        "the third slot"
    );
    // Only the second stone slot has room: 28 more.
    assert_eq!(
        group.insert(content, ItemStack::new(stone, 40)),
        Some(ItemStack::new(stone, 12))
    );
    assert_eq!(group.total(), 100 + 50);
    assert_eq!(
        group.insert(content, ItemStack::one(pickaxe)),
        Some(ItemStack::one(pickaxe))
    );
    assert_eq!(group.take(2, 60), Some(ItemStack::new(dirt, 50)));
    assert_eq!(group.slots[2], None);
    assert_eq!(group.take(2, 1), None);
    // A unique item takes a slot of its own.
    assert_eq!(
        group.insert(content, ItemStack::new(pickaxe, 2)),
        Some(ItemStack::one(pickaxe))
    );
    assert_eq!(group.slots[2], Some(ItemStack::one(pickaxe)));
}

#[test]
fn parts_round_trip_through_their_saved_form() {
    let content = content();
    let state = oven("north");
    let mut slots = Slots::new(state, content).unwrap();
    slots
        .group_mut("output")
        .unwrap()
        .insert(content, ItemStack::new(item("fixture:planks"), 3));
    // A unique item's data a script changed comes back too.
    let mut pickaxe = ItemStack::one(item("fixture:pickaxe"));
    pickaxe.data.table = Some([("worn".to_string(), Value::Float(0.5))].into());
    slots.group_mut("output").unwrap().insert(content, pickaxe);
    let saved = slots.save(content);
    assert_eq!(
        Slots::load(&saved, Slots::VERSION, state, content),
        Some(slots)
    );
    let mut tanks = Tanks::new(state, content).unwrap();
    tanks.0[0].fill("fixture:water", 12);
    let saved = tanks.save(content);
    assert_eq!(Tanks::load(&saved, 1, state, content), Some(tanks));
    // A slot with an item that's gone keeps it.
    let saved = Value::Table(
        [(
            "input".to_string(),
            Value::List(vec![Value::Table(
                [
                    ("item".to_string(), Value::Text("fixture:nothing".into())),
                    ("count".to_string(), Value::Int(4)),
                ]
                .into(),
            )]),
        )]
        .into(),
    );
    let loaded = Slots::load(&saved, Slots::VERSION, state, content).unwrap();
    let input = loaded.group("input").unwrap().slots[0].as_ref().unwrap();
    assert_eq!(
        (input.item, input.count),
        (defaria_core::content::ItemState::MISSING, 4)
    );
    assert_eq!(input.data.missing.as_deref(), Some("fixture:nothing"));
    // Ports and the active flag aren't saved, but worked out again.
    const { assert!(!<Ports as BlockEntityPart>::SAVED) };
    const { assert!(!<MachineActive as BlockEntityPart>::SAVED) };
}

/// Breaking a machine spills what its slots held, as dropped items where
/// it was: none are lost.
#[test]
fn a_broken_machine_spills_its_items() {
    use crate::dropped_item::DroppedItem;
    let mut app = app(None);
    set(&mut app, POS, oven("north"));
    let stone = item("fixture:stone");
    edit::<Slots>(&mut app, POS, |slots| {
        let input = slots.group_mut("input").unwrap();
        assert!(input.insert(content(), ItemStack::new(stone, 70)).is_none());
    });
    // Replaced, then broken, in one frame: it spills once.
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            assert!(voxels.set(POS, state("fixture:stone", &[])));
            assert!(voxels.set(POS, BlockState::AIR));
        })
        .unwrap();
    app.update();
    app.update();
    let mut dropped: Vec<(ItemStack, IVec3)> = app
        .world_mut()
        .query::<(&DroppedItem, &Transform)>()
        .iter(app.world())
        .map(|(item, transform)| (item.stack.clone(), transform.translation.floor().as_ivec3()))
        .collect();
    dropped.sort_by_key(|(stack, _)| stack.count);
    assert_eq!(
        dropped,
        [
            (ItemStack::new(stone, 20), POS),
            (ItemStack::new(stone, 50), POS)
        ]
    );
}

#[test]
fn heavy_items_fit_alone_and_old_stacks_can_only_shrink() {
    let content = test_content(&[(
        "items/boulder.json5",
        r#"{name:"Boulder",texture:"fixture:glass",weight:101}"#,
    )]);
    let state = content.default_state("fixture:crate").unwrap();
    let mut slots = Slots::new(state, &content).unwrap();
    let group = &mut slots.0[0];
    let stone = content.default_item("fixture:stone").unwrap();
    let light = content.default_item("fixture:planks").unwrap();
    let boulder = content.default_item("test:boulder").unwrap();
    assert_eq!(group.slot_size(&content, &ItemStack::one(light)), 100);
    assert_eq!(group.slot_size(&content, &ItemStack::one(boulder)), 1);
    assert_eq!(group.insert(&content, ItemStack::new(boulder, 2)), None);
    assert_eq!(group.slots[1], Some(ItemStack::one(boulder)));
    group.slots.fill(Some(ItemStack::new(stone, 64)));
    let saved = slots.save(&content);
    let mut loaded = Slots::load(&saved, Slots::VERSION, state, &content).unwrap();
    assert_eq!(loaded, slots);
    let group = &mut loaded.0[0];
    let one = ItemStack::one(stone);
    assert_eq!(group.insert(&content, one.clone()), Some(one.clone()));
    assert_eq!(group.take(0, 15), Some(ItemStack::new(stone, 15)));
    assert_eq!(group.room_for(&content, &one), 1);
    assert_eq!(group.insert(&content, one), None);
    assert_eq!(group.slots[0], Some(ItemStack::new(stone, 50)));
}

#[test]
fn wrench_settings_follow_the_machine_and_survive_a_restart() {
    use Direction::*;
    use defaria_core::machine::sides::Side;
    let folder = temp_folder("machine-sides");
    let kind = content().network("fixture:item").unwrap();
    let pipe = content().network("fixture:fluid").unwrap();
    let power = content().network("fixture:electric").unwrap();
    let machine = content().machine(oven("north")).unwrap();
    let input = Some((East, PortRole::Input));
    {
        let mut app = app(Some(&folder));
        set(&mut app, POS, oven("north"));
        edit::<Sides>(&mut app, POS, |s| {
            let mut set = |kind, face, source| s.set(machine, Side { kind, face, source });
            assert!(!set(power, South, None));
            assert!(!set(kind, North, Some((East, PortRole::Output))));
            assert!(!set(kind, North, Some((West, PortRole::Input))));
            assert!(set(kind, East, None));
            assert!(set(kind, North, input));
            assert!(set(pipe, North, Some((West, PortRole::Input))));
        });
        set(&mut app, POS, oven("south"));
        edit::<MachineActive>(&mut app, POS, |a| a.0 = true);
        let ports = part::<Ports>(&app, POS).unwrap();
        assert!(ports.get(South, "fixture:item").is_some());
        assert!(ports.get(West, "fixture:item").is_none());
        app.world_mut().write_message(AppExit::Success);
        app.update();
    }
    let mut app = app(Some(&folder));
    let ports = part::<Ports>(&app, POS).unwrap();
    assert_eq!(ports.get(South, "fixture:item").unwrap().source, West);
    assert_eq!(ports.get(South, "fixture:fluid").unwrap().source, East);
    assert_eq!(ports.get(South, "fixture:item").unwrap().slots, Some(0));
    assert_eq!(ports.get(South, "fixture:fluid").unwrap().tank, Some(0));
    assert!(ports.get(North, "fixture:electric").is_some());
    assert!(ports.get(West, "fixture:item").is_none());
    set(&mut app, POS, state("fixture:crate", &[]));
    assert_eq!(part::<Sides>(&app, POS), Some(Sides::default()));
}

#[test]
fn a_new_side_joins_a_pipe_and_changes_role_without_replacing_the_pipe() {
    use Direction::*;
    use defaria_core::machine::sides::Side;
    let mut app = app(None);
    let kind = content().network("fixture:fluid").unwrap();
    let tank = state("fixture:tank", &[]);
    let machine = content().machine(tank).unwrap();
    let pipe = POS + East.normal();
    set(&mut app, POS, tank);
    set(&mut app, pipe, state("fixture:pipe", &[]));
    assert!(!content().joined(get(&mut app, pipe), West));
    for role in [
        Some(PortRole::Input),
        Some(PortRole::Output),
        Some(PortRole::Store),
        None,
    ] {
        edit::<Sides>(&mut app, POS, |s| {
            assert!(s.set(
                machine,
                Side {
                    kind,
                    face: East,
                    source: role.map(|r| (Up, r))
                }
            ));
        });
        let id = app.world().resource::<Networks>().at(pipe).unwrap();
        assert_eq!(content().joined(get(&mut app, pipe), West), role.is_some());
        let ports = app.world().resource::<MachinePorts>().on(id);
        assert_eq!(ports.first().map(|p| p.role), role);
        assert_eq!(
            part::<Ports>(&app, POS)
                .unwrap()
                .get(East, "fixture:fluid")
                .map(|p| p.role),
            role
        );
    }
    assert_eq!(part::<Sides>(&app, POS), Some(Sides::default()));
}

#[test]
fn wrench_settings_do_not_reopen_a_blocked_pipe() {
    use crate::connections::BlockedFaces;
    use defaria_core::machine::sides::Side;
    let mut app = app(None);
    let tank = state("fixture:tank", &[]);
    let pipe = POS + IVec3::X;
    set(&mut app, POS, tank);
    set(&mut app, pipe, state("fixture:pipe", &[]));
    let entity = app.world().resource::<BlockEntities>().get(pipe).unwrap();
    let mut blocked = BlockedFaces::default();
    blocked.toggle(Direction::West);
    app.world_mut().entity_mut(entity).insert(blocked);
    edit::<Sides>(&mut app, POS, |s| {
        assert!(s.set(
            content().machine(tank).unwrap(),
            Side {
                kind: content().network("fixture:fluid").unwrap(),
                face: Direction::East,
                source: Some((Direction::Up, PortRole::Input)),
            }
        ));
    });
    assert!(!content().joined(get(&mut app, pipe), Direction::West));
    app.world_mut().entity_mut(entity).remove::<BlockedFaces>();
    app.update();
    assert!(content().joined(get(&mut app, pipe), Direction::West));
}

#[test]
fn wrench_settings_survive_turns_that_temporarily_match_the_default() {
    use defaria_core::machine::sides::Side;
    let content = test_content(&[(
        "blocks/fixed.json5",
        r#"{
        properties: { facing: ["north", "south"] },
        model: "fixture:cube", textures: { all: "fixture:crate_side" },
        machine: { facing: "facing", slots: { items: 1 },
            ports: [{ faces: ["east"], network: "fixture:item", role: "input" }] }
    }"#,
    )]);
    let north = content.default_state("test:fixed").unwrap();
    let south = content
        .block_state("test:fixed", &[("facing", "south")])
        .unwrap();
    let kind = content.network("fixture:item").unwrap();
    let machine = content.machine(north).unwrap();
    let mut sides = Sides::default();
    assert!(sides.set(
        machine,
        Side {
            kind,
            face: Direction::East,
            source: None
        }
    ));
    let loaded = Sides::load(&sides.save(&content), 1, south, &content).unwrap();
    assert!(loaded.port(machine, kind, Direction::East).is_none());
}

#[test]
fn replacing_a_machine_discards_wrench_settings_before_connecting() {
    use defaria_core::machine::sides::Side;
    let mut app = app(None);
    let crate_ = state("fixture:crate", &[]);
    let tube = POS + IVec3::Y;
    set(&mut app, POS, crate_);
    set(&mut app, tube, state("fixture:tube", &[]));
    edit::<Sides>(&mut app, POS, |s| {
        assert!(s.set(
            content().machine(crate_).unwrap(),
            Side {
                kind: content().network("fixture:item").unwrap(),
                face: Direction::Up,
                source: None,
            }
        ));
    });
    assert!(!content().joined(get(&mut app, tube), Direction::Down));
    let generator = state("fixture:combustion_generator", &[]);
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| assert!(voxels.set(POS, generator)))
        .unwrap();
    app.update();
    assert!(content().joined(get(&mut app, tube), Direction::Down));
}

/// Pins weigh a quarter each, and never count together.
fn with_pins() -> Content {
    test_content(&[(
        "items/pin.json5",
        r#"{ name: "Pin", texture: "fixture:glass", weight: 0.25, unique: true }"#,
    )])
}

fn bin(content: &Content) -> Slots {
    Slots::new(content.default_state("fixture:bin").unwrap(), content).unwrap()
}

fn numbered(item: defaria_core::content::ItemState, number: usize) -> ItemStack {
    let mut stack = ItemStack::one(item);
    let table = [("number".to_owned(), Value::Int(number as i64))];
    stack.data.table = Some(table.into());
    stack
}

/// A group limited by weight takes any number of a kind in one slot, adds
/// slots for more kinds, and stops at the weight and no sooner.
#[test]
fn a_group_limited_by_weight_grows() {
    let content = content();
    let of = |id: &str, count| ItemStack::new(item(id), count);
    let mut slots = bin(content);
    let group = &mut slots.0[0];
    assert!(group.slots.is_empty());
    let stone = of("fixture:stone", 1);
    assert_eq!(group.room_for(content, &stone), 450);
    assert_eq!(group.insert(content, of("fixture:stone", 300)), None);
    assert_eq!(group.insert(content, of("fixture:planks", 50)), None);
    assert_eq!(group.insert(content, of("fixture:stone", 20)), None);
    let expected = [of("fixture:stone", 320), of("fixture:planks", 50)].map(Some);
    assert_eq!(group.slots, expected);
    let weight = group.weight(content);
    let room = group.room_for(content, &stone);
    assert_eq!(room, ((900.0 - weight) / 2.0) as u32);
    // What doesn't fit comes back.
    let left = group.insert(content, of("fixture:stone", 1000));
    assert_eq!(left, Some(of("fixture:stone", 1000 - room)));
    assert!(group.weight(content) <= 900.0);
    assert_eq!(group.room_for(content, &stone), 0);
    let left = group.insert(content, stone.clone());
    assert_eq!(left, Some(stone));
}

/// Taking a slot's items leaves the others where they are, so what's asked
/// for by its slot is what comes out; and what's put back goes where it was.
#[test]
fn a_group_limited_by_weight_keeps_its_places() {
    let content = with_pins();
    let pin = content.default_item("test:pin").unwrap();
    let mut slots = bin(&content);
    let group = &mut slots.0[0];
    for number in 0..4 {
        assert_eq!(group.insert(&content, numbered(pin, number)), None);
    }
    let full = group.clone();
    assert_eq!(group.take(1, 1), Some(numbered(pin, 1)));
    assert_eq!(group.slots[1], None);
    assert_eq!(group.slots[2..], full.slots[2..]);
    // The last ones out take the empty slots before them along.
    assert_eq!(group.take(3, 1), Some(numbered(pin, 3)));
    assert_eq!(group.take(2, 1), Some(numbered(pin, 2)));
    assert_eq!(group.slots, [Some(numbered(pin, 0))]);
    assert_eq!(group.take(2, 1), None);
    for number in [3, 1, 2] {
        group.put_back(number, numbered(pin, number));
    }
    assert_eq!(*group, full);
    // The next goes in the first empty one.
    group.take(1, 1);
    group.insert(&content, numbered(pin, 9));
    assert_eq!(group.slots[1], Some(numbered(pin, 9)));
}

/// However little its items weigh, a group holds only so many kinds; more
/// of those it has still go in.
#[test]
fn a_group_limited_by_weight_holds_so_many_kinds() {
    let content = with_pins();
    let pin = content.default_item("test:pin").unwrap();
    let moss = ItemStack::one(content.default_item("fixture:moss").unwrap());
    let mut slots = bin(&content);
    let group = &mut slots.0[0];
    assert_eq!(group.insert(&content, moss.clone()), None);
    for number in 1..MAX_KINDS {
        assert_eq!(group.insert(&content, numbered(pin, number)), None);
    }
    assert!(group.weight(&content) < 300.0);
    let more = numbered(pin, MAX_KINDS);
    assert_eq!(group.room_for(&content, &more), 0);
    assert_eq!(group.insert(&content, more.clone()), Some(more.clone()));
    assert!(group.room_for(&content, &moss) > 1000);
    assert_eq!(group.insert(&content, moss), None);
    // One out, one in.
    assert!(group.take(500, 1).is_some());
    assert_eq!(group.insert(&content, more), None);
    assert_eq!(group.slots.len(), MAX_KINDS);
}

/// Random insertions and withdrawals make and lose nothing, never go over
/// the weight, and leave no empty slot at the end.
#[test]
fn a_group_limited_by_weight_never_makes_or_loses_items() {
    let content = content();
    let kinds = ["stone", "planks", "glass", "stick", "pickaxe", "moss"]
        .map(|id| item(&format!("fixture:{id}")));
    let mut slots = bin(content);
    let group = &mut slots.0[0];
    let mut outside = [2000u64; 6];
    let mut dice = 7u64;
    let mut roll = |most: u64| {
        dice = dice
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (dice >> 33) % most
    };
    for _ in 0..5000 {
        let which = roll(6) as usize;
        let count = roll(200) as u32 + 1;
        if roll(2) == 0 {
            let stack = ItemStack::new(kinds[which], count);
            let room = group.room_for(content, &stack);
            let left = group.insert(content, stack).map_or(0, |left| left.count);
            assert_eq!(count - left, count.min(room));
            outside[which] = outside[which].wrapping_sub(u64::from(count - left));
        } else if let Some(taken) = group.take(roll(12) as usize, count) {
            let which = kinds.iter().position(|&kind| kind == taken.item).unwrap();
            outside[which] = outside[which].wrapping_add(u64::from(taken.count));
        }
        assert!(group.weight(content) <= 900.01);
        assert!(group.slots.last().is_none_or(Option::is_some));
        for (&kind, &outside) in kinds.iter().zip(&outside) {
            let inside = group.slots.iter().flatten().filter(|s| s.item == kind);
            let inside: u64 = inside.map(|s| u64::from(s.count)).sum();
            assert_eq!(inside.wrapping_add(outside), 2000);
        }
    }
}

/// A crate saved when it had nine slots has all it held once it's limited
/// by weight, each kind in one slot, however much that weighs; and it saves
/// and loads the same from then on.
#[test]
fn a_crate_with_slots_loads_as_one_limited_by_weight() {
    let content = with_pins();
    let pin = content.default_item("test:pin").unwrap();
    let stone = content.default_item("fixture:stone").unwrap();
    let boxed = defaria_core::testing::crate_of(&content, &[ItemStack::new(stone, 3)]);
    let state = content.default_state("fixture:crate").unwrap();
    let mut old = Slots::new(state, &content).unwrap();
    old.0[0].slots = vec![
        Some(ItemStack::new(stone, 100)),
        None,
        Some(numbered(pin, 1)),
        // More than a slot or the crate holds now.
        Some(ItemStack::new(stone, 700)),
        Some(numbered(pin, 1)),
        Some(boxed.clone()),
        Some(boxed.clone()),
        None,
        None,
    ];
    let saved = old.save(&content);
    let state = content.default_state("fixture:bin").unwrap();
    let mut new = Slots::load(&saved, Slots::VERSION, state, &content).unwrap();
    let expected = [
        ItemStack::new(stone, 800),
        numbered(pin, 1),
        numbered(pin, 1),
        boxed.clone(),
        boxed,
    ];
    assert_eq!(new.0[0].slots, expected.map(Some));
    let again = new.save(&content);
    let loaded = Slots::load(&again, Slots::VERSION, state, &content);
    assert_eq!(loaded.as_ref(), Some(&new));
    // Over its limit, nothing goes in until enough has come out.
    let group = &mut new.0[0];
    let one = ItemStack::one(stone);
    assert_eq!(group.room_for(&content, &one), 0);
    assert_eq!(group.take(0, 400), Some(ItemStack::new(stone, 400)));
    assert!(group.room_for(&content, &one) > 0);
}

/// Crates limited by weight go in one another as deep as others do, and
/// weigh what's in them too.
#[test]
fn a_group_limited_by_weight_nests() {
    let content = content();
    let boxed = |stack: ItemStack| defaria_core::testing::crate_of(content, &[stack]);
    let one = boxed(ItemStack::new(item("fixture:stone"), 100));
    let two = boxed(one.clone());
    let mut slots = bin(content);
    let group = &mut slots.0[0];
    assert_eq!(group.slot_size(content, &two), 1);
    let each = one.weight_each(content);
    assert!(each > 200.0);
    let fit = (900.0 / each) as u32;
    assert_eq!(group.room_for(content, &one), fit);
    assert_eq!(group.insert(content, two), None);
    assert_eq!(group.insert(content, boxed(one.clone())), None);
    assert_eq!(group.slots.len(), 2);
    let three = boxed(boxed(one));
    assert_eq!(group.room_for(content, &three), 0);
}
