//! The shape of falling fluid: a sheet against each side it came over, as
//! wide as the ledge and as thick as what's falling, down to where it
//! lands. What's drawn, fogged under and burned by is this one shape.
//!
//! The world keeps fluid as an amount a voxel, so a fall is a column of
//! voxels, each part full. [`Falls`] says which voxels fluid falls through
//! and which [`Fall`] each has, from the voxels around it and the one
//! above; [`boxes`] is the shape of one, its corners moved in from the
//! voxel's so that it meets the falls around it.

use bevy::prelude::*;

use super::{CHUNK_SIZE, Chunk, FLUID_STEPS, FluidTop, fluid_surface};
use crate::content::{BlockState, Content, FULL_FLUID};

/// How far up a fall is followed to where it came over a ledge, from the top
/// of the chunk it's in, so that all of a chunk's go by the same. One further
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
/// it, so that a vertex can hold one (see the client's `packed`). Up it, a
/// surface's corners are whole steps, being averages of up to four voxels in
/// [`FLUID_STEPS`], so falls meet them exactly.
pub const ACROSS_STEPS: u32 = 16;
pub const UP_STEPS: u32 = 12 * FLUID_STEPS as u32;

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
    /// Those it comes over here first: their sheets begin at the ledge, even
    /// under a fall from further up.
    starts: u8,
}

