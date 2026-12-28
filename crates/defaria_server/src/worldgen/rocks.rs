//! Rock formations on the land: where the planet's `rocks` placements
//! say, a boulder, an outcrop, a spire or an arch of one block (rock),
//! standing on the ground.
//!
//! As with pools, the world is split into square columns of cells (each
//! placement's `cell` blocks across), each with the placement's count of
//! formations, and everything about one (where it stands, its sizes,
//! which way it faces and leans, and the noise that roughens it) comes
//! from the seed, the placement and its cell alone, so every chunk a
//! formation reaches works out the same one. Each form is a shape worked
//! out voxel by voxel ([`Shape::distance`]), its surface pushed in and out
//! by 3D noise as much as the feature's `rough` says (at `rough` 1, by up
//! to half its size), so no two look stamped. A formation stands on the ground's top in the column it's
//! placed in; where the ground falls away under a part that stands on it
//! (a lump's foot, a leg), that part reaches down to the ground, so
//! nothing floats. It's left out where any part on the ground would be
//! at or under the sea's level (it would rest on the water), or over a
//! cave's mouth (it would cap the hole), as trees are.

use std::collections::HashSet;

use bevy::prelude::*;

use defaria_core::{
    content::{ROCK_REACH, Rocks, schema::RockFormDef},
    perlin::{Perlin, splitmix64},
};

/// How far apart, in blocks, the roughening noise's features are.
const GRAIN: f32 = 3.5;

/// One formation, placed.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedRock {
    /// Which of the planet's `rocks` placements it's of.
    pub kind: usize,
    /// Where it stands: the ground's top voxel under its middle.
    pub base: IVec3,
    /// Its voxels.
    pub blocks: HashSet<IVec3>,
    /// The columns it has voxels in.
    pub columns: HashSet<IVec2>,
}

impl PlacedRock {
    /// Its highest voxel's height.
    pub fn top(&self) -> i32 {
        (self.blocks.iter().map(|pos| pos.y).max()).unwrap_or(self.base.y)
    }

    /// Whether it has a voxel in the column at `(x, z)`.
    pub fn covers(&self, x: i32, z: i32) -> bool {
        self.columns.contains(&IVec2::new(x, z))
    }
}

/// A part of a formation, around where it stands (the ground's top at
/// `y` 0).
#[derive(Debug, Clone, Copy)]
enum Shape {
    /// A squashed ball, its middle at `middle`.
    Lump { middle: Vec3, radii: Vec3 },
    /// A flat-topped column with a flared foot.
    Column { radius: f32, height: f32 },
    /// A column narrowing to a point at `height`, leaning a little.
    Spire {
        radius: f32,
        height: f32,
        lean: Vec2,
    },
    /// Two legs and the half ring joining them, the legs `half_span`
    /// either way of the middle along `facing` (a unit vector).
    Arch {
        half_span: f32,
        legs: f32,
        thickness: f32,
        facing: Vec2,
    },
}

impl Shape {
    /// How far out of the shape `pos` is: under 1 inside, more outside.
    fn distance(&self, pos: Vec3) -> f32 {
        match *self {
            Shape::Lump { middle, radii } => ((pos - middle) / radii).length(),
            Shape::Column { radius, height } => {
                let up = (pos.y / height).clamp(0.0, 1.0);
                let width = radius * (0.76 + 0.24 * (1.0 - up).powi(3));
                (pos.xz().length() / width).max((pos.y - height).max(-pos.y) + 0.5)
            }
            Shape::Spire {
                radius,
                height,
                lean,
            } => {
                let up = (pos.y / height).clamp(0.0, 1.0);
                let width = radius * (1.0 - up).powf(0.7) + 0.6;
                let side = (pos.xz() - lean * pos.y.clamp(0.0, height)).length() / width;
                // Over its top, a point the noise can raise or break.
                side + (pos.y - height).max(0.0)
            }
            Shape::Arch {
                half_span,
                legs,
                thickness,
                facing,
            } => {
                let along = pos.xz().dot(facing);
                let across = pos.xz().perp_dot(facing);
                // How far from its middle line, in its plane: the legs up
                // to `legs`, then the half ring over them.
                let in_plane = if pos.y <= legs {
                    (along.abs() - half_span).abs()
                } else {
                    (Vec2::new(along, pos.y - legs).length() - half_span).abs()
                };
                Vec2::new(in_plane, across).length() / thickness
            }
        }
    }

