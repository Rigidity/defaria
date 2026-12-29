use std::{collections::HashMap, sync::LazyLock};

use super::*;
use crate::{
    content::{block, fixture},
    testing::test_content,
};

/// Blocks by hand, everything else air.
#[derive(Default, Clone)]
struct Blocks(HashMap<IVec3, BlockState>);

impl Blocks {
    fn set(&mut self, from: [i32; 3], to: [i32; 3], state: BlockState) {
        for x in from[0]..=to[0] {
            for y in from[1]..=to[1] {
                for z in from[2]..=to[2] {
                    self.0.insert(IVec3::new(x, y, z), state);
                }
            }
        }
    }

    fn one(&mut self, at: [i32; 3], state: BlockState) {
        self.set(at, at, state);
    }

    fn find(&self, at: IVec3) -> Layout {
        find(&CONTENT, at, |pos| {
            Some(self.0.get(&pos).copied().unwrap_or(BlockState::AIR))
        })
    }

    /// From the pad.
    fn ship(&self) -> Layout {
        self.find(PAD)
    }
}

/// The fixture's, and a pad with room for a bigger ship.
static CONTENT: LazyLock<Content> = LazyLock::new(|| {
    test_content(&[(
        "blocks/big_pad.json5",
        r##"{
            model: "fixture:cube",
            textures: { all: "fixture:machine_side" },
            launch_pad: {
                max_size: 13, height: 8,
                outline: { ship: "#7fe0ff", problem: "#ff6a4a" },
            },
        }"##,
    )])
});

const PAD: IVec3 = IVec3::ZERO;
const SEAT: IVec3 = IVec3::new(2, 2, 2);

/// A 5 by 5 pad from the origin, and a sealed 5 by 5 by 4 box of planks on
/// it with a seat inside: 100 blocks, less its 3 by 3 by 2 inside, and the
/// seat.
fn boxed() -> Blocks {
    let mut blocks = Blocks::default();
    blocks.set([0, 0, 0], [4, 0, 4], block("launch_pad"));
    blocks.set([0, 1, 0], [4, 4, 4], block("planks"));
    blocks.set([1, 2, 1], [3, 3, 3], BlockState::AIR);
    blocks.one([2, 2, 2], block("ship_seat"));
    blocks
}

fn sorted(mut positions: Vec<IVec3>) -> Vec<[i32; 3]> {
    positions.sort_by_key(|pos| pos.to_array());
    positions.into_iter().map(|pos| pos.to_array()).collect()
}

#[test]
fn a_ship_is_what_is_joined_to_its_seat() {
    let mut blocks = boxed();
    // The seat isn't joined to the floor under it by a gap: it stands on
    // it. Something loose beside the hull's corner, touching only its edge.
    blocks.set([0, 1, 0], [0, 4, 0], BlockState::AIR);
    blocks.one([0, 5, 0], block("stone"));
    let ship = blocks.ship();
    assert_eq!(ship.problems, []);
    assert_eq!(ship.blocks.len(), 100 - 18 - 4 + 1);
    assert_eq!(ship.loose, 1);
    // The seat's voxel is air too: it's half a block.
    assert_eq!(ship.cabin.len(), 18);
    assert!(ship.cabin.contains(&SEAT));
    let pad = ship.pad.unwrap();
    assert_eq!((pad.min, pad.max), (IVec3::Y, IVec3::new(4, 6, 4)));
    // From any of the pad's blocks, it's the same ship.
    let again = blocks.find(IVec3::new(4, 0, 3));
    assert_eq!(sorted(again.blocks), sorted(ship.blocks));
    assert_eq!(again.pad, ship.pad);
}

/// A pad's controls find it from beside it, on the ground it's sunk in or
/// lies on, and at its corners, but not a block away; and they're no part of
/// the ship, though it reaches the pad's edge beside them.
#[test]
fn a_pads_controls_touch_it() {
    let ship = boxed().ship();
    let controls = block("launch_controller");
    for at in [
        [2, 0, 5],
        [2, 1, 5],
        [2, -1, 5],
        [-1, 1, -1],
        [5, 0, 4],
        [3, -1, 3],
    ] {
        let mut blocks = boxed();
        blocks.one(at, controls);
        assert_eq!(blocks.find(at.into()), ship, "{at:?}");
    }
    for at in [[2, 0, 6], [2, 2, 5], [6, 1, 5]] {
        let mut blocks = boxed();
        blocks.one(at, controls);
        let problems = blocks.find(at.into()).problems;
        assert_eq!(problems, [Problem::NoPad], "{at:?}");
    }
    // Beside two pads, the nearer one: its side before another's edge.
    let mut blocks = boxed();
    blocks.set([6, 1, 0], [7, 1, 1], block("launch_pad"));
    blocks.one([5, 1, 1], controls);
    let near = blocks.find(IVec3::new(5, 1, 1)).pad.unwrap();
    assert_eq!(near.min, IVec3::new(6, 2, 0));
}

