use super::*;
use crate::content::{Joins, fixture, test_mod};

fn network(content: &Content, id: &str) -> usize {
    content.network(id).unwrap()
}

/// Faces of the ports of `state` on network kind `kind`, in order.
fn port_faces(content: &Content, state: BlockState, kind: &str) -> Vec<Direction> {
    let kind = network(content, kind);
    content
        .machine(state)
        .unwrap()
        .ports
        .iter()
        .filter(|port| port.network == kind)
        .map(|port| port.face)
        .collect()
}

#[test]
fn base_machines_have_their_ports_and_stores() {
    let content = fixture();
    let battery = content.default_state("fixture:battery").unwrap();
    let machine = content.machine(battery).unwrap();
    assert_eq!(
        port_faces(content, battery, "fixture:electric"),
        [Direction::North, Direction::South]
    );
    assert!(machine.ports.iter().all(|p| p.role == PortRole::Store));
    assert_eq!(
        machine.energy,
        Some(EnergySpec {
            capacity: 100_000,
            max_in: 1000,
            max_out: 1000,
            generate: 0,
            max_generate: 0,
            uses: 0,
        })
    );
    assert!(content.block_of(battery).has_block_entity());

    let tank = content.default_state("fixture:tank").unwrap();
    let machine = content.machine(tank).unwrap();
    assert_eq!(
        port_faces(content, tank, "fixture:fluid"),
        [Direction::Up, Direction::Down]
    );
    assert_eq!(
        machine.tanks,
        [TankSpec {
            name: "fluid".into(),
            capacity: 16 * FULL_FLUID as u64,
            accepts: vec!["fixture:lava".into(), "fixture:water".into()],
            label: None,
        }]
    );
    assert!(machine.ports.iter().all(|p| p.tank == Some(0)));

    let crate_ = content.default_state("fixture:crate").unwrap();
    let machine = content.machine(crate_).unwrap();
    assert_eq!(
        machine.slots,
        [SlotGroupSpec {
            name: "items".into(),
            count: 9,
            size: 100,
            max_weight: None,
            label: None,
            nesting: 2,
            loaded: true,
            plain: false,
            storage: false,
        }]
    );
    let roles: Vec<_> = machine.ports.iter().map(|p| (p.face, p.role)).collect();
    assert_eq!(
        roles,
        [
            (Direction::Up, PortRole::Input),
            (Direction::Down, PortRole::Output)
        ]
    );
    // A casing is just a block.
    let casing = content.default_state("fixture:machine_casing").unwrap();
    assert!(content.machine(casing).is_none());
    assert!(!content.block_of(casing).has_block_entity());
}

#[test]
fn relative_faces_follow_facing() {
    let content = fixture();
    let battery = |facing| {
        content
            .block_state("fixture:battery", &[("facing", facing)])
            .unwrap()
    };
    for (facing, faces) in [
        ("north", [Direction::North, Direction::South]),
        ("south", [Direction::South, Direction::North]),
        ("east", [Direction::East, Direction::West]),
        ("west", [Direction::West, Direction::East]),
    ] {
        assert_eq!(
            port_faces(content, battery(facing), "fixture:electric"),
            faces,
            "{facing}"
        );
    }
    use Direction::*;
    for (facing, left) in [
        (North, West),
        (West, South),
        (South, East),
        (East, North),
        (Up, West),
        (Down, West),
    ] {
        assert_eq!(resolve_face(PortFace::Left, Some(facing)), Some(left));
        assert_eq!(
            resolve_face(PortFace::Right, Some(facing)),
            Some(left.opposite())
        );
        assert_eq!(
            resolve_face(PortFace::Back, Some(facing)),
            Some(facing.opposite())
        );
    }
    assert_eq!(resolve_face(PortFace::Front, None), None);
}

/// A machine whose `rotate` turns it: absolute port faces turn with it.
const TURNED: &str = r#"{
    model: "quad",
    textures: { all: "a" },
    properties: { axis: ["z", "x", "y"] },
    variants: [
        { when: { axis: "x" }, rotate: [0, 90, 0] },
        { when: { axis: "y" }, rotate: [90, 0, 0] },
    ],
    machine: {
        ports: [{ faces: ["north"], network: "power", role: "consume" }],
        energy: { capacity: 10 },
    },
}"#;

