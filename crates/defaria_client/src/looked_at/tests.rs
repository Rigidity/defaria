//! What's under the crosshair, and how what the server says of it is
//! worded.

use std::time::Duration;

use bevy::ecs::system::RunSystemOnce;

use super::*;
use defaria_core::{
    content::{block, fixture, slab},
    fluid::FluidAmount,
    machine::{Burning, EnergyBuffer, MachineStatus, Tank, Tanks},
    recipe::RecipeProgress,
    testing::{chunk_app, insert_chunk, test_content},
    world::{Chunk, VoxelBlock, VoxelFluid},
};

/// What a player looking straight down at `block`, with `fluid` in its
/// voxel, sees with `held` in hand.
fn seen_below(
    block: impl Into<VoxelBlock>,
    fluid: Option<VoxelFluid>,
    held: Option<&str>,
) -> Option<Seen> {
    let mut app = chunk_app(fixture().clone(), Duration::from_millis(10));
    insert_chunk(&mut app, IVec3::ZERO, Chunk::default());
    app.update();
    let (at, block) = (IVec3::new(4, 4, 4), block.into());
    let held = held.map(|id| fixture().default_item(id).unwrap());
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            assert!(voxels.set_block(at, block));
            if fluid.is_some() {
                assert!(voxels.set_fluid(at, fluid));
            }
            let eyes = Transform::from_xyz(4.5, 6.5, 4.5).looking_to(Vec3::NEG_Y, Vec3::Z);
            seen(fixture(), &voxels, &eyes.into(), held)
        })
        .unwrap()
}

/// A bucket sees fluid, on its own or round a plant, where anything else
/// looks through it; and a block, or the half of two, as anything does.
#[test]
fn a_bucket_sees_fluid_and_blocks() {
    let bucket = Some("fixture:bucket");
    let water = VoxelFluid::of(block("water"), 400);
    let at = IVec3::new(4, 4, 4);
    assert_eq!(
        seen_below(BlockState::AIR, water, bucket),
        Some(Seen::Fluid(block("water")))
    );
    assert_eq!(seen_below(BlockState::AIR, water, None), None);
    assert_eq!(
        seen_below(block("sapling"), water, bucket),
        Some(Seen::Fluid(block("water")))
    );
    let sapling = Some(Seen::Block(at, block("sapling")));
    assert_eq!(seen_below(block("sapling"), water, None), sapling);
    assert_eq!(seen_below(block("sapling"), None, bucket), sapling);
    let halves = [slab("slab(stone)", "bottom"), slab("slab(planks)", "top")];
    for held in [bucket, None] {
        assert_eq!(
            seen_below(VoxelBlock::Halves(halves), None, held),
            Some(Seen::Block(at, halves[1]))
        );
    }
}

/// The mod something's from is said only when there are several; and an
/// item that no mod defines still has a name.
#[test]
fn a_panel_names_things() {
    let named = |content: &Content, seen| {
        let panel = panel_for(content, &UiTheme::default(), seen, None);
        (panel.name, panel.from)
    };
    let stone = Seen::Block(IVec3::ZERO, block("stone"));
    assert_eq!(named(fixture(), stone), ("Stone".into(), None));
    let two = test_content(&[]);
    let stone = Seen::Block(IVec3::ZERO, two.default_state("fixture:stone").unwrap());
    let (_, from) = named(&two, stone);
    assert_eq!(from.as_deref(), Some(two.mods[0].name.as_str()));
    let missing = Seen::Item(ItemState::MISSING);
    assert_eq!(named(fixture(), missing).0, "Missing item");
}

/// A line that an iron wire six blocks west of (9, 0, 0) holds back.
fn held_back() -> PowerLine {
    let iron = fixture()
        .block_state("fixture:wire", &[("metal", "fixture:iron")])
        .unwrap();
    PowerLine {
        carried: 680,
        limit: 680,
        made: 680,
        needed: 2020,
        stored: 0,
        capacity: 100_000,
        state: LineState::HeldBack,
        weakest: Some((IVec3::new(3, 0, 0), iron)),
        no_cables: None,
    }
}