#[test]
fn grass_and_what_cant_be_mined_stay_behind() {
    let mut blocks = boxed();
    let unmineable = fixture()
        .blocks
        .iter()
        .find(|block| !block.mineable)
        .unwrap()
        .default_state();
    let grass = block("tuft");
    assert!(fixture().state(grass).replaceable);
    blocks.one([0, 5, 0], unmineable);
    blocks.one([1, 5, 1], grass);
    // Beside the pad's space, they aren't in the way either.
    blocks.one([5, 1, 2], grass);
    blocks.one([-1, 1, 2], unmineable);
    let ship = blocks.ship();
    assert_eq!(ship.problems, []);
    assert_eq!((ship.blocks.len(), ship.loose), (83, 0));
}

#[test]
fn a_ship_reaching_out_of_its_pads_space_is_refused() {
    // Sideways, and over the pad's 6 blocks.
    for (out, inside) in [([5, 2, 2], None), ([2, 7, 2], Some([2, 5, 2]))] {
        let mut blocks = boxed();
        if let Some(from) = inside {
            blocks.set(from, [2, 6, 2], block("planks"));
        }
        blocks.one(out, block("planks"));
        let ship = blocks.ship();
        assert_eq!(ship.problems, [Problem::SticksOut(6)]);
        assert_eq!(ship.in_the_way, [IVec3::from(out)]);
        assert!(!ship.blocks.contains(&IVec3::from(out)));
    }
}

#[test]
fn the_pad_has_to_be_a_whole_rectangle_of_its_size() {
    let mut blocks = boxed();
    blocks.one([5, 0, 0], block("launch_pad"));
    assert_eq!(blocks.ship().problems, [Problem::PadShape]);
    blocks.set([0, 0, 0], [6, 0, 6], block("launch_pad"));
    assert_eq!(blocks.ship().problems, []);
    blocks.set([0, 0, 0], [7, 0, 6], block("launch_pad"));
    let ship = blocks.ship();
    assert_eq!(ship.problems, [Problem::PadTooBig(7)]);
    assert!(ship.blocks.is_empty());
}

#[test]
fn a_ship_has_one_seat_over_a_pad() {
    let mut blocks = boxed();
    blocks.one([1, 2, 1], block("ship_seat"));
    let two = blocks.ship();
    assert_eq!(two.problems, [Problem::ManySeats(2)]);
    assert_eq!(sorted(two.in_the_way), [[1, 2, 1], SEAT.to_array()]);
    blocks.set([1, 2, 1], [3, 3, 3], BlockState::AIR);
    assert_eq!(blocks.ship().problems, [Problem::NoSeat]);
}

#[test]
fn what_isnt_loaded_isnt_guessed_at() {
    let blocks = boxed();
    let ship = find(fixture(), PAD, |pos| {
        (pos.y < 5).then(|| blocks.0.get(&pos).copied().unwrap_or(BlockState::AIR))
    });
    assert_eq!(ship.problems, [Problem::NotLoaded]);
    assert!(ship.blocks.is_empty());
}

#[test]
fn a_gap_in_the_cabin_is_found() {
    let holes = [
        vec![[4, 3, 2]],
        // The roof, and the floor, which the pad under it doesn't close.
        vec![[1, 4, 3]],
        vec![[3, 1, 3]],
        vec![[4, 3, 2], [2, 2, 0], [2, 4, 2]],
        // A window's worth.
        vec![
            [1, 2, 4],
            [2, 2, 4],
            [3, 2, 4],
            [1, 3, 4],
            [2, 3, 4],
            [3, 3, 4],
        ],
    ];
    for holes in holes {
        let mut blocks = boxed();
        for &hole in &holes {
            blocks.one(hole, BlockState::AIR);
        }
        let ship = blocks.ship();
        assert_eq!(ship.problems, [Problem::Gaps(holes.len() as u32)]);
        let mut holes = holes.clone();
        holes.sort();
        assert_eq!(sorted(ship.gaps), holes);
        assert!(ship.cabin.is_empty());
    }
}

#[test]
fn an_open_platform_has_no_cabin_to_point_at() {
    let mut blocks = boxed();
    blocks.set([0, 2, 0], [4, 4, 4], BlockState::AIR);
    blocks.one([2, 2, 2], block("ship_seat"));
    let ship = blocks.ship();
    assert_eq!(ship.problems, [Problem::Gaps(0)]);
    assert_eq!(ship.blocks.len(), 26);
}

