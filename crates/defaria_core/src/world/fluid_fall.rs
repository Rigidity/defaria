//! The shape of falling fluid: a sheet against each side it came over, as
//! wide as the ledge and as thick as what's falling, down to where it
//! lands. What's drawn, swum in and fogged under is this one shape.
//!
//! The world keeps fluid as an amount a voxel, so a fall is a column of
//! voxels, each part full. [`Falls`] says which voxels fluid falls through
//! and which [`Fall`] each has, from the voxels around it and the one
//! above; [`boxes`] is the shape of one, its corners moved in from the
//! voxel's so that it meets the falls around it.

use bevy::prelude::*;

use super::{Chunk, FLUID_STEPS, FluidTop, fluid_surface};
use crate::content::{BlockState, Content, FULL_FLUID};

/// How far up a fall is followed to where it came over a ledge. One further
/// down than this keeps to the wall behind it instead, if there is one.
pub const REACH: i32 = 64;

/// A voxel as falls see it; by default, one that isn't loaded, which fluid
/// neither falls into nor comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FallCell {
    pub fluid: Option<BlockState>,
    /// The height its fluid is drawn at (see [`Chunk::fluid_step_at`]).
    pub step: u16,
    /// Its block's `fluid_room`.
    pub room: u16,
}

impl FallCell {
    /// The voxel at the chunk-local position `local` of `chunk`.
    pub fn of(content: &Content, chunk: &Chunk, local: IVec3) -> Self {
        Self {
            fluid: chunk.fluid_at(local).map(|fluid| fluid.kind),
            step: chunk.fluid_step_at(local),
            room: content.state(chunk.at(local)).fluid_room,
        }
    }
}

/// The sides a fall can come over, as [`Fall`] numbers them.
pub const SIDES: [IVec3; 4] = [IVec3::NEG_X, IVec3::X, IVec3::NEG_Z, IVec3::Z];

/// How high the voxel below may be drawn for fluid to fall into it: fuller,
/// it's standing fluid. From just over a ledge it may be less, as less of a
/// drop than that is drawn as a slope.
const ROOM_LEFT: u16 = FLUID_STEPS - 3;
const LIP_ROOM_LEFT: u16 = FLUID_STEPS / 2;

/// How finely a fall's corners are placed in their voxel, across it and up
/// it, so that a vertex can hold one (see the client's `packed`).
pub const ACROSS_STEPS: u32 = 16;
pub const UP_STEPS: u32 = 48;

/// How fluid falls through a voxel, or into it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fall {
    /// Whether it falls on, rather than landing here.
    pub falling: bool,
    /// How much falls, of a block: how thick it is.
    pub amount: f32,
    pub shape: Shape,
    /// The sides it has come over, here and above: a bit each, by
    /// [`SIDES`].
    sides: u8,
}

/// How a [`Fall`] fills its voxel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// All of it, where fluid pours in from opposite sides.
    Full,
    /// A sheet against each side it came over.
    Sheets,
    /// A column in the middle: it has nothing to keep to, or came over
    /// opposite sides further up.
    Column,
}

impl Fall {
    /// Whether it has a sheet against the side `side` of [`SIDES`].
    pub fn has_sheet(&self, side: usize) -> bool {
        self.shape == Shape::Sheets && self.sides & (1 << side) != 0
    }

    /// Whether what's behind it shows past it.
    pub fn is_thin(&self) -> bool {
        self.falling && self.shape != Shape::Full
    }
}

/// Whether two opposite sides are among `sides`.
fn opposite(sides: u8) -> bool {
    sides & 0b11 == 0b11 || sides & 0b1100 == 0b1100
}

/// The falls of one fluid, in the voxels that `cell` reads.
pub struct Falls<F> {
    pub kind: BlockState,
    pub cell: F,
}

impl<F: Fn(IVec3) -> FallCell> Falls<F> {
    fn is(&self, pos: IVec3) -> bool {
        (self.cell)(pos).fluid == Some(self.kind)
    }