const POWER: (&str, &str) = (
    "networks/power.json5",
    r#"{ name: "Power", solver: "energy" }"#,
);

#[test]
fn ports_turn_with_rotate() {
    let content = test_mod(&[POWER, ("blocks/m.json5", TURNED)]);
    assert!(content.errors.is_empty(), "{:?}", content.errors);
    let state = |axis| content.block_state("test:m", &[("axis", axis)]).unwrap();
    // About Y, north goes to west, as the model's faces do; about X, north
    // goes down.
    assert_eq!(
        port_faces(&content, state("z"), "test:power"),
        [Direction::North]
    );
    assert_eq!(
        port_faces(&content, state("x"), "test:power"),
        [Direction::West]
    );
    assert_eq!(
        port_faces(&content, state("y"), "test:power"),
        [Direction::Up]
    );
    let kind = network(&content, "test:power");
    assert!(content.has_port(state("x"), kind, Direction::West));
    assert!(!content.has_port(state("x"), kind, Direction::North));
}

#[test]
fn conduits_join_only_port_faces_of_their_kind() {
    let content = fixture();
    let battery = content.default_state("fixture:battery").unwrap();
    let wire = content.default_state("fixture:wire").unwrap();
    let pipe = content.default_state("fixture:pipe").unwrap();
    let joins = |state| content.joins(state).unwrap();
    assert!(content.accepts(battery, joins(wire), Direction::North));
    assert!(content.accepts(battery, joins(wire), Direction::South));
    assert!(!content.accepts(battery, joins(wire), Direction::East));
    assert!(!content.accepts(battery, joins(wire), Direction::Up));
    assert!(!content.accepts(battery, joins(pipe), Direction::North));
    // A wire north of the battery joins it on its south side.
    let state = content.connected(wire, |side| {
        Some(if side == Direction::South {
            battery
        } else {
            BlockState::AIR
        })
    });
    assert!(content.joined(state, Direction::South));
    let state = content.connected(wire, |side| {
        Some(if side == Direction::West {
            battery
        } else {
            BlockState::AIR
        })
    });
    assert!(!content.joined(state, Direction::West));
    // The machine itself doesn't connect: it has no connection properties.
    assert!(!content.connects(battery));
    assert!(!content.accepts(battery, Joins::Rule("fixture:anything"), Direction::North));
}

#[test]
fn numbers_come_from_materials() {
    let content = test_mod(&[
        POWER,
        (
            "materials/copper.json5",
            r##"{ tags: ["metal"], palette: ["#000000", "#ffffff"], hardness: 1, weight: 1, stats: { conductivity: 1 } }"##,
        ),
        (
            "materials/iron.json5",
            r##"{ tags: ["metal"], palette: ["#000000", "#ffffff"], hardness: 1, weight: 1, stats: { conductivity: 0.25 } }"##,
        ),
        (
            "blocks/cell.json5",
            r##"{
                model: "quad",
                textures: { all: "a" },
                properties: { metal: { materials: "#metal" } },
                machine: {
                    energy: {
                        capacity: { base: 1000, stat: "conductivity", materials: { metal: 1 } },
                        max_in: 5,
                    },
                    tanks: { t: { capacity: { base: 2, stat: "conductivity", materials: { metal: 1 } } } },
                },
            }"##,
        ),
    ]);
    assert!(content.errors.is_empty(), "{:?}", content.errors);
    let cell = |metal| {
        content
            .machine(
                content
                    .block_state("test:cell", &[("metal", metal)])
                    .unwrap(),
            )
            .unwrap()
            .clone()
    };
    let copper = cell("test:copper");
    assert_eq!(
        copper.energy,
        Some(EnergySpec {
            capacity: 1000,
            max_in: 5,
            max_out: 0,
            generate: 0,
            max_generate: 0,
            uses: 0,
        })
    );
    assert_eq!(copper.tanks[0].capacity, 2000);
    let iron = cell("test:iron");
    assert_eq!(iron.energy.unwrap().capacity, 250);
    assert_eq!(iron.tanks[0].capacity, 500);
}