/// Glass closes a cabin, a slab only on the side it covers, and a crossed
/// plant not at all.
#[test]
fn a_cabin_is_closed_by_what_covers_a_side() {
    let content = fixture();
    let slab = |half: &str| {
        let slab = content.block("fixture:slab(fixture:planks)").unwrap();
        slab.state(&[("half", half)]).unwrap()
    };
    let with = |at: [i32; 3], state: BlockState| {
        let mut blocks = boxed();
        blocks.one(at, state);
        blocks.ship().problems
    };
    assert_eq!(with([4, 2, 2], block("glass")), []);
    assert_eq!(with([2, 4, 2], slab("bottom")), []);
    assert_eq!(with([2, 4, 2], slab("top")), []);
    assert_eq!(with([4, 2, 2], slab("bottom")), [Problem::Gaps(1)]);
}

/// The cabin's over the seat, whatever the seat's shape; with something
/// there, it has none, however closed in the seat is.
#[test]
fn the_cabin_is_over_the_seat() {
    let content = test_content(&[(
        "blocks/chair.json5",
        r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" }, ship: { seat: true } }"#,
    )]);
    let chair = content.default_state("test:chair").unwrap();
    for (seat, air) in [(block("ship_seat"), 18), (chair, 17)] {
        let look = |blocks: &Blocks| {
            find(&content, PAD, |pos| {
                Some(blocks.0.get(&pos).copied().unwrap_or(BlockState::AIR))
            })
        };
        let mut blocks = boxed();
        blocks.one([2, 2, 2], seat);
        let ship = look(&blocks);
        assert_eq!((ship.problems, ship.cabin.len()), (vec![], air));
        // However little of it is filled.
        let slab = content.block("fixture:slab(fixture:planks)").unwrap();
        blocks.one([2, 3, 2], slab.state(&[("half", "bottom")]).unwrap());
        assert_eq!(look(&blocks).problems, [Problem::NoRoom]);
        blocks.one([2, 3, 2], block("planks"));
        assert_eq!(look(&blocks).problems, [Problem::NoRoom]);
        // Without a roof too: covering the seat's no way to close it in.
        blocks.set([1, 4, 1], [3, 4, 3], BlockState::AIR);
        assert_eq!(look(&blocks).problems, [Problem::NoRoom]);
    }
}

/// The proposal's first ship: 71 of blocks, a full tank and a full pack.
fn first_ship() -> ShipStats {
    ShipStats {
        blocks: 50,
        hull: 71.0,
        cargo: 16.0,
        carried: 100.0,
        lift: 300.0,
        burn: 0.01,
        fuel: 16.0,
        fuel_weight: 1.0,
        travellers: 1,
        life_support: 1,
        ..default()
    }
}

#[test]
fn weight_lift_and_life_support_decide_whether_it_lifts() {
    let ship = first_ship();
    assert_eq!(ship.problems(1.0), []);
    let one = ShipStats {
        lift: 150.0,
        ..ship
    };
    assert_eq!(one.problems(1.0), [Problem::TooHeavy(37.0)]);
    // Lighter where gravity is weaker.
    assert_eq!(one.problems(0.6), []);
    let none = ShipStats {
        lift: 0.0,
        life_support: 0,
        ..ship
    };
    let short = Problem::LifeSupport {
        travellers: 1,
        room: 0,
    };
    assert_eq!(none.problems(1.0), [Problem::NoThruster, short]);
}

#[test]
fn trips_take_fuel_by_weight_gravity_and_distance() {
    let content = fixture();
    let ship = first_ship();
    let trips = trips(content, &ship);
    let names: Vec<&str> = trips.iter().map(|trip| trip.to.name.as_str()).collect();
    // The planets with a `space`, nearest first.
    assert_eq!(names, ["Rock World", "Masses"]);
    let near = &trips[0];
    // 187 × 0.01 × (2 × 1 + 1).
    assert!((near.fuel - 5.61).abs() < 1e-3, "{}", near.fuel);
    assert_eq!((near.short, near.back), (None, None));
    // 187 × 0.01 × 42, and what's added has to be lifted too.
    let far = &trips[1];
    let Some(Short::By(more)) = far.short else {
        panic!("{far:?}");
    };
    let with = (ship.weight() + more) * 0.01 * 42.0;
    assert!((with - (ship.fuel + more)).abs() < 1e-2, "{more}");
    // What it says it takes is what it'd have.
    assert!((far.fuel - with).abs() < 1e-2, "{}", far.fuel);
    assert_eq!((far.back, far.over), (None, None));

    // Leaving takes less where gravity is weaker: 187 × 0.01 × (2 × 0.8 + 1).
    let mut there = content.clone();
    there.set_planet("fixture:rocks").unwrap();
    let home = self::trips(&there, &ship)[0];
    assert_eq!(home.to.id, "fixture:home");
    assert!((home.fuel - 4.862).abs() < 1e-3, "{}", home.fuel);
}

