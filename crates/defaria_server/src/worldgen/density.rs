//! Where the ground is solid: the density function, in three dimensions.
//!
//! A voxel is solid where the density is above 0. A planet's `shape` says
//! which generator makes it:
//!
//! - **`land`**: the land's surface ([`TerrainShape`]) less the height,
//!   so solid below the surface and air above, plus, where the land is
//!   rugged, 3D noise moving the ground in or out by up to its overhangs'
//!   `depth`. Squashed upwards, the noise lays out ledges and overhangs
//!   on cliffs and mountainsides. Where nothing moves it, it's the
//!   heightmap it always was, voxel for voxel.
//! - **`masses`**: 3D noise plus a curve by height, solid all the way
//!   down, thinning out upwards into floating masses and arches, and air
//!   all the way up.
//!
//! 3D noise is costly, so like Minecraft's it's sampled only every
//! [`CELL`] voxels, at points fixed in the world, and blended between
//! them ([`Lattice`]): a voxel's density is the same whichever chunk or
//! column asks for it.

use bevy::prelude::*;

use super::shape::{STRETCH, TerrainShape};
use defaria_core::{
    content::{Masses, Noise3, Overhangs},
    perlin::Perlin,
};

/// The voxels between the points 3D noise is sampled at, on each axis.
pub const CELL: i32 = 4;

/// A planet's 3D noise.
pub struct Field {
    perlin: Perlin,
    noise: Noise3,
}

impl Field {
    pub fn new(seed: u64, noise: Noise3) -> Self {
        Self {
            perlin: Perlin::new(seed),
            noise,
        }
    }

    /// The noise at a point, stretched and clamped to -1 to 1.
    pub(super) fn at(&self, pos: IVec3) -> f32 {
        let Noise3 {
            scale,
            squash,
            octaves,
        } = self.noise;
        // Off the noise's own lattice, where it's 0.
        let p = pos.as_vec3() + 0.5;
        let n = self
            .perlin
            .fbm3(p.x / scale, p.y * squash / scale, p.z / scale, octaves);
        (n * STRETCH).clamp(-1.0, 1.0)
    }
}

/// A field sampled every [`CELL`] voxels over a box, at points fixed in
/// the world, to blend between.
pub struct Lattice {
    /// The first point, a multiple of [`CELL`].
    min: IVec3,
    /// How many points along each axis.
    size: IVec3,
    values: Vec<f32>,
}

impl Lattice {
    /// `field` around the voxels from `min` to `max`, both included.
    pub fn new(field: &Field, min: IVec3, max: IVec3) -> Self {
        let first = min.div_euclid(IVec3::splat(CELL)) * CELL;
        // A point past every voxel, so each has one either side.
        let last = (max.div_euclid(IVec3::splat(CELL)) + 1) * CELL;
        let size = (last - first) / CELL + 1;
        let mut values = Vec::with_capacity((size.x * size.y * size.z) as usize);
        for z in 0..size.z {
            for y in 0..size.y {
                for x in 0..size.x {
                    values.push(field.at(first + IVec3::new(x, y, z) * CELL));
                }
            }
        }
        Self {
            min: first,
            size,
            values,
        }
    }

    fn value(&self, at: IVec3) -> f32 {
        self.values[((at.z * self.size.y + at.y) * self.size.x + at.x) as usize]
    }

    /// The field at a voxel in the box, blended between the points around
    /// it.
    pub fn at(&self, pos: IVec3) -> f32 {
        let from = pos - self.min;
        let cell = from.div_euclid(IVec3::splat(CELL));
        let t = from.rem_euclid(IVec3::splat(CELL)).as_vec3() / CELL as f32;
        let corner = |dx: i32, dy: i32, dz: i32| self.value(cell + IVec3::new(dx, dy, dz));
        let along_x = |dy, dz| corner(0, dy, dz).lerp(corner(1, dy, dz), t.x);
        let near = along_x(0, 0).lerp(along_x(1, 0), t.y);
        let far = along_x(0, 1).lerp(along_x(1, 1), t.y);
        near.lerp(far, t.z)
    }
}