    /// Whether the fluid at `pos` falls into the voxel below.
    fn falling(&self, pos: IVec3) -> bool {
        let here = (self.cell)(pos);
        if here.fluid != Some(self.kind) || here.room < FULL_FLUID {
            return false;
        }
        let below = (self.cell)(pos - IVec3::Y);
        match below.fluid {
            None => below.room > 0,
            Some(kind) => {
                let most = if self.is(pos + IVec3::Y) {
                    ROOM_LEFT
                } else {
                    LIP_ROOM_LEFT
                };
                kind == self.kind && below.room == FULL_FLUID && below.step <= most
            }
        }
    }

    /// Whether it falls through `pos`, or into it.
    fn passing(&self, pos: IVec3) -> bool {
        let here = (self.cell)(pos);
        here.fluid == Some(self.kind)
            && here.room == FULL_FLUID
            && (self.falling(pos) || self.falling(pos + IVec3::Y))
    }

    /// The sides fluid comes over into the falling voxel at `pos`.
    fn sources(&self, pos: IVec3) -> u8 {
        SIDES.iter().enumerate().fold(0, |sides, (i, &side)| {
            let there = pos + side;
            sides | (((self.is(there) && !self.passing(there)) as u8) << i)
        })
    }

    /// The fall at `pos`, if there is one, given the one `above` it.
    pub fn at(&self, pos: IVec3, above: Option<Fall>) -> Option<Fall> {
        if !self.passing(pos) {
            return None;
        }
        let falling = self.falling(pos);
        let above = above.filter(|above| above.falling);
        let sources = if falling { self.sources(pos) } else { 0 };
        let mut sides = sources | above.map_or(0, |above| above.sides);
        if sides == 0 && above.is_none() {
            // Cut off from its ledge, or too far below it: the wall beside
            // it, unless there's one opposite too.
            let solid = |s: IVec3| (self.cell)(pos + s - IVec3::Y).room == 0;
            if let Some(i) = (0..4).find(|&i| solid(SIDES[i]) && !solid(-SIDES[i])) {
                sides = 1 << i;
            }
        }
        let from = if falling { pos } else { pos + IVec3::Y };
        let amount = (self.cell)(from).step.clamp(1, FLUID_STEPS) as f32 / FLUID_STEPS as f32;
        let alone = above.is_none() && !self.is(pos - IVec3::Y);
        let shape = if opposite(sources) || (alone && sides == 0) {
            Shape::Full
        } else if sides == 0 || opposite(sides) {
            Shape::Column
        } else {
            Shape::Sheets
        };
        Some(Fall {
            falling,
            amount,
            shape,
            sides,
        })
    }

    /// The fall at `pos`, if there is one, following it up to where it
    /// began (see [`REACH`]).
    pub fn find(&self, pos: IVec3) -> Option<Fall> {
        if !self.passing(pos) {
            return None;
        }
        let mut top = pos;
        while top.y - pos.y < REACH && self.passing(top + IVec3::Y) {
            top += IVec3::Y;
        }
        (pos.y..=top.y)
            .rev()
            .fold(None, |above, y| self.at(pos.with_y(y), above))
    }

    /// The surface of the fluid standing in the voxel at `pos`.
    pub fn top(&self, pos: IVec3) -> FluidTop {
        FluidTop::of(
            pos,
            |at| {
                let cell = (self.cell)(at);
                (cell.fluid == Some(self.kind)).then(|| fluid_surface(cell.step, cell.room))
            },
            |at| self.falling(at),
        )
    }

    /// The fluid in the voxel at `pos`, if it falls through it or into it.
    pub fn shape(&self, pos: IVec3) -> Option<FallShape> {
        if !self.passing(pos) {
            return None;
        }
        // Each column its shape depends on, followed up once.
        let column = |at: IVec3| {
            let above = self.find(at + IVec3::Y);
            let here = self.at(at, above);
            [self.at(at - IVec3::Y, here), here, above]
        };
        let own = column(pos);
        let around = SIDES.map(|side| column(pos + side));
        let falls = |at: IVec3| {
            let offset = at - pos;
            let side = SIDES.iter().position(|&s| s == offset.with_y(0));
            side.map_or(own, |side| around[side])[(offset.y + 1) as usize]
        };
        let fall = own[1]?;
        let top = self.top(pos);
        Some(FallShape {
            boxes: boxes(pos, fall, falls, &top, self.is(pos + IVec3::Y)),
            standing: (!fall.falling).then_some(top),
        })
    }
}