/// How a [`Fall`] fills its voxel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// All of it, where fluid pours in from opposite sides, or joins a fall
    /// that keeps to another place than its own would.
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

    /// Whether its sheet against the side `side` begins here.
    pub fn starts(&self, side: usize) -> bool {
        self.starts & (1 << side) != 0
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

/// The top of the chunk that `pos` is in.
fn chunk_top(pos: IVec3) -> i32 {
    let size = CHUNK_SIZE as i32;
    (pos.y.div_euclid(size) + 1) * size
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
    pub fn falling(&self, pos: IVec3) -> bool {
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

    /// Whether the fluid at `pos` stands there and can hold something up,
    /// rather than falling on, however much of it. Under more of it, that's
    /// where there's ground under it, or deep water: none of it open beside
    /// it, or the face of such, as in the mouth of a gate. The rest is a fall
    /// that fills its voxels, and so is what only falls close in, in a corner
    /// they both run down.
    pub fn stands(&self, pos: IVec3) -> bool {
        let covered = |at: IVec3| self.is(at) && self.is(at + IVec3::Y);
        let open = |at: IVec3| {
            SIDES.iter().any(|&side| {
                let there = (self.cell)(at + side);
                there.fluid.is_none() && there.room > 0
            })
        };
        let grounded = |at: IVec3| (self.cell)(at - IVec3::Y).room == 0;
        let closed = |at: IVec3| covered(at) && !self.falling(at) && !open(at);
        let deep = |at: IVec3| {
            let beside = || SIDES.iter().map(|&side| at + side);
            closed(at)
                && (grounded(at)
                    || beside().any(closed)
                    || !beside().any(|there| covered(there) && open(there)))
        };
        !self.falling(pos)
            && (!covered(pos)
                || grounded(pos)
                || deep(pos)
                || SIDES.iter().any(|&side| deep(pos + side)))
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
        let before = above.map_or(0, |above| above.sides);
        let mut sides = sources | before;
        if sides == 0 && above.is_none() {
            // Down a stair of steps a voxel long, each lands beside the
            // next. Or it's cut off from its ledge, or too far below it: the
            // wall beside it. Neither, if there's one opposite too.
            let lands = |s: IVec3| self.passing(pos + s) && !self.falling(pos + s);
            let solid = |s: IVec3| (self.cell)(pos + s - IVec3::Y).room == 0;
            let only =
                |is: &dyn Fn(IVec3) -> bool| SIDES.iter().position(|&side| is(side) && !is(-side));
            if let Some(side) = only(&lands).or_else(|| only(&solid)) {
                sides = 1 << side;
            }
        }
        let from = if falling { pos } else { pos + IVec3::Y };
        let amount = (self.cell)(from).step.clamp(1, FLUID_STEPS) as f32 / FLUID_STEPS as f32;
        let alone = above.is_none() && !self.is(pos - IVec3::Y);
        // Water joining a fall that isn't where its own would be fills the
        // voxel, and what goes on down goes on from there.
        let elsewhere = above.is_some_and(|above| above.shape == Shape::Column)
            || opposite(sides) && !opposite(before);
        let joins = above.is_some() && sources != 0 && elsewhere;
        let shape = if opposite(sources) || joins || (alone && sides == 0) {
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
            starts: sources & !before,
        })
    }

    /// The fall at `pos`, if there is one, following it up to where it
    /// began (see [`REACH`]).
    pub fn find(&self, pos: IVec3) -> Option<Fall> {
        self.find_within(pos, chunk_top(pos))
    }

    /// The fall at `pos` as the chunk whose top is at `chunk_top` sees it
    /// (see [`REACH`]).
    pub fn find_within(&self, pos: IVec3, chunk_top: i32) -> Option<Fall> {
        if !self.passing(pos) {
            return None;
        }
        let mut top = pos;
        while top.y < chunk_top + REACH && self.passing(top + IVec3::Y) {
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
            let above = self.find_within(at + IVec3::Y, chunk_top(pos));
            let here = self.at(at, above);
            [self.at(at - IVec3::Y, here), here, above]
        };
        let own = column(pos);
        let around = SIDES.map(|side| column(pos + side));
        let falls = |at: IVec3| {
            let offset = at - pos;
            let column = match offset.with_y(0) {
                IVec3::ZERO => own,
                side => match SIDES.iter().position(|&s| s == side) {
                    Some(side) => around[side],
                    // Diagonally across, which only columns look at.
                    None => return self.find_within(at, chunk_top(pos)),
                },
            };
            column[(offset.y + 1) as usize]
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
        let starts = against.is_some_and(|side| fall.starts(side));
        let corner = |x: usize, y: usize, z: usize| {
            let at = across(x, y, z);
            let height = match (y, fall.falling) {
                // Under more of it, it goes on up.
                (1, _) if covered && !starts => 1.0,
                // Over the ledge it dips, to half as high away from its side.
                (1, _) => match against {
                    Some(side) if [x, z][side / 2] != side % 2 => {
                        let mut near = [x, z];
                        near[side / 2] = side % 2;
                        surface.corner(near[0], near[1]) * 0.5
                    }
                    _ => surface.corner(x, z),
                },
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
            // In from each side by half of what a square of its amount
            // leaves, evened out among those that meet at each corner. All
            // the way out where there are more across the side, or one that
            // fills its voxel, so that they join with no gaps between.
            let gap = |fall: Fall| (1.0 - fall.amount.sqrt()) / 2.0;
            let across = |x: usize, y: usize, z: usize| {
                let up = IVec3::Y * (2 * y as i32 - 1);
                let beside = [SIDES[x], SIDES[2 + z]];
                let column = |at: IVec3| falls(at).filter(|fall| fall.shape != Shape::Sheets);
                let inset = |axis: usize| {
                    let (out, along) = (beside[axis], beside[1 - axis]);
                    let near = [pos, pos + up, pos + along, pos + along + up];
                    if near.iter().any(|&at| column(at + out).is_some()) {
                        return 0.0;
                    }
                    let (mut sum, mut count) = (0.0, 0.0);
                    for fall in near.into_iter().filter_map(column) {
                        if fall.shape == Shape::Full {
                            return 0.0;
                        }
                        sum += gap(fall);
                        count += 1.0;
                    }
                    sum / count
                };
                let place = |axis: usize, end: usize| match end {
                    0 => inset(axis),
                    _ => 1.0 - inset(axis),
                };
                Vec2::new(place(0, x), place(1, z))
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

    /// A sheet keeps to whichever side it came over, as thick there, and
    /// dips away from it over the ledge.
    #[test]
    fn a_sheet_keeps_to_the_side_it_came_over() {
        for (side, &from) in SIDES.iter().enumerate() {
            let ledge = |y: i32| from.with_y(y).to_array();
            let scene = Scene::default()
                .stone(ledge(0), ledge(9))
                .water(ledge(10), ledge(10), 4)
                .water([0, 1, 0], [0, 10, 0], 4);
            let fall = scene.falls().find(IVec3::new(0, 5, 0)).unwrap();
            assert!((0..4).all(|s| fall.has_sheet(s) == (s == side)));
            let near = Vec2::splat(0.5) + from.xz().as_vec2() * 0.3;
            let past = Vec2::splat(0.5) + from.xz().as_vec2() * 0.2;
            assert_eq!(scene.height([0, 5, 0], near.x, near.y), 1.0);
            assert_eq!(scene.height([0, 5, 0], past.x, past.y), 0.0);
            let lip = scene.boxes(IVec3::new(0, 10, 0))[0].corners;
            for (x, z) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let against = [x, z][side / 2] == side % 2;
                assert_eq!(lip[x][1][z].y, if against { 0.25 } else { 0.125 });
            }
        }
    }

    /// Down steps a voxel long each falls against the step it came off,
    /// not the walls beside the stair.
    #[test]
    fn down_a_stair_it_keeps_to_the_steps() {
        let mut scene =
            Scene::default()
                .stone([-1, 0, -9], [-1, 20, 9])
                .water([0, 10, 0], [0, 10, 0], 4);
        for z in 0..5 {
            scene = scene.stone([0, 0, z], [0, 9 - 2 * z, z]);
            scene = scene.water([0, 8 - 2 * z, z + 1], [0, 10 - 2 * z, z + 1], 4);
        }
        for z in 1..4 {
            for y in [11 - 2 * z, 12 - 2 * z] {
                let fall = scene.falls().find(IVec3::new(0, y, z)).unwrap();
                assert!(fall.falling && fall.has_sheet(2), "{fall:?} at {y}, {z}");
                assert!(!fall.has_sheet(0), "at {y}, {z}");
            }
        }
    }

    /// Water that joins a fall lower down begins at its own ledge, rather
    /// than reaching up beside the fall.
    #[test]
    fn a_lower_ledge_begins_its_own_sheet() {
        let scene = over_a_ledge(1)
            .stone([0, 1, -9], [9, 5, -1])
            .water([0, 6, -2], [0, 6, -1], 4);
        let [Some(tall), Some(low)] = scene.falls().shape(IVec3::new(0, 6, 0)).unwrap().boxes
        else {
            panic!("two sheets");
        };
        assert_eq!(tall.corners[0][1][0].y, 1.0);
        assert_eq!(low.against, Some(2));
        assert_eq!(low.corners[1][1][0].y, 0.25);
        assert!((low.corners[1][1][1].y - 0.125).abs() < 0.02);
        assert_eq!(low.corners[1][0][1].y, 0.0);
        let below = scene.boxes(IVec3::new(0, 5, 0));
        assert!(below.iter().all(|sheet| sheet.corners[1][1][0].y == 1.0));
    }

    /// The chunk's mesh, which works down from the falls in the layer above
    /// it, sees each fall as [`Falls::find`] does.
    #[test]
    fn a_chunk_and_its_voxels_follow_falls_as_far() {
        let size = CHUNK_SIZE as i32;
        for over in [
            REACH - 2,
            REACH + size / 2,
            REACH + size - 1,
            REACH + size + 2,
        ] {
            let ledge = size + over;
            let scene = Scene::default()
                .stone([-3, ledge - 1, 0], [-1, ledge - 1, 0])
                .water([-1, ledge, 0], [-1, ledge, 0], 4)
                .water([0, 0, 0], [0, ledge, 0], 4);
            let falls = scene.falls();
            let mut above = falls.find_within(IVec3::new(0, size, 0), size);
            for y in (1..size).rev() {
                let pos = IVec3::new(0, y, 0);
                above = falls.at(pos, above);
                assert_eq!(falls.find(pos), above, "at {y}, under a ledge at {ledge}");
            }
        }
    }

    /// Over a lower ledge two wide, with a fall from further up past one of
    /// the two, the sheets still meet where they dip.
    #[test]
    fn a_lower_ledge_is_unbroken_beside_a_higher_fall() {
        let scene = Scene::default()
            .stone([-4, 0, -4], [-1, 4, 6])
            .stone([0, 0, -4], [0, 9, -1])
            .water([-3, 5, 0], [-1, 5, 1], 8)
            .water([0, 10, -3], [0, 10, -1], 8)
            .water([0, 0, 0], [0, 10, 0], 8)
            .water([0, 0, 1], [0, 5, 1], 2);
        let sheet = |z| {
            let boxes = scene.boxes(IVec3::new(0, 5, z));
            *boxes.iter().find(|sheet| sheet.against == Some(0)).unwrap()
        };
        let (here, beside) = (sheet(0).corners, sheet(1).corners);
        for x in [0, 1] {
            assert_eq!(here[x][1][1].y, beside[x][1][0].y);
        }
    }

    /// Water that joins a fall which isn't where its own would be fills the
    /// voxel, so neither ends in the air.
    #[test]
    fn a_fall_joined_from_across_fills_the_voxel() {
        // Down past a ledge opposite the one it came over.
        let across = over_a_ledge(1)
            .stone([1, 0, 0], [3, 4, 0])
            .water([1, 5, 0], [3, 5, 0], 4);
        assert_eq!(across.shape([0, 6, 0]), Shape::Sheets);
        assert_eq!(across.shape([0, 5, 0]), Shape::Full);
        assert_eq!(across.shape([0, 4, 0]), Shape::Column);
        // Free in the air, past one ledge.
        let free = Scene::default()
            .water([0, 0, 0], [0, 10, 0], 4)
            .stone([1, 0, 0], [3, 4, 0])
            .water([1, 5, 0], [3, 5, 0], 4);
        assert_eq!(free.shape([0, 6, 0]), Shape::Column);
        assert_eq!(free.shape([0, 5, 0]), Shape::Full);
        assert_eq!(free.shape([0, 4, 0]), Shape::Sheets);
    }

    /// Columns side by side meet at their corners, though one's thicker,
    /// and round a bend.
    #[test]
    fn columns_meet_at_their_corners() {
        let shaft = |cells: &[([i32; 2], u16)]| {
            let mut scene = Scene::default();
            for &([x, z], step) in cells {
                scene = scene.water([x, 0, z], [x, 200, z], step);
            }
            scene
        };
        let scene = shaft(&[([0, 0], 4), ([0, 1], 8), ([1, 1], 6)]);
        let at = |x, z| scene.boxes(IVec3::new(x, 5, z))[0].corners;
        assert_eq!(scene.shape([0, 5, 0]), Shape::Column);
        for (x, y) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            assert_eq!(at(0, 0)[x][y][1].x, at(0, 1)[x][y][0].x);
            assert_eq!(at(0, 1)[1][y][x].z, at(1, 1)[0][y][x].z);
        }
        assert_eq!(at(0, 1)[1][0][0].x, 1.0);
        assert_eq!(at(0, 0)[1][0][1], Vec3::new(1.0, 0.0, 1.0), "at the bend");
        assert!(at(0, 0)[1][0][0].x < 1.0);
    }

    /// Down an overhang it stays under the ledge it came over, as far as
    /// it's followed up; past that it keeps to a wall if there's one.
    #[test]
    fn a_tall_fall_stays_in_line() {
        let tall = REACH + CHUNK_SIZE as i32 + 20;
        let fall = Scene::default()
            .water([-1, tall, 0], [-1, tall, 0], 4)
            .water([0, 0, 0], [0, tall, 0], 4);
        let ledge = |scene: Scene| scene.stone([-9, tall - 1, 0], [-1, tall - 1, 0]);
        let overhang = ledge(fall);
        assert_eq!(overhang.shape([0, tall - REACH, 0]), Shape::Sheets);
        // All of the lowest chunk goes by the same.
        for y in [5, CHUNK_SIZE as i32 - 1] {
            assert_eq!(overhang.shape([0, y, 0]), Shape::Column);
        }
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

    /// A fall that all but fills its voxels, by a little more in some than
    /// in others, holds nobody up on its way down, only where it lands.
    #[test]
    fn an_uneven_thick_fall_stands_nowhere() {
        let mut scene = Scene::default()
            .stone([-3, 0, -3], [3, 0, 3])
            .stone([-1, 1, 0], [-1, 9, 0])
            .water([-3, 10, 0], [-1, 10, 0], 14)
            .water([-1, 1, -1], [1, 1, 1], 6);
        for y in 2..=10 {
            scene = scene.water([0, y, 0], [0, y, 0], [13, 14, 14, 13, 16][y as usize % 5]);
        }
        let falls = scene.falls();
        for y in 2..10 {
            assert!(!falls.stands(IVec3::new(0, y, 0)), "at {y}");
        }
        assert!(falls.stands(IVec3::new(0, 1, 0)));
    }

    /// Nor does one down an inside corner, closed in by the walls and by the
    /// falls beside it over each; but water in a shaft as narrow does.
    #[test]
    fn a_fall_down_a_corner_stands_nowhere() {
        let falls = Scene::default()
            .stone([-3, 0, -3], [3, 0, 3])
            .stone([-1, 1, -1], [-1, 9, 3])
            .stone([-1, 1, -1], [3, 9, -1])
            .water([0, 1, 0], [2, 1, 2], 6)
            .water([0, 2, 0], [0, 9, 2], 15)
            .water([0, 2, 0], [2, 9, 0], 15);
        let falls = falls.falls();
        for y in 3..9 {
            for (x, z) in [(0, 0), (0, 1), (1, 0), (0, 2), (2, 0)] {
                assert!(!falls.stands(IVec3::new(x, y, z)), "at {x}, {y}, {z}");
            }
        }
        let shaft = Scene::default()
            .stone([-1, 0, -1], [1, 0, 1])
            .stone([-1, 1, -1], [-1, 9, 1])
            .stone([1, 1, -1], [1, 9, 1])
            .stone([0, 1, -1], [0, 9, -1])
            .stone([0, 1, 1], [0, 9, 1])
            .water([0, 1, 0], [0, 9, 0], FLUID_STEPS);
        for y in 1..=9 {
            assert!(shaft.falls().stands(IVec3::new(0, y, 0)), "at {y}");
        }
    }

    /// Water standing in the mouth of a deep gate, with nothing beside it
    /// out in front, holds a player up from the sill to the surface.
    #[test]
    fn the_mouth_of_a_gate_stands() {
        let scene = Scene::default()
            .stone([-8, 0, -3], [0, 5, 3])
            .stone([-8, 6, -3], [0, 10, -1])
            .stone([-8, 6, 1], [0, 10, 3])
            .water([-8, 6, 0], [0, 9, 0], FLUID_STEPS)
            .water([1, 1, 0], [1, 6, 0], 12);
        let falls = scene.falls();
        for x in -4..=0 {
            for y in 6..=9 {
                assert!(falls.stands(IVec3::new(x, y, 0)), "at {x}, {y}");
            }
        }
        assert!(!falls.stands(IVec3::new(1, 4, 0)));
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
