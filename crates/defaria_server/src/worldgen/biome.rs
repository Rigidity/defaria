//! Biomes: which of a planet's biomes each column is, and how their
//! shapes blend.
//!
//! A column's climate is a point: the land's own two noises (`inland`,
//! its continents, and `smooth`, its erosion) and the planet's climate
//! noises, each -1 to 1. Each biome sits in a box in that space (a range
//! along each noise it names), and its distance from the column is how
//! far the point is outside the box. The column is the nearest biome
//! (the first listed of those as near), and its land is a blend of every
//! biome within the planet's `blend` of the nearest, weighted by how much
//! nearer than that each is. The weights change smoothly with the noise,
//! so the land does too: there's no step where one biome meets another.
//! With region fields each biome gets its own broad noise, offset so the
//! lattice points don't coincide. Climate distance then penalizes unsuitable
//! land. A finer noise interleaves ground and plants where scores nearly tie,
//! without changing the region used for names, music or geology.
//! (The nearest-point picking is the multi-noise scheme of Minecraft
//! 1.18's generator; the boxes, blending and numbers are this game's.)

use defaria_core::{
    content::{BiomeLand, Biomes, LAND_CLIMATE, MAX_CLIMATE, Noise, Regions},
    perlin::{Perlin, splitmix64},
};

use super::shape::{smoothstep, stretched};

/// What a column's climate makes of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blend {
    /// The biome it is: an index into the planet's biomes.
    pub biome: u8,
    /// Ground and vegetation at this column.
    pub surface: u8,
    /// Its land: the nearby biomes' blended.
    pub land: BiomeLand,
}

impl Blend {
    /// A column of a planet without biomes: its one, the planet's land.
    pub const PLANET: Self = Self {
        biome: 0,
        surface: 0,
        land: BiomeLand::PLANET,
    };
}

/// A planet's climate, and its biomes in it.
pub struct Climate {
    regions: Option<Box<RegionFields>>,
    /// The planet's own climate noises, after the land's.
    noises: Vec<(Perlin, Noise)>,
    blend: f32,
    /// Each biome's ranges, as (climate, low, high).
    ranges: Vec<Vec<(usize, f32, f32)>>,
    lands: Vec<BiomeLand>,
}

struct RegionFields {
    settings: Regions,
    fields: Vec<(Perlin, f32, f32)>,
    bend_x: Perlin,
    bend_z: Perlin,
    patches: Perlin,
}

impl RegionFields {
    fn new(seed: u64, settings: &Regions, biomes: &Biomes) -> Self {
        let fields = biomes
            .list
            .iter()
            .map(|b| {
                let key = seed ^ name_hash(&b.id);
                let phase = splitmix64(&mut (key ^ 44));
                let offset = |bits: u64| (bits & 0xffff) as f32 * settings.scale / 65536.0;
                (Perlin::new(key), offset(phase), offset(phase >> 16))
            })
            .collect();
        Self {
            fields,
            settings: settings.clone(),
            bend_x: Perlin::new(seed ^ name_hash("bendX")),
            bend_z: Perlin::new(seed ^ name_hash("bendZ")),
            patches: Perlin::new(seed ^ name_hash("patches")),
        }
    }

    fn bend(&self, x: f32, z: f32) -> (f32, f32) {
        let r = &self.settings;
        let offset = |p: &Perlin| r.warp * p.fbm(2.0 * x / r.scale, 2.0 * z / r.scale, 2);
        (x + offset(&self.bend_x), z + offset(&self.bend_z))
    }
}

impl Climate {
    pub fn new(seed: u64, biomes: &Biomes) -> Self {
        Self {
            regions: biomes
                .regions
                .as_ref()
                .map(|r| Box::new(RegionFields::new(seed, r, biomes))),
            // Each noise seeded by its name, so adding one moves no other.
            noises: (biomes.climate.iter())
                .map(|(name, noise)| (Perlin::new(seed ^ name_hash(name)), *noise))
                .collect(),
            blend: biomes.blend,
            ranges: biomes.list.iter().map(|b| b.ranges.clone()).collect(),
            lands: biomes.list.iter().map(|b| b.land).collect(),
        }
    }