/// The fluid in a voxel that fluid falls through or into.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FallShape {
    /// What falls.
    boxes: [Option<FallBox>; 2],
    /// The surface of what stands under it, where it lands.
    standing: Option<FluidTop>,
}

impl FallShape {
    /// How high the fluid is above `xz` (in the voxel, each from 0 to 1):
    /// it fills the voxel there from the bottom up to this, 0 for none.
    pub fn height(&self, xz: Vec2) -> f32 {
        let standing = self.standing.map_or(0.0, |top| top.at(xz));
        let falling = self.boxes.iter().flatten();
        falling
            .filter(|fall| fall.contains(xz))
            .map(FallBox::height)
            .fold(standing, f32::max)
    }

    /// The boxes the fluid is in, from corner to corner in the voxel.
    pub fn bounds(&self) -> impl Iterator<Item = (Vec3, Vec3)> + '_ {
        let standing = self.standing.map(|top| {
            let corners = [(0, 0), (0, 1), (1, 0), (1, 1)];
            let height = corners.map(|(x, z)| top.corner(x, z));
            (
                Vec3::ZERO,
                Vec3::ONE.with_y(height.into_iter().fold(0.0, f32::max)),
            )
        });
        let falling = self.boxes.iter().flatten().map(|fall| {
            let corners = || fall.corners.iter().flatten().flatten().copied();
            (
                corners().fold(Vec3::ONE, Vec3::min),
                corners().fold(Vec3::ZERO, Vec3::max),
            )
        });
        falling.chain(standing)
    }
}

/// A sheet or column of falling fluid in a voxel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FallBox {
    /// The side of [`SIDES`] a sheet is against.
    pub against: Option<usize>,
    /// Its corners in the voxel, by `[x][y][z]`, each 0 or 1.
    pub corners: [[[Vec3; 2]; 2]; 2],
}

impl FallBox {
    /// Whether `xz` (in the voxel) is in it, halfway up it.
    fn contains(&self, xz: Vec2) -> bool {
        let middle =
            |x: usize, z: usize| (self.corners[x][0][z] + self.corners[x][1][z]).xz() / 2.0;
        let x = |x: usize| middle(x, 0).x.lerp(middle(x, 1).x, xz.y);
        let z = |z: usize| middle(0, z).y.lerp(middle(1, z).y, xz.x);
        (x(0)..=x(1)).contains(&xz.x) && (z(0)..=z(1)).contains(&xz.y)
    }

    /// How high its top is, on average.
    fn height(&self) -> f32 {
        let tops = self.corners.iter().flat_map(|x| x[1]);
        tops.map(|corner| corner.y).sum::<f32>() / 4.0
    }
}