/// What's said of the block `name` at (9, 0, 0), each line in words.
fn words(name: &str, of: LookedAt) -> Vec<String> {
    (lines(fixture(), &UiTheme::default(), block(name), &of).into_iter())
        .map(|line| match line {
            Line::Status(text, _) => text,
            Line::Number(name, value) => format!("{name}: {value}"),
            Line::Meter { name, value, .. } => format!("{name}: {value}"),
            Line::Items(items, more) => format!("{} and {more}", items.len()),
        })
        .collect()
}

fn wire(line: PowerLine) -> LookedAt {
    at_nine(Doing::Wire(line))
}

fn machine(doing: MachineDoing) -> LookedAt {
    at_nine(Doing::Machine(Box::new(doing)))
}

fn gets(got: u64, needed: u64) -> Option<MachinePower> {
    Some(MachinePower {
        got,
        needed,
        supply: if got < needed {
            Supply::Short
        } else {
            Supply::Enough
        },
        ..default()
    })
}

#[test]
fn a_wire_says_how_its_line_is_doing() {
    assert_eq!(
        words("wire", wire(held_back())),
        [
            "Its line can't carry enough",
            "Held back by Iron Wire, 6 blocks west",
            "Through it: 680 W of 680 W",
            "Needed: 2 kW",
            "Made: 680 W",
            "Stored: 0 J of 100 kJ",
        ]
    );
    let mut at_it = held_back();
    at_it.weakest = at_it.weakest.map(|(_, state)| (IVec3::new(9, 0, 0), state));
    let said = words("wire", wire(at_it));
    assert_eq!(said[1], "This is full");
    // Too little made, on a line that could carry more.
    let too_little = PowerLine {
        limit: 1000,
        state: LineState::Short,
        ..held_back()
    };
    assert_eq!(words("wire", wire(too_little))[0], "Not enough power");
    let stopped = PowerLine {
        state: LineState::Stopped,
        ..held_back()
    };
    assert_eq!(
        words("wire", wire(stopped))[0],
        "Stopped: part of it isn't loaded"
    );
    let idle = PowerLine {
        limit: 1000,
        ..default()
    };
    assert_eq!(words("wire", wire(idle)), ["Through it: 0 W of 1 kW"]);
}

/// What's said of the block at (9, 0, 0).
fn at_nine(doing: Doing) -> LookedAt {
    LookedAt {
        pos: IVec3::new(9, 0, 0),
        doing,
    }
}

/// A pipe says what stops it, what it holds and how fast that flows, and
/// what to change once it can't flow faster.
#[test]
fn a_pipe_says_what_it_carries() {
    let iron = fixture()
        .block_state("fixture:pipe", &[("metal", "fixture:iron")])
        .unwrap();
    let water = |amount| FluidAmount {
        fluid: "fixture:water".into(),
        amount,
    };
    let flowing = FluidLine {
        held: vec![water(1200)],
        capacity: 3000,
        moved: 1000,
        limit: 1000,
        slowest: Some((IVec3::new(9, 2, 0), iron)),
        ..default()
    };
    let says = |line| words("pipe", at_nine(Doing::Pipe(line)));
    assert_eq!(
        says(flowing.clone()),
        [
            "Water: 1,200 L of 3,000 L",
            "Flows: 1,000 L/s of 1,000 L/s",
            "Slowest part: Iron Pipe, 2 blocks up",
        ]
    );
    let slower = FluidLine {
        moved: 400,
        ..flowing.clone()
    };
    assert_eq!(says(slower).len(), 2, "it could flow faster");
    let empty = FluidLine {
        capacity: 3000,
        limit: 1000,
        ..default()
    };
    assert_eq!(
        says(empty),
        ["Empty: 0 L of 3,000 L", "Flows: 0 L/s of 1,000 L/s"]
    );
    let lava = || "fixture:lava".to_owned();
    for (state, text) in [
        (FluidState::Stopped, "Stopped: part of it isn't loaded"),
        (FluidState::Full, "Full, and nothing takes it"),
        (FluidState::TooHot(lava()), "Lava is too hot for it"),
        (
            FluidState::Refuses {
                fluid: lava(),
                holds: "fixture:water".to_owned(),
            },
            "Won't take Lava with Water",
        ),
        (FluidState::TooFar, "Part of it is too far away to run"),
        (
            FluidState::Mixed,
            "Holds two fluids, so it takes no more in",
        ),
    ] {
        let line = FluidLine {
            state,
            ..flowing.clone()
        };
        assert_eq!(says(line)[0], text);
    }
}

