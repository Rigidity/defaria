//! The trial's machines that go by where they stand: the electric
//! furnace and the combustion generator, as fast as their sides are
//! cooled (`scripts/hot_machine.luau`), and the solar panel, by the sky
//! over it (`scripts/solar_panel.luau`).

use bevy::prelude::*;
use defaria_client::looked_at::{Line, LookedAtPanel};
use defaria_core::{
    machine::{Burning, EnergyBuffer, MachineSpeed, MachineStatus, Slots},
    recipe::RecipeProgress,
};
use defaria_server::block_entity::{BlockData, BlockEntities};

use crate::headless::{Script, run_more, server, server_world, settle, test_game};

/// Where the machine under test goes, high in open air.
const AT: IVec3 = IVec3::new(40, 120, 40);

/// The trial, the player hovering south of [`AT`] and looking at it.
fn game() -> App {
    let script = "mods trial-mods\ncamera 40.5 120.5 44.5 0 0\nwait 2";
    let mut app = test_game(Script::parse(script).unwrap());
    settle(&mut app);
    app
}

fn part<T: Component + Clone>(app: &App, pos: IVec3) -> T {
    let world = server_world(app);
    let entity = world.resource::<BlockEntities>().get(pos).unwrap();
    world.get::<T>(entity).unwrap().clone()
}

/// The speed of the machine at [`AT`] as a percentage, and what it says.
fn speed(app: &App) -> (f64, String) {
    let speed: MachineSpeed = part(app, AT);
    let status: MachineStatus = part(app, AT);
    (speed.factor() * 100.0, status.0)
}

/// Read the script's message above the power diagnostics. The panel updates
/// every quarter second, so at dusk the server may already have a new value.
fn panel_lines(app: &mut App) -> &[Line] {
    run_more(app, "wait 20");
    let world = app.world_mut();
    &world
        .query::<&LookedAtPanel>()
        .single(world)
        .unwrap()
        .shows
        .as_ref()
        .unwrap()
        .lines
}

fn looked_at(app: &mut App) -> String {
    match panel_lines(app).first() {
        Some(Line::Status(text, _)) => text.clone(),
        _ => String::new(),
    }
}

fn too_hot(percent: u32) -> (f64, String) {
    let says = format!("Too hot: {percent}%. Clear space or add water");
    (percent.into(), says)
}

/// Each side a block covers slows a furnace by a quarter, whatever the
/// block, down to a quarter speed and no slower; wires and tubes cover
/// none, and air alone never takes it past its usual speed.
#[test]
fn closed_sides_slow_a_furnace() {
    let mut app = game();
    run_more(
        &mut app,
        "fill 40 120 40 40 120 40 electric_furnace\nwait 3",
    );
    assert_eq!(speed(&app), (100.0, String::new()));
    // Conduits on two sides, the ground and one machine: still enough.
    run_more(
        &mut app,
        "fill 40 119 39 40 119 39 stone\n\
         fill 40 120 39 40 120 39 wire\n\
         fill 40 121 40 40 121 40 tube\n\
         fill 40 119 40 40 119 40 stone\n\
         fill 41 120 40 41 120 40 combustion_generator\n\
         wait 3",
    );
    assert_eq!(speed(&app), (100.0, String::new()));
    run_more(
        &mut app,
        "fill 39 120 40 39 120 40 electric_furnace\nwait 3",
    );
    assert_eq!(speed(&app), too_hot(75));
    assert_eq!(looked_at(&mut app), too_hot(75).1);
    // A wrench offers to edit ports. Cooling still calls for free space.
    run_more(&mut app, "hotbar 1 wrench");
    assert!(matches!(
        panel_lines(&mut app),
        [Line::Number(action, _), Line::Status(hint, _), ..]
            if action == "Set sides" && hint == &too_hot(75).1
    ));
    run_more(&mut app, "fill 40 121 40 40 121 40 glass\nwait 3");
    assert_eq!(speed(&app), too_hot(50));
    run_more(&mut app, "fill 40 120 39 40 120 39 stone\nwait 3");
    assert_eq!(speed(&app), too_hot(25));
    run_more(&mut app, "fill 40 120 41 40 120 41 stone\nwait 3");
    assert_eq!(speed(&app), too_hot(25));
    // Opened up again, it works as it did. A block that fills only one
    // side of its space closes the machine's if it's the one against it.
    run_more(
        &mut app,
        "fill 39 119 39 41 121 41 air\n\
         fill 40 120 40 40 120 40 electric_furnace\nwait 3",
    );
    assert_eq!(speed(&app), (100.0, String::new()));
    run_more(
        &mut app,
        "fill 40 120 39 40 120 39 stone\n\
         fill 40 119 40 40 119 40 stone\nwait 3",
    );
    for (half, wanted) in [("west", too_hot(75)), ("east", (100.0, String::new()))] {
        let slab = format!("vertical_slab(stone)[half={half}]");
        run_more(
            &mut app,
            &format!("fill 41 120 40 41 120 40 {slab}\nwait 3"),
        );
        assert_eq!(speed(&app), wanted, "{half}");
    }
}