    pub fn terrain_first(&self) -> bool {
        self.regions.is_some()
    }

    /// The column at `(x, z)` (at its middle), whose land's own climate
    /// (`inland` and `smooth`, -1 to 1) is given.
    pub fn at(
        &self,
        x: f32,
        z: f32,
        inland: f32,
        smooth: f32,
        elevation: f32,
        rugged: f32,
    ) -> Blend {
        let mut point = [0.0; LAND_CLIMATE.len() + MAX_CLIMATE];
        let scale = self
            .regions
            .as_ref()
            .map_or(1.0, |r| r.settings.elevation_scale);
        point[..LAND_CLIMATE.len()].copy_from_slice(&[inland, smooth, elevation / scale, rugged]);
        for (value, (perlin, noise)) in point[LAND_CLIMATE.len()..].iter_mut().zip(&self.noises) {
            *value = stretched(perlin, *noise, x, z);
        }
        self.blend(&point, x, z)
    }

    /// How far climate `point` is from biome `i`'s place in it.
    fn distance(&self, i: usize, point: &[f32]) -> f32 {
        (self.ranges[i].iter())
            .map(|&(axis, low, high)| {
                let v = point[axis];
                let off = (low - v).max(v - high).max(0.0);
                off * off
            })
            .sum::<f32>()
            .sqrt()
    }

    /// What the climate `point` makes of a column.
    fn blend(&self, point: &[f32], x: f32, z: f32) -> Blend {
        let (u, v) = self.regions.as_ref().map_or((x, z), |r| r.bend(x, z));
        // Evaluate each noise only once. Lower cost wins.
        let mut costs = [0.0; u8::MAX as usize];
        let costs = &mut costs[..self.ranges.len()];
        let mut runner_up = None;
        let (mut nearest, mut least) = (0, f32::INFINITY);
        for (i, cost) in costs.iter_mut().enumerate() {
            let distance = self.distance(i, point);
            *cost = match &self.regions {
                None => distance,
                Some(r) => {
                    let (noise, dx, dz) = &r.fields[i];
                    let scale = r.settings.scale;
                    distance * r.settings.climate_weight
                        - r.settings.bias[i]
                        - 2.0 * noise.get((u + dx) / scale, (v + dz) / scale)
                }
            };
            if *cost < least {
                if i > 0 {
                    runner_up = Some((nearest, least));
                }
                (nearest, least) = (i, *cost);
            } else if runner_up.is_none_or(|(_, d)| *cost < d) {
                runner_up = Some((i, *cost));
            }
        }
        let mut surface = nearest;
        if let (Some(r), Some((other, cost))) = (&self.regions, runner_up)
            && cost - least < r.settings.transition
        {
            // Keep the same patch noise on both sides of a boundary.
            let size = r.settings.scale.sqrt();
            let patch = r.patches.fbm(x / size, z / size, 3);
            let signed = if nearest < other { patch } else { -patch };
            if signed * r.settings.transition > cost - least {
                surface = other;
            }
        }
        if self.terrain_first() {
            return Blend {
                biome: nearest as u8,
                surface: surface as u8,
                land: BiomeLand::PLANET,
            };
        }
        let mut total = 0.0;
        let mut sum = [0.0; 5];
        for (i, land) in self.lands.iter().enumerate() {
            let d = costs[i];
            let weight = smoothstep(0.0, 1.0, 1.0 - (d - least) / self.blend);
            if weight > 0.0 {
                total += weight;
                for (sum, value) in sum.iter_mut().zip(factors(land)) {
                    *sum += weight * value;
                }
            }
        }
        let [height, hills, rugged, rivers, plateaus] = sum.map(|sum| sum / total);
        Blend {
            biome: nearest as u8,
            surface: surface as u8,
            land: BiomeLand {
                height,
                hills,
                rugged,
                rivers,
                plateaus,
            },
        }
    }
}