/// Fuel weighs, so what a trip is short of may be more than it lifts.
#[test]
fn fuel_a_ship_cant_lift_is_no_answer() {
    let ship = ShipStats {
        lift: 200.0,
        ..first_ship()
    };
    assert_eq!(ship.problems(1.0), []);
    let trips = trips(fixture(), &ship);
    assert_eq!(trips[0].over, None);
    let far = &trips[1];
    let Some(Short::By(more)) = far.short else {
        panic!("{far:?}");
    };
    assert!((far.over.unwrap() - (187.0 + more - 200.0)).abs() < 1e-3);
}

#[test]
fn not_being_able_to_come_back_is_only_a_warning() {
    let content = fixture();
    let to_rocks = |stats: &ShipStats| trips(content, stats)[0];
    // Enough to get there, and not back.
    let trip = to_rocks(&ShipStats {
        fuel: 7.0,
        ..first_ship()
    });
    assert_eq!(trip.short, None);
    // 187 less the 5.61 it burnt, × 0.01 × (2 × 0.8 + 1), of which 1.39 is
    // left, and what's added has to be lifted too.
    let Some(Back::Fuel(Short::By(more))) = trip.back else {
        panic!("{trip:?}");
    };
    let expected = (181.39 * 0.026 - 1.39) / (1.0 - 0.026);
    assert!((more - expected).abs() < 1e-3, "{more}");
    let exact = to_rocks(&ShipStats {
        hull: 70.615,
        cargo: 4.128,
        carried: 0.,
        fuel: 4.128,
        ..first_ship()
    });
    assert_eq!(fuel_litres(exact.fuel), 2243);
    assert_eq!(exact.back, None);
    // The last fraction of an outbound litre isn't there for the return.
    let tight = to_rocks(&ShipStats {
        hull: 174.,
        cargo: 10.170,
        carried: 0.,
        fuel: 10.170,
        ..first_ship()
    });
    assert_eq!(fuel_litres(tight.fuel), 5526);
    assert!(matches!(tight.back, Some(Back::Fuel(_))));
    // From a planet of less gravity to home, whose gravity it can't leave.
    let mut there = content.clone();
    there.set_planet("fixture:rocks").unwrap();
    let ship = ShipStats {
        lift: 160.0,
        ..first_ship()
    };
    assert_eq!(ship.problems(0.8), []);
    let trips = trips(&there, &ship);
    let home = trips.iter().find(|trip| trip.to.id == "fixture:home");
    let home = home.unwrap();
    assert_eq!(home.short, None);
    assert!(matches!(home.back, Some(Back::TooHeavy(_))), "{home:?}");
}

#[test]
fn fuel_that_cant_lift_itself_is_never_enough() {
    let ship = ShipStats {
        burn: 0.03,
        ..first_ship()
    };
    // Each block added burns 1.26 more.
    assert_eq!(trips(fixture(), &ship)[1].short, Some(Short::Never));
}

#[test]
fn planets_with_no_space_have_no_trips() {
    let mut content = fixture().clone();
    content.set_planet("fixture:trees").unwrap();
    assert!(trips(&content, &first_ship()).is_empty());
}

/// Walls with no roof have the roof as their gaps, all at one height, over
/// the seat's too.
#[test]
fn a_missing_roof_is_outlined_where_it_goes() {
    // As high inside as the seat and the voxel over it.
    let mut blocks = boxed();
    blocks.set([1, 4, 1], [3, 4, 3], BlockState::AIR);
    let ship = blocks.ship();
    assert_eq!(ship.problems, [Problem::Gaps(9)]);
    assert!(ship.gaps.iter().all(|gap| gap.y == 4), "{:?}", ship.gaps);
    assert_closes(&blocks);
    // And with no top to the walls, over them, out to where it rests on
    // them.
    blocks.set([0, 4, 0], [4, 4, 4], BlockState::AIR);
    let ship = blocks.ship();
    assert_eq!(ship.problems, [Problem::Gaps(21)]);
    assert!(ship.gaps.iter().all(|gap| gap.y == 4), "{:?}", ship.gaps);
    assert_closes(&blocks);
}

/// Walls with no roof yet get a level one, however little of the floor the
/// machines leave free.
#[test]
fn a_roof_over_machines_is_level_too() {
    for (long, wide, free) in [(2, 2, 0), (2, 2, 1), (3, 3, 0), (3, 3, 4), (5, 4, 0)] {
        for (x, z) in (1..=long).flat_map(|x| (1..=wide).map(move |z| (x, z))) {
            let mut blocks = Blocks::default();
            blocks.set([0, 0, 0], [6, 0, 6], block("launch_pad"));
            blocks.set([0, 1, 0], [long + 1, 3, wide + 1], block("planks"));
            blocks.set([1, 3, 1], [long, 3, wide], BlockState::AIR);
            let floor = (1..=long).flat_map(|x| (1..=wide).map(move |z| [x, 2, z]));
            for at in floor.take(free) {
                blocks.one(at, BlockState::AIR);
            }
            blocks.one([x, 2, z], block("ship_seat"));
            let gaps = blocks.ship().gaps;
            let level = gaps.iter().all(|gap| gap.y == 4);
            let size = (long * wide + 2 * (long + wide)) as usize;
            assert!(level && gaps.len() == size, "seat at {x}, {z}: {gaps:?}");
            assert_closes(&blocks);
        }
    }
}