/// Cooling alone leaves a plain item. Closing an item port with a wrench
/// gives it a setting worth carrying. Put it back with more free space:
/// the port stays closed but its old speed and warning must change.
#[test]
fn moving_a_furnace_keeps_its_ports_and_rechecks_its_surroundings() {
    use defaria_core::{
        content::{Content, Direction},
        machine::sides::{Side, Sides},
    };
    use defaria_server::packed::pack;

    let mut app = game();
    run_more(
        &mut app,
        "hotbar 1 none\n\
         fill 40 119 40 40 119 40 stone\n\
         fill 40 120 39 40 120 39 stone\n\
         fill 39 120 40 41 120 40 stone\n\
         fill 40 120 40 40 120 40 electric_furnace\n\
         wait 5\nhold MouseLeft 1\nwait 2",
    );
    assert_eq!(speed(&app), too_hot(50));
    let world = server(&mut app);
    let content = world.resource::<Content>();
    let state = content.default_state("defaria:electric_furnace").unwrap();
    assert!(pack(world, AT, state).is_none());
    let mut sides = Sides::default();
    let close = Side {
        kind: content.network("defaria:item").unwrap(),
        face: Direction::Up,
        source: None,
    };
    assert!(sides.set(content.machine(state).unwrap(), close));
    let entity = world.resource::<BlockEntities>().get(AT).unwrap();
    world.entity_mut(entity).insert(sides.clone());
    let packed = pack(world, AT, state).unwrap();
    assert!(packed.contents.parts.contains_key("speed"));

    run_more(
        &mut app,
        "hold MouseLeft 1\nwait 5\nfill 39 120 40 39 120 40 air\nwait 3",
    );
    super::portable::on_first_slot(server(&mut app));
    run_more(
        &mut app,
        "wait 3\nhold Digit1 1\nwait 2\nhold MouseRight 1\nwait 5",
    );
    assert_eq!(part::<Sides>(&app, AT), sides);
    assert_eq!(speed(&app), too_hot(75));
}

/// Water cools a side three times as well as air, once it half fills its
/// space, and takes a furnace to one and a half times its usual speed at
/// most, and a generator no further than its usual one. Oil cools less,
/// and lava not at all. It's noticed within a couple of seconds, though
/// fluid flowing up doesn't count as a neighbour changing.
#[test]
fn fluid_cools_better_than_air() {
    let mut app = game();
    // A furnace in a stone box, but for the side to the east.
    let boxed = |machine: &str| {
        format!(
            "fill 38 118 38 43 122 42 stone\n\
             fill 40 120 40 40 120 40 {machine}\n\
             fill 41 120 40 41 120 40 air\nwait 3"
        )
    };
    run_more(&mut app, &boxed("electric_furnace"));
    assert_eq!(speed(&app), too_hot(25));
    run_more(&mut app, "pour 41 120 40 water 0.4\nwait 150");
    assert_eq!(speed(&app), too_hot(25), "not half full");
    run_more(&mut app, "pour 41 120 40 water 0.7\nwait 150");
    assert_eq!(speed(&app), too_hot(75));
    // A second side of water: 150%, and a third no more.
    run_more(&mut app, "fill 40 121 40 40 121 40 water\nwait 150");
    assert_eq!(speed(&app), (150.0, "Up to 150% with stored power".into()));
    run_more(&mut app, "fill 40 120 41 40 120 41 water\nwait 150");
    assert_eq!(speed(&app).0, 150.0);

    run_more(&mut app, &boxed("combustion_generator"));
    run_more(
        &mut app,
        "fill 41 120 40 41 120 40 water\n\
         fill 40 121 40 40 121 40 water\nwait 150",
    );
    assert_eq!(speed(&app), (100.0, String::new()));

    for (fluid, percent) in [("oil", 65), ("lava", 25)] {
        run_more(&mut app, &boxed("electric_furnace"));
        run_more(
            &mut app,
            // Air on the opposite side distinguishes zero from 25% cooling.
            &format!("fill 39 120 40 39 120 40 air\nfill 41 120 40 41 120 40 {fluid}\nwait 150"),
        );
        assert_eq!(speed(&app), too_hot(percent), "{fluid}");
    }
}