/// What the `fall` at `pos` is drawn as. `falls` is the fall at a position,
/// `surface` the surface of the fluid here, and `covered` whether there's
/// more of the fluid above.
pub fn boxes(
    pos: IVec3,
    fall: Fall,
    falls: impl Fn(IVec3) -> Option<Fall>,
    surface: &FluidTop,
    covered: bool,
) -> [Option<FallBox>; 2] {
    let snap = |v: f32, steps: u32| (v.clamp(0.0, 1.0) * steps as f32).round() / steps as f32;
    let shaped = |against: Option<usize>, across: &dyn Fn(usize, usize, usize) -> Vec2| {
        let corner = |x: usize, y: usize, z: usize| {
            let at = across(x, y, z);
            let height = match (y, fall.falling) {
                // Under more of it, it goes on up.
                (1, _) if covered => 1.0,
                (1, _) => {
                    // Over the ledge it dips, away from its side.
                    let high = surface.corner(x, z);
                    let dips = against.is_some_and(|side| [x, z][side / 2] != side % 2);
                    if dips { high * 0.5 } else { high }
                }
                (_, true) => 0.0,
                // Down to what it lands in.
                (_, false) => surface.at(at),
            };
            Vec3::new(
                snap(at.x, ACROSS_STEPS),
                snap(height, UP_STEPS),
                snap(at.y, ACROSS_STEPS),
            )
        };
        FallBox {
            against,
            corners: std::array::from_fn(|x| {
                std::array::from_fn(|y| std::array::from_fn(|z| corner(x, y, z)))
            }),
        }
    };
    match fall.shape {
        Shape::Full => {
            let across = |x: usize, _: usize, z: usize| Vec2::new(x as f32, z as f32);
            [Some(shaped(None, &across)), None]
        }
        Shape::Column => {
            // In from each side it isn't joined to more of it on, by half
            // of what a square of its amount leaves.
            let gap = |fall: Fall| (1.0 - fall.amount.sqrt()) / 2.0;
            let across = |x: usize, y: usize, z: usize| {
                let next = falls(pos + IVec3::Y * (2 * y as i32 - 1));
                let inset = |side: usize| {
                    let joined = falls(pos + SIDES[side]).is_some_and(|f| f.shape != Shape::Sheets);
                    match next.map(|next| (next.shape, next)) {
                        _ if joined => 0.0,
                        Some((Shape::Column, next)) => (gap(fall) + gap(next)) / 2.0,
                        Some((Shape::Full, _)) => 0.0,
                        _ => gap(fall),
                    }
                };
                let place = |low: usize, end: usize| match end {
                    0 => inset(low),
                    _ => 1.0 - inset(low + 1),
                };
                Vec2::new(place(0, x), place(2, z))
            };
            [Some(shaped(None, &across)), None]
        }
        Shape::Sheets => {
            // Two at most: over opposite sides it isn't sheets.
            let mut sheets = (0..SIDES.len())
                .filter(|&side| fall.has_sheet(side))
                .map(|side| {
                    // As thick as what falls here and in the voxels it meets
                    // at each corner, evened out, so they meet.
                    let across = |x: usize, y: usize, z: usize| {
                        let mut at = Vec2::new(x as f32, z as f32);
                        let (axis, near) = (side / 2, side % 2);
                        if [x, z][axis] == near {
                            return at;
                        }
                        let along = 1 - axis;
                        let up = IVec3::Y * (2 * y as i32 - 1);
                        let next = SIDES[along * 2 + [x, z][along]];
                        let (mut sum, mut count) = (0.0, 0.0);
                        for at in [pos, pos + up, pos + next, pos + next + up] {
                            if let Some(there) = falls(at).filter(|f| f.has_sheet(side)) {
                                sum += there.amount;
                                count += 1.0;
                            }
                        }
                        let thick = sum / count;
                        at[axis] = if near == 0 { thick } else { 1.0 - thick };
                        at
                    };
                    shaped(Some(side), &across)
                });
            [sheets.next(), sheets.next()]
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::platform::collections::HashMap;

    use super::*;
    use crate::content::block;

    /// Water by voxel, with the step it's drawn at, among stone and air.
    #[derive(Default)]
    struct Scene {
        water: HashMap<IVec3, u16>,
        stone: Vec<(IVec3, IVec3)>,
    }

    impl Scene {
        /// Water drawn `step` high in every voxel from `low` to `high`.
        fn water(mut self, low: [i32; 3], high: [i32; 3], step: u16) -> Self {
            for x in low[0]..=high[0] {
                for y in low[1]..=high[1] {
                    for z in low[2]..=high[2] {
                        self.water.insert(IVec3::new(x, y, z), step);
                    }
                }
            }
            self
        }

        /// Stone from `low` to `high`.
        fn stone(mut self, low: [i32; 3], high: [i32; 3]) -> Self {
            self.stone.push((low.into(), high.into()));
            self
        }

        fn falls(&self) -> Falls<impl Fn(IVec3) -> FallCell + '_> {
            let cell = |pos: IVec3| {
                let within =
                    |(low, high): &(IVec3, IVec3)| pos.cmpge(*low).all() && pos.cmple(*high).all();
                let step = self.water.get(&pos).copied();
                FallCell {
                    fluid: step.map(|_| block("water")),
                    step: step.unwrap_or(0),
                    room: if self.stone.iter().any(within) {
                        0
                    } else {
                        FULL_FLUID
                    },
                }
            };
            Falls {
                kind: block("water"),
                cell,
            }
        }

        fn shape(&self, pos: [i32; 3]) -> Shape {
            self.falls().find(pos.into()).expect("a fall").shape
        }

        /// How high the water is in the voxel at `pos` this far across it.
        fn height(&self, pos: [i32; 3], x: f32, z: f32) -> f32 {
            let falls = self.falls();
            let fall = falls.shape(pos.into()).expect("a fall");
            fall.height(Vec2::new(x, z))
        }

        fn boxes(&self, pos: IVec3) -> Vec<FallBox> {
            let fall = self.falls().shape(pos);
            fall.map_or(vec![], |fall| fall.boxes.into_iter().flatten().collect())
        }
    }

    /// A ledge at x < 0, `wide` along z, with water 4 sixteenths deep going
    /// over it down a cliff to a pool drawn 6 sixteenths high at y = 0.
    fn over_a_ledge(wide: i32) -> Scene {
        Scene::default()
            .stone([-9, -1, -9], [9, -1, 9])
            .stone([-9, 0, -9], [-1, 9, 9])
            .water([-3, 10, 0], [-1, 10, wide - 1], 4)
            .water([0, 1, 0], [0, 10, wide - 1], 4)
            .water([0, 0, -2], [3, 0, wide + 1], 6)
    }

    /// Water over a ledge is a sheet against the cliff, as thick as what
    /// falls and as wide as the ledge, all the way down.
    #[test]
    fn over_a_ledge_its_a_sheet() {
        let scene = over_a_ledge(3);
        for y in 1..=9 {
            for z in 0..3 {
                assert_eq!(scene.shape([0, y, z]), Shape::Sheets);
                assert_eq!(scene.height([0, y, z], 0.2, 0.01), 1.0, "in it");
                assert_eq!(scene.height([0, y, z], 0.2, 0.99), 1.0, "in it");
                assert_eq!(scene.height([0, y, z], 0.3, 0.5), 0.0, "in front of it");
            }
        }
        // Over the ledge it's as high as what comes, and dips.
        let lip = &scene.boxes(IVec3::new(0, 10, 1))[0];
        assert_eq!(lip.corners[0][1][0], Vec3::new(0.0, 0.25, 0.0));
        assert_eq!(lip.corners[1][1][0], Vec3::new(0.25, 0.125, 0.0));
        // It doesn't fall on the ledge, nor in the pool.
        assert_eq!(scene.falls().shape(IVec3::new(-1, 10, 1)), None);
        assert_eq!(scene.falls().shape(IVec3::new(2, 0, 1)), None);
    }

    /// Where it lands it goes on down to the pool, which isn't raised to
    /// meet it.
    #[test]
    fn it_lands_in_a_level_pool() {
        let scene = over_a_ledge(3);
        let pool = 6.0 / FLUID_STEPS as f32;
        assert_eq!(scene.height([0, 0, 1], 0.2, 0.5), 1.0, "under the sheet");
        assert_eq!(scene.height([0, 0, 1], 0.9, 0.5), pool, "beside it");
        for x in 0..=2 {
            let top = scene.falls().top(IVec3::new(x, 0, 1));
            assert_eq!(top, FluidTop::flat(pool), "at {x}");
        }
        let landing = &scene.boxes(IVec3::new(0, 0, 1))[0];
        assert_eq!(landing.corners[1][0][0].y, pool, "down to the pool");
    }

    /// The corners of falls beside, over and under each other meet, though
    /// what falls differs from voxel to voxel: the sheet has no steps.
    #[test]
    fn falls_meet_at_their_corners() {
        let mut scene = over_a_ledge(3);
        for (pos, step) in &mut scene.water {
            if pos.x == 0 && pos.y > 0 {
                *step = 1 + (pos.y * 5 + pos.z * 3).rem_euclid(9) as u16;
            }
        }
        for y in 1..9 {
            for z in 0..3 {
                let pos = IVec3::new(0, y, z);
                let here = scene.boxes(pos)[0].corners;
                let above = scene.boxes(pos + IVec3::Y)[0].corners;
                for (x, z) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                    assert_eq!(here[x][1][z].xz(), above[x][0][z].xz(), "over {pos}");
                }
                if z < 2 {
                    let beside = scene.boxes(pos + IVec3::Z)[0].corners;
                    for (x, y) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                        assert_eq!(here[x][y][1].x, beside[x][y][0].x, "beside {pos}");
                    }
                }
            }
        }
    }

    /// From two sides of a corner it's a sheet against each. From opposite
    /// ones it fills the voxel it pours into, and goes on as a column.
    #[test]
    fn more_than_one_side() {
        let corner =
            over_a_ledge(1)
                .stone([0, 1, -9], [9, 9, -1])
                .water([0, 10, -2], [0, 10, -1], 4);
        for y in [5, 10] {
            assert_eq!(corner.boxes(IVec3::new(0, y, 0)).len(), 2, "at {y}");
        }
        assert_eq!(corner.height([0, 5, 0], 0.9, 0.2), 1.0);
        assert_eq!(corner.height([0, 5, 0], 0.2, 0.9), 1.0);
        assert_eq!(corner.height([0, 5, 0], 0.9, 0.9), 0.0);

        let shaft = over_a_ledge(1)
            .stone([1, 1, -9], [9, 9, 9])
            .water([1, 10, 0], [3, 10, 0], 4);
        assert_eq!(shaft.shape([0, 10, 0]), Shape::Full);
        assert_eq!(shaft.shape([0, 5, 0]), Shape::Column);
        // A quarter of a block of it: half a block across, in the middle.
        assert_eq!(shaft.height([0, 5, 0], 0.5, 0.5), 1.0);
        assert_eq!(shaft.height([0, 5, 0], 0.2, 0.5), 0.0);
    }

    /// Down an overhang it stays under the ledge it came over, as far as
    /// it's followed up; past that it keeps to a wall if there's one.
    #[test]
    fn a_tall_fall_stays_in_line() {
        let tall = REACH + 20;
        let fall = Scene::default()
            .water([-1, tall, 0], [-1, tall, 0], 4)
            .water([0, 0, 0], [0, tall, 0], 4);
        let ledge = |scene: Scene| scene.stone([-9, tall - 1, 0], [-1, tall - 1, 0]);
        let overhang = ledge(fall);
        assert_eq!(overhang.shape([0, tall - REACH, 0]), Shape::Sheets);
        assert_eq!(overhang.shape([0, 5, 0]), Shape::Column);
        let cliff = overhang.stone([-9, 0, 0], [-1, tall - 1, 0]);
        for y in [1, 5, tall - REACH, tall - 1] {
            assert!(
                cliff
                    .falls()
                    .find(IVec3::new(0, y, 0))
                    .unwrap()
                    .has_sheet(0)
            );
        }
    }

    /// Standing water isn't a fall, however deep, nor what lies a little
    /// lower than what's beside it.
    #[test]
    fn standing_water_doesnt_fall() {
        let pond = Scene::default()
            .stone([-9, -1, -9], [9, -1, 9])
            .water([0, 0, 0], [3, 2, 3], FLUID_STEPS)
            .water([0, 3, 0], [3, 3, 3], 5);
        for x in 0..4 {
            for y in 0..4 {
                assert_eq!(pond.falls().find(IVec3::new(x, y, 1)), None, "{x}, {y}");
            }
        }
        assert!(pond.falls().top(IVec3::new(1, 2, 1)).is_full());
        // What isn't loaded isn't fallen into.
        let falls = Falls {
            kind: block("water"),
            cell: |pos: IVec3| match pos.y {
                0 => FallCell {
                    fluid: Some(block("water")),
                    step: 4,
                    room: FULL_FLUID,
                },
                _ => FallCell::default(),
            },
        };
        assert_eq!(falls.find(IVec3::ZERO), None);
    }

    /// The boxes a fall is in bound what's there: the sheet, and the pool
    /// it lands in.
    #[test]
    fn its_bounds_are_where_it_is() {
        let scene = over_a_ledge(1);
        let bounds = |y| -> Vec<(Vec3, Vec3)> {
            let fall = scene.falls().shape(IVec3::new(0, y, 0)).unwrap();
            fall.bounds().collect()
        };
        assert_eq!(bounds(5), [(Vec3::ZERO, Vec3::new(0.25, 1.0, 1.0))]);
        let landing = bounds(0);
        assert_eq!(landing.len(), 2);
        assert_eq!(landing[1], (Vec3::ZERO, Vec3::new(1.0, 0.375, 1.0)));
    }
}