/// What a biome's land says, to blend.
fn factors(land: &BiomeLand) -> [f32; 5] {
    [
        land.height,
        land.hills,
        land.rugged,
        land.rivers,
        land.plateaus,
    ]
}

/// A well-mixed number from a climate noise's name.
pub(super) fn name_hash(name: &str) -> u64 {
    let mut h = 0xB10E_5EED_u64;
    for byte in name.bytes() {
        h = splitmix64(&mut (h ^ byte as u64));
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn land(height: f32) -> BiomeLand {
        BiomeLand {
            height,
            ..BiomeLand::PLANET
        }
    }

    /// Two biomes along `inland`: low below -0.1, high above 0.1.
    fn two() -> Climate {
        Climate {
            regions: None,
            noises: Vec::new(),
            blend: 0.2,
            ranges: vec![vec![(0, -1.0, -0.1)], vec![(0, 0.1, 1.0)]],
            lands: vec![land(0.0), land(30.0)],
        }
    }

    #[test]
    fn a_column_is_the_nearest_biome() {
        let climate = two();
        assert_eq!(climate.blend(&[-0.5, 0.0], 0.0, 0.0).biome, 0);
        assert_eq!(climate.blend(&[0.5, 0.0], 0.0, 0.0).biome, 1);
        assert_eq!(climate.blend(&[-0.01, 0.0], 0.0, 0.0).biome, 0);
        assert_eq!(climate.blend(&[0.01, 0.0], 0.0, 0.0).biome, 1);
        // As near both: the first.
        assert_eq!(climate.blend(&[0.0, 0.0], 0.0, 0.0).biome, 0);
    }

    /// Deep in a biome its land is its own; between two, a blend that
    /// changes a little with each step of the climate, never jumping.
    #[test]
    fn land_blends_smoothly_across_borders() {
        let climate = two();
        let at = |v: f32| climate.blend(&[v, 0.0], 0.0, 0.0).land.height;
        assert_eq!(at(-0.6), 0.0);
        assert_eq!(at(0.6), 30.0);
        assert!((at(0.0) - 15.0).abs() < 1e-4, "{}", at(0.0));
        let mut last = at(-1.0);
        for i in 1..=2000 {
            let now = at(-1.0 + i as f32 * 0.001);
            assert!(now >= last - 1e-4, "it goes back down at step {i}");
            assert!(now - last < 0.5, "a jump of {} at step {i}", now - last);
            last = now;
        }
    }

    /// A biome that names no climate is everywhere, as near as can be.
    #[test]
    fn a_biome_naming_no_climate_is_everywhere() {
        let climate = Climate {
            regions: None,
            noises: Vec::new(),
            blend: 0.1,
            ranges: vec![Vec::new()],
            lands: vec![land(5.0)],
        };
        let blend = climate.blend(&[0.9, -0.9], 0.0, 0.0);
        assert_eq!(blend.biome, 0);
        assert_eq!(blend.land.height, 5.0);
    }

    use bevy::prelude::*;

    use crate::worldgen::{Terrain, TerrainSettings, shape::TerrainShape};
    use defaria_core::{
        content::{Planet, fixture},
        world::ChunkCoord,
    };

    fn varied() -> &'static Planet {
        (fixture().planets.iter())
            .find(|p| p.id == "fixture:varied")
            .unwrap()
    }

    fn seed() -> u64 {
        TerrainSettings::default().seed
    }

    /// Columns every `step` blocks over a square `size` across, around
    /// the origin.
    fn columns(size: i32, step: usize) -> impl Iterator<Item = (i32, i32)> {
        (-size / 2..size / 2)
            .step_by(step)
            .flat_map(move |x| (-size / 2..size / 2).step_by(step).map(move |z| (x, z)))
    }

    /// Every biome shows up, and each column's top is its biome's.
    #[test]
    fn each_biome_has_its_own_ground() {
        let terrain = Terrain::new(seed(), varied());
        let biomes = varied().biomes.as_ref().unwrap();
        let mut seen = vec![0; biomes.list.len()];
        let mut tops = 0;
        for (x, z) in columns(6000, 97) {
            let column = terrain.column_at(x, z);
            seen[column.biome as usize] += 1;
            // Where the top is the ground's top, it's the biome's.
            if column
                .top_height(terrain.blocks.sea.level, terrain.rock_line)
                .is_some()
            {
                let top = terrain.ground_voxel(IVec3::new(x, column.top - 1, z));
                assert_eq!(
                    top, biomes.list[column.biome as usize].ground.top,
                    "at ({x}, {z}), {}",
                    biomes.list[column.biome as usize].id
                );
                tops += 1;
            }
        }
        assert!(seen.iter().all(|&n| n > 50), "{seen:?}");
        assert!(tops > 1000, "{tops}");
    }

    /// A `masses` planet's columns are its biomes too, by its own
    /// climate, each with its own ground on top.
    #[test]
    fn masses_have_biomes_too() {
        let mut planet = (fixture().planets.iter())
            .find(|p| p.id == "fixture:masses")
            .unwrap()
            .clone();
        planet.biomes = varied().biomes.clone();
        planet.veins.clear();
        let terrain = Terrain::new(seed(), &planet);
        let biomes = planet.biomes.as_ref().unwrap();
        let mut seen = vec![0; biomes.list.len()];
        for (x, z) in columns(4000, 101) {
            seen[terrain.column_at(x, z).biome as usize] += 1;
        }
        assert!(seen.iter().filter(|&&n| n > 0).count() >= 3, "{seen:?}");
        // The desert's sand on its tops.
        let sand = biomes.list[1].ground.top;
        let (x, z) = columns(4000, 101)
            .find(|&(x, z)| terrain.column_at(x, z).biome == 1)
            .unwrap();
        let tops = (-20..200)
            .filter(|&y| terrain.ground_voxel(IVec3::new(x, y, z)) == sand)
            .count();
        assert!(tops > 0, "no sand at ({x}, {z})");
    }

    /// What the biomes make of the land changes a little a column: no
    /// steps where biomes meet. (Within a biome its shape may well be
    /// steeper, as the highlands' doubled ruggedness is.)
    #[test]
    fn biomes_make_no_steps_at_their_borders() {
        let planet = varied();
        // Without the rivers and plateaus, whose own sides are steep.
        let mut land = planet.shape.land().unwrap().clone();
        (land.rivers, land.plateaus) = (None, None);
        let climate = Climate::new(seed(), planet.biomes.as_ref().unwrap());
        let shape = TerrainShape::new(seed(), &land, Some(climate));
        let plain = TerrainShape::new(seed(), &land, None);
        let (mut borders, mut height, mut factor) = (0, 0.0f32, 0.0f32);
        let mut step = f32::NEG_INFINITY;
        for (x, z) in columns(4000, 7) {
            let here = shape.blend_at(x, z);
            for (nx, nz) in [(x + 1, z), (x, z + 1)] {
                let next = shape.blend_at(nx, nz);
                if next.biome != here.biome {
                    borders += 1;
                    let rise =
                        |shape: &TerrainShape| (shape.surface(nx, nz) - shape.surface(x, z)).abs();
                    // As steep as the land without biomes was, give or
                    // take their ruggedness (at most twice) and their heights' blend.
                    step = step.max(rise(&shape) - 2.0 * rise(&plain));
                }
                height = height.max((next.land.height - here.land.height).abs());
                factor = factor
                    .max((next.land.rugged - here.land.rugged).abs())
                    .max((next.land.hills - here.land.hills).abs());
            }
        }
        assert!(borders > 20, "{borders} borders crossed");
        // 33 blocks between the wetlands and the highlands, climbed at
        // most a block and a bit a column: a slope, well short of the
        // planet's `cliff` of 4.5.
        assert!(height < 2.0, "the height changes {height} in a column");
        // Ruggedness 0 in the desert to 2 in the highlands, over twenty
        // columns or more.
        assert!(factor < 0.12, "a factor changes {factor} in a column");
        // And where they meet, the ground's as steep as it would be
        // without them, but for their ruggedness.
        assert!(step < 2.0, "a step of {step} more at a border");
    }

    /// Each biome's trees grow only in it, of the kinds it says: the
    /// grassland's oak, birch and spruce, the highlands' spruce, the
    /// wetlands' birch, and none in the desert.
    #[test]
    fn biomes_grow_their_own_trees() {
        let terrain = Terrain::new(seed(), varied());
        let log = |id: &str| {
            let wood = format!("fixture:{id}");
            defaria_core::content::block_with("log", &[("wood", &wood), ("axis", "y")])
        };
        let (oak, birch, spruce) = (log("oak"), log("birch"), log("spruce"));
        let mut seen = [0; 4];
        let trees = terrain.trees(IVec2::splat(-1500), IVec2::splat(1500));
        for tree in &trees {
            let biome = terrain.column_at(tree.root.x, tree.root.z).biome;
            let trunk = terrain
                .blocks
                .tree_part(tree.kind, crate::worldgen::trees::Part::Log);
            let allowed: &[_] = match biome {
                0 => &[oak, birch, spruce],
                2 => &[spruce],
                3 => &[birch],
                _ => &[],
            };
            assert!(
                allowed.contains(&trunk),
                "a tree in biome {biome} at {}",
                tree.root
            );
            seen[biome as usize] += 1;
        }
        assert!(seen[0] > 50 && seen[2] > 5 && seen[3] > 50, "{seen:?}");
    }

    /// Each biome's cover grows only in it: tufts in the grassland, dead
    /// bushes in the desert, ferns in the wetlands, none in the
    /// highlands.
    #[test]
    fn biomes_grow_their_own_cover() {
        let terrain = Terrain::new(seed(), varied());
        let expected = [
            Some("fixture:tuft"),
            Some("fixture:dead_bush"),
            None,
            Some("fixture:fern"),
        ];
        let mut seen = [0; 4];
        for (x, z) in columns(4000, 7) {
            let column = terrain.column_at(x, z);
            if let Some(cover) = column.cover.top {
                let id = fixture().block_of(cover).id.as_str();
                assert_eq!(Some(id), expected[column.biome as usize], "({x}, {z})");
                seen[column.biome as usize] += 1;
            }
        }
        assert!(seen[0] > 100 && seen[1] > 10 && seen[3] > 100, "{seen:?}");
    }

    /// Exercise clipping at an actual border with the same positions,
    /// first with only the start constrained, then with every voxel.
    #[test]
    fn contained_veins_stop_at_their_own_depth_and_biome() {
        let mut planet = varied().clone();
        planet.veins.clear();
        let placement = &mut planet.biomes.as_mut().unwrap().list[1].features.veins[0];
        assert!(placement.contained);
        placement.count = (32, 0);
        placement.depth = (15, 15);
        let ore = placement.vein.block;
        let clipped = Terrain::new(seed(), &planet);
        planet.biomes.as_mut().unwrap().list[1].features.veins[0].contained = false;
        let full = Terrain::new(seed(), &planet);
        let mut actual = super::super::tests::generated(&clipped);
        let mut original = super::super::tests::generated(&full);
        let mut checked = [false; 3];
        let climate = Climate::new(seed(), planet.biomes.as_ref().unwrap());
        let shape = TerrainShape::new(seed(), planet.shape.land().unwrap(), Some(climate));
        for (x, z) in columns(800, 16) {
            if shape.blend_at(x, z).biome != 1
                || [(-16, 0), (16, 0), (0, -16), (0, 16)]
                    .iter()
                    .all(|&(dx, dz)| shape.blend_at(x + dx, z + dz).biome == 1)
            {
                continue;
            }
            let middle = IVec2::new(x, z);
            for vein in full.veins(middle - 16, middle + 16) {
                for pos in vein.blocks {
                    let col = full.column_at(pos.x, pos.z);
                    let case = match (col.biome == 1, col.top - 1 - pos.y == 15) {
                        (false, true) => 0,
                        (true, false) => 1,
                        (true, true) => 2,
                        (false, false) => continue,
                    };
                    if checked[case] || original(pos) != ore {
                        continue;
                    }
                    assert_eq!(actual(pos) == ore, case == 2, "{pos}");
                    assert_eq!(clipped.voxel(pos) == ore, case == 2, "{pos}");
                    checked[case] = true;
                }
                if checked == [true; 3] {
                    return;
                }
            }
        }
        panic!("missing coverage: {checked:?}");
    }

    /// A biome's veins start only in it.
    #[test]
    fn biomes_place_their_own_veins() {
        let terrain = Terrain::new(seed(), varied());
        let kinds = terrain.lodes.veins();
        let desert = kinds.iter().position(|v| v.biome == Some(1)).unwrap();
        let (mut theirs, mut others) = (0, 0);
        for vein in terrain.veins(IVec2::splat(-600), IVec2::splat(600)) {
            if vein.kind == desert {
                assert_eq!(terrain.column_at(vein.start.x, vein.start.z).biome, 1);
                theirs += 1;
            } else {
                others += 1;
            }
        }
        assert!(
            theirs > 20 && others > 100,
            "{theirs} desert, {others} others"
        );
    }

    /// Rivers and plateaus change the land.
    #[test]
    fn rivers_and_plateaus_shape_the_land() {
        let mut plain = varied().clone();
        let land = plain.shape.land_mut().unwrap();
        assert!(land.rivers.is_some() && land.plateaus.is_some());
        (land.rivers, land.plateaus) = (None, None);
        let without = Terrain::new(seed(), &plain);
        let with = Terrain::new(seed(), varied());
        let differ = (-3000..3000)
            .step_by(37)
            .flat_map(|x| (-3000..3000).step_by(41).map(move |z| (x, z)))
            .filter(|&(x, z)| with.top(x, z) != without.top(x, z))
            .count();
        assert!(differ > 100, "rivers and plateaus changed {differ} columns");
    }

    /// How long chunks take to generate, with and without biomes: run by
    /// hand (`cargo nextest run -p defaria_server chunk_generation_time
    /// --run-ignored only --no-capture`) to compare.
    #[test]
    #[ignore]
    fn chunk_generation_time() {
        let planets: Vec<&Planet> = fixture().planets.iter().collect();
        let base = defaria_core::content::Content::load(defaria_core::content::MODS_DIR);
        let home = base.planet().unwrap().clone();
        for planet in planets.into_iter().chain([&home]) {
            if planet.shape.land().is_none() {
                continue;
            }
            let mut plain = planet.clone();
            plain.biomes = None;
            for (kind, planet) in [("without", &plain), ("with", planet)] {
                // The best of a few runs, each from scratch: the machine
                // may be busy with other work.
                let (mut best, mut chunks) = (std::time::Duration::MAX, 0);
                for _ in 0..7 {
                    let terrain = Terrain::new(seed(), planet);
                    let start = std::time::Instant::now();
                    chunks = 0;
                    for cx in 0..12 {
                        for cz in 0..12 {
                            let column = IVec2::new(cx * 9 + 62, cz * 7 - 56);
                            let top = terrain.top(column.x * 16 + 8, column.y * 16 + 8);
                            for cy in (top.div_euclid(16) - 3)..=(top.div_euclid(16) + 1) {
                                terrain.chunk(ChunkCoord(IVec3::new(column.x, cy, column.y)));
                                chunks += 1;
                            }
                        }
                    }
                    best = best.min(start.elapsed());
                }
                println!(
                    "{} {kind} biomes: {chunks} chunks in {best:.0?}, {:.2?} each",
                    planet.id,
                    best / chunks
                );
            }
        }
    }
}