/// How fast a furnace is changes how long an ingot takes and what it
/// draws meanwhile, not what each costs.
#[test]
fn an_ingot_costs_the_same_at_any_speed() {
    let mut app = game();
    // How far a furnace gets with a lump, 6 kJ over 120 ticks, in 3
    // seconds: 60 ticks at its usual speed.
    let mut smelt = |around: &str| {
        run_more(
            &mut app,
            &format!(
                "fill 37 117 37 43 123 43 air\nwait 2\n{around}\
                 fill 40 120 40 40 120 40 electric_furnace\nwait 150"
            ),
        );
        let entity = server_world(&app).resource::<BlockEntities>().get(AT);
        let mut buffer = server(&mut app)
            .get_mut::<EnergyBuffer>(entity.unwrap())
            .unwrap();
        buffer.stored = buffer.capacity;
        run_more(
            &mut app,
            "put 40 120 40 input 1 ore_lump[metal=iron]\nwait 180",
        );
        let progress: RecipeProgress = part(&app, AT);
        let energy: EnergyBuffer = part(&app, AT);
        assert_eq!(
            energy.capacity - energy.stored,
            u64::from(progress.ticks) * 50
        );
        progress.ticks
    };
    for (around, ticks) in [
        ("", 60),
        ("fill 38 118 38 42 122 42 stone\n", 15),
        (
            "fill 39 118 38 41 119 42 stone\n\
             fill 38 120 39 39 120 41 stone\n\
             fill 41 120 39 42 120 41 stone\n",
            45,
        ),
        (
            "fill 37 117 37 43 123 43 stone\nfill 38 118 38 42 122 42 water\n",
            90,
        ),
    ] {
        let ran = smelt(around);
        assert!(ran.abs_diff(ticks) <= 3, "{ran}, not {ticks}: {around}");
    }
}

/// A closed-in generator burns its fuel more slowly, making less power
/// for longer: as much from each piece of fuel.
#[test]
fn a_closed_in_generator_burns_slowly() {
    let mut app = game();
    run_more(
        &mut app,
        "fill 38 118 38 42 122 42 stone\n\
         fill 40 120 40 40 120 40 combustion_generator\nwait 3\n\
         put 40 120 40 fuel 1 log\nwait 480",
    );
    assert_eq!(speed(&app), too_hot(25));
    // 8 seconds at 250 W.
    let energy: EnergyBuffer = part(&app, AT);
    assert!(energy.stored.abs_diff(2000) <= 100, "{}", energy.stored);
    let burning: Burning = part(&app, AT);
    let burnt = u64::from(burning.total - burning.left);
    assert_eq!(energy.stored, burnt * 50);
}