    /// The box of offsets it reaches, roughened as much as it may be:
    /// half as far again from its middle.
    fn reach(&self) -> (Vec3, Vec3) {
        let (low, high) = match *self {
            Shape::Lump { middle, radii } => (middle - radii, middle + radii),
            Shape::Column { radius, height } => (
                Vec3::new(-radius, 0.0, -radius),
                Vec3::new(radius, height, radius),
            ),
            Shape::Spire {
                radius,
                height,
                lean,
            } => {
                let far = lean * height;
                let side = Vec2::splat(radius + 0.6);
                let (low, high) = (far.min(Vec2::ZERO) - side, far.max(Vec2::ZERO) + side);
                (
                    Vec3::new(low.x, 0.0, low.y),
                    Vec3::new(high.x, height + 1.0, high.y),
                )
            }
            Shape::Arch {
                half_span,
                legs,
                thickness,
                ..
            } => {
                let out = half_span + thickness;
                (
                    Vec3::new(-out, -thickness, -out),
                    Vec3::new(out, legs + half_span + thickness, out),
                )
            }
        };
        let (middle, half) = ((low + high) / 2.0, (high - low) / 2.0 * 1.5);
        (middle - half, middle + half)
    }
}

/// Where a planet's rock formations are.
pub struct Outcrops {
    seed: u64,
    rocks: Vec<Rocks>,
    /// The noise that roughens them.
    noise: Perlin,
}

impl Outcrops {
    pub fn new(seed: u64, rocks: Vec<Rocks>) -> Self {
        // Not the trees', structures', veins' or pools' cells.
        let seed = seed ^ 0x2c45_57a6_d5ee;
        Self {
            seed,
            rocks,
            noise: Perlin::new(seed),
        }
    }

    /// The placements' formations.
    pub fn rocks(&self) -> &[Rocks] {
        &self.rocks
    }

    /// Whether the planet has any.
    pub fn is_empty(&self) -> bool {
        self.rocks.is_empty()
    }

    /// The formations reaching into the columns from `min` to `max`, both
    /// included, in the order they're placed. `top` gives the height of
    /// the ground's top in a column (its top voxel is at `top - 1`), or
    /// none where nothing stands on it (a cave's mouth), `sea`
    /// the sea's level, and `blocked` whether a pool sunk into the land
    /// (a formation would rest on its fluid) or a structure lies in the
    /// columns between two corners.
    pub fn reaching(
        &self,
        min: IVec2,
        max: IVec2,
        top: impl Fn(i32, i32) -> Option<i32>,
        sea: i32,
        start: IVec2,
        biome: impl Fn(i32, i32) -> u8,
        blocked: impl Fn(IVec2, IVec2) -> bool,
    ) -> Vec<PlacedRock> {
        let mut placed = Vec::new();
        let reach = IVec2::splat(ROCK_REACH);
        let (low, high) = (min - reach, max + reach);
        for (kind, rocks) in self.rocks.iter().enumerate() {
            let cell = rocks.cell;
            for cx in low.x.div_euclid(cell)..=high.x.div_euclid(cell) {
                for cz in low.y.div_euclid(cell)..=high.y.div_euclid(cell) {
                    for (at, mut rng) in self.in_cell(kind, cx, cz) {
                        if (at - reach).cmpgt(max).any() || (at + reach).cmplt(min).any() {
                            continue;
                        }
                        if rocks.biome.is_some_and(|b| biome(at.x, at.y) != b) {
                            continue;
                        }
                        let shapes = shapes(rocks, &mut rng);
                        // Its columns, before working out its voxels,
                        // which is most of the cost.
                        let (from, to) = columns(&shapes);
                        let (from, to) = (at + from, at + to);
                        if from.cmpgt(max).any() || to.cmplt(min).any() || blocked(from, to) {
                            continue;
                        }
                        let Some(rock) = self.place(kind, at, &shapes, &top, sea, &mut rng) else {
                            continue;
                        };
                        // None within the clearing, by its nearest column.
                        let clearing = rocks.clearing as f32;
                        if clearing > 0.0
                            && (rock.columns.iter()).any(|c| {
                                c.as_vec2().length().min((*c - start).as_vec2().length())
                                    <= clearing
                            })
                        {
                            continue;
                        }
                        placed.push(rock);
                    }
                }
            }
        }
        placed
    }