#[test]
fn active_state_names_the_working_and_idle_states() {
    let content = test_mod(&[
        POWER,
        (
            "blocks/oven.json5",
            r#"{
                model: "quad",
                textures: { all: "a" },
                properties: {
                    lit: ["false", "true"],
                    facing: ["north", "south", "east", "west"],
                },
                machine: {
                    facing: "facing",
                    ports: [{ faces: ["back"], network: "power", role: "consume" }],
                    energy: { capacity: 10, max_in: 1 },
                    active_state: { lit: "true" },
                },
            }"#,
        ),
        (
            "blocks/box.json5",
            r#"{ model: "quad", textures: { all: "a" }, machine: { slots: { a: 1 } } }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{:?}", content.errors);
    let oven = |lit, facing| {
        content
            .block_state("test:oven", &[("lit", lit), ("facing", facing)])
            .unwrap()
    };
    for state in [oven("false", "east"), oven("true", "east")] {
        let machine = content.machine(state).unwrap();
        assert_eq!(machine.active, oven("true", "east"));
        assert_eq!(machine.idle, oven("false", "east"));
        assert_eq!(machine.state(true), oven("true", "east"));
        assert_eq!(port_faces(&content, state, "test:power"), [Direction::West]);
    }
    // Without `active_state`, both are itself.
    let block = content.default_state("test:box").unwrap();
    let machine = content.machine(block).unwrap();
    assert_eq!((machine.active, machine.idle), (block, block));
    assert!(machine.ports.is_empty());
}

#[test]
fn machine_mistakes_are_reported() {
    let fluid_net = (
        "networks/pipes.json5",
        r#"{ name: "Pipes", solver: "fluid" }"#,
    );
    let items_net = (
        "networks/tubes.json5",
        r#"{ name: "Tubes", solver: "item" }"#,
    );
    let water = (
        "blocks/water.json5",
        r##"{ textures: { all: "a" }, fluid: { rate: 10, speed: 10, fall: 1, film: 0.06, ripple: 0.01, move_speed: 0.5, view: { color: "#203060", distance: 12 } } }"##,
    );
    for (machine, error) in [
        (r#"{ irrigation: "sprinkler" }"#, "needs exactly one tank"),
        (
            r#"{ irrigation: "soil", tanks: { a: { capacity: 1 }, b: { capacity: 1 } } }"#,
            "needs exactly one tank",
        ),
        (
            r#"{ ports: [{ faces: ["up"], network: "pipes", role: "store", tank: "out" }], tanks: { in: { capacity: 1 } } }"#,
            "names tank `out`",
        ),
        (
            r#"{ ports: [{ faces: ["up"], network: "steam", role: "store" }] }"#,
            "no network kind `test:steam`",
        ),
        (
            r#"{ ports: [{ faces: ["up"], network: "power", role: "input" }], energy: { capacity: 1 } }"#,
            "not `input`",
        ),
        (
            r#"{ ports: [{ faces: ["up"], network: "pipes", role: "consume" }], tanks: { a: { capacity: 1 } } }"#,
            "not `consume`",
        ),
        (
            r#"{ ports: [{ faces: ["up"], network: "power", role: "consume" }] }"#,
            "needs the machine's `energy`",
        ),
        (
            r#"{ ports: [{ faces: ["up"], network: "pipes", role: "store" }] }"#,
            "has no tanks",
        ),
        (
            r#"{ ports: [{ faces: ["up"], network: "pipes", role: "store" }], tanks: { a: { capacity: 1 }, b: { capacity: 1 } } }"#,
            "say which with `tank`",
        ),
        (
            r#"{ ports: [{ faces: ["up"], network: "tubes", role: "input", slots: "x" }], slots: { a: 1 } }"#,
            "names slot group `x`",
        ),
        (
            r#"{ ports: [{ faces: ["up"], network: "tubes", role: "input", tank: "a" }], tanks: { a: { capacity: 1 } }, slots: { s: 1 } }"#,
            "only a port on a fluid network has a `tank`",
        ),
        (
            r#"{ ports: [{ faces: ["front"], network: "power", role: "consume" }], energy: { capacity: 1 } }"#,
            "need the machine's `facing`",
        ),
        (
            r#"{ ports: [{ faces: ["up", "up"], network: "power", role: "consume" }], energy: { capacity: 1 } }"#,
            "two ports",
        ),
        (
            r#"{ ports: [{ faces: [], network: "power", role: "consume" }], energy: { capacity: 1 } }"#,
            "`faces` is empty",
        ),
        (
            r#"{ ports: [{ faces: ["sideways"], network: "power", role: "consume" }] }"#,
            "sideways",
        ),
        (r#"{ slots: { a: 0 } }"#, "has 0 slots"),
        (
            r#"{ active_state: { lit: "true" } }"#,
            "`lit`, which isn't a property",
        ),
        (r#"{ active_state: { mode: "on" } }"#, "`mode` to `on`"),
        (
            r#"{ active_state: { mode: "off" } }"#,
            "`mode` to `off`, its default",
        ),
        (r#"{ energy: { capacity: -5 } }"#, "at least 0"),
        (
            r#"{ tanks: { a: { capacity: 1, accepts: ["a_block"] } } }"#,
            "machine tank `a` accepts: `test:a_block` isn't a fluid",
        ),
        (
            r#"{ tanks: { a: { capacity: 1, accepts: ["gone"] } } }"#,
            "`test:gone` isn't a fluid",
        ),
        (
            r##"{ tanks: { a: { capacity: 1, accepts: "#liquid" } } }"##,
            "no fluid has tag `liquid`",
        ),
        (
            r#"{ slots: { input: { count: 1, storage: true }, output: 1 }, recipes: "x" }"#,
            "slot group `input` is `storage`",
        ),
        (
            r#"{ slots: { input: 1, output: 1 }, recipes: { tags: "x", power: 5 } }"#,
            "`recipes.power` needs its `energy`",
        ),
        (
            r#"{ slots: { input: 1, output: 1 }, recipes: { tags: "x", ahead: 2 } }"#,
            "`recipes.ahead` needs `choose: true`",
        ),
        (
            r#"{ slots: { input: 1, output: 1 }, recipes: { tags: "x", choose: true, ahead: 0 } }"#,
            "`recipes.ahead` is 0",
        ),
        (r#"{ slots: { a: 1 }, nesting: 0 }"#, "nesting"),
        (r#"{ slots: { a: 1 }, nesting: 4 }"#, "nesting"),
        (r#"{ energy: { capacity: 1 }, nesting: 1 }"#, "nesting"),
    ] {
        let block = format!(
            r#"{{ model: "quad", textures: {{ all: "a" }}, properties: {{ mode: ["off", "idle"] }}, machine: {machine} }}"#
        );
        let content = test_mod(&[
            POWER,
            fluid_net,
            items_net,
            water,
            (
                "blocks/a_block.json5",
                r#"{ model: "quad", textures: { all: "a" } }"#,
            ),
            ("blocks/thing.json5", &block),
        ]);
        assert!(
            content
                .errors
                .iter()
                .any(|e| e.contains("thing.json5") && e.contains(error)),
            "{machine}: {:?}",
            content.errors
        );
    }
    // `facing` must name sides.
    let content = test_mod(&[
        POWER,
        (
            "blocks/thing.json5",
            r#"{ model: "quad", textures: { all: "a" }, properties: { facing: ["in", "out"] },
                 machine: { facing: "facing", ports: [{ faces: ["front"], network: "power", role: "consume" }], energy: { capacity: 1 } } }"#,
        ),
    ]);
    assert!(
        content.errors.iter().any(|e| e.contains("value `in`")),
        "{:?}",
        content.errors
    );
    // A fluid from a file after the machine's is fine.
    let content = test_mod(&[
        (
            "blocks/a_tank.json5",
            r#"{ model: "quad", textures: { all: "a" }, machine: { tanks: { a: { capacity: 1, accepts: ["water"] } } } }"#,
        ),
        water,
    ]);
    assert!(content.errors.is_empty(), "{:?}", content.errors);
}

#[test]
fn roles_say_which_way_things_go() {
    use PortRole::*;
    for (role, gives, takes) in [
        (Produce, true, false),
        (Consume, false, true),
        (Store, true, true),
        (Input, false, true),
        (Output, true, false),
    ] {
        assert_eq!((role.gives(), role.takes()), (gives, takes), "{role:?}");
    }
    assert!(Store.fits(Solver::Energy) && Store.fits(Solver::Fluid) && Store.fits(Solver::Item));
    assert!(!Produce.fits(Solver::Item) && !Input.fits(Solver::Energy));
}

/// A pump, an outlet and a gauge are named on the machine, each with its
/// tank; a property called `level` or `fluid`, or a stat called
/// `pump_rate`, does nothing by itself.
#[test]
fn pumps_outlets_and_gauges_are_named() {
    let content = test_mod(&[(
        "blocks/well.json5",
        r#"{ model: "quad", textures: { all: "a" },
             properties: { way: ["north", "south"], fill: ["0", "1", "2"], level: ["0", "1"] },
             stats: { pump_rate: 5 },
             machine: {
               facing: "way",
               tanks: { a: { capacity: 1 }, b: { capacity: 2 } },
               pump: { rate: 2, tank: "b" },
               outlet: { rate: 0.5, tank: "a" },
               gauge: { tank: "b", level: "fill" },
             } }"#,
    )]);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let well = content.block("test:well").unwrap();
    let south = well.state(&[("way", "south")]).unwrap();
    let machine = content.machine(south).unwrap();
    assert_eq!(machine.front, Some(Direction::South));
    assert_eq!(
        machine.pump,
        Some(Pump {
            mover: FluidMover { rate: 2.0, tank: 1 },
            reach: 8
        })
    );
    assert_eq!(machine.outlet, Some(FluidMover { rate: 0.5, tank: 0 }));
    let fill = well.properties.iter().position(|p| p.name == "fill");
    assert_eq!(
        machine.gauge,
        Some(Gauge {
            tank: 1,
            level: fill,
            fluid: None
        })
    );
    // Its `level` property and `pump_rate` stat are only a property and a
    // stat.
    let plain = test_mod(&[(
        "blocks/barrel.json5",
        r#"{ model: "quad", textures: { all: "a" }, properties: { level: ["0", "1"], facing: ["north", "south"] },
             stats: { pump_rate: 1 }, machine: { tanks: { a: { capacity: 1 } } } }"#,
    )]);
    let barrel = plain.default_state("test:barrel").unwrap();
    let machine = plain.machine(barrel).unwrap();
    assert_eq!(
        (machine.pump, machine.gauge, machine.front),
        (None, None, None)
    );
}

/// Every mistake in a pump, an outlet, a gauge or `facing` is an error
/// naming it.
#[test]
fn behaviour_mistakes_are_reported() {
    for (machine, error) in [
        (
            r#"{ drill: { blocks: "thing", radius: 3, depth: 10, energy: 1 } }"#,
            "radius of 0 to 2",
        ),
        (
            r#"{ drill: { blocks: "thing", radius: 1, depth: 33, energy: 1 } }"#,
            "depth of 1 to 32",
        ),
        (
            r#"{ slots: { a: 1 }, drill: { blocks: "thing", radius: 0, depth: 2, energy: 1 } }"#,
            "needs an energy buffer",
        ),
        (
            r#"{ energy: { capacity: 2 }, slots: { a: 1 }, drill: { blocks: "thing", radius: 0, depth: 2, energy: 0 } }"#,
            "positive energy cost",
        ),
        (
            r#"{ energy: { capacity: 2 }, slots: { a: 1 }, drill: { blocks: "thing", radius: 0, depth: 1, energy: 3 } }"#,
            "`drill.energy` exceeds",
        ),
        (
            r#"{ energy: { capacity: 2 }, slots: { a: 1 }, drill: { blocks: "thing", radius: 0, depth: 1, energy: 1, slots: "missing" } }"#,
            "machine `drill`",
        ),
        (
            r#"{ tanks: { a: { capacity: 1 } }, pump: { rate: 1 } }"#,
            "needs its `facing`",
        ),
        (
            r#"{ facing: "way", tanks: { a: { capacity: 1 } }, pump: { rate: 0 } }"#,
            "`pump.rate` is 0",
        ),
        (
            r#"{ facing: "way", tanks: { a: { capacity: 1 } }, pump: { rate: 1, reach: 33 } }"#,
            "`pump.reach` is 33; it must be at most 32",
        ),
        (
            r#"{ slots: { a: { count: 1, size: 0 } } }"#,
            "slots of `size` 0; give it 1 to 10000",
        ),
        (
            r#"{ slots: { a: { count: 1, size: 10001 } } }"#,
            "slots of `size` 10001",
        ),
        (r#"{ slots: { a: { count: 0 } } }"#, "has 0 slots"),
        (
            r#"{ slots: { a: {} } }"#,
            "needs a `count` of slots or a `max_weight`",
        ),
        (
            r#"{ slots: { a: { max_weight: 0 } } }"#,
            "`max_weight` of 0; give it 1 to 10000",
        ),
        (
            r#"{ slots: { a: { max_weight: 10001 } } }"#,
            "`max_weight` of 10001",
        ),
        (
            r#"{ slots: { a: { max_weight: 10, count: 2 } } }"#,
            "leave out `count` and `size`",
        ),
        (
            r#"{ slots: { a: { max_weight: 10, size: 2 } } }"#,
            "leave out `count` and `size`",
        ),
        (
            r#"{ slots: { fuel: { max_weight: 10 } }, energy: { capacity: 100 }, burns: { stat: "fuel", power: 100 } }"#,
            "its recipes or fuel use it",
        ),
        (
            r#"{ slots: { input: { max_weight: 10 }, output: 1 }, recipes: "a" }"#,
            "its recipes or fuel use it",
        ),
        (
            r#"{ slots: { input: 1 }, recipes: { tags: "a", speed: 0 } }"#,
            "`recipes.speed` is 0; it must be over 0",
        ),
        (
            r#"{ slots: { input: 1 }, recipes: { tags: "a", energy: -1 } }"#,
            "`recipes.energy` is -1; it must be at least 0",
        ),
        (
            r#"{ facing: "way", tanks: { a: { capacity: 1 }, b: { capacity: 1 } }, outlet: { rate: 1 } }"#,
            "machine `outlet`",
        ),
        (
            r#"{ facing: "nowhere", tanks: { a: { capacity: 1 } } }"#,
            "`facing` names `nowhere`",
        ),
        (
            r#"{ facing: "fill", tanks: { a: { capacity: 1 } } }"#,
            "isn't a side",
        ),
        (
            r#"{ tanks: { a: { capacity: 1 } }, gauge: { level: "way" } }"#,
            "isn't a number",
        ),
        (
            r#"{ tanks: { a: { capacity: 1 } }, gauge: { fluid: "nothing" } }"#,
            "`gauge.fluid` names `nothing`",
        ),
        (
            r#"{ tanks: { a: { capacity: 1 } }, gauge: { fluid: "way" } }"#,
            "`gauge.fluid`: `way` isn't a property of `fluids`",
        ),
        (
            r#"{ tanks: { a: { capacity: 1 } }, gauge: {} }"#,
            "`gauge` sets nothing",
        ),
        (r#"{ gauge: { level: "fill" } }"#, "machine `gauge`"),
    ] {
        let block = format!(
            r#"{{ model: "quad", textures: {{ all: "a" }},
                 properties: {{ way: ["north", "south"], fill: ["0", "1"] }}, machine: {machine} }}"#
        );
        let content = test_mod(&[("blocks/thing.json5", &block)]);
        assert!(
            content.errors.iter().any(|e| e.contains(error)),
            "{machine}: {:#?}",
            content.errors
        );
    }
}

/// A slot group and a tank are called their names in title case, or what
/// their `label` says.
#[test]
fn a_machines_parts_can_be_labelled() {
    let content = test_mod(&[(
        "blocks/vat.json5",
        r#"{ model: "quad", textures: { all: "a" }, machine: {
             slots: { a: 1, seed_bed: { count: 2 }, z: { count: 1, label: "Off cuts" } },
             tanks: { waste_water: { capacity: 1 }, x: { capacity: 1, label: "Clean Water" } },
           } }"#,
    )]);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let vat = content.default_state("test:vat").unwrap();
    let machine = content.machine(vat).unwrap();
    let slots: Vec<_> = machine.slots.iter().map(|g| g.display_name()).collect();
    let tanks: Vec<_> = machine.tanks.iter().map(|t| t.display_name()).collect();
    assert_eq!(slots, ["A", "Seed bed", "Off cuts"]);
    assert_eq!(tanks, ["Waste water", "Clean Water"]);
}

/// Something to burn, for a second.
const TWIG: (&str, &str) = (
    "items/twig.json5",
    r#"{ texture: "a", stats: { fuel: 1 } }"#,
);

/// A machine whose slots hold more of an item than a recipe takes of it at
/// once can run it, and one whose hold less can't; nor can one whose
/// buffer a tick of its `energy` and `speed` is too much for.
#[test]
fn a_machines_numbers_are_checked_against_its_recipes() {
    for (machine, error) in [
        (
            r#"{ slots: { input: { count: 1, size: 20 }, output: 1 }, energy: { capacity: 5, max_in: 1 }, PORT, recipes: "press" }"#,
            None,
        ),
        (
            r#"{ slots: { input: { count: 1, size: 19 }, output: 1 }, energy: { capacity: 5, max_in: 1 }, PORT, recipes: "press" }"#,
            Some("slot"),
        ),
        (
            r#"{ slots: { input: 1, output: { count: 1, size: 2 } }, energy: { capacity: 5, max_in: 1 }, PORT, recipes: "press" }"#,
            Some("slot"),
        ),
        (
            r#"{ slots: { input: 1, output: 1 }, energy: { capacity: 5, max_in: 1 }, PORT, recipes: { tags: "press", speed: 2 } }"#,
            Some("tick"),
        ),
        (
            r#"{ slots: { input: 1, output: 1 }, energy: { capacity: 5, max_in: 1 }, PORT, recipes: { tags: "press", speed: 2, energy: 0.5 } }"#,
            None,
        ),
        (
            r#"{ slots: { input: 1, output: 1 }, energy: { capacity: 5, max_in: 1 }, PORT, recipes: { tags: "press", energy: 2 } }"#,
            Some("tick"),
        ),
        // One that uses none needs no buffer.
        (
            r#"{ slots: { input: 1, output: 1 }, recipes: { tags: "press", energy: 0 } }"#,
            None,
        ),
    ] {
        let port = r#"ports: [{ faces: ["up"], network: "wire", role: "consume" }]"#;
        let block = format!(
            r#"{{ model: "quad", textures: {{ all: "a" }}, machine: {} }}"#,
            machine.replace("PORT", port)
        );
        let content = test_mod(&[
            ("blocks/press.json5", &block),
            (
                "networks/wire.json5",
                r#"{ name: "Wire", solver: "energy" }"#,
            ),
            TWIG,
            (
                "recipes/press.json5",
                r#"{ tags: "press", inputs: [{ item: "twig", count: 20 }, { energy: 100 }],
                     outputs: [{ item: "press", count: 3 }], time: 1 }"#,
            ),
        ]);
        match error {
            None => assert!(
                content.errors.is_empty(),
                "{machine}: {:#?}",
                content.errors
            ),
            Some(error) => assert!(
                content.errors.iter().any(|e| e.contains(error)),
                "{machine}: {:#?}",
                content.errors
            ),
        }
    }
}

/// A machine's `burns` names the stat it burns by and its slot group (its
/// only one unless it says), and needs an energy buffer holding at least a
/// network tick of its power.
#[test]
fn a_burning_machine_names_its_fuel_and_power() {
    let block = |machine: &str| {
        format!(r#"{{ model: "quad", textures: {{ all: "a" }}, machine: {machine} }}"#)
    };
    let content = test_mod(&[
        (
            "blocks/hearth.json5",
            &block(
                r#"{ slots: { coal: 2, fuel: 1 }, energy: { capacity: 100 }, burns: { stat: "fuel", slots: "fuel", power: 2000 } }"#,
            ),
        ),
        TWIG,
    ]);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let machine = content
        .machine(content.default_state("test:hearth").unwrap())
        .unwrap();
    assert_eq!(
        machine.burns,
        Some(Burns {
            heat_stat: None,
            stat: "fuel".into(),
            slots: 1,
            power: 2000
        })
    );
    for (machine, error) in [
        (
            r#"{ slots: { fuel: 1 }, burns: { stat: "fuel", power: 10 } }"#,
            "`burns` needs its `energy`",
        ),
        (
            r#"{ slots: { fuel: 1 }, energy: { capacity: 100 }, burns: { stat: "fuel", power: 0 } }"#,
            "`burns.power` is 0; it must be at least 20",
        ),
        (
            r#"{ slots: { coal: 1, fuel: 1 }, energy: { capacity: 100 }, burns: { stat: "fuel", power: 20 } }"#,
            "machine `burns` ",
        ),
        (
            r#"{ slots: { fuel: 1 }, energy: { capacity: 100 }, burns: { stat: "fuel", slots: "coal", power: 20 } }"#,
            "machine `burns` ",
        ),
        (
            r#"{ slots: { input: 1, output: 1 }, energy: { capacity: 100 }, burns: { stat: "fuel", slots: "input", power: 20 }, recipes: "smelting" }"#,
            "which its recipes take from or put in",
        ),
        (
            r#"{ slots: { input: 1, output: 1 }, energy: { capacity: 100 }, burns: { stat: "fuel", slots: "output", power: 20 }, recipes: "smelting" }"#,
            "which its recipes take from or put in",
        ),
        (
            r#"{ slots: { fuel: 1 }, energy: { capacity: 99 }, burns: { stat: "fuel", power: 1981 } }"#,
            "holds less than a network tick of its `burns.power` (100)",
        ),
        (
            r#"{ slots: { fuel: 1 }, energy: { capacity: 100 }, burns: { stat: "feul", power: 20 } }"#,
            "`burns.stat` names `feul`, a stat no item has",
        ),
        (
            r#"{ slots: { fuel: 1 }, energy: { capacity: 100 }, burns: { stat: "weight", power: 20 } }"#,
            "`burns.stat` is `weight`, which every item has",
        ),
    ] {
        let content = test_mod(&[("blocks/thing.json5", &block(machine)), TWIG]);
        assert!(
            content.errors.iter().any(|e| e.contains(error)),
            "{machine}: {:#?}",
            content.errors
        );
    }
}

#[test]
fn drilling_only_collects_plain_blocks_and_uses_the_hand_mined_variant() {
    let load = |extra: &str| {
        let rig = format!(
            r#"{{
            model: "quad", textures: {{ all: "a" }},
            machine: {{
                energy: {{ capacity: 10 }}, slots: {{ output: 1 }},
                drill: {{ blocks: ["sealed", "scripted", "chest", "custom", "other"{extra}],
                          radius: 0, depth: 1, energy: 1 }}
            }}
        }}"#
        );
        test_mod(&[
            ("blocks/rig.json5", &rig),
            (
                "blocks/other.json5",
                r#"{ model: "quad", textures: { all: "a" }, item: false }"#,
            ),
            ("items/alias.json5", r#"{ texture: "a", block: "other" }"#),
            ("items/other.json5", r#"{ texture: "a", block: "other" }"#),
            (
                "blocks/sealed.json5",
                r#"{ model: "quad", textures: { all: "a" }, mineable: false }"#,
            ),
            (
                "blocks/scripted.json5",
                r#"{ model: "quad", textures: { all: "a" }, script: "s" }"#,
            ),
            ("scripts/s.luau", "return {}"),
            (
                "blocks/chest.json5",
                r#"{ model: "quad", textures: { all: "a" }, machine: { slots: { items: 1 } } }"#,
            ),
            (
                "blocks/custom.json5",
                r#"{ model: "quad", textures: { all: "a" }, drops: [] }"#,
            ),
            (
                "blocks/plain.json5",
                r#"{ model: "quad", textures: { all: "a" }, item: false }"#,
            ),
            (
                "items/plain.json5",
                r#"{ texture: "a", block: "plain", properties: { grade: ["raw", "refined"] } }"#,
            ),
        ])
    };
    let content = load(r#", "plain""#);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let rig = content.default_state("test:rig").unwrap();
    let plain = content.default_state("test:plain").unwrap();
    let drill = content.machine(rig).unwrap().drill.as_ref().unwrap();
    assert_eq!(drill.targets.len(), 1);
    assert_eq!(
        drill.targets[&plain],
        crate::game_mode::item_for_block(&content, plain).unwrap()
    );

    let other = content.default_state("test:other").unwrap();
    assert_eq!(
        crate::game_mode::item_for_block(&content, other),
        content.default_item("test:alias")
    );
    assert!(!drill.targets.contains_key(&other));

    let invalid = load("");
    assert!(
        invalid
            .errors
            .iter()
            .any(|error| error.contains("matches no mineable")),
        "{:#?}",
        invalid.errors
    );
}