/// A furnace from a world saved before heat slowed it goes on as it was
/// until its first random tick, which finds it closed in. Nothing it holds
/// is lost.
#[test]
fn a_furnace_from_an_older_world_finds_its_speed() {
    let mut app = game();
    run_more(
        &mut app,
        "fill 38 118 38 42 122 42 stone\n\
         fill 40 120 40 40 120 40 electric_furnace\nwait 3\n\
         put 40 120 40 input 5 ore_lump[metal=iron]\nwait 3",
    );
    run_more(&mut app, "random-ticks 0\nwait 2");
    // As it would load: nothing set by the script, and no look to come.
    let world = server(&mut app);
    let entity = world.resource::<BlockEntities>().get(AT).unwrap();
    world
        .entity_mut(entity)
        .insert((MachineSpeed::default(), MachineStatus::default()));
    world
        .query::<&mut defaria_server::script::schedule::ScheduledTicks>()
        .iter_mut(world)
        .for_each(|mut ticks| *ticks = default());
    run_more(&mut app, "wait 200");
    assert_eq!(speed(&app), (100.0, String::new()));
    run_more(&mut app, "random-ticks 4096\nwait 120\nrandom-ticks 0");
    assert_eq!(speed(&app), too_hot(25));
    let slots: Slots = part(&app, AT);
    assert_eq!(slots.group("input").unwrap().total(), 5);
    // And from then on it looks for itself: the water's found with no
    // block beside it changing.
    run_more(
        &mut app,
        "fill 41 120 40 41 120 40 air\nwait 3\npour 41 120 40 water 1\nwait 150",
    );
    assert_eq!(speed(&app), too_hot(75));
}

/// A solar panel makes 200 W in open sky at noon, 60% of it in the
/// heaviest rain and a tenth or so at night, and says why to whoever
/// looks at it.
#[test]
fn a_panel_makes_less_in_rain_and_at_night_and_says_why() {
    let mut app = game();
    run_more(
        &mut app,
        "time set noon\nweather clear\n\
         fill 40 120 40 40 120 40 solar_panel\nwait 10",
    );
    // What it makes in two seconds, in watts.
    let watts = |app: &mut App| {
        let made = |app: &App| {
            let data: BlockData = part(app, AT);
            data.0["made"].as_int().unwrap()
        };
        let before = made(app);
        // Emptied first, so it always has room.
        let entity = server_world(app).resource::<BlockEntities>().get(AT);
        server(app)
            .get_mut::<EnergyBuffer>(entity.unwrap())
            .unwrap()
            .stored = 0;
        run_more(app, "wait 120");
        (made(app) - before) / 2
    };
    let near = |watts: i64, wanted: i64| assert!((watts - wanted).abs() <= 6, "{watts}, {wanted}");
    near(watts(&mut app), 200);
    assert_eq!(looked_at(&mut app), "");

    run_more(&mut app, "weather rain 1 600\nwait 10");
    near(watts(&mut app), 120);
    assert_eq!(looked_at(&mut app), "Raining: 60%");
    run_more(&mut app, "weather rain 0.5 600\nwait 10");
    near(watts(&mut app), 160);
    assert_eq!(looked_at(&mut app), "Raining: 80%");

    run_more(&mut app, "weather clear\ntime set midnight\nwait 10");
    near(watts(&mut app), 16);
    let says = looked_at(&mut app);
    assert!(says.starts_with("Night: ") && says.ends_with('%'), "{says}");

    run_more(
        &mut app,
        "time set noon\nfill 40 121 40 40 121 40 stone\nwait 10",
    );
    assert_eq!(watts(&mut app), 0);
    assert_eq!(looked_at(&mut app), "Covered: 0%");

    // It says what holds it back most.
    run_more(&mut app, "fill 40 121 40 40 121 40 leaves\nwait 10");
    let says = looked_at(&mut app);
    assert!(says.starts_with("Shaded: "), "{says}");
    run_more(
        &mut app,
        "fill 40 121 40 40 121 40 air\ntime set 17:30\nwait 10",
    );
    let says = looked_at(&mut app);
    assert!(says.starts_with("Low sun: "), "{says}");
    run_more(&mut app, "time set midnight\nweather rain 1 600\nwait 10");
    let says = looked_at(&mut app);
    assert!(says.starts_with("Night: "), "{says}");
}