/// Fills in every gap found, which leaves a cabin.
#[track_caller]
fn assert_closes(blocks: &Blocks) {
    let mut filled = blocks.clone();
    let gaps = blocks.ship().gaps;
    for &gap in &gaps {
        filled.one(gap.to_array(), block("planks"));
    }
    let ship = filled.ship();
    assert_eq!((ship.problems, ship.loose), (vec![], 0), "filled {gaps:?}");
    assert!(!ship.cabin.is_empty());
}

/// `whole` with each of `holes` made in it has those as its gaps.
#[track_caller]
fn assert_holes(whole: &Blocks, holes: &[&[[i32; 3]]]) {
    assert_eq!(whole.ship().problems, []);
    for &holes in holes {
        assert_gaps(whole, holes, holes);
    }
}

#[track_caller]
fn assert_gaps(whole: &Blocks, holes: &[[i32; 3]], gaps: &[[i32; 3]]) {
    let mut blocks = whole.clone();
    for &hole in holes {
        blocks.one(hole, BlockState::AIR);
    }
    let mut gaps = gaps.to_vec();
    gaps.sort();
    assert_eq!(sorted(blocks.ship().gaps), gaps, "holes at {holes:?}");
    assert_closes(&blocks);
}

/// The trial's sample ship: rounded, with no posts at its corners, on
/// thrusters. `room` is what's around its seat.
fn rounded(room: [&str; 2]) -> Blocks {
    let rows = [
        ["Tk.T", "....", "....", "...."],
        ["####", "####", "####", "####"],
        [".##.", room[0], room[1], ".##."],
        [".##.", "#..#", "#..#", ".##."],
        [".##.", "####", "####", ".##."],
    ];
    let mut whole = Blocks::default();
    whole.set([0, 0, 0], [4, 0, 4], block("launch_pad"));
    for (y, layer) in rows.iter().enumerate() {
        for (z, row) in layer.iter().enumerate() {
            for (x, cell) in row.chars().enumerate() {
                let state = match cell {
                    '#' => block("planks"),
                    'T' => block("thruster"),
                    'k' => block("tank"),
                    'S' => block("ship_seat"),
                    _ => continue,
                };
                // The thrusters are under the second row.
                let z = if y == 0 { z + 1 } else { z };
                whole.one([x as i32, y as i32 + 1, z as i32], state);
            }
        }
    }
    whole
}

/// Whatever's missing is outlined where it was.
#[test]
fn gaps_are_in_the_hull_with_no_corner_posts() {
    let whole = rounded(["#S.#", "#..#"]);
    assert_holes(
        &whole,
        &[
            &[[1, 4, 3], [2, 4, 3]],
            &[[1, 4, 0], [2, 4, 0]],
            &[[3, 4, 1], [3, 4, 2]],
            &[[2, 3, 0], [3, 4, 2]],
            // The floor, between the thrusters and clear of them.
            &[[2, 2, 1]],
            &[[1, 2, 2]],
            &[[1, 5, 1]],
            &[[1, 5, 1], [2, 5, 1], [1, 5, 2], [2, 5, 2]],
        ],
    );
    // With all of a wall gone, nothing says that it wasn't further in.
    assert_gaps(
        &whole,
        &[[1, 3, 3], [2, 3, 3], [1, 4, 3], [2, 4, 3]],
        &[[1, 3, 2], [2, 3, 2], [1, 4, 2], [2, 4, 2]],
    );
    // At the floor's edge, out to where the walls are.
    assert_gaps(&whole, &[[0, 2, 2], [1, 2, 2]], &[[1, 2, 2]]);
}

