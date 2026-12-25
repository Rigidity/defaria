use std::collections::HashMap;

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
        find(fixture(), at, |pos| {
            Some(self.0.get(&pos).copied().unwrap_or(BlockState::AIR))
        })
    }

    /// From the pad.
    fn ship(&self) -> Layout {
        self.find(PAD)
    }
}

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
    // From the seat, and from any of the pad's blocks, it's the same ship.
    for at in [SEAT, IVec3::new(4, 0, 3)] {
        let again = blocks.find(at);
        assert_eq!(sorted(again.blocks), sorted(ship.blocks.clone()));
        assert_eq!(again.pad, ship.pad);
    }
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
    let mut blocks = boxed();
    blocks.set([0, 0, 0], [4, 0, 4], block("stone"));
    assert_eq!(blocks.find(SEAT).problems, [Problem::NoPad]);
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

/// A seat that fills its voxel has its cabin beside or over it.
#[test]
fn a_whole_seat_has_its_cabin_beside_it() {
    let content = test_content(&[(
        "blocks/chair.json5",
        r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" }, ship: { seat: true } }"#,
    )]);
    let chair = content.default_state("test:chair").unwrap();
    let look = |blocks: &Blocks| {
        find(&content, PAD, |pos| {
            Some(blocks.0.get(&pos).copied().unwrap_or(BlockState::AIR))
        })
    };
    let mut blocks = boxed();
    blocks.one([2, 2, 2], chair);
    let ship = look(&blocks);
    assert_eq!(ship.problems, []);
    assert_eq!(ship.cabin.len(), 17);
    // In the hull, with the outside on its other side.
    blocks.one([2, 2, 2], BlockState::AIR);
    blocks.one([4, 2, 2], chair);
    let ship = look(&blocks);
    assert_eq!(ship.problems, []);
    assert_eq!(ship.cabin.len(), 18);
    blocks.one([2, 4, 2], BlockState::AIR);
    assert_eq!(look(&blocks).gaps, [IVec3::new(2, 4, 2)]);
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

/// An unfinished hull is all gaps: looking for them stops at the most
/// worth pointing out.
#[test]
fn a_hull_with_no_roof_has_as_many_gaps_as_are_shown() {
    let mut blocks = Blocks::default();
    blocks.set([0, 0, 0], [6, 0, 6], block("launch_pad"));
    blocks.set([0, 1, 0], [6, 3, 6], block("planks"));
    blocks.set([1, 2, 1], [5, 3, 5], BlockState::AIR);
    blocks.one([3, 2, 3], block("ship_seat"));
    let ship = blocks.ship();
    assert_eq!(ship.problems, [Problem::Gaps(25)]);
    assert!(ship.gaps.iter().all(|gap| gap.y == 3));
}
