//! The shape of the land: how high the ground is in each column.
//!
//! Like Minecraft's terrain, the height comes from a few kinds of noise,
//! each mapped through a [`Spline`]:
//!
//! - **Continentalness**, the largest: how high the land is overall, from
//!   lowland basins up through plains to high plateaus.
//! - **Erosion**: how rugged it is. Eroded land stays smooth; where it isn't
//!   eroded, the peaks rise.
//! - **Peaks and valleys**: ridged noise (one minus the noise's size), so
//!   its highs are sharp ridgelines and crests, and between them valleys.
//!   How much of it shows is the erosion's ruggedness times how inland the
//!   land is (higher continentalness has bigger mountains).
//! - **Hills**: the small rolling hills everywhere.
//!
//! Fractal noise rarely strays far from 0, so each kind is stretched by
//! [`STRETCH`] (and clamped to -1 to 1) to use the splines' whole range.
//!
//! Where the land is rugged, a planet's `cliffs` climb in steps: flat
//! ledges, then sheer cliffs between them ([`TerrainShape::sample`]).
//!
//! The planet says each noise's size, the curves and the heights
//! ([`Land`]); this module says how they're put together. The land around
//! the origin can be kept to the plain rolling hills the start and the
//! scenarios were built on: the bigger shapes fade in over the planet's
//! `calm` ring.

#[cfg(test)]
use std::f32::consts::SQRT_2;

use crate::worldgen::{
    biome::{Blend, Climate},
    spline::{Spline, knot},
};
use defaria_core::{
    content::{Cliffs, Knot, Land, MAX_HEIGHT, Noise},
    perlin::Perlin,
};

/// How much the continentalness, erosion and peaks noise are stretched:
/// fractal noise's spread is about ±0.19, and this brings it to about ±0.5.
pub const STRETCH: f32 = 2.6;
/// The columns next to one, in the order [`TerrainShape::is_rock`] takes
/// their heights: east, west, south, north.
pub const NEIGHBOURS: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

/// Works out the ground's height in any column.
pub struct TerrainShape {
    shape: Land,
    hills: Perlin,
    /// Moves the cliffs' steps up and down.
    steps: Perlin,
    continents: Perlin,
    erosion: Perlin,
    peaks: Perlin,
    /// Continentalness to height, from the base height.
    continental_height: Spline,
    /// Continentalness to how big mountains get there, 0 to 1.
    mountainous: Spline,
    /// Erosion to ruggedness, 0 (worn smooth) to 1.
    ruggedness: Spline,
    /// Peaks-and-valleys noise (0 in valleys, 1 on crests) to height, at full
    /// ruggedness.
    peak_height: Spline,
    /// The planet's biomes, which change the land where they are.
    climate: Option<Climate>,
}

/// A column of the land: see [`TerrainShape::sample`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    /// The ground's height before it's rounded.
    pub surface: f32,
    /// How rugged the land is, 0 to 1.
    pub rugged: f32,
    /// Which of the planet's biomes it is (0 without biomes).
    pub biome: u8,
}

/// The spline through a curve's knots.
pub(super) fn spline(knots: &[Knot]) -> Spline {
    Spline::new(
        knots
            .iter()
            .map(|k| knot(k.x, k.y, k.slope))
            .collect::<Vec<_>>(),
    )
}

/// Noise `noise` at `(x, z)`, stretched and clamped to -1 to 1.
pub(super) fn stretched(perlin: &Perlin, noise: Noise, x: f32, z: f32) -> f32 {
    (perlin.fbm(x / noise.scale, z / noise.scale, noise.octaves) * STRETCH).clamp(-1.0, 1.0)
}

impl TerrainShape {
    /// The land of `shape`, changed by `climate`'s biomes if it's given.
    pub fn new(seed: u64, shape: &Land, climate: Option<Climate>) -> Self {
        Self {
            // The hills keep the world's own seed, so they're as they were.
            hills: Perlin::new(seed),
            continents: Perlin::new(seed ^ 0xC0A7_1E47),
            erosion: Perlin::new(seed ^ 0xE205_1011),
            peaks: Perlin::new(seed ^ 0x9EA6_5A11),
            steps: Perlin::new(seed ^ 0x57E9_5000),
            continental_height: spline(&shape.continental_height),
            mountainous: spline(&shape.mountains),
            ruggedness: spline(&shape.ruggedness),
            peak_height: spline(&shape.peak_height),
            shape: shape.clone(),
            climate,
        }
    }