/// The seat's voxel is open, being half a block, and hemmed in by what's
/// beside it, but it's never what to fill.
#[test]
fn the_seat_is_never_a_gap() {
    // Something beside the seat, and in front of it, as in the trial's.
    let whole = rounded(["#S##", "##.#"]);
    assert_holes(
        &whole,
        &[&[[1, 3, 0]], &[[0, 3, 1]], &[[1, 3, 0], [1, 4, 0]]],
    );
    // What's behind what's beside it needs no filling.
    assert_gaps(&whole, &[[1, 3, 0], [2, 3, 0]], &[[1, 3, 0]]);
    assert_gaps(&whole, &[[0, 3, 1], [0, 3, 2]], &[[0, 3, 1]]);
    // A whole wall, over what's at its foot.
    let wall = [[1, 3, 3], [2, 3, 3], [1, 4, 3], [2, 4, 3]];
    assert_gaps(&whole, &wall, &[[1, 4, 2], [2, 4, 2]]);

    // At a wall whose foot is gone, floor and all.
    let mut edge = boxed();
    edge.one(SEAT.to_array(), BlockState::AIR);
    edge.one([3, 2, 2], block("ship_seat"));
    edge.set([4, 1, 0], [4, 2, 4], BlockState::AIR);
    assert_eq!(sorted(edge.ship().gaps), [[4, 2, 1], [4, 2, 2], [4, 2, 3]]);

    // A cockpit no bigger than its pilot.
    let mut cockpit = Blocks::default();
    cockpit.set([0, 0, 0], [4, 0, 4], block("launch_pad"));
    cockpit.set([1, 1, 1], [3, 4, 3], block("planks"));
    cockpit.one(SEAT.to_array(), block("ship_seat"));
    cockpit.one([2, 3, 2], BlockState::AIR);
    assert_holes(
        &cockpit,
        &[
            &[[1, 2, 2]],
            &[[2, 2, 1], [2, 3, 1]],
            // Windows on most sides of the pilot's head.
            &[[1, 3, 2], [2, 3, 1], [3, 3, 2]],
            // And over it.
            &[[2, 4, 2], [1, 3, 2], [3, 3, 2]],
        ],
    );
}

/// A hole with more of the ship around it outside is still the hole, not
/// everywhere past it that's open.
#[test]
fn a_gap_is_the_hole_not_whats_outside_it() {
    // On two rows of engines, two high.
    let mut raised = Blocks::default();
    raised.set([0, 0, 0], [4, 0, 4], block("launch_pad"));
    raised.set([0, 3, 0], [4, 6, 4], block("planks"));
    raised.set([1, 4, 1], [3, 5, 3], BlockState::AIR);
    raised.one([2, 4, 2], block("ship_seat"));
    raised.set([0, 1, 0], [0, 2, 4], block("thruster"));
    raised.set([4, 1, 0], [4, 2, 4], block("thruster"));
    assert_holes(
        &raised,
        &[
            &[[1, 3, 2]],
            &[[1, 3, 1], [1, 3, 2]],
            &[[1, 3, 2], [4, 5, 2]],
        ],
    );
    // With a floor and a roof that stick out past a wall.
    let mut porch = boxed();
    porch.set([0, 0, 0], [6, 0, 4], block("launch_pad"));
    porch.set([5, 1, 0], [6, 1, 4], block("planks"));
    porch.set([5, 4, 0], [6, 4, 4], block("planks"));
    assert_holes(
        &porch,
        &[
            &[[4, 3, 2]],
            &[[4, 2, 2], [4, 3, 2]],
            &[[4, 3, 1], [4, 3, 2]],
            &[[4, 3, 2], [2, 4, 2]],
        ],
    );
}

/// Blocks past the pad's space never join the ship, so they're no way to
/// close it.
#[test]
fn a_cabin_open_at_the_edge_of_the_space_cant_be_closed_there() {
    let mut blocks = Blocks::default();
    blocks.set([0, 0, 0], [4, 0, 4], block("launch_pad"));
    blocks.set([0, 1, 0], [4, 6, 4], block("planks"));
    blocks.set([1, 5, 1], [3, 6, 3], BlockState::AIR);
    blocks.one([2, 5, 2], block("ship_seat"));
    let ship = blocks.ship();
    assert_eq!((ship.problems, ship.gaps), (vec![Problem::AtEdge], vec![]));
    // What can be filled is still said.
    blocks.one([4, 5, 2], BlockState::AIR);
    let ship = blocks.ship();
    assert_eq!(ship.problems, [Problem::AtEdge, Problem::Gaps(1)]);
    assert_eq!(ship.gaps, [IVec3::new(4, 5, 2)]);
    // The seat as high as the space goes.
    blocks.set([1, 5, 1], [3, 5, 3], block("planks"));
    blocks.one([4, 5, 2], block("planks"));
    blocks.one([2, 6, 2], block("ship_seat"));
    let ship = blocks.ship();
    assert_eq!((ship.problems, ship.gaps), (vec![Problem::AtEdge], vec![]));
}

/// One wall missing from a cockpit no bigger than its pilot, and two walls
/// with nothing over them, which are no cabin yet.
#[test]
fn a_cabin_has_to_be_mostly_there() {
    let mut blocks = Blocks::default();
    blocks.set([0, 0, 0], [4, 0, 4], block("launch_pad"));
    blocks.set([1, 1, 1], [3, 4, 3], block("planks"));
    blocks.one(SEAT.to_array(), block("ship_seat"));
    blocks.set([2, 3, 2], [2, 3, 3], BlockState::AIR);
    assert_eq!(blocks.ship().gaps, [IVec3::new(2, 3, 3)]);

    let mut blocks = boxed();
    blocks.set([1, 2, 1], [4, 4, 4], BlockState::AIR);
    blocks.one(SEAT.to_array(), block("ship_seat"));
    assert_eq!(blocks.ship().problems, [Problem::Gaps(0)]);
}