/// How a planet's ground is solid: see the module docs.
pub enum Density {
    Land {
        /// The land's surface.
        shape: Box<TerrainShape>,
        /// The overhangs' noise and depth.
        overhangs: Option<(Field, f32)>,
    },
    Masses {
        field: Field,
        /// What's added to the noise at each height from just over
        /// `floor` to just under `ceiling`: the curve, worked out once.
        curve: Vec<f32>,
        /// Everything at or below this is solid.
        floor: i32,
        /// Everything at or above this is air.
        ceiling: i32,
    },
}

impl Density {
    pub fn land(seed: u64, shape: TerrainShape, overhangs: Option<Overhangs>) -> Self {
        Self::Land {
            shape: Box::new(shape),
            overhangs: overhangs.map(|o| (Field::new(seed ^ 0x0E4A_4C35, o.noise), o.depth)),
        }
    }

    pub fn masses(seed: u64, masses: &Masses) -> Self {
        let (first, last) = (masses.density[0], masses.density[masses.density.len() - 1]);
        let (floor, ceiling) = (first.x.floor() as i32, last.x.ceil() as i32);
        let spline = super::shape::spline(&masses.density);
        Self::Masses {
            field: Field::new(seed ^ 0x3A55_E500, masses.noise),
            curve: (floor + 1..ceiling).map(|y| spline.at(y as f32)).collect(),
            floor,
            ceiling,
        }
    }

    /// The 3D noise, if any.
    pub fn field(&self) -> Option<&Field> {
        match self {
            Self::Land { overhangs, .. } => overhangs.as_ref().map(|(field, _)| field),
            Self::Masses { field, .. } => Some(field),
        }
    }

    /// How far a `land` column whose land is `rugged` (0 to 1) has its
    /// ground moved in or out, in blocks.
    pub fn amount(&self, rugged: f32) -> f32 {
        match self {
            Self::Land {
                overhangs: Some((_, depth)),
                ..
            } => depth * rugged,
            _ => 0.0,
        }
    }
}

/// Where a column's density can be anything but plainly solid below its
/// surface and air above: see [`Band::solid`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Band {
    /// A `land` column: solid below `height` but where the overhangs
    /// move it, by up to `amount` blocks.
    Land { height: i32, amount: f32 },
    /// A `masses` column: solid at or below `floor`, air at or above
    /// `ceiling`, and 3D in between.
    Masses { floor: i32, ceiling: i32 },
}

impl Band {
    /// Everything at or below this is solid.
    pub fn floor(self) -> i32 {
        match self {
            Self::Land { height, amount } => height - amount.ceil() as i32 - 1,
            Self::Masses { floor, .. } => floor,
        }
    }

    /// Everything at or above this is air.
    pub fn ceiling(self) -> i32 {
        match self {
            Self::Land { height, amount } => height + amount.ceil() as i32,
            Self::Masses { ceiling, .. } => ceiling,
        }
    }

    /// Whether it's 3D anywhere: whether the [`Lattice`] is needed.
    pub fn is_3d(self) -> bool {
        match self {
            Self::Land { amount, .. } => amount > 0.0,
            Self::Masses { .. } => true,
        }
    }