    /// Where the formations of placement `kind` in cell `(cx, cz)` stand,
    /// each with its own numbers to work out the rest from.
    fn in_cell(&self, kind: usize, cx: i32, cz: i32) -> Vec<(IVec2, u64)> {
        let rocks = &self.rocks[kind];
        let mut rng = self.seed
            ^ (kind as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (cx as u32 as u64) << 32
            ^ cz as u32 as u64;
        splitmix64(&mut rng);
        let (whole, per_thousand) = rocks.count;
        let count = whole + u32::from(below(&mut rng, 1000) < per_thousand);
        (0..count)
            .map(|_| {
                let mut own = splitmix64(&mut rng);
                let cell = rocks.cell;
                let x = cx * cell + below(&mut own, cell as u64) as i32;
                let z = cz * cell + below(&mut own, cell as u64) as i32;
                (IVec2::new(x, z), own)
            })
            .collect()
    }

    /// The formation of placement `kind` made of `shapes`, standing on
    /// the ground at `at`, if it goes there.
    fn place(
        &self,
        kind: usize,
        at: IVec2,
        shapes: &[Shape],
        top: &impl Fn(i32, i32) -> Option<i32>,
        sea: i32,
        rng: &mut u64,
    ) -> Option<PlacedRock> {
        let base_top = top(at.x, at.y)?;
        if base_top <= sea {
            return None;
        }
        let base = IVec3::new(at.x, base_top - 1, at.y);
        let rough = self.rocks[kind].rock.rough;
        // Where in the noise this one is, so no two match.
        let offset = Vec3::new(
            below(rng, 4096) as f32 + 0.37,
            below(rng, 4096) as f32 + 0.61,
            below(rng, 4096) as f32 + 0.13,
        );
        let (low, high) = reach(shapes);
        let (low, high) = (low.floor().as_ivec3(), high.ceil().as_ivec3());
        let (mut blocks, mut columns) = (HashSet::new(), HashSet::new());
        for x in low.x..=high.x {
            for z in low.z..=high.z {
                let mut lowest = None;
                for y in low.y..=high.y {
                    let pos = IVec3::new(x, y, z);
                    let p = pos.as_vec3();
                    let bump = self.noise.get3(
                        (p.x + offset.x) / GRAIN,
                        (p.y + offset.y) / GRAIN,
                        (p.z + offset.z) / GRAIN,
                    );
                    let edge = 1.0 + 0.5 * rough * bump;
                    if shapes.iter().any(|shape| shape.distance(p) < edge) {
                        lowest.get_or_insert(y);
                        blocks.insert(base + pos);
                        columns.insert(base.xz() + pos.xz());
                    }
                }
                // A part standing on the ground reaches down to it where
                // it falls away; one up in the air (an arch's span) stays.
                if let Some(lowest) = lowest
                    && lowest <= 1
                {
                    // Nor over a cave's mouth, where it would cap the hole.
                    let ground = top(base.x + x, base.z + z)? - 1;
                    // Not out over the sea, where it would rest on water.
                    if ground < sea {
                        return None;
                    }
                    for y in ground + 1..base.y + lowest {
                        blocks.insert(IVec3::new(base.x + x, y, base.z + z));
                    }
                }
            }
        }
        (!blocks.is_empty()).then_some(PlacedRock {
            kind,
            base,
            blocks,
            columns,
        })
    }
}

/// The box of offsets `shapes` reach, roughened as much as they may be.
fn reach(shapes: &[Shape]) -> (Vec3, Vec3) {
    (shapes.iter().map(Shape::reach)).fold((Vec3::MAX, Vec3::MIN), |(low, high), (a, b)| {
        (low.min(a), high.max(b))
    })
}

/// The columns `shapes` may reach, around where they stand.
fn columns(shapes: &[Shape]) -> (IVec2, IVec2) {
    let (low, high) = reach(shapes);
    (low.xz().floor().as_ivec2(), high.xz().ceil().as_ivec2())
}

/// The shapes of a formation of `rocks`, its sizes and turns from `rng`.
fn shapes(rocks: &Rocks, rng: &mut u64) -> Vec<Shape> {
    let rock = &rocks.rock;
    let size = between(rng, rock.size.0, rock.size.1) as f32;
    let height = between(rng, rock.height.0, rock.height.1) as f32;
    // A little longer one way than the other.
    let squash = 0.75 + below(rng, 50) as f32 / 100.0;
    let angle = below(rng, 628) as f32 / 100.0;
    match rock.form {
        RockFormDef::Column => vec![Shape::Column {
            radius: size,
            height,
        }],
        RockFormDef::Boulder => vec![lump(Vec2::ZERO, size, height, squash)],
        RockFormDef::Outcrop => {
            // A ridge of lumps along a line, tallest in the middle.
            let lumps = between(rng, 3, 5);
            let along = Vec2::from_angle(angle);
            (0..lumps)
                .map(|i| {
                    let t = i as f32 - (lumps - 1) as f32 / 2.0;
                    let fall = 1.0 - t.abs() / lumps as f32;
                    let jitter = below(rng, 60) as f32 / 100.0 - 0.3;
                    let at = along * (t * size * 0.9 + jitter);
                    lump(
                        at,
                        size * (0.6 + 0.4 * fall),
                        height * fall.max(0.4),
                        squash,
                    )
                })
                .collect()
        }
        RockFormDef::Spire => {
            let lean = Vec2::from_angle(angle) * (below(rng, 15) as f32 / 100.0);
            vec![Shape::Spire {
                radius: size,
                height,
                lean,
            }]
        }
        RockFormDef::Arch => {
            // Its top `height` up: the legs, then the half ring over them;
            // but wide enough inside that roughening (half its thickness
            // again) never shuts it, so a thick, short arch stands taller.
            let thickness = size * 0.6 + 0.5;
            let half_span = ((height - thickness) * 0.5).max(thickness * 1.5 + 1.5);
            vec![Shape::Arch {
                half_span,
                legs: (height - half_span - thickness).max(0.0),
                thickness,
                facing: Vec2::from_angle(angle),
            }]
        }
    }
}

/// A lump `size` across and `height` tall at `at`, sunk a sixth of its
/// height into the ground.
fn lump(at: Vec2, size: f32, height: f32, squash: f32) -> Shape {
    let radii = Vec3::new(size, height / 2.0, size * squash) + 0.5;
    Shape::Lump {
        middle: Vec3::new(at.x, height / 2.0 - height / 6.0, at.y),
        radii,
    }
}

/// A random number from `low` to `high`, both included.
fn between(rng: &mut u64, low: i32, high: i32) -> i32 {
    low + below(rng, (high - low + 1).max(1) as u64) as i32
}

/// A random number below `n` (more than 0).
fn below(rng: &mut u64, n: u64) -> u64 {
    splitmix64(rng) % n.max(1)
}

#[cfg(test)]
mod tests {
    use defaria_core::content::{BlockState, MAX_ROCK_HEIGHT, MAX_ROCK_SIZE, Rock};