/// A box on a pad with room to spare, 3 by 3 by 3 inside, its seat between
/// machines at the back wall. Its floor and roof stick out this far.
fn lodge(floor: i32, roof: i32) -> Blocks {
    let mut lodge = Blocks::default();
    let pad = CONTENT.default_state("test:big_pad").unwrap();
    lodge.set([0, 0, 0], [12, 0, 12], pad);
    let around = |out: i32, y: i32| ([4 - out, y, 4 - out], [8 + out, y, 8 + out]);
    let (from, to) = around(floor, 1);
    lodge.set(from, to, block("planks"));
    let (from, to) = around(roof, 5);
    lodge.set(from, to, block("planks"));
    lodge.set([4, 2, 4], [8, 4, 8], block("planks"));
    lodge.set([5, 2, 5], [7, 4, 7], BlockState::AIR);
    lodge.one([5, 2, 5], block("tank"));
    lodge.one([6, 2, 5], block("ship_seat"));
    lodge.one([7, 2, 5], block("tank"));
    lodge
}

/// However many holes a cabin has, and whatever sticks out past them,
/// they're its gaps.
#[test]
fn several_holes_are_each_a_gap() {
    let [front, right, back, left] = [[6, 3, 8], [8, 3, 6], [6, 3, 4], [4, 3, 6]];
    let floor = [6, 1, 6];
    for (out, over) in [(0, 0), (0, 2), (1, 1), (2, 2), (3, 3)] {
        assert_holes(
            &lodge(out, over),
            &[
                &[front, right],
                &[front, back],
                &[front, right, back],
                &[front, right, back, left],
                &[front, right, floor],
                &[front, right, back, left, floor],
            ],
        );
    }
}

/// A hole that opens into a bay with walls of its own is still the gap, not
/// where the bay ends, though there's as much ship around the bay.
#[test]
fn a_hole_into_a_bay_is_the_gap() {
    for (floor, roof) in [(true, true), (true, false), (false, true)] {
        let bay = bay(floor, roof);
        assert_holes(
            &bay,
            &[
                &[[6, 3, 8]],
                &[[7, 4, 8]],
                &[[6, 2, 8], [6, 3, 8]],
                &[[5, 3, 8], [6, 3, 8]],
                &[[6, 3, 8], [8, 3, 6]],
            ],
        );
    }
}

/// A lodge with a bay past its front, three deep.
fn bay(floor: bool, roof: bool) -> Blocks {
    let mut bay = lodge(0, 0);
    bay.set([4, 1, 9], [4, 5, 11], block("planks"));
    bay.set([8, 1, 9], [8, 5, 11], block("planks"));
    if floor {
        bay.set([4, 1, 9], [8, 1, 11], block("planks"));
    }
    if roof {
        bay.set([4, 5, 9], [8, 5, 11], block("planks"));
    }
    bay
}

/// A lodge with a second room past a doorway in its front.
fn two_rooms() -> Blocks {
    let mut rooms = bay(true, true);
    rooms.set([4, 1, 12], [8, 5, 12], block("planks"));
    rooms.set([6, 2, 8], [6, 3, 8], BlockState::AIR);
    rooms
}

/// It's closed off from the pilot's, which is what has to be closed.
#[test]
fn an_open_second_room_is_closed_at_its_doorway() {
    let doorway = [[6, 2, 8], [6, 3, 8]];
    let roof: Vec<_> = (5..8)
        .flat_map(|x| (9..12).map(move |z| [x, 5, z]))
        .collect();
    assert_eq!(two_rooms().ship().problems, []);
    assert_gaps(&two_rooms(), &roof, &doorway);
    // A single hole in it, though, takes less.
    assert_holes(&two_rooms(), &[&[[6, 5, 10]], &[[8, 3, 10]]]);
}

/// All of a cockpit a block wide is one room, and so is what's over the
/// machines in one, though both are as narrow as a doorway.
#[test]
fn narrow_rooms_are_one_room() {
    let mut cockpit = Blocks::default();
    cockpit.set([0, 0, 0], [6, 0, 6], block("launch_pad"));
    cockpit.set([1, 1, 0], [3, 4, 5], block("planks"));
    cockpit.set([2, 2, 1], [2, 3, 4], BlockState::AIR);
    cockpit.one([2, 2, 1], block("ship_seat"));
    let roof = [[2, 4, 1], [2, 4, 2], [2, 4, 3], [2, 4, 4]];
    assert_holes(&cockpit, &[&roof, &[[2, 3, 5]], &[[2, 2, 5], [2, 3, 5]]]);

    let mut counter = Blocks::default();
    counter.set([0, 0, 0], [6, 0, 6], block("launch_pad"));
    counter.set([1, 1, 0], [5, 4, 6], block("planks"));
    counter.set([2, 2, 1], [4, 3, 5], BlockState::AIR);
    counter.set([2, 2, 5], [4, 2, 5], block("tank"));
    counter.one([3, 2, 1], block("ship_seat"));
    assert_holes(&counter, &[&[[2, 3, 6], [3, 3, 6], [4, 3, 6]]]);
}