/// A tube says what stops it, how many items it carries and which, and
/// what to change once it can't carry more.
#[test]
fn a_tube_says_what_it_carries() {
    let planks = fixture().default_item("fixture:planks").unwrap();
    let name = fixture().item_name(planks).unwrap();
    let busy = ItemLine {
        items: vec![(planks, 5)],
        sent: 2.0,
        limit: 2.5,
        slowest: Some((IVec3::new(9, 0, 0), block("tube"))),
        ..default()
    };
    let says = |line| words("tube", at_nine(Doing::Tube(line)));
    assert_eq!(
        says(busy.clone()),
        [
            "Carries: 2 of 2.5 items/s",
            "This is its slowest part",
            "1 and 0",
        ]
    );
    let slower = |sent, limit| ItemLine {
        sent,
        limit,
        ..busy.clone()
    };
    assert_eq!(
        says(slower(1.0, 2.5)),
        ["Carries: 1 of 2.5 items/s", "1 and 0"]
    );
    assert_eq!(says(slower(0.25, 0.5)).len(), 2);
    assert_eq!(says(slower(0.5, 0.5))[1], "This is its slowest part");
    let at = |x| ItemLineState::Stuck(planks, IVec3::new(x, 0, 0));
    for (state, text) in [
        (
            ItemLineState::Stopped,
            "Stopped: part of it isn't loaded".to_owned(),
        ),
        (
            ItemLineState::TooFar,
            "Part of it is too far away to run".to_owned(),
        ),
        (at(9), format!("Stuck here: {name}")),
        (at(5), format!("Stuck 4 blocks west: {name}")),
        (
            ItemLineState::Unwanted(planks),
            format!("Nothing takes {name}"),
        ),
        (ItemLineState::NoRoom(planks), format!("No room for {name}")),
    ] {
        let line = ItemLine {
            state,
            ..busy.clone()
        };
        assert_eq!(says(line)[0], text);
    }
}

/// A furnace part way through a recipe.
fn furnace(status: RecipeStatus, line: Option<PowerLine>, power: Option<MachinePower>) -> LookedAt {
    machine(MachineDoing {
        progress: Some(RecipeProgress {
            recipe: Some("fixture:smelt".into()),
            ticks: 20,
            total: 80,
            status,
            ..default()
        }),
        energy: Some(EnergyBuffer {
            stored: 1500,
            capacity: 10_000,
            ..default()
        }),
        power,
        line,
        ..default()
    })
}