/// The same coordinates can show different machines on each visit. Rain
/// dims the panel on its own planet and leaves the furnace's cooling alone.
#[test]
fn cooling_and_solar_readouts_follow_the_player_between_planets() {
    let mut app = game();
    let build = "fill 39 119 39 41 121 40 stone\n\
                 fill 40 120 40 40 120 40 electric_furnace\n\
                 fill 40 120 39 40 120 39 air\n\
                 fill 45 120 40 45 120 40 solar_panel\nwait 10";
    let check = |app: &mut App, percent, raining| {
        run_more(app, "camera 40.5 120.5 44.5 0 0\nsettle");
        let rain = app
            .world()
            .resource::<defaria_client::weather::Clouds>()
            .heard;
        assert_eq!(rain, if raining { 1.0 } else { 0.0 });
        let solar = if raining { "Raining: 60%" } else { "" };
        assert_eq!(speed(app), too_hot(percent));
        assert_eq!(looked_at(app), too_hot(percent).1);
        run_more(app, "camera 45.5 120.5 44.5 0 0");
        assert_eq!(looked_at(app), solar);
    };
    // The planets share a clock. Setting noon again on the other one
    // would skip a day and end the storm at home.
    run_more(
        &mut app,
        &format!("time set noon\nweather rain 1 600\n{build}"),
    );
    check(&mut app, 50, true);

    run_more(
        &mut app,
        "command planet ship:near\nwait 5\ncamera 40.5 120.5 44.5 0 0\nsettle",
    );
    run_more(
        &mut app,
        &format!("{build}\nfill 40 121 40 40 121 40 air\nwait 3"),
    );
    check(&mut app, 75, false);

    run_more(&mut app, "command planet defaria:home\nwait 5");
    check(&mut app, 50, true);
    run_more(&mut app, "weather clear\nwait 10");
    check(&mut app, 50, false);
}

/// Three electric furnaces with independent wires, and a fuel furnace.
/// Extra generation cannot bypass a furnace's input rate. A charged one
/// can spend the energy it saved while idle, then settles at that rate.
#[test]
fn cooling_changes_throughput_within_the_power_available() {
    let mut app = game();
    run_more(&mut app, "fill 34 118 36 52 119 42 stone\nwait 2");
    for x in [36, 40, 44] {
        run_more(
            &mut app,
            &format!(
                "fill {x} 120 37 {x} 120 37 combustion_generator\n\
             fill {x} 120 38 {x} 120 39 wire\n\
             fill {x} 120 40 {x} 120 40 electric_furnace\nwait 3"
            ),
        );
    }
    run_more(
        &mut app,
        "fill 39 120 40 39 120 40 stone\n\
         fill 41 120 40 41 120 40 stone\n\
         fill 40 121 40 40 121 40 stone\n\
         fill 44 119 40 44 119 40 water\n\
         fill 45 120 38 45 120 38 combustion_generator\n\
         fill 48 120 40 48 120 40 furnace\nwait 5\n\
         put 36 120 37 fuel 4 coal\n\
         put 40 120 37 fuel 4 coal\n\
         put 44 120 37 fuel 4 coal\n\
         put 45 120 38 fuel 4 coal\nwait 660",
    );
    let at = |x| IVec3::new(x, 120, 40);
    for (x, factor) in [(36, 1.0), (40, 0.5), (44, 1.5)] {
        let buffer: EnergyBuffer = part(&app, at(x));
        assert_eq!((buffer.max_in, buffer.stored), (1000, 10_000));
        assert_eq!(part::<MachineSpeed>(&app, at(x)).factor(), factor);
    }
    run_more(
        &mut app,
        "put 36 120 40 input 8 ore_lump[metal=iron]\n\
         put 40 120 40 input 8 ore_lump[metal=iron]\n\
         put 44 120 40 input 8 ore_lump[metal=iron]\n\
         put 48 120 40 fuel 4 coal\n\
         put 48 120 40 input 8 ore_lump[metal=iron]\nwait 750",
    );
    let ingots = |app: &App| {
        [36, 40, 44, 48].map(|x| part::<Slots>(app, at(x)).group("output").unwrap().total())
    };
    assert_eq!(ingots(&app), [2, 1, 3, 1]);
    // At 24.5 seconds the boosted furnace has spent its buffer. Over
    // the next twelve seconds, even two generators add only two ingots.
    run_more(&mut app, "wait 720");
    assert_eq!(ingots(&app), [4, 2, 5, 2]);
    assert!(part::<EnergyBuffer>(&app, at(44)).stored < 100);
    run_more(&mut app, "wait 720");
    assert_eq!(ingots(&app), [6, 3, 7, 3]);
}