/// Walls that are missing are outlined in line with those that aren't, not
/// where the floor and roof end.
#[test]
fn whole_walls_are_outlined_where_they_were() {
    // Less what's behind the machines, which close that side themselves.
    let machines = [[8, 2, 5], [5, 2, 4], [7, 2, 4]];
    let wall = |from: [i32; 3], to: [i32; 3]| {
        let mut wall = Blocks::default();
        wall.set(from, to, BlockState::AIR);
        (wall.0.into_keys().map(|pos| pos.to_array()))
            .filter(|pos| !machines.contains(pos))
            .collect::<Vec<_>>()
    };
    let front = wall([5, 2, 8], [7, 4, 8]);
    let right = wall([8, 2, 5], [8, 4, 7]);
    let back = wall([5, 2, 4], [7, 4, 4]);
    let roof = wall([5, 5, 5], [7, 5, 7]);
    let corner = [&front[..], &right].concat();
    for (out, over) in [(0, 0), (0, 1), (1, 1), (2, 2), (3, 3)] {
        assert_holes(&lodge(out, over), &[&front, &right, &back, &roof, &corner]);
    }
}

/// Walls too low to be round the pilot's head are no cabin yet: closing in
/// just the pilot would be no help.
#[test]
fn low_walls_are_no_cabin_yet() {
    for (long, wide) in [(2, 2), (2, 3), (3, 3), (4, 5)] {
        for (x, z) in (0..long).flat_map(|x| (0..wide).map(move |z| (x, z))) {
            let mut blocks = Blocks::default();
            blocks.set([0, 0, 0], [6, 0, 6], block("launch_pad"));
            blocks.set([0, 1, 0], [long + 1, 2, wide + 1], block("planks"));
            blocks.set([1, 2, 1], [long, 2, wide], BlockState::AIR);
            blocks.one([1 + x, 2, 1 + z], block("ship_seat"));
            let ship = blocks.ship();
            assert_eq!((ship.problems, ship.gaps), (vec![Problem::Gaps(0)], vec![]));
            // One of them as high as it should be is no better.
            blocks.set([0, 3, 0], [long + 1, 4, 0], block("planks"));
            assert_eq!(blocks.ship().gaps, [], "{long} by {wide}, seat at {x}, {z}");
        }
    }
    // A row more, and it only needs its roof.
    let mut blocks = lodge(0, 0);
    blocks.set([4, 4, 4], [8, 5, 8], BlockState::AIR);
    let ship = blocks.ship();
    assert!(ship.gaps.iter().all(|gap| gap.y == 4), "{:?}", ship.gaps);
    assert_eq!(ship.gaps.len(), 21);
    assert_closes(&blocks);
}

/// Whatever's knocked out of a ship, filling what's outlined closes it. In
/// one with a single room and no bay, it takes no more blocks than were
/// knocked out.
#[test]
fn filling_what_is_outlined_always_closes_the_cabin() {
    let ships = [
        (boxed(), true),
        (rounded(["#S.#", "#..#"]), true),
        (rounded(["#S##", "##.#"]), true),
        (lodge(0, 0), true),
        (lodge(0, 2), true),
        (lodge(2, 2), true),
        (bay(true, true), false),
        (bay(false, true), false),
        (two_rooms(), false),
    ];
    // The same numbers every time (xorshift).
    let mut state = 0x2545_f491_u32;
    let mut random = |below: usize| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as usize % below
    };
    let mut tried = 0;
    for (whole, fewest) in &ships {
        let is_hull = |pos: &IVec3| whole.0[pos] == block("planks");
        let mut hull: Vec<IVec3> = whole.0.keys().copied().filter(is_hull).collect();
        hull.sort_by_key(|pos| pos.to_array());
        for holes in (1..=6).cycle().take(120) {
            let mut blocks = whole.clone();
            let holes: Vec<IVec3> = (0..holes).map(|_| hull[random(hull.len())]).collect();
            for hole in &holes {
                blocks.one(hole.to_array(), BlockState::AIR);
            }
            let ship = blocks.ship();
            // Some knock off a part of the ship too.
            if ship.problems.is_empty() || ship.loose > 0 {
                continue;
            }
            assert!(!ship.gaps.is_empty(), "nothing outlined for {holes:?}");
            if *fewest {
                let gaps = &ship.gaps;
                assert!(gaps.len() <= holes.len(), "{gaps:?} for {holes:?}");
            }
            assert_closes(&blocks);
            tried += 1;
        }
    }
    assert!(tried > 200, "only {tried} had a hole in the cabin");
}
