use defaria_core::content::fixture;

use super::*;

/// The proposal's first ship, fuelled, at the fixture's home.
fn stats() -> ShipStats {
    ShipStats {
        blocks: 50,
        loose: 0,
        hull: 71.0,
        cargo: 16.0,
        carried: 100.0,
        lift: 300.0,
        burn: 0.01,
        fuel: 16.0,
        fuel_room: 0.0,
        fuel_weight: 1.0,
        travellers: 1,
        life_support: 1,
    }
}

fn report(stats: ShipStats) -> ShipReport {
    ShipReport {
        problems: stats.problems(1.0),
        stats: Some(stats),
        fuels: vec!["fixture:water".into()],
    }
}

fn pair(lines: &[Line], name: &str) -> (String, Tone) {
    (lines.iter())
        .find_map(|line| match line {
            Line::Pair(left, right, tone) if left == name => Some((right.clone(), *tone)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {name} in {lines:#?}"))
}

fn note(words: &str, tone: Tone) -> Line {
    Line::Note(words.into(), tone)
}

fn under(words: &str, tone: Tone) -> Line {
    Line::Under(words.into(), tone)
}

#[test]
fn a_ship_that_flies_says_where_to() {
    let report = report(stats());
    assert_eq!(
        verdict(fixture(), &report),
        ("Ready to fly".into(), Tone::Good)
    );
    let lines = lines(fixture(), &report, "Shift");
    assert!(!lines.contains(&Line::Heading("Fix first".into())));
    let plain = |words: &str| (words.to_owned(), Tone::Plain);
    assert_eq!(
        pair(&lines, "Weight, of what it lifts here"),
        plain("187 of 300")
    );
    assert_eq!(
        pair(&lines, "Fuel, of what its tanks can hold"),
        plain("16,000 L of 16,000 L")
    );
    assert_eq!(
        pair(&lines, "Travellers, of its life support"),
        plain("1 of 1")
    );
    assert_eq!(
        pair(&lines, "Rock World"),
        ("5,610 L of fuel".into(), Tone::Good)
    );
    assert_eq!(
        pair(&lines, "Masses"),
        ("123,828 L of fuel".into(), Tone::Bad)
    );
    // (78.54 − 16) ÷ (1 − 0.42) blocks, none of which its tanks hold.
    let short = "107,828 L short, and its tanks are full: add more tanks";
    assert_eq!(lines.last(), Some(&under(short, Tone::Bad)));
}

/// It lifts more where gravity's weaker, and the screen says how much.
#[test]
fn what_it_lifts_is_by_the_planets_gravity() {
    let mut content = fixture().clone();
    content.set_planet("fixture:rocks").unwrap();
    let stats = ShipStats {
        lift: 160.0,
        ..stats()
    };
    let report = ShipReport {
        problems: stats.problems(content.gravity() as f32),
        stats: Some(stats),
        ..default()
    };
    assert_eq!(report.problems, []);
    assert_eq!(
        pair(
            &lines(&content, &report, "Shift"),
            "Weight, of what it lifts here"
        ),
        ("187 of 200".into(), Tone::Plain)
    );
}

/// Only what's outlined is said to be.
#[test]
fn an_open_cabin_says_what_to_do_about_it() {
    let words = [
        Problem::Gaps(0),
        Problem::Gaps(1),
        Problem::Gaps(2),
        Problem::AtEdge,
        Problem::NoRoom,
    ]
    .map(|problem| problem_words(&problem));
    let outlined = words.each_ref().map(|words| words.contains("(outlined)"));
    assert_eq!(outlined, [false, true, true, false, false]);
    assert_eq!(
        words[0],
        "The seat's in the open: build a closed cabin around it"
    );
    assert_eq!(
        words[2],
        "The cabin's open: it's missing 2 blocks (outlined)"
    );
    assert!(words[3].contains("edge of the pad's space"));
    assert!(words[4].contains("over the seat"));
}

#[test]
fn what_is_short_is_said_in_plain_words() {
    let heavy = report(ShipStats {
        lift: 150.0,
        hull: 67.0,
        travellers: 2,
        ..stats()
    });
    let (words, _) = verdict(fixture(), &heavy);
    assert_eq!(words, "Can't fly");
    let lines = lines(fixture(), &heavy, "Shift");
    let first = [
        Line::Heading("Fix first".into()),
        note(
            "33 too heavy: add thrusters, or leave behind some cargo or some of what you carry",
            Tone::Bad,
        ),
        note(
            "Life support for 1, but 2 would travel: add more",
            Tone::Bad,
        ),
    ];
    assert_eq!(lines[..3], first);
    assert_eq!(
        pair(&lines, "Weight, of what it lifts here"),
        ("183 of 150".into(), Tone::Bad)
    );
}

/// Until it lifts, nowhere reads as reachable, and what it'd take to come
/// back isn't worth a word.
#[test]
fn a_ship_that_cant_lift_can_go_nowhere() {
    let heavy = report(ShipStats {
        hull: 300.0,
        fuel: 16.0,
        ..stats()
    });
    let lines = lines(fixture(), &heavy, "Shift");
    // 416 × 0.03: there's fuel for it.
    assert_eq!(
        pair(&lines, "Rock World"),
        ("12,480 L of fuel".into(), Tone::Plain)
    );
    let told = |line: &Line| {
        matches!(
            line,
            Line::Under(_, Tone::Warning) | Line::Pair(_, _, Tone::Good)
        )
    };
    assert!(!lines.iter().any(told), "{lines:#?}");
}

/// Being stuck there is a warning: it still flies.
#[test]
fn not_coming_back_is_a_warning() {
    let report = report(ShipStats {
        fuel: 6.0,
        fuel_room: 10.0,
        ..stats()
    });
    let (words, _) = verdict(fixture(), &report);
    assert_eq!(words, "Ready to fly");
    let lines = lines(fixture(), &report, "Shift");
    let warned = lines.iter().any(|line| {
        matches!(line, Line::Under(words, Tone::Warning)
            if words.starts_with("Warning: it couldn't come back as it is: it'd be"))
    });
    assert!(warned, "{lines:#?}");
}

#[test]
fn an_empty_ship_needs_fuel() {
    let report = report(ShipStats {
        fuel: 0.0,
        cargo: 0.0,
        fuel_room: 16.0,
        loose: 3,
        ..stats()
    });
    let (words, _) = verdict(fixture(), &report);
    assert_eq!(words, "Needs fuel");
    let lines = lines(fixture(), &report, "Shift");
    // 171 × 0.03 ÷ (1 − 0.03).
    assert!(
        lines.contains(&under("5,289 L short", Tone::Bad)),
        "{lines:#?}"
    );
    // (171 × 0.42) ÷ (1 − 0.42), of which its tanks take 16.
    let far = "123,828 L short, and its tanks only take 16,000 L more: add more tanks";
    assert!(lines.contains(&under(far, Tone::Bad)), "{lines:#?}");
    let loose = "3 other blocks here aren't joined to the seat, and would stay";
    assert!(lines.contains(&note(loose, Tone::Warning)));
}

/// Short of fuel, with room for it: it says what to do with what.
#[test]
fn it_says_how_to_add_fuel() {
    let how = |content: &Content, stats: ShipStats| {
        lines(content, &report(stats), "Shift")
            .into_iter()
            .find_map(|line| match line {
                Line::Note(words, _) if words.starts_with("To add fuel") => Some(words),
                _ => None,
            })
    };
    let content = fixture();
    let empty = ShipStats {
        fuel: 0.0,
        cargo: 0.0,
        fuel_room: 16.0,
        ..stats()
    };
    assert_eq!(
        how(content, empty).unwrap(),
        "To add fuel: stand by a tank on the ship, hold Shift and right click it with a \
         Bucket of Water"
    );
    let mut no_buckets = content.clone();
    for item in &mut no_buckets.items {
        item.fluid_capacity = None;
    }
    let words = how(&no_buckets, empty).unwrap();
    assert!(words.starts_with("To add fuel: pipe Water into a tank"));
    // Full tanks or none need more tanks, and a ship with fuel for
    // everywhere needs nothing.
    let full = ShipStats {
        fuel_room: 0.0,
        ..empty
    };
    let plenty = ShipStats {
        fuel: 1000.0,
        fuel_room: 16.0,
        ..stats()
    };
    // Nor does fuel help one that's too heavy, or that it'd make so.
    let heavy = ShipStats {
        hull: 400.0,
        ..empty
    };
    let laden = ShipStats {
        hull: 199.5,
        ..empty
    };
    assert_eq!(laden.problems(1.0), []);
    for stats in [full, plenty, heavy, laden] {
        assert_eq!(how(content, stats), None, "{stats:?}");
    }
}

/// No tank at all, or only one of something else.
#[test]
fn a_ship_with_no_tank_for_fuel_isnt_told_its_tanks_are_full() {
    let report = report(ShipStats {
        fuel: 0.0,
        fuel_room: 0.0,
        ..stats()
    });
    let lines = lines(fixture(), &report, "Shift");
    let says = |words: &str| {
        (lines.iter()).any(|line| matches!(line, Line::Under(under, _) if under.contains(words)))
    };
    assert!(
        says("short, and it has no tank for fuel: add one"),
        "{lines:#?}"
    );
    assert!(!says("tanks are full"), "{lines:#?}");
}

/// Fuel weighs: more of it isn't all a ship may need.
#[test]
fn fuel_too_heavy_to_lift_asks_for_thrusters_too() {
    let report = report(ShipStats {
        lift: 200.0,
        ..stats()
    });
    let lines = lines(fixture(), &report, "Shift");
    // 187 and 107.8 more, of 200.
    let heavy = "That much fuel would make it 95 too heavy: add thrusters too";
    assert_eq!(lines.last(), Some(&under(heavy, Tone::Bad)));
}

/// Trips aren't free for want of anything to burn fuel.
#[test]
fn a_ship_with_no_thruster_says_nothing_of_where_to() {
    let report = report(ShipStats {
        lift: 0.0,
        burn: 0.0,
        ..stats()
    });
    let lines = lines(fixture(), &report, "Shift");
    assert_eq!(
        lines[1],
        note("Nothing lifts it: add a thruster", Tone::Bad)
    );
    assert!(!lines.contains(&Line::Heading("Where it could go".into())));
    // Nor that its full tank is empty, as nothing burns what's in it.
    let fuel = |line: &Line| matches!(line, Line::Pair(name, ..) if name.starts_with("Fuel"));
    assert!(!lines.iter().any(fuel));
}

#[test]
fn a_trip_no_fuel_covers_is_out_of_reach() {
    let report = report(ShipStats {
        burn: 0.03,
        ..stats()
    });
    let lines = lines(fixture(), &report, "Shift");
    let far = pair(&lines, "Masses");
    assert_eq!(far, ("Out of reach".into(), Tone::Bad));
    // Nothing's near enough for this one, so it isn't fuel it needs.
    let hungry = self::report(ShipStats {
        burn: 0.4,
        ..stats()
    });
    let (words, _) = verdict(fixture(), &hungry);
    assert_eq!(words, "Can't get anywhere");
}

/// With no ship to add up, only what's wrong is said.
#[test]
fn a_pad_with_no_ship_says_only_why() {
    let report = ShipReport {
        problems: vec![Problem::NoSeat],
        ..default()
    };
    assert_eq!(
        lines(fixture(), &report, "Shift"),
        [
            Line::Heading("Fix first".into()),
            note(&problem_words(&Problem::NoSeat), Tone::Bad),
        ]
    );
}

/// Nor is it fuel a ship needs if it couldn't lift what it's short of.
#[test]
fn fuel_that_wont_lift_isnt_what_it_needs() {
    let full = report(ShipStats {
        hull: 197.0,
        cargo: 0.0,
        fuel: 0.0,
        fuel_room: 16.0,
        ..stats()
    });
    assert_eq!(full.problems, []);
    assert_eq!(verdict(fixture(), &full).0, "Can't get anywhere");
}

#[test]
fn the_parts_of_a_weight_add_up_to_it() {
    let report = report(ShipStats {
        hull: 81.5,
        cargo: 1016.0,
        carried: 0.5,
        lift: 3000.0,
        ..stats()
    });
    let lines = lines(fixture(), &report, "Shift");
    assert_eq!(
        pair(&lines, "Weight, of what it lifts here").0,
        "1,098 of 3,000"
    );
    assert_eq!(
        pair(&lines, "Blocks + cargo and fuel + carried").0,
        "81.5 + 1,016 + 0.5"
    );
}

#[test]
fn weights_never_read_as_lifted_when_they_are_not() {
    assert_eq!((up(150.4), down(150.4)), ("151".into(), "150".into()));
    // What adding up floats leaves over isn't a unit.
    assert_eq!((up(150.0001), down(149.9999)), ("150".into(), "150".into()));
}

#[test]
fn the_minimap_makes_room_for_the_screen() {
    let mut app = App::new();
    app.add_systems(Update, clear_corner);
    let corner = app.world_mut().spawn((HudCorner, Visibility::default()));
    let corner = corner.id();
    let shown = |app: &mut App| {
        app.update();
        app.world().get::<Visibility>(corner) == Some(&Visibility::Inherited)
    };
    assert!(shown(&mut app));
    let screen = app.world_mut().spawn(ShipScreen { pos: IVec3::ZERO });
    let screen = screen.id();
    assert!(!shown(&mut app));
    app.world_mut().despawn(screen);
    assert!(shown(&mut app));
}