/// A machine that's short says why, and not twice, and the same whether
/// or not it can pay for this very tick; one with enough says what it's
/// working on.
#[test]
fn a_furnace_says_why_it_waits() {
    let says = |of| words("electric_furnace", of);
    for status in [RecipeStatus::NoEnergy, RecipeStatus::Running] {
        assert_eq!(
            says(furnace(status, Some(held_back()), gets(330, 1000))),
            [
                "Working slowly: short of power",
                "Held back by Iron Wire, 6 blocks west",
                "Progress: 1 of 4 s",
                "Gets: 330 W of 1 kW",
            ]
        );
    }
    let none = says(furnace(
        RecipeStatus::NoEnergy,
        Some(held_back()),
        gets(0, 1000),
    ));
    assert_eq!(none[0], "No power");
    // A lamp has no work to slow down.
    let lamp = machine(MachineDoing {
        power: gets(5, 20),
        line: Some(held_back()),
        ..default()
    });
    assert_eq!(words("powered_lamp", lamp)[0], "Short of power");
    let why = |line, power| says(furnace(RecipeStatus::NoEnergy, Some(line), power))[1].clone();
    let too_little = PowerLine {
        state: LineState::Short,
        ..held_back()
    };
    assert_eq!(
        why(too_little, gets(330, 1000)),
        "Not enough power on its line"
    );
    let alike = PowerLine {
        weakest: None,
        ..held_back()
    };
    assert_eq!(
        why(alike, gets(330, 1000)),
        "Its line can't carry over 680 W"
    );
    let too_slow = gets(1000, 3000).map(|power| MachinePower {
        supply: Supply::TooSlow,
        ..power
    });
    assert_eq!(why(default(), too_slow), "Can't take power any faster");
    assert_eq!(
        says(furnace(
            RecipeStatus::Running,
            Some(default()),
            gets(500, 500)
        )),
        [
            "Progress: 1 of 4 s",
            "Uses: 500 W",
            "Stored: 1.5 kJ of 10 kJ"
        ]
    );
    assert_eq!(
        says(furnace(RecipeStatus::NoEnergy, None, gets(0, 0))),
        ["Not joined to any power", "Stored: 1.5 kJ of 10 kJ"]
    );
    // Its line's stopped, so nothing says it was short.
    let stopped = PowerLine {
        state: LineState::Stopped,
        ..default()
    };
    assert_eq!(
        says(furnace(RecipeStatus::NoEnergy, Some(stopped), gets(0, 0))),
        [
            "Part of its line isn't loaded",
            "Needs energy",
            "Stored: 1.5 kJ of 10 kJ"
        ]
    );
    // Between recipes, its progress keeps its place.
    let mut between = furnace(RecipeStatus::NoEnergy, Some(held_back()), gets(330, 1000));
    if let Doing::Machine(doing) = &mut between.doing {
        doing.progress.as_mut().unwrap().recipe = None;
    }
    assert_eq!(says(between)[2], "Progress: Not started");
    let too_far = PowerLine {
        state: LineState::TooFar,
        ..default()
    };
    assert_eq!(
        why(too_far, gets(330, 1000)),
        "Part of its line is too far away to run"
    );
    // Its line's just been mended.
    assert_eq!(why(default(), gets(330, 1000)), "Progress: 1 of 4 s");
    let full = says(furnace(
        RecipeStatus::OutputFull,
        Some(default()),
        gets(0, 0),
    ));
    assert_eq!(full[0], "Output full");
}

/// A machine that takes power, but can burn fuel for its own, needn't be
/// joined to any.
#[test]
fn one_that_burns_fuel_needs_no_line() {
    let content = test_content(&[(
        "blocks/kiln.json5",
        r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" },
             machine: { ports: [{ faces: ["up"], network: "fixture:electric", role: "consume" }],
                        slots: { fuel: 1 },
                        energy: { capacity: 1000, max_in: 100, use: 20 },
                        burns: { stat: "fuel", slots: "fuel", power: 100 } } }"#,
    )]);
    let state = content.default_state("test:kiln").unwrap();
    let of = machine(MachineDoing {
        power: gets(0, 20),
        ..default()
    });
    let lines = lines(&content, &UiTheme::default(), state, &of);
    assert!(!matches!(&lines[..], [Line::Status(..), ..]), "{lines:?}");
}

/// A machine that has just run out of things to make was short of power a
/// moment ago, but isn't working slowly.
#[test]
fn an_idle_machine_isnt_working_slowly() {
    let idle = furnace(RecipeStatus::Idle, Some(held_back()), gets(330, 1000));
    let said = words("electric_furnace", idle);
    assert_eq!(said[0], "Short of power");
}

/// What a machine's script says of it comes first, over what the engine
/// does.
#[test]
fn what_a_script_says_comes_first() {
    let mut of = furnace(RecipeStatus::NoEnergy, Some(held_back()), gets(330, 1000));
    let Doing::Machine(doing) = &mut of.doing else {
        unreachable!()
    };
    doing.status = Some(MachineStatus("Too hot".into()));
    let said = words("electric_furnace", of);
    assert_eq!(said[..2], ["Too hot", "Working slowly: short of power"]);
}