    /// The height of the ground in the column at `(x, z)`: its top solid
    /// voxel is at `y = height - 1`. Chunks round [`Self::surface`]
    /// themselves, since they also need it unrounded.
    #[cfg(test)]
    pub fn height(&self, x: i32, z: i32) -> i32 {
        self.surface(x, z).round() as i32
    }

    /// The ground's height at `(x, z)` before it's rounded to whole blocks,
    /// for measuring slopes smoothly.
    #[cfg(test)]
    pub fn surface(&self, x: i32, z: i32) -> f32 {
        self.sample(x, z).surface
    }

    /// The ground's height at `(x, z)` before it's rounded (see
    /// [`Self::surface`]), how rugged the land is there, 0 to 1 (its
    /// erosion's ruggedness times its continents' mountains, times its
    /// biomes', faded out over the calm land around the start), and its
    /// biome.
    pub fn sample(&self, x: i32, z: i32) -> Sample {
        let s = &self.shape;
        // Sample at voxel centers so lattice points (where noise is 0) don't
        // line up with voxel edges.
        let (x, z) = (x as f32 + 0.5, z as f32 + 0.5);
        let hills = self
            .hills
            .fbm(x / s.hills.scale, z / s.hills.scale, s.hills.octaves);
        let continents = stretched(&self.continents, s.continents, x, z);
        let erosion = stretched(&self.erosion, s.erosion, x, z);
        let ridges = 1.0 - stretched(&self.peaks, s.peaks, x, z).abs();
        let blend = self.blend(x, z, continents, erosion);
        let biome = blend.land;

        let rugged = (self.ruggedness.at(erosion).clamp(0.0, 1.0)
            * self.mountainous.at(continents).clamp(0.0, 1.0)
            * biome.rugged)
            .clamp(0.0, 1.0);
        let shaped = self.continental_height.at(continents)
            + rugged * self.peak_height.at(ridges)
            + biome.height;
        let calm = s.calm.map_or(1.0, |calm| {
            smoothstep(calm.radius, calm.radius + calm.edge, x.hypot(z))
        });
        // The biomes' hills fade in with the rest, so the start is as it was.
        let hill_height = s.hill_height * (1.0 + (biome.hills - 1.0) * calm);
        let mut height = s.height + calm * shaped + hills * hill_height;
        let rugged = rugged * calm;
        if let Some(cliffs) = s.cliffs {
            let offset = self.steps.fbm(x / cliffs.scale, z / cliffs.scale, 2) * STRETCH;
            height += (terraced(height, offset, cliffs) - height) * rugged;
        }
        // A planet's numbers are bounded, but a curve carries on past its
        // knots, so keep the ground where adding a tree or a chunk to its
        // height can't overflow.
        let limit = 4.0 * MAX_HEIGHT;
        Sample {
            surface: height.clamp(-limit, limit),
            rugged,
            biome: blend.biome,
        }
    }

    /// What the biomes make of the column at `(x, z)` (its middle), with
    /// the land's continents and erosion there.
    fn blend(&self, x: f32, z: f32, continents: f32, erosion: f32) -> Blend {
        (self.climate.as_ref()).map_or(Blend::PLANET, |climate| {
            climate.at(x, z, continents, erosion)
        })
    }

    /// What the biomes make of the column at `(x, z)`.
    #[cfg(test)]
    pub fn blend_at(&self, x: i32, z: i32) -> Blend {
        let s = &self.shape;
        let (x, z) = (x as f32 + 0.5, z as f32 + 0.5);
        let continents = stretched(&self.continents, s.continents, x, z);
        let erosion = stretched(&self.erosion, s.erosion, x, z);
        self.blend(x, z, continents, erosion)
    }

    /// Whether a column `height` tall is bare rock: high up, or a cliff.
    /// `neighbours` are the unrounded heights ([`Self::surface`]) of the
    /// columns next to it, in [`NEIGHBOURS`] order.
    #[cfg(test)]
    pub fn is_rock(&self, height: i32, neighbours: [f32; 4]) -> bool {
        height >= self.rock_line() || self.is_steep(neighbours)
    }

    /// Ground whose top is at this height or higher is bare rock.
    pub fn rock_line(&self) -> i32 {
        self.shape.height as i32 + self.shape.rock_line
    }