    use super::*;

    /// Formations of `form`, `height` tall, as wide and rough as they may
    /// be, two to a cell.
    fn biggest(form: RockFormDef, height: i32) -> Outcrops {
        let rock = Rock {
            id: "test:rock".into(),
            block: BlockState::AIR,
            form,
            size: (MAX_ROCK_SIZE, MAX_ROCK_SIZE),
            height: (height, height),
            rough: 1.0,
        };
        let rocks = Rocks {
            rock,
            cell: 64,
            count: (2, 0),
            biome: None,
            clearing: 0,
        };
        Outcrops::new(3, vec![rocks])
    }

    /// Ground rising and falling, so parts reach down to it.
    fn top(x: i32, z: i32) -> Option<i32> {
        Some(((x as f32 / 7.0).sin() * 4.0 + (z as f32 / 11.0).cos() * 4.0) as i32)
    }

    #[test]
    fn a_column_has_a_broad_flat_cap_and_a_wider_foot() {
        let mut outcrops = biggest(RockFormDef::Column, 10);
        outcrops.rocks[0].rock.rough = 0.0;
        let rocks = outcrops.reaching(
            IVec2::splat(-64),
            IVec2::splat(63),
            |_, _| Some(1),
            0,
            IVec2::ZERO,
            |_, _| 0,
            |_, _| false,
        );
        assert!(!rocks.is_empty());
        for rock in rocks {
            let area = |y| rock.blocks.iter().filter(|p| p.y == y).count();
            assert_eq!(rock.top(), 10);
            assert!(area(0) > area(10) && area(10) > 64);
        }
    }