/// A machine that burns fuel says how much is left; tanks say what's in
/// them, or that they're empty.
#[test]
fn fires_and_tanks_are_shown() {
    let fire = |left, status| {
        machine(MachineDoing {
            progress: Some(RecipeProgress {
                status,
                ..default()
            }),
            burning: Some(Burning {
                left,
                total: 200,
                ..default()
            }),
            ..default()
        })
    };
    let lit = words("forge", fire(100, RecipeStatus::Idle));
    assert_eq!(lit[0], "Idle");
    assert!(lit[1].starts_with("Fuel: "), "{lit:?}");
    // Not that it needs energy, as it runs on nothing but fuel.
    let out = words("forge", fire(0, RecipeStatus::NoEnergy));
    assert_eq!(out, ["Needs fuel"]);
    let tank = |fluid: Option<&str>, amount| Tank {
        fluid: fluid.map(Into::into),
        amount,
        capacity: 4000,
        ..default()
    };
    let says = |tanks: Vec<Tank>| {
        let tanks = Some(Tanks(tanks));
        words("tank", machine(MachineDoing { tanks, ..default() }))
    };
    let (water, empty) = (|| tank(Some("fixture:water"), 2500), || tank(None, 0));
    let line = "Water: 2,500 L of 4,000 L";
    assert_eq!(says(vec![empty(), water()]), [line]);
    assert_eq!(says(vec![empty(), empty()]), ["Empty: 0 L of 4,000 L"]);
    // Only the first few, so the panel stays clear of the crosshair.
    let four = (0..4).map(|_| water()).collect();
    assert_eq!(says(four), [line, line, line, "1 more tank"]);
}

/// A generator that's out of fuel says so, unless it's full and so needs
/// none.
#[test]
fn a_generator_says_it_needs_fuel() {
    let says = |stored, left| {
        words(
            "combustion_generator",
            machine(MachineDoing {
                energy: Some(EnergyBuffer {
                    stored,
                    capacity: 10_000,
                    ..default()
                }),
                burning: Some(Burning {
                    left,
                    total: 200,
                    ..default()
                }),
                ..default()
            }),
        )[0]
        .clone()
    };
    assert_eq!(says(0, 0), "Needs fuel");
    assert!(says(0, 100).starts_with("Fuel: "));
    assert!(says(10_000, 0).starts_with("Stored: "));
}

#[test]
fn generators_and_batteries_say_which_way_power_goes() {
    let says = |name, given, got| {
        let power = Some(MachinePower {
            given,
            got,
            ..default()
        });
        words(name, machine(MachineDoing { power, ..default() }))
    };
    assert_eq!(says("battery", 0, 960), ["Charging: 960 W"]);
    assert_eq!(says("battery", 40, 0), ["Giving: 40 W"]);
    assert!(says("battery", 0, 0).is_empty());
    assert_eq!(says("creative_generator", 170, 0), ["Gives: 170 W"]);
}

#[test]
fn ways_are_the_nearest_of_eight_and_up_or_down() {
    let of = |x, y, z| way(IVec3::new(x, y, z));
    assert_eq!(of(-6, 0, 0), "6 blocks west");
    assert_eq!(of(0, 0, -1), "1 block north");
    assert_eq!(of(5, 0, -5), "7 blocks north-east");
    assert_eq!(of(0, 0, 4), "4 blocks south");
    assert_eq!(of(9, -3, 1), "9 blocks east, 3 down");
    assert_eq!(of(0, 2, 0), "2 blocks up");
}