    /// Whether a column is a cliff, bare rock: `neighbours` are the
    /// unrounded heights ([`Self::surface`]) of the columns next to it, in
    /// [`NEIGHBOURS`] order.
    pub fn is_steep(&self, neighbours: [f32; 4]) -> bool {
        let [east, west, south, north] = neighbours;
        let slope = (east - west).hypot(south - north) / 2.0;
        slope >= self.shape.cliff
    }
}

/// `height` in `cliffs`' steps, moved up or down by `offset` of a step:
/// flat for the `ledge` share of each, then climbing steeply to the next.
fn terraced(height: f32, offset: f32, cliffs: Cliffs) -> f32 {
    let at = height / cliffs.step + offset;
    let step = at.floor();
    (step + smoothstep(cliffs.ledge, 1.0, at - step) - offset) * cliffs.step
}

/// 0 up to `low`, 1 from `high`, and a smooth S between.
pub(super) fn smoothstep(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::worldgen::TerrainSettings;
    use defaria_core::content::fixture;

    /// The fixture planet's shape.
    fn planet() -> &'static Land {
        fixture().planet().unwrap().shape.land().unwrap()
    }

    fn seed() -> u64 {
        TerrainSettings::default().seed
    }

    fn shape() -> TerrainShape {
        TerrainShape::new(seed(), planet(), None)
    }

    /// Columns sampled every `step` blocks over a square `size` blocks
    /// across, around `(x0, z0)`.
    fn sample(x0: i32, z0: i32, size: i32, step: usize) -> impl Iterator<Item = (i32, i32)> {
        (x0 - size / 2..x0 + size / 2)
            .step_by(step)
            .flat_map(move |x| {
                (z0 - size / 2..z0 + size / 2)
                    .step_by(step)
                    .map(move |z| (x, z))
            })
    }

    #[test]
    fn there_are_mountains_and_valleys() {
        let shape = shape();
        let base = planet().height as i32;
        let heights: Vec<i32> = sample(0, 0, 8000, 16)
            .map(|(x, z)| shape.height(x, z))
            .collect();
        let peaks = heights.iter().filter(|&&h| h >= base + 150).count();
        let lowlands = heights.iter().filter(|&&h| h <= base - 20).count();
        let plains = heights
            .iter()
            .filter(|&&h| (base - 10..=base + 30).contains(&h))
            .count();
        let n = heights.len();
        // Some of each, and the plains are common.
        assert!(peaks * 200 > n, "{peaks} of {n} columns are peaks");
        assert!(lowlands * 50 > n, "{lowlands} of {n} columns are lowlands");
        assert!(plains * 4 > n, "{plains} of {n} columns are plains");
        let (min, max) = (heights.iter().min().unwrap(), heights.iter().max().unwrap());
        assert!(max - min >= 250, "heights only span {min}..={max}");
    }

    /// Mountainsides are steep but the ground never jumps a whole chunk
    /// between neighbouring columns.
    #[test]
    fn slopes_are_steep_but_not_walls() {
        let shape = shape();
        let mut steepest = 0;
        for (x, z) in sample(1500, -400, 1200, 3) {
            let h = shape.height(x, z);
            for (nx, nz) in [(x + 1, z), (x, z + 1)] {
                steepest = steepest.max((shape.height(nx, nz) - h).abs());
            }
        }
        assert!(steepest >= 8, "the steepest step is {steepest}");
        assert!(steepest <= 16, "a step of {steepest}");
    }

    /// The land around the start is the plain hills it always was.
    #[test]
    fn the_start_is_calm() {
        let shape = shape();
        let s = planet();
        let hills = Perlin::new(seed());
        let calm = (s.calm.unwrap().radius / SQRT_2) as i32;
        for (x, z) in sample(0, 0, calm * 2, 7) {
            let (fx, fz) = (x as f32 + 0.5, z as f32 + 0.5);
            let plain = s.height
                + hills.fbm(fx / s.hills.scale, fz / s.hills.scale, s.hills.octaves)
                    * s.hill_height;
            assert_eq!(shape.height(x, z), plain.round() as i32, "at ({x}, {z})");
        }
    }

    #[test]
    fn peaks_and_cliffs_are_bare_rock() {
        let shape = shape();
        let base = planet().height as i32;
        let b = base as f32;
        let flat = |h: i32| [h as f32; 4];
        assert!(!shape.is_rock(base, flat(base)));
        assert!(shape.is_rock(base + planet().rock_line, flat(base + planet().rock_line)));
        assert!(!shape.is_rock(
            base + planet().rock_line - 1,
            flat(base + planet().rock_line - 1)
        ));
        // East to west across the column: 9 blocks over 2 is a cliff, 8.9
        // isn't; and the plain hills' steepest, 3 a block each way, isn't.
        assert!(shape.is_rock(base, [b + 5.0, b - 4.0, b, b]));
        assert!(!shape.is_rock(base, [b + 4.9, b - 4.0, b, b]));
        assert!(!shape.is_rock(base, [b + 3.0, b - 3.0, b + 3.0, b - 3.0]));
        // Diagonal: 3.5 a block both ways, about 4.95.
        assert!(shape.is_rock(base, [b + 7.0, b, b + 7.0, b]));
    }

    /// The land eases from the plain hills into the shaped terrain: walking
    /// out from the start in any direction, no step between neighbouring
    /// columns is a wall.
    #[test]
    fn the_edge_of_the_calm_land_is_smooth() {
        let shape = shape();
        let mut steepest = 0;
        for step in 0..720 {
            let angle = (step as f32 * 0.5).to_radians();
            let (dx, dz) = (angle.cos(), angle.sin());
            let mut last: Option<((i32, i32), i32)> = None;
            let calm = planet().calm.unwrap();
            for r in (calm.radius as i32 - 50)..((calm.radius + calm.edge) as i32 + 50) {
                let column = ((dx * r as f32) as i32, (dz * r as f32) as i32);
                if last.is_some_and(|(at, _)| at == column) {
                    continue;
                }
                let h = shape.height(column.0, column.1);
                if let Some((_, before)) = last {
                    steepest = steepest.max((h - before).abs());
                }
                last = Some((column, h));
            }
        }
        assert!(steepest <= 16, "a step of {steepest}");
    }

    /// Steps of ledge then cliff: flat across most of each, climbing a
    /// whole step over the rest, the same height at a step's ends either
    /// way, and moved by the offset.
    #[test]
    fn terraces_climb_in_steps() {
        let cliffs = Cliffs {
            step: 10.0,
            ledge: 0.8,
            scale: 100.0,
        };
        let at = |h: f32| terraced(h, 0.0, cliffs);
        for step in -3..3 {
            let base = step as f32 * 10.0;
            assert!((at(base) - base).abs() < 1e-3, "{}", at(base));
            assert!((at(base + 7.9) - base).abs() < 1e-3, "a ledge");
            assert!(
                (at(base + 9.0) - base - 5.0).abs() < 1e-3,
                "the cliff's middle"
            );
        }
        // Monotonic: never lower further up.
        let mut last = at(-50.0);
        for i in 0..1000 {
            let h = at(-50.0 + i as f32 * 0.1);
            assert!(h >= last - 1e-3);
            last = h;
        }
        // Half a step up: ledges at -5, 5, ...
        assert!((terraced(2.9, 0.5, cliffs) + 5.0).abs() < 1e-3);
    }

    /// With cliffs, rugged land has sheer faces: steps between
    /// neighbouring columns a good deal steeper than without them.
    #[test]
    fn cliffs_make_sheer_faces() {
        let mut land = planet().clone();
        let plain = TerrainShape::new(seed(), &land, None);
        land.cliffs = Some(Cliffs {
            step: 16.0,
            ledge: 0.8,
            scale: 120.0,
        });
        let cliffy = TerrainShape::new(seed(), &land, None);
        let steepest = |shape: &TerrainShape| {
            let mut steepest = 0;
            for (x, z) in sample(1500, -400, 600, 2) {
                let h = shape.height(x, z);
                for (nx, nz) in [(x + 1, z), (x, z + 1)] {
                    steepest = steepest.max((shape.height(nx, nz) - h).abs());
                }
            }
            steepest
        };
        let (before, after) = (steepest(&plain), steepest(&cliffy));
        assert!(after >= 12 && after > before, "{before} then {after}");
        // The calm start is as it was.
        for (x, z) in sample(0, 0, 200, 9) {
            assert_eq!(plain.height(x, z), cliffy.height(x, z));
        }
    }

    #[test]
    fn smoothstep_eases_between_its_edges() {
        assert_eq!(smoothstep(1.0, 3.0, 0.0), 0.0);
        assert_eq!(smoothstep(1.0, 3.0, 2.0), 0.5);
        assert_eq!(smoothstep(1.0, 3.0, 5.0), 1.0);
    }
}