    /// However big and rough, a formation's voxels are within
    /// [`ROCK_REACH`] of where it stands, so every chunk it reaches finds
    /// it.
    #[test]
    fn formations_keep_within_their_reach() {
        for form in [
            RockFormDef::Column,
            RockFormDef::Boulder,
            RockFormDef::Outcrop,
            RockFormDef::Spire,
            RockFormDef::Arch,
        ] {
            let outcrops = biggest(form, MAX_ROCK_HEIGHT);
            let (min, max) = (IVec2::splat(-256), IVec2::splat(255));
            let rocks = outcrops.reaching(min, max, top, -100, IVec2::ZERO, |_, _| 0, |_, _| false);
            assert!(rocks.len() >= 20, "{form:?}: {}", rocks.len());
            for rock in &rocks {
                for column in &rock.columns {
                    let far = (*column - rock.base.xz()).abs().max_element();
                    assert!(
                        far <= ROCK_REACH,
                        "{form:?} at {}: {column} is {far} out",
                        rock.base
                    );
                }
            }
        }
    }

    /// An arch, even the thickest and roughest, stands about as tall as
    /// it's asked and stays open under its span: the column under its
    /// middle is air just over the ground.
    #[test]
    fn arches_stay_open() {
        for height in [12, 18, MAX_ROCK_HEIGHT] {
            let flat = |_: i32, _: i32| Some(10);
            let (min, max) = (IVec2::splat(-256), IVec2::splat(255));
            let rocks = biggest(RockFormDef::Arch, height).reaching(
                min,
                max,
                flat,
                -100,
                IVec2::ZERO,
                |_, _| 0,
                |_, _| false,
            );
            assert!(rocks.len() >= 20);
            for rock in &rocks {
                let tall = rock.top() - rock.base.y;
                assert!(
                    (height / 2..=height * 3 / 2).contains(&tall),
                    "{height}: {} is {tall} tall",
                    rock.base
                );
                let under = rock.base + IVec3::Y;
                assert!(
                    !rock.blocks.contains(&under),
                    "{height}: {} is shut",
                    rock.base
                );
            }
        }
    }

    /// Columns whose ground-standing parts reach down, by their lowest
    /// voxel's height over the formation's base.
    fn standing(rock: &PlacedRock) -> impl Iterator<Item = IVec2> + '_ {
        (rock.columns.iter().copied()).filter(|column| {
            (rock.blocks.iter()).any(|pos| pos.xz() == *column && pos.y <= rock.base.y + 1)
        })
    }

    /// No formation stands on ground at or under the sea's level, even
    /// with only a part of it out over the water.
    #[test]
    fn formations_stay_off_the_sea() {
        // Land to the east, sea to the west, the shore wandering.
        let shore = |x: i32, z: i32| {
            if x + ((z as f32 / 9.0).sin() * 6.0) as i32 > 0 {
                20
            } else {
                5
            }
        };
        let sea = 12;
        let (min, max) = (IVec2::splat(-256), IVec2::splat(255));
        let outcrops = biggest(RockFormDef::Outcrop, 12);
        let rocks = outcrops.reaching(
            min,
            max,
            |x, z| Some(shore(x, z)),
            sea,
            IVec2::ZERO,
            |_, _| 0,
            |_, _| false,
        );
        assert!(rocks.len() >= 10, "{}", rocks.len());
        for rock in &rocks {
            for column in standing(rock) {
                assert!(
                    shore(column.x, column.y) > sea,
                    "{} reaches the sea at {column}",
                    rock.base
                );
            }
        }
    }

    /// `blocked` leaves out exactly the formations whose columns would
    /// touch what it marks (a basin, a structure), and no others.
    #[test]
    fn blocked_columns_leave_formations_out() {
        let outcrops = biggest(RockFormDef::Boulder, 8);
        let (min, max) = (IVec2::splat(-256), IVec2::splat(255));
        let all = outcrops.reaching(min, max, top, -100, IVec2::ZERO, |_, _| 0, |_, _| false);
        // A box over the first one's foot, and one far out in the middle
        // of nowhere.
        let marked = (all[0].base.xz() - 1, all[0].base.xz() + 1);
        let touches =
            |low: IVec2, high: IVec2| marked.0.cmple(high).all() && marked.1.cmpge(low).all();
        let kept = outcrops.reaching(min, max, top, -100, IVec2::ZERO, |_, _| 0, touches);
        assert!(kept.len() < all.len() && !kept.is_empty());
        for rock in &kept {
            assert!(
                rock.columns
                    .iter()
                    .all(|c| c.cmplt(marked.0).any() || c.cmpgt(marked.1).any()),
                "{} touches the marked box",
                rock.base
            );
        }
        for rock in &all {
            let clear = (rock.columns.iter())
                .all(|c| c.cmplt(marked.0 - 12).any() || c.cmpgt(marked.1 + 12).any());
            if clear {
                assert!(kept.contains(rock), "{} was left out", rock.base);
            }
        }
    }
}