/// A panel with more to say than fits above the crosshair says what
/// matters most, and less of it under notices.
#[test]
fn what_does_not_fit_above_the_crosshair_is_left_out() {
    let theme = UiTheme::default();
    let status = Line::Status("Short of power".into(), theme.made_first);
    let meter = Line::out_of("Gets", (1, 2), format_power, theme.energy);
    let panel = |lines: Vec<Line>| Panel {
        icon: Some(fixture().default_item("fixture:stone").unwrap()),
        name: "Machine".into(),
        from: None,
        lines,
    };
    let fits = |lines: &[&Line], notices| {
        let lines = lines.iter().map(|&line| line.clone()).collect();
        how_many_fit(&theme, &panel(lines), tallest(notices))
    };
    // As much as a furnace short of power has.
    let furnace = [&status, &status, &meter, &meter, &status];
    assert_eq!(fits(&furnace, 0.0), 5);
    // Under two notices.
    assert_eq!(fits(&furnace, 122.0), 4);
    // One with fuel and three tanks too.
    let most = [&[&status; 3][..], &[&meter; 6]].concat();
    assert_eq!(fits(&most, 0.0), 7);
    assert_eq!(fits(&most, 1000.0), 0);
}

/// A pole that's strung to nothing says what strings it.
#[test]
fn a_pole_with_no_cables_says_so() {
    let line = PowerLine {
        no_cables: Some(16),
        limit: 1000,
        ..default()
    };
    assert_eq!(
        words("power_pole", wire(line))[0],
        "No cables: needs another within 16 blocks, with nothing between"
    );
}

/// A crate that's told what to keep says which kinds, and how many of each.
#[test]
fn a_crate_says_what_its_told_to_keep() {
    let kinds = ["fixture:stone", "fixture:planks", "fixture:glass"]
        .map(|id| fixture().default_item(id).unwrap());
    let [stone, planks, _] = kinds.map(|item| fixture().item_name(item).unwrap());
    let says = |only, most| {
        let keeps = Some(defaria_core::looked_at::Keeps { only, most });
        let of = machine(MachineDoing { keeps, ..default() });
        words("store", of)
    };
    let one = says(Some((kinds[..1].to_vec(), 0)), Some(10));
    assert_eq!(
        one[..2],
        [format!("Only: {stone}"), "Up to: 10 of each".into()]
    );
    let many = says(Some((kinds.to_vec(), 4)), None);
    assert_eq!(many[0], format!("Only: {stone}, {planks} and 5 more"));
    let gone = says(Some((Vec::new(), 1)), None);
    assert_eq!(gone[0], "Only: Nothing there is now");
    assert!(!says(None, Some(5)).iter().any(|line| line.contains("Only")));
}

/// A machine that's told what to make says what, what it still needs for
/// it, and that its line has no power before it has anything to make.
#[test]
fn a_machine_says_what_its_told_to_make_and_what_it_waits_for() {
    let [stick, planks] =
        ["fixture:stick", "fixture:planks"].map(|id| fixture().default_item(id).unwrap());
    let name = |item| fixture().item_name(item).unwrap();
    let says = |status, lacks, more_lacks, stored| {
        let of = machine(MachineDoing {
            progress: Some(RecipeProgress {
                status,
                ..default()
            }),
            energy: Some(EnergyBuffer {
                stored,
                capacity: 1000,
                ..default()
            }),
            makes: Some(defaria_core::looked_at::Chosen {
                item: stick,
                lacks,
                more_lacks,
            }),
            line: Some(default()),
            ..default()
        });
        words("assembler", of)
    };
    let waiting = says(RecipeStatus::Idle, Some((planks, 2)), 0, 500);
    let makes = format!("Makes: {}", name(stick));
    let waits = format!("Waiting for 2 {}", name(planks));
    assert_eq!(waiting[..2], [makes.clone(), waits.clone()]);
    let both = says(RecipeStatus::Idle, Some((planks, 2)), 1, 500);
    assert_eq!(both[1], format!("{waits} and 1 other item"));
    let full = says(RecipeStatus::OutputFull, Some((planks, 2)), 0, 500);
    assert_eq!(full[..2], [makes.clone(), "Output full".to_owned()]);
    let dark = says(RecipeStatus::Idle, None, 0, 0);
    assert_eq!(dark[..2], [makes, "No power on its line".to_owned()]);
}
