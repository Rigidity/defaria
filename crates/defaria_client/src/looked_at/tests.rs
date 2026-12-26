//! How what the server says is worded.

use super::*;
use defaria_core::{
    content::{block, fixture},
    machine::EnergyBuffer,
    net::MachineContents,
    recipe::RecipeProgress,
};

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
        short: true,
        frozen: false,
        weakest: Some((IVec3::new(3, 0, 0), iron)),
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

fn of(line: Option<PowerLine>, energy: Option<MachinePower>) -> LookedAt {
    LookedAt {
        pos: IVec3::new(9, 0, 0),
        machine: default(),
        items: Vec::new(),
        more_kinds: 0,
        energy,
        line,
    }
}

fn uses(got: u64, needed: u64) -> Option<MachinePower> {
    Some(MachinePower {
        does: PowerRole::Uses,
        given: 0,
        got,
        needed,
        short: got < needed,
    })
}

#[test]
fn a_wire_says_how_its_line_is_doing() {
    assert_eq!(
        words("wire", of(Some(held_back()), None)),
        [
            "Can't carry enough",
            "Held back by Iron Wire, 6 blocks west",
            "Carries: 680 W of 680 W",
            "Needed: 2 kW",
            "Made: 680 W",
            "Stored: 0 J of 100 kJ",
        ]
    );
    let mut at_it = held_back();
    at_it.weakest = at_it.weakest.map(|(_, state)| (IVec3::new(9, 0, 0), state));
    let said = words("wire", of(Some(at_it), None));
    assert_eq!(said[1], "This is its weakest part");
    // Too little made, on a line that could carry more.
    let too_little = PowerLine {
        limit: 1000,
        ..held_back()
    };
    assert_eq!(
        words("wire", of(Some(too_little), None))[0],
        "Not enough power"
    );
    let idle = PowerLine {
        limit: 1000,
        ..default()
    };
    assert_eq!(
        words("wire", of(Some(idle), None)),
        ["Carries: 0 W of 1 kW"]
    );
}

/// A machine that's short says why, and not twice; one with enough says
/// what it's working on.
#[test]
fn a_furnace_says_why_it_waits() {
    let furnace = |status, line, energy| LookedAt {
        machine: MachineContents {
            progress: Some(RecipeProgress {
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
            ..default()
        },
        ..of(line, energy)
    };
    assert_eq!(
        words(
            "electric_furnace",
            furnace(RecipeStatus::NoEnergy, Some(held_back()), uses(330, 1000))
        ),
        [
            "Short of power",
            "Held back by Iron Wire, 6 blocks west",
            "Gets: 330 W of 1 kW",
        ]
    );
    assert_eq!(
        words(
            "electric_furnace",
            furnace(RecipeStatus::Running, Some(default()), uses(500, 500))
        ),
        [
            "Working: 1 of 4 s",
            "Uses: 500 W",
            "Stored: 1.5 kJ of 10 kJ"
        ]
    );
    assert_eq!(
        words(
            "electric_furnace",
            furnace(RecipeStatus::NoEnergy, None, uses(0, 0))
        ),
        ["Not joined to any power", "Stored: 1.5 kJ of 10 kJ"]
    );
    // Its line's stopped, so nothing says it was short.
    let stopped = PowerLine {
        frozen: true,
        ..default()
    };
    assert_eq!(
        words(
            "electric_furnace",
            furnace(RecipeStatus::NoEnergy, Some(stopped), uses(0, 0))
        ),
        [
            "Part of its line isn't loaded",
            "Needs energy",
            "Stored: 1.5 kJ of 10 kJ"
        ]
    );
}

#[test]
fn a_battery_says_which_way_it_goes() {
    let battery = |given, got| {
        let energy = MachinePower {
            does: PowerRole::Stores,
            given,
            got,
            needed: 0,
            short: false,
        };
        words("battery", of(None, Some(energy)))
    };
    assert_eq!(battery(0, 960), ["Charging: 960 W"]);
    assert_eq!(battery(40, 0), ["Giving: 40 W"]);
    assert!(battery(0, 0).is_empty());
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