    /// Whether the voxel at `pos`, in this column, is solid. `lattice`
    /// holds the 3D noise wherever the band is 3D, between its floor and
    /// ceiling.
    pub fn solid(self, density: &Density, lattice: Option<&Lattice>, pos: IVec3) -> bool {
        if pos.y <= self.floor() {
            return true;
        }
        if pos.y >= self.ceiling() {
            return false;
        }
        let noise = || lattice.expect("a lattice over the band").at(pos);
        match (self, density) {
            (Self::Land { height, amount }, _) => {
                // Over the voxel's middle, so with no noise it's solid
                // exactly below `height`.
                height as f32 - pos.y as f32 - 0.5 + amount * noise() > 0.0
            }
            (Self::Masses { .. }, Density::Masses { curve, floor, .. }) => {
                noise() + curve[(pos.y - floor - 1) as usize] > 0.0
            }
            (Self::Masses { .. }, Density::Land { .. }) => unreachable!("a masses band on land"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use defaria_core::content::Noise3;

    fn field() -> Field {
        Field::new(
            7,
            Noise3 {
                scale: 24.0,
                squash: 2.0,
                octaves: 3,
            },
        )
    }

    /// The lattice is the field at its points, blends smoothly between
    /// them, and gives a voxel the same value whatever box it was made
    /// over.
    #[test]
    fn the_lattice_is_the_same_whatever_its_box() {
        let field = field();
        let a = Lattice::new(&field, IVec3::new(-20, -9, 3), IVec3::new(17, 30, 40));
        let b = Lattice::new(&field, IVec3::new(-3, 0, 11), IVec3::new(2, 6, 12));
        for x in -3..=2 {
            for y in 0..=6 {
                for z in 11..=12 {
                    let pos = IVec3::new(x, y, z);
                    assert_eq!(a.at(pos), b.at(pos), "{pos}");
                }
            }
        }
        for pos in [IVec3::new(-20, -8, 4), IVec3::new(16, 28, 40)] {
            assert_eq!(a.at(pos), field.at(pos));
        }
        let mut last = a.at(IVec3::new(0, 0, 20));
        for y in 1..30 {
            let now = a.at(IVec3::new(0, y, 20));
            assert!((now - last).abs() < 0.5, "a jump at {y}");
            last = now;
        }
    }

    /// The noise is spread over most of -1 to 1, not stuck near 0.
    #[test]
    fn the_field_uses_its_range() {
        let field = field();
        let values: Vec<f32> = (0..2000)
            .map(|i| field.at(IVec3::new(i * 7 % 300, i % 50, i * 13 % 211)))
            .collect();
        let high = values.iter().filter(|&&v| v > 0.5).count();
        let low = values.iter().filter(|&&v| v < -0.5).count();
        assert!(high > 50 && low > 50, "{high} high, {low} low");
    }

    /// A land band is solid below its height and air above where nothing
    /// moves it, and only within its amount of it otherwise.
    #[test]
    fn land_bands_are_solid_below_and_air_above() {
        let land = defaria_core::content::fixture()
            .planet()
            .unwrap()
            .shape
            .land()
            .unwrap();
        let density = Density::land(1, TerrainShape::new(1, land, None), None);
        let flat = Band::Land {
            height: 10,
            amount: 0.0,
        };
        assert!(!flat.is_3d());
        for y in -5..20 {
            assert_eq!(flat.solid(&density, None, IVec3::new(0, y, 0)), y < 10);
        }
        let field = field();
        let rugged = Band::Land {
            height: 10,
            amount: 6.5,
        };
        let lattice = Lattice::new(&field, IVec3::new(0, -10, 0), IVec3::new(0, 30, 0));
        assert_eq!((rugged.floor(), rugged.ceiling()), (2, 17));
        let (mut moved, mut solid) = (0, 0);
        // Moved in or out somewhere, solid somewhere.
        for y in -10..30 {
            let pos = IVec3::new(0, y, 0);
            let noise = lattice.at(pos);
            let expected = 10.0 - y as f32 - 0.5 + 6.5 * noise > 0.0;
            let is = rugged.solid(&density, Some(&lattice), pos);
            assert_eq!(is, expected, "{y}");
            moved += (is != (y < 10)) as u32;
            solid += is as u32;
        }
        assert!(solid > 0 && moved > 0, "{solid} solid, {moved} moved");
    }
}
